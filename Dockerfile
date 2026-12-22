FROM rust:1.93-slim-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
# Build the libraries first, so code changes rebuild quickly.
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs && cargo build --release --locked --bin zchess
COPY src src
RUN touch src/main.rs src/lib.rs && cargo build --release --locked --bin zchess

FROM gcr.io/distroless/cc-debian13
COPY --from=build /app/target/release/zchess /zchess
ENV ZCHESS_CONFIG=/config/config.toml ZCHESS_DATA=/data
CMD ["/zchess"]
