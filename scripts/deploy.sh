#!/usr/bin/env bash
#
# Build the Docker images, push them to Docker Hub, and release them to the
# cluster that serves words.ninja.
#
#   scripts/deploy.sh                    everything
#   scripts/deploy.sh api frontend       only these (api, api-legacy, frontend)
#
#   --dry-run      print the commands instead of running them
#   --no-build     only release (this commit's images are already pushed)
#   --no-release   only build and push; what is live doesn't change
#   -y, --yes      don't ask for confirmation
#
# You need to be logged in to Docker Hub (docker login), and kubectl's current
# context has to be the cluster; set KUBE_CONTEXT to use another one.
#
# The live manifests are in the server-config repository (apps/wordsninja), not
# in k8s/ here. Argo CD applies them, and its Image Updater checks Docker Hub
# every two minutes and pins api and frontend to the digest that `latest` has.
# So moving `latest` is what releases those two; restarting them would only
# start the old digest again. The updater leaves api-legacy alone, which runs
# plain `latest` and does need a restart.
#
# Images are first pushed with only the commit as their tag. To go back to one:
#   docker buildx imagetools create --prefer-index=false \
#     -t andrewsbw/wordsninja-api:latest andrewsbw/wordsninja-api:<commit>
# (and for api-legacy, restart it). `kubectl set image` doesn't last: Argo CD
# undoes it.
#
# api-legacy compiles the C++ tools. On an Apple silicon Mac that is emulated
# and slow unless Docker still has it cached; leave it out if it hasn't changed.

# Written for bash 3.2, which is what macOS has. Needs Unix line endings, which
# .gitattributes sees to.
set -euo pipefail

HUB=andrewsbw # what the manifests in server-config use
NAMESPACE=wordsninja
PLATFORM=linux/amd64

die() { echo "deploy: $*" >&2; exit 1; }

dry_run='' build=1 release=1 yes='' components=''
while [ $# -gt 0 ]; do
  case $1 in
    --dry-run) dry_run=1 ;;
    --no-build) build='' ;;
    --no-release) release='' ;;
    -y | --yes) yes=1 ;;
    -h | --help) sed -n '3,/^$/{/^#/!q;s/^# \{0,1\}//;p;}' "$0"; exit 0 ;;
    api | api-legacy | frontend) components="$components $1" ;;
    *) die "don't know '$1' (try --help)" ;;
  esac
  shift
done
components=${components:- api api-legacy frontend}
[ -n "$build$release" ] || die "--no-build and --no-release leave nothing to do"

cd "$(dirname "$0")/.."

run() {
  echo "+ $*"
  [ -n "$dry_run" ] || "$@"
}

KUBECTL=(kubectl -n "$NAMESPACE")
[ -z "${KUBE_CONTEXT:-}" ] || KUBECTL=(kubectl --context "$KUBE_CONTEXT" -n "$NAMESPACE")

build_and_push() {
  local image=$HUB/wordsninja-$1 dockerfile context=.
  case $1 in
    api) dockerfile=rustomatic/Dockerfile ;;
    api-legacy) dockerfile=api/Dockerfile ;;
    frontend) dockerfile=frontend/Dockerfile context=frontend ;;
  esac
  run docker buildx build --platform "$PLATFORM" -f "$dockerfile" \
    -t "$image:$commit" --push "$context"
}

digest_of() { docker buildx imagetools inspect "$1" --format '{{.Manifest.Digest}}'; }

# Point `latest` at this commit's image. A plain copy, so that both tags have
# the same digest.
move_latest() {
  local image=$HUB/wordsninja-$1 old
  if [ -z "$dry_run" ]; then
    old=$(digest_of "$image:latest") || old=unknown
    echo "$1: latest was $image@$old"
  fi
  run docker buildx imagetools create --prefer-index=false -t "$image:latest" "$image:$commit"
}

