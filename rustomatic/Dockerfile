# Rustomatic API image: builds the Rust binary, downloads the pre-built
# indexes, and produces a small self-contained runtime image that serves
# the Words.ninja API on port 8000.
#
#   docker buildx build --platform linux/amd64 -t andrewsbw/wordsninja-api:latest -f rustomatic/Dockerfile --push .
#   docker run --rm -p 8000:8000 andrewsbw/wordsninja-api
#   docker run --rm andrewsbw/wordsninja-api find-expr /data/wikipedia.index '<listen>' | head
#
# The build context is the repository root.

# Stage 1: compile. Runs on the build host's own architecture and
# cross-compiles for the target, so building linux/amd64 on an Apple
# Silicon machine does not have to run rustc under emulation.
FROM --platform=$BUILDPLATFORM rust:1-bookworm AS builder
ARG TARGETARCH
RUN apt-get update && apt-get install -y --no-install-recommends gcc-x86-64-linux-gnu gcc-aarch64-linux-gnu libc6-dev-amd64-cross libc6-dev-arm64-cross \
    && rm -rf /var/lib/apt/lists/*
RUN case "$TARGETARCH" in \
      amd64) echo x86_64-unknown-linux-gnu ;; \
      arm64) echo aarch64-unknown-linux-gnu ;; \
      *) echo "unsupported TARGETARCH $TARGETARCH" >&2; exit 1 ;; \
    esac > /rust-target && rustup target add "$(cat /rust-target)"
ENV CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CARGO_PROFILE_RELEASE_STRIP=true
WORKDIR /build
COPY rustomatic/Cargo.toml rustomatic/Cargo.lock* ./
# Warm the dependency cache with a stub crate so source edits rebuild fast.
RUN mkdir -p src/bin && echo 'fn main() {}' > src/bin/rustomatic.rs && echo '' > src/lib.rs \
    && cargo build --release --target "$(cat /rust-target)" 2>/dev/null || true
COPY rustomatic/src ./src
RUN touch src/lib.rs src/bin/rustomatic.rs \
    && cargo build --release --target "$(cat /rust-target)" \
    && cp "target/$(cat /rust-target)/release/rustomatic" /rustomatic

# Stage 2: index files (their own layer so they are cached across rebuilds)
FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS indexer
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /data
RUN curl -L -o wikipedia.index \
    https://github.com/bandrews/wordsdotninja/releases/download/wikipedia.2025-05-21/wikipedia-2025-05-21.index
RUN curl -L -o 12dicts.index \
    https://github.com/bandrews/wordsdotninja/releases/download/wikipedia.2025-05-21/12dicts.index

# Stage 3: runtime
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /rustomatic /usr/local/bin/rustomatic
# Tool-name aliases so the classic commands keep working.
RUN for t in find-expr find-anagrams find-phone-words dump-index explore-index make-index merge-indexes remove-markup; do \
      ln -s /usr/local/bin/rustomatic /usr/local/bin/$t; done
COPY --from=indexer /data/ /data/

ENV RUSTOMATIC_DATA_DIR=/data \
    RUSTOMATIC_LISTEN=0.0.0.0:8000 \
    NUTRIMATIC_MAX_COMPUTATION=1000000 \
    NUTRIMATIC_CPU_LIMIT=30 \
    RUST_LOG=info

EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD curl -f http://localhost:8000/health || exit 1

ENTRYPOINT ["/usr/local/bin/rustomatic"]
CMD ["serve"]
