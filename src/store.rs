//! Games in progress, saved to disk after every change.

use crate::game::Game;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    next_id: u64,
    games: Vec<Game>,
}

pub struct Store {
    path: PathBuf,
    saved: Saved,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, String> {
        let mut saved: Saved = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{} is damaged: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        saved.games.retain(Game::is_valid);
        let store = Store { path: path.to_path_buf(), saved };
        store.save().map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        Ok(store)
    }

    /// Writes a new file and swaps it in, so a crash cannot leave half a file.
    fn save(&self) -> std::io::Result<()> {
        let temp = self.path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_string(&self.saved)?)?;
        std::fs::rename(temp, &self.path)
    }

    fn save_or_log(&self) {
        if let Err(e) = self.save() {
            eprintln!("could not save games: {e}");
        }
    }

    pub fn new_id(&mut self) -> u64 {
        self.saved.next_id += 1;
        self.saved.next_id
    }

    pub fn get(&self, id: u64) -> Option<&Game> {
        self.saved.games.iter().find(|g| g.id == id)
    }

    pub fn of(&self, user: u64) -> Option<&Game> {
        self.saved.games.iter().find(|g| g.has(user))
    }

    pub fn all(&self) -> &[Game] {
        &self.saved.games
    }

    /// Changes a game in place, so nothing done meanwhile is lost.
    pub fn update(&mut self, id: u64, change: impl FnOnce(&mut Game)) {
        if let Some(g) = self.saved.games.iter_mut().find(|g| g.id == id) {
            change(g);
            self.save_or_log();
        }
    }

    pub fn put(&mut self, game: Game) {
        self.saved.games.retain(|g| g.id != game.id);
        self.saved.games.push(game);
        self.save_or_log();
    }

    pub fn remove(&mut self, id: u64) {
        self.saved.games.retain(|g| g.id != id);
        self.save_or_log();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::tests::after;

    #[test]
    fn games_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("zchess-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("games.json");
        let mut s = Store::open(&path).unwrap();
        let mut g = after("e4 e5");
        g.id = s.new_id();
        s.put(g.clone());
        let mut broken = after("");
        broken.id = s.new_id();
        broken.moves = vec!["e2e5".into()];
        s.put(broken);

        let mut s = Store::open(&path).unwrap();
        assert_eq!(s.all().len(), 1, "the damaged game is dropped");
        assert_eq!(s.of(20).unwrap().moves, g.moves);
        assert_eq!(s.new_id(), 3, "numbers are not reused");
        s.remove(g.id);
        assert!(Store::open(&path).unwrap().of(10).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
