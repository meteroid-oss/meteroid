# syntax=docker/dockerfile:1
# The all-in-one `standalone` binary: API, workers and metering in one process, for a single node.
FROM lukemathwalker/cargo-chef:latest-rust-1.96.0-trixie AS chef
ARG CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse
ENV CARGO_NET_GIT_FETCH_WITH_CLI=true
WORKDIR /opt/src
# The pinned toolchain, before the cook: else `COPY . .` switches compilers and every cooked
# dependency is compiled again.
COPY rust-toolchain.toml .
RUN rustup toolchain install

FROM chef AS planner
COPY . .
# The Enterprise edition when ee/ is present, the open-source edition otherwise.
# EDITION=oss|enterprise overrides.
ARG EDITION=auto
RUN edition="$EDITION"; \
    if [ "$edition" = auto ]; then [ -d ee ] && edition=enterprise || edition=oss; fi; \
    mkdir -p /opt/chef && echo "$edition" > /opt/chef/edition && \
    cargo chef prepare --recipe-path /opt/chef/recipe.json && \
    if [ "$edition" = enterprise ]; then (cd ee && cargo chef prepare --recipe-path /opt/chef/recipe-ee.json); fi

FROM chef AS builder
ARG PROTO_VERSION=21.8

ARG PROTO_ARCH
ARG GRPC_HEALTH_PROBE_ARCH

RUN test -n "$PROTO_ARCH" || (echo "PROTO_ARCH not set" && false)
RUN test -n "$GRPC_HEALTH_PROBE_ARCH" || (echo "GRPC_HEALTH_PROBE_ARCH not set" && false)

RUN apt-get update

# install needed packages
RUN DEBIAN_FRONTEND=noninteractive && \
    apt-get -y install --no-install-recommends curl pkg-config unzip build-essential libssl-dev openssl cmake clang wget

# Install protoc
RUN wget https://github.com/protocolbuffers/protobuf/releases/download/v${PROTO_VERSION}/protoc-${PROTO_VERSION}-linux-${PROTO_ARCH}.zip && \
    unzip protoc*.zip && \
    mv bin/protoc /usr/local/bin && \
    mv include/google /usr/local/include

# Install grpc health checker
RUN GRPC_HEALTH_PROBE_VERSION=v0.4.61 && \
    wget -qO/bin/grpc_health_probe https://github.com/grpc-ecosystem/grpc-health-probe/releases/download/${GRPC_HEALTH_PROBE_VERSION}/grpc_health_probe-linux-${GRPC_HEALTH_PROBE_ARCH} && \
    chmod +x /bin/grpc_health_probe

# Cleanup
RUN apt-get clean; \
    rm -rf /var/lib/apt/lists/*

# Compiles through sccache when the build is given the GitHub Actions cache (ACTIONS_* secrets),
# so a commit recompiles only the crates it changed. Without them, plain cargo.
ARG SCCACHE_VERSION=0.12.0
RUN name=sccache-v${SCCACHE_VERSION}-$(uname -m)-unknown-linux-musl && \
    curl -sSfL https://github.com/mozilla/sccache/releases/download/v${SCCACHE_VERSION}/$name.tar.gz \
      | tar xz -C /usr/local/bin --strip-components=1 $name/sccache && \
    printf '%s\n' 'if [ -n "$ACTIONS_RUNTIME_TOKEN" ]; then export RUSTC_WRAPPER=sccache SCCACHE_GHA_ENABLED=true; fi' > /opt/sccache-env

COPY --from=planner /opt/chef /opt/chef

ARG PROFILE
ARG CI
# Build dependencies & cache. ee/ is its own workspace: its recipe is cooked over the root
# skeleton, which holds the path dependencies it reaches outside ee/.
RUN --mount=type=secret,id=ACTIONS_RESULTS_URL,env=ACTIONS_RESULTS_URL \
    --mount=type=secret,id=ACTIONS_RUNTIME_TOKEN,env=ACTIONS_RUNTIME_TOKEN \
    . /opt/sccache-env && \
    if [ "$(cat /opt/chef/edition)" = enterprise ]; then \
      cargo chef cook --recipe-path /opt/chef/recipe.json --no-build && mkdir -p ee && \
      cd ee && CARGO_TARGET_DIR=/opt/src/target cargo chef cook --recipe-path /opt/chef/recipe-ee.json --profile $PROFILE --package meteroid-enterprise-standalone --features metering-server; \
    else \
      cargo chef cook --recipe-path /opt/chef/recipe.json --profile $PROFILE --package meteroid-oss-standalone --features metering-server; \
    fi
# Build application. The target directory is dropped in the same layer: it changes on every
# commit, and exporting it to the build cache would evict the cooked dependencies above.
COPY . .

# The license public key, when provided; only the Enterprise edition verifies licenses
ARG LICENSE_PUBLIC_KEY_PEM
RUN if [ -n "$LICENSE_PUBLIC_KEY_PEM" ] && [ -d ee/crates/enterprise-license ]; then \
      echo "$LICENSE_PUBLIC_KEY_PEM" > ee/crates/enterprise-license/keys/public.pem; \
    fi

# Reported by the anonymous instance report; a release build passes its tag.
ARG METEROID_VERSION

# The edition the planner chose.
RUN --mount=type=secret,id=ACTIONS_RESULTS_URL,env=ACTIONS_RESULTS_URL \
    --mount=type=secret,id=ACTIONS_RUNTIME_TOKEN,env=ACTIONS_RUNTIME_TOKEN \
    . /opt/sccache-env && \
    if [ "$(cat /opt/chef/edition)" = enterprise ]; then \
      cd ee && CARGO_TARGET_DIR=/opt/src/target cargo build --locked -p meteroid-enterprise-standalone --bin standalone --features metering-server --profile $PROFILE; \
    else \
      cargo build --locked -p meteroid-oss-standalone --bin standalone --features metering-server --profile $PROFILE; \
    fi && \
    { [ -z "$RUSTC_WRAPPER" ] || sccache --show-stats; } && \
    out=/opt/src/target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE") && \
    install -D -t /opt/bin "$out/standalone" && rm -rf /opt/src/target


FROM debian:trixie-slim AS runtime
COPY LICENSE /usr/share/doc/meteroid/LICENSE
# Official images send the anonymous daily report (docs.meteroid.com/self-hosting/telemetry); METEROID_TELEMETRY=off stops it.
ENV METEROID_TELEMETRY=on \
    METEROID_DEPLOYMENT=docker-standalone \
    METERING_INGEST_SINK=clickhouse
RUN apt-get update && \
    apt-get upgrade -y && \
    apt-get install --no-install-recommends -y ca-certificates libssl3 && \
    rm -rf /var/lib/apt/lists/*
COPY --from=builder /opt/bin/standalone /usr/local/bin/standalone
COPY --from=builder /bin/grpc_health_probe /bin/grpc_health_probe

RUN groupadd --system md --gid 151 \
    && useradd --system --gid md --uid 151 md

USER md

EXPOSE 50061 50062 8084

CMD ["standalone"]
