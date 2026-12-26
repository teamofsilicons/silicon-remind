# syntax=docker/dockerfile:1.7

# Remind's programs. `docker build .` makes the small image for pods (the last stage); `--target
# runtime` makes the one for compose.yaml and for the server Remind runs on today.
FROM rust:1.98.0-bookworm AS builder

RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates cmake clang curl pkg-config \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /workspace

COPY Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml ./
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

# The authorities that sign the certificates of Amazon's databases. The database address names
# this file (sslmode=verify-full, sslrootcert), at the same place as on the server of today.
RUN curl --fail --silent --show-error --location --retry 3 \
        https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem \
        --output /opt/remind/aws-rds-global-bundle.pem \
    && grep -q 'BEGIN CERTIFICATE' /opt/remind/aws-rds-global-bundle.pem \
    && chmod 0644 /opt/remind/aws-rds-global-bundle.pem

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install --yes --no-install-recommends busybox ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 remind \
    && useradd --uid 10001 --gid remind --no-create-home \
        --home-dir /nonexistent --shell /usr/sbin/nologin remind

COPY --from=builder /opt/remind/bin/ /usr/local/bin/

USER 10001:10001
WORKDIR /app

ENV RUST_BACKTRACE=0

EXPOSE 8080 9090
STOPSIGNAL SIGTERM

ENTRYPOINT ["/usr/local/bin/remind-api"]

# No shell, no package manager, not root. It holds time zone files, which the program reads.
FROM gcr.io/distroless/cc-debian12:nonroot AS pod

COPY --from=builder /opt/remind/bin/remind-server /server
COPY --from=builder /opt/remind/bin/remind-worker /remind-worker
COPY --from=builder /opt/remind/aws-rds-global-bundle.pem /opt/silicon-remind/aws-rds-global-bundle.pem

ENV RUST_BACKTRACE=0

EXPOSE 8080
STOPSIGNAL SIGTERM

ENTRYPOINT ["/server"]
CMD ["serve"]
