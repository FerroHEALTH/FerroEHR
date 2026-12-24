# syntax=docker/dockerfile:1
#
# The single Dockerfile for the `ferroehr-viewer` image, the third OCI image
# next to the app and postgres images. The viewer is a Laravel for Rust app:
# one binary that serves the Inertia pages, with the pages' Vite bundle
# (public/) and the root view (resources/views/) beside it under /app. The
# pages render in the browser, so the image carries no Node runtime. At
# runtime the viewer is a pure ITS-REST client of the CDR, with no database.
#
# Same two-target shape as docker/Dockerfile (docs.docker.com/build/building/multi-stage):
#
#   runtime-from-source  compose/local: one builder RUN under a persistent
#                         BuildKit cache mount on /app/target (the official
#                         Rust caching pattern, docs.docker.com/guides/rust/
#                         develop). The mount path is the SAME as the server
#                         image's, so the one workspace's artifacts are shared
#                         across both image builds and `sharing=locked`
#                         serializes their cargo phases.
#   runtime-prebuilt     CI: packaging of a context-provided native binary
#                         (bin/${TARGETARCH}/ferroehr-viewer).
#
# Both share ONE runtime-base stage, which holds the bundle, so the
# compose-built and CI-published images cannot drift. The bundle stage runs on
# the build platform and its output is the same for every target platform, so
# a multi-arch buildx needs no QEMU.
#
# RUST_VERSION is single-sourced from rust-toolchain.toml.

ARG RUST_VERSION=1.100.1

# ── bundle: the pages' Vite bundle ─────────────────────────────────────────────
# Digest-pinned node:26.15.0-trixie-slim, the version
# app/ferroehr-viewer/.node-version names, resolved 2026-12-19.
FROM --platform=$BUILDPLATFORM node:26.15.0-trixie-slim@sha256:d1bc497dd8ceb2b022365a924f667bca16d1cfe64079911ede70f426a8346818 AS bundle
WORKDIR /viewer
COPY app/ferroehr-viewer/package.json app/ferroehr-viewer/package-lock.json ./
# `--ignore-scripts`: no dependency runs code at install, as in the CI job.
RUN --mount=type=cache,target=/root/.npm,sharing=locked \
    npm ci --ignore-scripts --no-audit --no-fund
COPY app/ferroehr-viewer/ ./
RUN npm run build

# ── builder: toolchain, then cargo under the cache ──────────────────────────────
# Digest-pinned rust:1.100.1-slim-trixie (Debian 13, glibc 2.41), resolved
# 2026-12-14, same base and rationale as docker/Dockerfile
# (docs.docker.com/build/building/best-practices, pin by digest).
FROM rust:${RUST_VERSION}-slim-trixie@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS builder
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
      pkg-config ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# cargo-auditable embeds the compressed dependency list in the binary's own
# `.dep-v0` section, so a scan of this image sees the viewer's Rust
# dependencies (#3675; https://github.com/rust-secure-code/cargo-auditable).
# Same pin and install as docker/Dockerfile.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo install cargo-auditable --version 0.7.5 --locked
COPY . .
# Serial-compile escape hatch for memory-constrained hosts, the same knob and
# the same default of 2 as docker/Dockerfile (cargo reads CARGO_BUILD_JOBS
# from the environment,
# doc.rust-lang.org/cargo/reference/environment-variables.html).
ARG CARGO_BUILD_JOBS=2
ENV CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS}
# The build and the copy-out share ONE RUN because /app/target is a MOUNT: it
# exists only while a RUN that declares it executes, so the binary must be
# copied into the image filesystem before the instruction ends
# (docs.docker.com/guides/rust/develop). `--locked` holds the build to
# Cargo.lock (#2877).
RUN --mount=type=cache,target=/app/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo auditable build --release --locked -p ferroehr-viewer --bin ferroehr-viewer \
    && mkdir -p /out \
    && cp /app/target/release/ferroehr-viewer /out/

