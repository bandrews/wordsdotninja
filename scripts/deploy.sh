#!/usr/bin/env bash
#
# Build the Docker images, push them to Docker Hub, and restart the
# Kubernetes deployments that run them.
#
#   scripts/deploy.sh                    everything
#   scripts/deploy.sh api frontend       only these (api, api-legacy, frontend)
#
#   --dry-run      print the commands instead of running them
#   --no-build     only restart (the images are already pushed)
#   --no-restart   only build and push
#   -y, --yes      don't ask for confirmation
#
# You need to be logged in to Docker Hub (docker login), and kubectl's current
# context has to be the cluster; set KUBE_CONTEXT to use another one.
#
# Images are tagged `latest`, which the cluster runs, and with the commit, to
# go back to:
#   kubectl -n wordsninja set image deployment/api api=andrewsbw/wordsninja-api:<commit>
#
# api-legacy compiles the C++ tools. On an Apple silicon Mac that is emulated
# and slow unless Docker still has it cached; leave it out if it hasn't changed.

# Written for bash 3.2, which is what macOS has. Needs Unix line endings, which
# .gitattributes sees to.
set -euo pipefail

HUB=${HUB:-andrewsbw}
NAMESPACE=wordsninja
PLATFORM=linux/amd64

die() { echo "deploy: $*" >&2; exit 1; }

dry_run='' build=1 restart=1 yes='' components=''
while [ $# -gt 0 ]; do
  case $1 in
    --dry-run) dry_run=1 ;;
    --no-build) build='' ;;
    --no-restart) restart='' ;;
    -y | --yes) yes=1 ;;
    -h | --help) sed -n '3,/^$/{/^#/!q;s/^# \{0,1\}//;p;}' "$0"; exit 0 ;;
    api | api-legacy | frontend) components="$components $1" ;;
    *) die "don't know '$1' (try --help)" ;;
  esac
  shift
done
components=${components:- api api-legacy frontend}
[ -n "$build$restart" ] || die "--no-build and --no-restart leave nothing to do"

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
    -t "$image:latest" -t "$image:$commit" --push "$context"
}

# Restart deployments and wait until the new pods are serving.
restart_and_wait() {
  local name
  for name in "$@"; do run "${KUBECTL[@]}" rollout restart "deployment/$name"; done
  for name in "$@"; do
    # Generous, because the API images carry the dictionaries (over 1 GB).
    run "${KUBECTL[@]}" rollout status "deployment/$name" --timeout=15m ||
      die "$name did not come up. The old pods keep serving; look at: ${KUBECTL[*]} describe pods -l app=$name"
  done
}

# --- Check what can be checked before spending time on builds.

commit=$(git rev-parse --short=12 HEAD)
warning=''
if [ -n "$build" ]; then
  [ -n "$dry_run" ] || git diff --quiet HEAD -- ||
    die "there are uncommitted changes; commit or stash them so the images match a commit"
  if git fetch --quiet origin main 2>/dev/null; then
    [ "$(git rev-parse HEAD)" = "$(git rev-parse FETCH_HEAD)" ] || warning="this is not the latest commit on origin/main"
  else
    warning="couldn't reach origin to check that this is the latest commit"
  fi
  if [ -z "$dry_run" ]; then
    docker buildx version >/dev/null 2>&1 || die "docker buildx is not available"
    docker info >/dev/null 2>&1 || die "the Docker daemon is not running"
  fi
fi
if [ -n "$restart" ] && [ -z "$dry_run" ]; then
  command -v kubectl >/dev/null || die "kubectl is not installed"
  for c in $components; do
    "${KUBECTL[@]}" get deployment "$c" >/dev/null || die "can't find deployment $c in namespace $NAMESPACE (is this the right cluster?)"
  done
fi

echo "Commit:     $commit $(git log -1 --format=%s)"
[ -z "$warning" ] || echo "WARNING:    $warning"
echo "Components:$components"
[ -z "$build" ] || echo "Push to:    $HUB/wordsninja-* on Docker Hub"
[ -z "$restart" ] || echo "Restart in: ${KUBE_CONTEXT:-$(kubectl config current-context 2>/dev/null || echo 'no current kubectl context')}, namespace $NAMESPACE"
if [ -z "$yes$dry_run" ]; then
  printf 'Go ahead? [y/N] '
  read -r answer || answer=
  case $answer in y | Y | yes) ;; *) die "cancelled" ;; esac
fi

# --- Push every image before restarting anything, so that a failed build
# leaves the cluster alone.

if [ -n "$build" ]; then
  for c in $components; do build_and_push "$c"; done
fi

# The APIs go first: a new frontend may rely on them.
if [ -n "$restart" ]; then
  apis='' frontend=''
  for c in $components; do
    case $c in frontend) frontend=frontend ;; *) apis="$apis $c" ;; esac
  done
  # shellcheck disable=SC2086 # split into words on purpose
  [ -z "$apis" ] || restart_and_wait $apis
  [ -z "$frontend" ] || restart_and_wait frontend

  run curl -fsS --max-time 20 -o /dev/null https://words.ninja/
  run curl -fsS --max-time 20 https://api.words.ninja/health
  echo
fi
echo "Done."
