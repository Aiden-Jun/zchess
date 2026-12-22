# ZChess

Chess for one Discord channel, played with menus. Challenge a friend or play ZChess itself.

| Command | What it does |
|---|---|
| `/play` | Play ZChess (add `level` for easy, medium or hard) |
| `/play @friend` | Challenge a friend |
| `/board` | Show your game again |
| `/move e4` | Type a move instead of using the menus |
| `/help` | How to play |

To move, pick a piece in the menu under the board, then pick where it goes. Any number of games can run at once,
one per person, and they survive restarts.

## Set up

1. In the [Discord Developer Portal](https://discord.com/developers/applications), create an app. Under **Bot**, get
   its token. No privileged intents are needed.
2. Under **OAuth2 > URL Generator**, tick `bot` and `applications.commands`, then **View Channels**,
   **Send Messages**, **Embed Links**, **Attach Files** and **Read Message History**. Open the link to invite it.
3. Copy the settings file and fill in the token and channel ID:

   ```bash
   mkdir -p data && cp config/config.example.toml config/config.toml && chmod 600 config/config.toml && nano config/config.toml
   ```

4. Start it:

   ```bash
   docker compose up -d --build
   ```

If the settings are blank or Discord refuses the token, ZChess waits and rechecks the file every 10 seconds.
After changing settings on a running bot, use `docker compose restart`. The container runs as user 1000; set
`ZCHESS_UID` and `ZCHESS_GID` if your user differs.

## Develop

```bash
cargo test
```

The piece shapes are by Colin M.L. Burnett (BSD licence option).
