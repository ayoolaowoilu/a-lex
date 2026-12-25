FROM rust:1-bookworm

WORKDIR /app
COPY a-lex-server/Cargo.toml a-lex-server/Cargo.lock ./a-lex-server/
COPY a-lex-server/src ./a-lex-server/src
COPY src ./src
COPY site ./site
RUN cargo build --locked --release --manifest-path a-lex-server/Cargo.toml --bin alex-server

RUN useradd --create-home --uid 10001 alex \
    && mkdir -p /app/uploads \
    && chown -R alex:alex /app /home/alex

USER alex
EXPOSE 8080
CMD ["./a-lex-server/target/release/alex-server"]
