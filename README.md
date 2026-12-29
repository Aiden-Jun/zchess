<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.png">
  <img src="assets/logo.png" alt="ZChess logo: a chess king" width="180">
</picture>

# ZChess

**A self-hosted Discord bot for playing chess against friends or a built-in engine.**

[![Platform: Discord](https://img.shields.io/badge/platform-Discord-5865F2)](https://discord.com/developers/applications)
[![Rust 1.93](https://img.shields.io/badge/rust-1.93-B7410E)](Dockerfile)

[Install](#install) · [Usage](#usage) · [Configuration](#configuration) · [Security](#security) · [Development](#development)

</div>

ZChess runs in one Discord channel and posts each position as an image, with menus of legal moves below it. A single
Rust process handles the bot and the chess engine, and saves games to a local file after every change.

- Play the engine at three levels, or challenge a friend.
- Pick moves from menus, or type them as `e4`, `Nf3` or `e2e4`.
- Run many games at once, one per person.
- Resume games after a restart, including any engine reply that was cut short.
- Offer draws, resign or start a rematch with buttons.

## Install

You need Git and Docker with Compose.

```bash
git clone https://github.com/Aiden-Jun/zchess.git && cd zchess && mkdir -p data && install -m 600 config/config.example.toml config/config.toml && docker compose up -d --build
```

The bot starts and waits for its settings:

1. In the [Discord Developer Portal](https://discord.com/developers/applications), create an app and copy its token
   from **Bot**. No privileged intents are needed.
2. Under **OAuth2 > URL Generator**, select the `bot` and `applications.commands` scopes. Then select **View Channels**,
   **Send Messages**, **Embed Links**, **Attach Files** and **Read Message History**.
3. Open the generated link to add the bot to your server.
4. Put the token and channel ID in `config/config.toml`. To get the ID, turn on Developer Mode in Discord, right-click
   the channel and copy its ID.

ZChess connects within about 10 seconds. Run `docker compose logs` to check for `Playing in channel`.

On Linux, if `id -u` does not print `1000`, set [`ZCHESS_UID` and `ZCHESS_GID`](#configuration) or the container cannot
read its settings.

## Usage

| Command | Description |
|---|---|
| `/play` | Play the engine at medium level |
| `/play level:hard` | Play the engine at `easy`, `medium` or `hard` |
| `/play friend:@name` | Challenge a friend |
| `/move move:e4` | Type a move instead of using the menus |
| `/board` | Show your game again |
| `/help` | Show how to play |

The levels play at about 900, 1370 and 2370 Elo. These are estimates on Stockfish's scale, not Chess.com or Lichess
ratings.

## Configuration

Set these in `config/config.toml`. After changing them on a connected bot, run `docker compose restart`.

| Setting | Default | Description |
|---|---|---|
| `token` | Empty, required | Discord bot token |
| `channel_id` | Empty, required | Channel where games are played |

Set these in a `.env` file next to `compose.yaml`, then run `docker compose up -d`.

| Variable | Default | Description |
|---|---|---|
| `ZCHESS_UID` | `1000` | User ID the container runs as |
| `ZCHESS_GID` | `1000` | Group ID the container runs as |

## Security

> [!WARNING]
> Anyone with your bot token can control the bot. Never commit or share `config/config.toml`. If the token leaks, reset
> it in the Developer Portal right away.

- Keep `config/config.toml` at mode `600`, because the token is stored as plain text.
- Grant only the permissions listed above, to limit the damage if the token leaks.
- Keep `data/` private and backed up. It holds players' Discord user IDs and the only copy of unfinished games.

## Development

| Command | Description |
|---|---|
| `cargo test` | Run the tests |
| `cargo run` | Run the bot without Docker, on macOS or Linux |
| `cargo run --release --bin elo -- <stockfish> <level> <elo,...> <games each> [ms per move]` | Measure a level against a Stockfish binary |

Outside Docker, these variables set the file locations:

| Variable | Default | Description |
|---|---|---|
| `ZCHESS_CONFIG` | `config/config.toml` | Settings file |
| `ZCHESS_DATA` | `data` | Folder for saved games |

## License

Copyright (C) 2026 Aiden Jun. ZChess is licensed under the [GNU GPL](LICENSE), version 3 or any later version.

The piece shapes are by Colin M.L. Burnett, used under the BSD license. See [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).