# ── runtime-base: the SHARED final base (digest-pinned distroless, non-root) ───
# gcr.io/distroless/cc-debian13:nonroot, digest-pinned, resolved 2026-12-13,
# the same base and `cc`-not-base-nossl rationale (libgcc_s.so.1) as
# docker/Dockerfile.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS runtime-base
# NUMERIC, not `nonroot:nonroot`: the kubelet cannot resolve a username against
# an image it does not read, so `runAsNonRoot: true` with a named USER refuses
# the pod (hadolint DL3066). 65532 is what the distroless `:nonroot` tag sets.
USER 65532:65532
# The app reads public/ and resources/views/ under its base path, the working
# directory. Root-owned and not writable by the runtime user.
WORKDIR /app
COPY --chown=0:0 --chmod=0555 --from=bundle /viewer/public /app/public
COPY --chown=0:0 --chmod=0555 --from=bundle /viewer/resources/views /app/resources/views
# Laravel for Rust listens on loopback by default, so the image listens on
# every interface on the documented port. The viewer's own settings are
# FERROEHR_VIEWER__<SECTION>__<KEY>. LOG_FORMAT=json writes one object per line.
ENV APP_ENV=production APP_DEBUG=false LOG_FORMAT=json SERVER_HOST=0.0.0.0 SERVER_PORT=3000
EXPOSE 3000
# Shell-less image: the healthcheck is the binary's own subcommand, which asks
# its own GET /up over loopback and exits 0 on 200, 1 otherwise.
HEALTHCHECK --interval=30s --timeout=5s --start-period=15s --retries=3 \
    CMD ["/usr/local/bin/ferroehr-viewer", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/ferroehr-viewer"]
# OCI image labels. CI (docker/metadata-action) overrides source/revision/
# version/created at build time; these are the static defaults.
ARG VERSION="0.1.0"
ARG REVISION=""
# See docker/Dockerfile for the split: build-independent keys here, the four
# build-dependent ones from the publishing workflow. base.* is read from this
# runtime stage's `FROM` by build-image.yml (scripts/lib/base-image.sh).
LABEL org.opencontainers.image.title="FerroEHR Viewer" \
      org.opencontainers.image.description="The FerroEHR Viewer: a web client of an openEHR CDR over ITS-REST, a Laravel for Rust app with Inertia and React" \
      org.opencontainers.image.url="https://ferroehr.eu/" \
      org.opencontainers.image.documentation="https://ferroehr.eu/docs/latest/" \
      org.opencontainers.image.source="https://github.com/FerroHEALTH/FerroEHR" \
      org.opencontainers.image.vendor="Cadasto B.V." \
      org.opencontainers.image.authors="Cadasto B.V. <https://www.cadasto.com/contact/>" \
      org.opencontainers.image.licenses="BUSL-1.1" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}" \
      eu.ferroehr.image.manufacturer="Cadasto B.V., Comeniusstraat 2d, 1817 MS Alkmaar, The Netherlands, info@cadasto.com" \
      eu.ferroehr.image.accompanying-documents="Information sheet and instructions for use: the assets ferroehr-v<version>-information-sheet.md and ferroehr-v<version>-instructions-for-use.md of https://github.com/FerroHEALTH/FerroEHR/releases/tag/v<version>, where <version> is this image's org.opencontainers.image.version"

# ── runtime-from-source: compose/local (COPY the in-image build) ───────────────
FROM runtime-base AS runtime-from-source
COPY --from=builder /out/ferroehr-viewer /usr/local/bin/ferroehr-viewer

# ── runtime-prebuilt: CI (COPY the context-provided native binary) ─────────────
# The viewer binary is built natively per architecture on the CI runners
# (rust:*-slim-trixie, Debian 13 glibc 2.41, matching this base) and lands in
# the context as bin/${TARGETARCH}/ferroehr-viewer.
FROM runtime-base AS runtime-prebuilt
# amd64 | arm64, supplied by buildx per platform.
ARG TARGETARCH
COPY --chmod=0755 bin/${TARGETARCH}/ferroehr-viewer /usr/local/bin/ferroehr-viewer
