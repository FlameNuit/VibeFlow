# Template, never tested. From the root of the project:
#   docker build -f packaging/docker/Dockerfile -t vibeflow .
#   docker run -p 127.0.0.1:3011:3011 -v vibeflow:/data vibeflow
# Queue mode, a worker (same volume, same database and same variables as the servers):
#   docker run -e MODE=queue -e REDIS_URL=... -v vibeflow:/data --entrypoint vibeflow vibeflow worker --data-dir /data
FROM rust:1-bookworm AS build
RUN rustup target add wasm32-unknown-unknown && cargo install trunk --locked
WORKDIR /src
COPY . .
RUN cd crates/frontend/vibeflow-ui && trunk build --release
RUN cargo build --release -p vibeflow-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git bash && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 vibeflow && mkdir /data && chown vibeflow /data
COPY --from=build /src/target/release/vibeflow /usr/local/bin/vibeflow
COPY LICENSE NOTICE /usr/share/doc/vibeflow/
USER vibeflow
VOLUME /data
EXPOSE 3011
ENTRYPOINT ["vibeflow", "start", "--host", "0.0.0.0", "--data-dir", "/data"]
