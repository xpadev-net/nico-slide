FROM rust:1.94-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY server ./server
COPY src-tauri ./src-tauri
COPY participant ./participant
RUN cargo build --release --locked -p nico-server

FROM debian:bookworm-slim
WORKDIR /app
COPY --from=build /app/target/release/nico-server /app/server
USER 10001:10001
ENV PORT=3000
EXPOSE 3000
ENTRYPOINT ["/app/server"]
