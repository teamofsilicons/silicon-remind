# syntax=docker/dockerfile:1.7

# Remind's programs. `docker build .` makes the small image for pods (the last stage); `--target
# runtime` makes the one for compose.yaml and for the server Remind runs on today.
#
# The Debian of the builder. Change it together with the distroless image below. Today's server has no
# Docker and runs the programs directly, so its build stays on `--build-arg DEBIAN=bookworm`:
# programs built on a newer Debian may not start there.
ARG DEBIAN=trixie
FROM rust:1-${DEBIAN} AS builder

# tzdata-legacy: since Debian 13, old zone names like Asia/Calcutta are a package of their own.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates cmake clang pkg-config tzdata \
        $(apt-cache search --names-only '^tzdata-legacy$' | cut -d' ' -f1) \
    && test -e /usr/share/zoneinfo/Asia/Calcutta \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /workspace

COPY rust-toolchain.toml ./
RUN rustup show active-toolchain || rustup toolchain install

COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY migrations ./migrations
COPY testing ./testing
COPY crates ./crates
COPY src ./src

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/workspace/target,sharing=locked \
    cargo build --locked --release -p silicon-remind --bins \
    && for program in server api worker migrate; do \
        install -D -m 0755 "target/release/remind-$program" "/opt/remind/bin/remind-$program"; \
    done

FROM debian:${DEBIAN}-slim AS runtime

RUN apt-get update \
    && apt-get install --yes --no-install-recommends busybox ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 remind \
    && useradd --uid 10001 --gid remind --no-create-home \
        --home-dir /nonexistent --shell /usr/sbin/nologin remind

COPY --from=builder /usr/share/zoneinfo /usr/share/zoneinfo
COPY --from=builder /opt/remind/bin/ /usr/local/bin/

USER 10001:10001
WORKDIR /app

ENV RUST_BACKTRACE=0

EXPOSE 8080 9090
STOPSIGNAL SIGTERM

ENTRYPOINT ["/usr/local/bin/remind-api"]

# No shell, no package manager, not root. The programs read the time zone files, so every name that
# Remind accepts needs one here. The certificates of the database come with the pod:
# /certificates/rds.pem.
FROM gcr.io/distroless/cc-debian13:nonroot AS pod

COPY --from=builder /usr/share/zoneinfo /usr/share/zoneinfo
COPY --from=builder /opt/remind/bin/remind-server /server
COPY --from=builder /opt/remind/bin/remind-worker /remind-worker

ENV RUST_BACKTRACE=0

EXPOSE 8080
STOPSIGNAL SIGTERM

ENTRYPOINT ["/server"]
CMD ["serve"]
