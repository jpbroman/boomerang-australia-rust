# Boomerang Australia in Rust

A dependency-free Rust implementation of the same card game as the C++ project in
`../code-CPP`. It builds on Linux or macOS with a stable Rust toolchain and POSIX
sockets. The game rules, terminal prompts, scoring, ranking, and wire protocol
match the C++ version; a seeded four-bot game produces byte-identical output.

If `cargo` is not on your `PATH`, source `~/.cargo/env` first (or call
`~/.cargo/bin/cargo` directly).

```sh
cargo build --release
```

Start a server with the number of human players and bots. The total must be
between two and four. Start one client per human player in a separate terminal.

```sh
./target/release/boomerang-australia 1 1
./target/release/boomerang-australia 127.0.0.1
```

The server listens on TCP port 2048 when human players are present. The client
uses the Rust or C++ server. Its length-prefixed text protocol differs from the
Java application's object-stream protocol.

Select cards by their displayed letter or symbol, and activities by number.
Enter `0` to skip an activity. The server retries invalid choices and replaces
disconnected players with bots. To run a complete game without networking:

```sh
./target/release/boomerang-australia 0 4
```

## Project layout

- `src/deck.rs` — the 28 Australia cards and scoring metadata.
- `src/game.rs` — drafting, scoring, regional bonuses, bot choices, and ranking.
- `src/rng.rs` — a `std::mt19937`-compatible generator and shuffle for reproducible games.
- `src/net.rs` — TCP server/client with `M` / `Q` / `A` / `F` frames.
- `src/main.rs` — command-line parsing.

## Testing

```sh
cargo test
```

The tests cover input parsing, card data, generator/shuffle parity with
libstdc++, complete four-bot games, and bot fallback after a disconnect.

See `architecture.mmd` and `flowchart.mmd` for structure and control flow, and
`dynamics.mmd` for the runtime message flow between CLI, sockets, exchange,
engine, RNG, and log. Rendered PNG versions are in `diagrams/`.
