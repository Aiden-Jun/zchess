//! One game: who plays, the moves so far, and how it ends.

use crate::engine::{self, Level};
use serde::{Deserialize, Serialize};
use shakmaty::{Chess, Color, Move, Position, Role, Square, san::San, san::SanPlus, uci::UciMove};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Player {
    Human(u64),
    Engine(Level),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Checkmate { winner: Color },
    Resigned { winner: Color },
    Stalemate,
    Repetition,
    FiftyMoves,
    Material,
    Agreed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Game {
    pub id: u64,
    pub white: Player,
    pub black: Player,
    /// Every move so far, as UCI text such as `e2e4`.
    pub moves: Vec<String>,
    /// The Discord message showing this game.
    #[serde(default)]
    pub message: Option<u64>,
    /// The person whose draw offer is waiting for an answer.
    #[serde(default)]
    pub draw_offer: Option<u64>,
}

/// The board reached by replaying a game's moves.
pub struct Table {
    pub pos: Chess,
    pub hashes: Vec<u64>,
    pub last: Option<(Square, Square)>,
    pub last_san: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct IllegalMove;

impl Game {
    pub fn new(id: u64, white: Player, black: Player) -> Game {
        Game { id, white, black, moves: Vec::new(), message: None, draw_offer: None }
    }

    pub fn player(&self, color: Color) -> Player {
        if color.is_white() { self.white } else { self.black }
    }

    pub fn has(&self, user: u64) -> bool {
        self.color_of(user).is_some()
    }

    pub fn color_of(&self, user: u64) -> Option<Color> {
        Color::ALL.into_iter().find(|&c| self.player(c) == Player::Human(user))
    }

    pub fn against_engine(&self) -> bool {
        Color::ALL.into_iter().any(|c| matches!(self.player(c), Player::Engine(_)))
    }

    pub fn turn(&self) -> Color {
        if self.moves.len().is_multiple_of(2) { Color::White } else { Color::Black }
    }

    pub fn to_move(&self) -> Player {
        self.player(self.turn())
    }

    pub fn table(&self) -> Table {
        let mut t = Table {
            pos: Chess::default(),
            hashes: vec![engine::hash(&Chess::default())],
            last: None,
            last_san: None,
        };
        for (i, text) in self.moves.iter().enumerate() {
            let uci: UciMove = text.parse().expect("stored moves are valid");
            let m = uci.to_move(&t.pos).expect("stored moves are legal");
            t.last = uci.from().zip(uci.to());
            if i + 1 == self.moves.len() {
                t.last_san = Some(SanPlus::from_move(t.pos.clone(), m).to_string());
            }
            t.pos.play_unchecked(m);
            t.hashes.push(engine::hash(&t.pos));
        }
        t
    }

    /// Checks a saved game, so a damaged file cannot stop the bot.
    pub fn is_valid(&self) -> bool {
        let mut pos = Chess::default();
        self.moves.iter().all(|text| {
            let Ok(uci) = text.parse::<UciMove>() else { return false };
            let Ok(m) = uci.to_move(&pos) else { return false };
            pos.play_unchecked(m);
            true
        })
    }

    /// Plays a move and returns the game's end, if that ended it.
    pub fn play(&mut self, m: Move) -> Option<End> {
        self.moves.push(UciMove::from_standard(m).to_string());
        self.draw_offer = None;
        self.table().end()
    }

    pub fn resign(&self, user: u64) -> Option<End> {
        Some(End::Resigned { winner: self.color_of(user)?.other() })
    }
}

impl Table {
    pub fn end(&self) -> Option<End> {
        let last = *self.hashes.last().unwrap();
        if self.pos.is_checkmate() {
            Some(End::Checkmate { winner: self.pos.turn().other() })
        } else if self.pos.is_stalemate() {
            Some(End::Stalemate)
        } else if self.pos.is_insufficient_material() {
            Some(End::Material)
        } else if self.hashes.iter().filter(|&&h| h == last).count() >= 3 {
            Some(End::Repetition)
        } else if self.pos.halfmoves() >= 100 {
            Some(End::FiftyMoves)
        } else {
            None
        }
    }

    /// Reads `e4`, `Nf3`, `nf3`, `e2e4`, `O-O`, `e8=Q` and close variants.
    pub fn parse(&self, text: &str) -> Result<Move, IllegalMove> {
        let text: String = text
            .trim()
            .chars()
            .filter(|c| !matches!(c, '+' | '#' | '!' | '?' | ' '))
            .collect();
        let lower = text.to_lowercase();
        if matches!(lower.as_str(), "o-o" | "0-0" | "oo" | "castle") {
            return self.san("O-O");
        }
        if matches!(lower.as_str(), "o-o-o" | "0-0-0" | "ooo") {
            return self.san("O-O-O");
        }
        let plain = lower.replace(['-', '='], "");
        for t in [plain.clone(), format!("{plain}q")] {
            if let Some(m) = t.parse::<UciMove>().ok().and_then(|u| u.to_move(&self.pos).ok()) {
                return Ok(m);
            }
        }
        let mut chars = text.chars();
        let first = chars.next().ok_or(IllegalMove)?;
        let capital: String = first.to_uppercase().chain(chars).collect();
        self.san(&text)
            .or_else(|_| self.san(&format!("{text}=Q")))
            .or_else(|_| self.san(&capital))
    }

    fn san(&self, text: &str) -> Result<Move, IllegalMove> {
        let san: San = text.parse().map_err(|_| IllegalMove)?;
        san.to_move(&self.pos).map_err(|_| IllegalMove)
    }

    /// Pieces that can move, strongest last, with every place each can go.
    pub fn choices(&self) -> Vec<Choice> {
        let mut out: Vec<Choice> = Vec::new();
        for m in self.pos.legal_moves() {
            let uci = UciMove::from_standard(m);
            let (Some(from), Some(to)) = (uci.from(), uci.to()) else { continue };
            let target = Target {
                to,
                uci: uci.to_string(),
                capture: m.capture(),
                promotion: m.promotion(),
                castle: m.is_castle(),
            };
            match out.iter_mut().find(|c| c.from == from) {
                Some(c) => c.targets.push(target),
                None => out.push(Choice { from, role: m.role(), targets: vec![target] }),
            }
        }
        out.sort_by_key(|c| (c.role, c.from));
        for c in &mut out {
            c.targets.sort_by_key(|t| (t.to, std::cmp::Reverse(t.promotion)));
        }
        out
    }
}

pub struct Choice {
    pub from: Square,
    pub role: Role,
    pub targets: Vec<Target>,
}

pub struct Target {
    pub to: Square,
    pub uci: String,
    pub capture: Option<Role>,
    pub promotion: Option<Role>,
    pub castle: bool,
}

#[cfg(test)]
impl Table {
    pub fn pos_first(&self) -> Move {
        self.pos.legal_moves()[0]
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn after(moves: &str) -> Game {
        let mut g = Game::new(1, Player::Human(10), Player::Human(20));
        for m in moves.split_whitespace() {
            let m = g.table().parse(m).unwrap_or_else(|_| panic!("illegal {m}"));
            g.play(m);
        }
        g
    }

    #[test]
    fn checkmate_names_the_winner() {
        let g = after("f3 e5 g4 Qh4");
        assert_eq!(g.table().end(), Some(End::Checkmate { winner: Color::Black }));
        assert_eq!(g.table().last_san.as_deref(), Some("Qh4#"));
    }

    #[test]
    fn castling_en_passant_and_promotion() {
        let g = after("e4 e5 Nf3 Nf6 Bc4 Bc5 o-o");
        assert_eq!(g.moves.last().unwrap(), "e1g1");
        let g = after("e4 a6 e5 d5 e5d6");
        assert_eq!(g.table().last_san.as_deref(), Some("exd6"));
        let g = after("a4 b5 axb5 a6 bxa6 Bb7 axb7 Nc6 bxa8");
        assert_eq!(g.moves.last().unwrap(), "b7a8q");
        let g = after("a4 b5 axb5 a6 bxa6 Bb7 axb7 Nc6 b7a8n");
        assert_eq!(g.moves.last().unwrap(), "b7a8n");
    }

    #[test]
    fn stalemate_and_repetition() {
        let g = after(
            "e3 a5 Qh5 Ra6 Qxa5 h5 h4 Rah6 Qxc7 f6 Qxd7+ Kf7 Qxb7 Qd3 Qxb8 Qh7 Qxc8 Kg6 Qe6",
        );
        assert_eq!(g.table().end(), Some(End::Stalemate));
        let g = after("Nf3 Nf6 Ng1 Ng8 Nf3 Nf6 Ng1 Ng8");
        assert_eq!(g.table().end(), Some(End::Repetition));
    }

    #[test]
    fn accepts_loose_typing_and_rejects_nonsense() {
        let t = after("").table();
        for ok in ["e4", "e2e4", "E2E4", "e2-e4", " e4! ", "nf3", "Nf3"] {
            assert!(t.parse(ok).is_ok(), "{ok}");
        }
        for bad in ["", "e5", "Ke2", "hello", "é4", "♞", "e2e4e6", "--"] {
            assert!(t.parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn choices_cover_every_legal_move() {
        let t = after("e4 e5").table();
        let n: usize = t.choices().iter().map(|c| c.targets.len()).sum();
        assert_eq!(n, t.pos.legal_moves().len());
        let c = after("e4 e5 Nf3 Nf6 Bc4 Bc5").table().choices();
        let king = c.iter().find(|c| c.role == Role::King).unwrap();
        assert!(king.targets.iter().any(|t| t.castle && t.to == Square::G1));
    }

    #[test]
    fn resigning_gives_the_other_side_the_win() {
        let g = after("e4");
        assert_eq!(g.resign(10), Some(End::Resigned { winner: Color::Black }));
        assert_eq!(g.resign(99), None);
    }
}