# Wait until the Image Updater has pinned the deployment to this commit's image.
wait_for_pin() {
  local image=$HUB/wordsninja-$1 digest deadline=$((SECONDS + 600))
  if [ -n "$dry_run" ]; then
    echo "(wait for the Image Updater to pin deployment/wordsninja-$1 to $image:$commit)"
    return
  fi
  digest=$(digest_of "$image:$commit") || die "can't read the digest of $image:$commit"
  echo "Waiting for the Image Updater to pin wordsninja-$1 to $digest"
  until "${KUBECTL[@]}" get deployment "wordsninja-$1" \
    -o 'jsonpath={.spec.template.spec.containers[0].image}' | grep -qF "@$digest"; do
    [ $SECONDS -lt $deadline ] ||
      die "wordsninja-$1 was not updated in 10 minutes. Look at the logs of argocd-image-updater-controller and the wordsninja application in namespace argocd"
    sleep 10
  done
}

# Release components and wait until the new pods are serving.
release_and_wait() {
  local c
  for c in "$@"; do move_latest "$c"; done
  for c in "$@"; do
    case $c in
      api-legacy) run "${KUBECTL[@]}" rollout restart deployment/wordsninja-api-legacy ;;
      *) wait_for_pin "$c" ;;
    esac
  done
  for c in "$@"; do
    # Generous, because the API images carry the dictionaries (over 1 GB).
    run "${KUBECTL[@]}" rollout status "deployment/wordsninja-$c" --timeout=15m ||
      die "wordsninja-$c did not come up. The old pods keep serving; look at: ${KUBECTL[*]} describe pods -l app=$c"
  done
}

# --- Check what can be checked before spending time on builds.

commit=$(git rev-parse --short=12 HEAD)
warning=''
if [ -n "$build" ]; then
  # Only what goes into the images; includes untracked files, which COPY takes too.
  [ -n "$dry_run" ] || [ -z "$(git status --porcelain -- .dockerignore api frontend nutrimatic rustomatic)" ] ||
    die "there are uncommitted changes; commit or stash them so the images match a commit"
  if git fetch --quiet origin main 2>/dev/null; then
    [ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ] || warning="this is not the latest commit on origin/main"
  else
    warning="couldn't reach origin to check that this is the latest commit"
  fi
fi
if [ -z "$dry_run" ]; then
  docker buildx version >/dev/null 2>&1 || die "docker buildx is not available"
  [ -z "$build" ] || docker info >/dev/null 2>&1 || die "the Docker daemon is not running"
fi
if [ -n "$release" ] && [ -z "$dry_run" ]; then
  command -v kubectl >/dev/null || die "kubectl is not installed"
  for c in $components; do
    "${KUBECTL[@]}" get deployment "wordsninja-$c" >/dev/null || die "can't find deployment wordsninja-$c in namespace $NAMESPACE (is this the right cluster?)"
  done
fi

echo "Commit:     $commit $(git log -1 --format=%s)"
[ -z "$warning" ] || echo "WARNING:    $warning"
echo "Components:$components"
[ -z "$build" ] || echo "Push to:    $HUB/wordsninja-* on Docker Hub"
[ -z "$release" ] || echo "Release to: ${KUBE_CONTEXT:-$(kubectl config current-context 2>/dev/null || echo 'no current kubectl context')}, namespace $NAMESPACE"
if [ -z "$yes$dry_run" ]; then
  printf 'Go ahead? [y/N] '
  read -r answer || answer=
  case $answer in y | Y | yes) ;; *) die "cancelled" ;; esac
fi

# --- Push every image before releasing anything, so that a failed build
# leaves the cluster alone.

if [ -n "$build" ]; then
  for c in $components; do build_and_push "$c"; done
elif [ -z "$dry_run" ]; then
  for c in $components; do
    digest_of "$HUB/wordsninja-$c:$commit" >/dev/null || die "$HUB/wordsninja-$c:$commit has not been pushed"
  done
fi

# The APIs go first: a new frontend may rely on them.
if [ -n "$release" ]; then
  apis='' frontend=''
  for c in $components; do
    case $c in frontend) frontend=frontend ;; *) apis="$apis $c" ;; esac
  done
  # shellcheck disable=SC2086 # split into words on purpose
  [ -z "$apis" ] || release_and_wait $apis
  [ -z "$frontend" ] || release_and_wait frontend

  # The paths the ingress has: the site, and each API behind it.
  run curl -fsS --max-time 20 -o /dev/null https://words.ninja/
  for url in https://words.ninja/api/health https://words.ninja/api-legacy/health https://api.words.ninja/health; do
    run curl -fsS --max-time 20 "$url"
    echo
  done
fi
echo "Done."
