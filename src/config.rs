use serde::Deserialize;
use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub struct Config {
    pub token: String,
    pub channel: u64,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    token: String,
    #[serde(default)]
    channel_id: Id,
}

/// Accepts the ID with or without quotes.
#[derive(Deserialize)]
#[serde(untagged)]
enum Id {
    Text(String),
    Number(u64),
}

impl Default for Id {
    fn default() -> Self {
        Id::Text(String::new())
    }
}

pub fn load(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse(&text)
}

fn parse(text: &str) -> Result<Config, String> {
    // The parser's own message could quote the token, so it is not shown.
    let raw: Raw = toml::from_str(text)
        .map_err(|_| "config.toml is not valid; keep the quotes around both values".to_string())?;
    let token = raw.token.trim().trim_start_matches("Bot ").to_string();
    if token.is_empty() {
        return Err("token is empty in config.toml".into());
    }
    let channel = match raw.channel_id {
        Id::Number(n) => n,
        Id::Text(t) if t.trim().is_empty() => return Err("channel_id is empty in config.toml".into()),
        Id::Text(t) => t
            .trim()
            .parse()
            .map_err(|_| "channel_id in config.toml must be only digits".to_string())?,
    };
    if channel == 0 {
        return Err("channel_id in config.toml cannot be 0".into());
    }
    Ok(Config { token, channel })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_quoted_and_bare_ids() {
        let want = Config { token: "abc".into(), channel: 42 };
        assert_eq!(parse("token = \"abc\"\nchannel_id = \"42\"").unwrap(), want);
        assert_eq!(parse("token = \" abc \"\nchannel_id = 42").unwrap(), want);
    }

    #[test]
    fn explains_what_is_missing() {
        let example = include_str!("../config/config.example.toml");
        assert!(parse(example).unwrap_err().contains("token is empty"));
        assert!(parse("token = \"a\"").unwrap_err().contains("channel_id is empty"));
        assert!(parse("token = \"a\"\nchannel_id = \"general\"").unwrap_err().contains("digits"));
        assert!(!parse("token = secret").unwrap_err().contains("secret"));
    }
}
