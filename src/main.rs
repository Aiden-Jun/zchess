use serenity::all::{ActivityData, Client, GatewayIntents};
use std::{path::Path, sync::Arc, time::Duration};
use zchess::{bot::{Bot, Handler}, config::{self, Config}, store::Store};

const RETRY: Duration = Duration::from_secs(10);

#[tokio::main]
async fn main() {
    tokio::select! {
        _ = run() => {}
        _ = stop_signal() => println!("Stopping"),
    }
}

async fn run() {
    let config_path = std::env::var("ZCHESS_CONFIG").unwrap_or("config/config.toml".into());
    let data = std::env::var("ZCHESS_DATA").unwrap_or("data".into());
    let mut refused: Option<Config> = None;
    loop {
        let config = wait_for_config(Path::new(&config_path), refused.as_ref()).await;
        let store = std::fs::create_dir_all(&data)
            .map_err(|e| e.to_string())
            .and_then(|_| Store::open(&Path::new(&data).join("games.json")));
        let store = match store {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        };
        let handler = Handler(Arc::new(Bot::new(config.channel, store)));
        // Slash commands, menus and buttons need no special permissions to read.
        let client = Client::builder(&config.token, GatewayIntents::GUILDS)
            .activity(ActivityData::playing("chess"))
            .event_handler(handler)
            .await;
        let result = match client {
            Ok(mut c) => c.start().await,
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            eprintln!("Discord connection failed: {e}");
            let text = e.to_string().to_lowercase();
            if text.contains("401") || text.contains("unauthorized") || text.contains("authentication") || text.contains("token") {
                eprintln!("Discord did not accept the token. Fix config.toml and ZChess will try again.");
                refused = Some(config);
            }
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// Waits until the settings are filled in, and differ from any Discord refused.
async fn wait_for_config(path: &Path, refused: Option<&Config>) -> Config {
    let mut said = String::new();
    loop {
        match config::load(path) {
            Ok(c) if refused != Some(&c) => return c,
            Ok(_) => {}
            Err(why) if why != said => {
                println!("Waiting for settings: {why}");
                said = why;
            }
            Err(_) => {}
        }
        tokio::time::sleep(RETRY).await;
    }
}

async fn stop_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("signals are available");
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
