# Rustomatic API image: builds the Rust binary, downloads the pre-built
# indexes, and produces a small self-contained runtime image that serves
# the Words.ninja API on port 8000.
#
#   docker build -f rustomatic/Dockerfile -t wordsninja/api .
#   docker run --rm -p 8000:8000 wordsninja/api
#   docker run --rm wordsninja/api find-expr /data/wikipedia.index '<listen>' | head
#
# The build context is the repository root.

# Stage 1: compile
FROM rust:1-bookworm AS builder
WORKDIR /build
COPY rustomatic/Cargo.toml rustomatic/Cargo.lock* ./
# Warm the dependency cache with a stub crate so source edits rebuild fast.
RUN mkdir -p src/bin && echo 'fn main() {}' > src/bin/rustomatic.rs && echo '' > src/lib.rs \
    && cargo build --release 2>/dev/null || true
COPY rustomatic/src ./src
RUN touch src/lib.rs src/bin/rustomatic.rs && cargo build --release \
    && strip target/release/rustomatic

# Stage 2: index files (their own layer so they are cached across rebuilds)
FROM debian:bookworm-slim AS indexer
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
COPY --from=builder /build/target/release/rustomatic /usr/local/bin/rustomatic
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
