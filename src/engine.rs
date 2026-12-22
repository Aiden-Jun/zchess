//! The built-in opponent: alpha-beta search over shakmaty's move generator.

use serde::{Deserialize, Serialize};
use shakmaty::{
    Bitboard, Chess, Color, EnPassantMode, Move, Position, Role,
    zobrist::Zobrist64,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Easy,
    Medium,
    Hard,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Easy, Level::Medium, Level::Hard];

    pub fn name(self) -> &'static str {
        match self {
            Level::Easy => "easy",
            Level::Medium => "medium",
            Level::Hard => "hard",
        }
    }

    /// Measured against Stockfish with `src/bin/elo.rs`; measure again if `limits` changes.
    pub fn elo(self) -> u32 {
        match self {
            Level::Easy => 900,
            Level::Medium => 1370,
            Level::Hard => 2370,
        }
    }

    /// The level as shown in choices, such as `Easy (~900 Elo)`.
    pub fn label(self) -> String {
        let name = self.name();
        format!("{}{} (~{} Elo)", name[..1].to_uppercase(), &name[1..], self.elo())
    }

    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.name() == s)
    }

    /// Depth and node limits, not time, so strength is the same on any computer.
    fn limits(self, ply: usize) -> Limits {
        match self {
            Level::Easy => Limits { depth: 1, nodes: 50_000, noise: 150 },
            Level::Medium => Limits { depth: 2, nodes: 200_000, noise: 40 },
            // A little randomness in the opening, so games differ.
            Level::Hard if ply < 6 => Limits { depth: 4, nodes: 400_000, noise: 12 },
            Level::Hard => Limits { depth: 40, nodes: 400_000, noise: 0 },
        }
    }
}

struct Limits {
    depth: i32,
    nodes: u64,
    /// Random centipawns added to or taken from each root move.
    noise: i32,
}

const MATE: i32 = 30_000;
const MATE_NEAR: i32 = 29_000;
const INF: i32 = 32_000;
const MAX_PLY: usize = 96;
const TIME_CAP: Duration = Duration::from_secs(10);
const TT_SIZE: usize = 1 << 18;

pub fn hash(pos: &Chess) -> u64 {
    pos.zobrist_hash::<Zobrist64>(EnPassantMode::Legal).0
}

/// Picks a move. `history` holds the hash of every position of the game so far,
/// the current one last. The score is in centipawns for the side to move.
pub fn choose(pos: &Chess, history: &[u64], level: Level) -> Option<(Move, i32)> {
    let limits = level.limits(history.len().saturating_sub(1));
    let mut s = Search {
        tt: vec![None; TT_SIZE],
        path: history.to_vec(),
        killers: [[None; 2]; MAX_PLY],
        quiet: Box::new([[[0; 64]; 64]; 2]),
        nodes: 0,
        limit: limits.nodes,
        start: Instant::now(),
        stopped: false,
    };
    if limits.noise > 0 {
        s.noisy_root(pos, limits.depth, limits.noise)
    } else {
        s.deepen(pos, limits.depth)
    }
}

#[derive(Clone, Copy)]
enum Bound {
    Exact,
    Lower,
    Upper,
}

#[derive(Clone, Copy)]
struct Entry {
    key: u64,
    best: Option<Move>,
    score: i32,
    depth: i32,
    bound: Bound,
}

struct Search {
    tt: Vec<Option<Entry>>,
    path: Vec<u64>,
    killers: [[Option<Move>; 2]; MAX_PLY],
    quiet: Box<[[[i32; 64]; 64]; 2]>,
    nodes: u64,
    limit: u64,
    start: Instant,
    stopped: bool,
}

impl Search {
    fn noisy_root(&mut self, pos: &Chess, depth: i32, noise: i32) -> Option<(Move, i32)> {
        let mut best: Option<(Move, i32, i32)> = None;
        for m in pos.legal_moves() {
            let score = self.child(pos, m, depth - 1, -INF, INF, 0);
            if self.stopped && best.is_some() {
                break;
            }
            let noisy = score + rand::random_range(-noise..=noise);
            if best.is_none_or(|(_, _, b)| noisy > b) {
                best = Some((m, score, noisy));
            }
        }
        best.map(|(m, score, _)| (m, score))
    }

    fn deepen(&mut self, pos: &Chess, max_depth: i32) -> Option<(Move, i32)> {
        let mut moves: Vec<Move> = pos.legal_moves().into_iter().collect();
        if moves.is_empty() {
            return None;
        }
        self.order(pos, &mut moves, None, 0);
        let mut best = (moves[0], 0);
        for depth in 1..=max_depth {
            let mut alpha = -INF;
            let mut found = None;
            for (i, &m) in moves.iter().enumerate() {
                let mut score = -INF;
                if i > 0 {
                    score = self.child(pos, m, depth - 1, alpha, alpha + 1, 0);
                }
                if i == 0 || score > alpha {
                    score = self.child(pos, m, depth - 1, alpha, INF, 0);
                }
                if self.stopped {
                    break;
                }
                if score > alpha {
                    alpha = score;
                    found = Some((m, score));
                }
            }
            if let Some(b) = found {
                best = b;
                let at = moves.iter().position(|&m| m == b.0).unwrap();
                moves[..=at].rotate_right(1);
            }
            if self.stopped || best.1.abs() > MATE_NEAR {
                break;
            }
        }
        Some(best)
    }

    /// Score of `m` for the side playing it.
    fn child(&mut self, pos: &Chess, m: Move, depth: i32, alpha: i32, beta: i32, ply: usize) -> i32 {
        let mut next = pos.clone();
        next.play_unchecked(m);
        let key = hash(&next);
        self.path.push(key);
        let score = -self.negamax(&next, key, depth, -beta, -alpha, ply + 1, true);
        self.path.pop();
        score
    }

    fn out_of_budget(&mut self) -> bool {
        self.nodes += 1;
        if self.nodes >= self.limit
            || (self.nodes & 1023 == 0 && self.start.elapsed() > TIME_CAP)
        {
            self.stopped = true;
        }
        self.stopped
    }

    fn repeated(&self, pos: &Chess, key: u64) -> bool {
        self.path
            .iter()
            .rev()
            .skip(1)
            .take(pos.halfmoves() as usize)
            .any(|&k| k == key)
    }

    #[allow(clippy::too_many_arguments)]
    fn negamax(
        &mut self,
        pos: &Chess,
        key: u64,
        mut depth: i32,
        mut alpha: i32,
        beta: i32,
        ply: usize,
        allow_null: bool,
    ) -> i32 {
        if self.out_of_budget() {
            return 0;
        }
        if self.repeated(pos, key) || pos.is_insufficient_material() {
            return 0;
        }
        let check = pos.is_check();
        if check {
            depth += 1;
        }
        if depth <= 0 || ply >= MAX_PLY - 1 {
            return self.quiesce(pos, alpha, beta, ply);
        }

        let slot = key as usize & (TT_SIZE - 1);
        let mut hint = None;
        if let Some(e) = self.tt[slot].filter(|e| e.key == key) {
            hint = e.best;
            if e.depth >= depth && beta - alpha == 1 {
                let score = from_tt(e.score, ply);
                match e.bound {
                    Bound::Exact => return score,
                    Bound::Lower if score >= beta => return score,
                    Bound::Upper if score <= alpha => return score,
                    _ => {}
                }
            }
        }

        let has_pieces = (pos.us() & !pos.board().pawns()).count() > 1;
        if allow_null && !check && depth >= 3 && beta - alpha == 1 && has_pieces
            && evaluate(pos) >= beta
            && let Ok(next) = pos.clone().swap_turn()
        {
            let key = hash(&next);
            self.path.push(key);
            let score = -self.negamax(&next, key, depth - 3 - depth / 4, -beta, 1 - beta, ply + 1, false);
            self.path.pop();
            if self.stopped {
                return 0;
            }
            if score >= beta {
                return score.min(MATE_NEAR);
            }
        }

        let mut moves: Vec<Move> = pos.legal_moves().into_iter().collect();
        if moves.is_empty() {
            return if check { ply as i32 - MATE } else { 0 };
        }
        if pos.halfmoves() >= 100 {
            return 0;
        }
        self.order(pos, &mut moves, hint, ply);

        let side = pos.turn() as usize;
        let start_alpha = alpha;
        let mut best = -INF;
        let mut best_move = None;
        for (i, &m) in moves.iter().enumerate() {
            let calm = !m.is_capture() && !m.is_promotion();
            let mut score;
            if i == 0 {
                score = self.child(pos, m, depth - 1, alpha, beta, ply);
            } else {
                let late = calm && !check && depth >= 3 && i >= 4;
                let cut = if late { 1 + (i >= 12) as i32 } else { 0 };
                score = self.child(pos, m, depth - 1 - cut, alpha, alpha + 1, ply);
                if cut > 0 && score > alpha {
                    score = self.child(pos, m, depth - 1, alpha, alpha + 1, ply);
                }
                if score > alpha && score < beta {
                    score = self.child(pos, m, depth - 1, alpha, beta, ply);
                }
            }
            if self.stopped {
                return 0;
            }
            if score > best {
                best = score;
                best_move = Some(m);
            }
            alpha = alpha.max(score);
            if alpha >= beta {
                if calm {
                    if self.killers[ply][0] != Some(m) {
                        self.killers[ply][1] = self.killers[ply][0];
                        self.killers[ply][0] = Some(m);
                    }
                    let h = &mut self.quiet[side][from(m)][usize::from(m.to())];
                    *h = (*h + depth * depth).min(80_000);
                }
                break;
            }
        }
        let bound = if best >= beta {
            Bound::Lower
        } else if best > start_alpha {
            Bound::Exact
        } else {
            Bound::Upper
        };
        self.tt[slot] = Some(Entry { key, best: best_move, score: to_tt(best, ply), depth, bound });
        best
    }

    /// Plays out captures so the score is taken in a quiet position.
    fn quiesce(&mut self, pos: &Chess, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        if self.out_of_budget() {
            return 0;
        }
        let check = pos.is_check();
        let mut moves: Vec<Move>;
        let mut best;
        if check && ply < MAX_PLY - 1 {
            moves = pos.legal_moves().into_iter().collect();
            if moves.is_empty() {
                return ply as i32 - MATE;
            }
            best = -INF;
        } else {
            best = evaluate(pos);
            if best >= beta || ply >= MAX_PLY - 1 {
                return best;
            }
            alpha = alpha.max(best);
            moves = pos.capture_moves().into_iter().collect();
            moves.extend(pos.promotion_moves().into_iter().filter(|m| !m.is_capture()));
        }
        self.order(pos, &mut moves, None, ply);
        for m in moves {
            let mut next = pos.clone();
            next.play_unchecked(m);
            let score = -self.quiesce(&next, -beta, -alpha, ply + 1);
            if self.stopped {
                return 0;
            }
            best = best.max(score);
            alpha = alpha.max(score);
            if alpha >= beta {
                break;
            }
        }
        best
    }

    fn order(&self, pos: &Chess, moves: &mut [Move], hint: Option<Move>, ply: usize) {
        let side = pos.turn() as usize;
        moves.sort_by_cached_key(|&m| {
            let rank = if Some(m) == hint {
                1_000_000
            } else if let Some(victim) = m.capture() {
                200_000 + value(victim) * 16 - value(m.role()) + m.promotion().map_or(0, value)
            } else if let Some(p) = m.promotion() {
                150_000 + value(p)
            } else if self.killers[ply].contains(&Some(m)) {
                100_000
            } else {
                self.quiet[side][from(m)][usize::from(m.to())]
            };
            -rank
        });
    }
}

fn from(m: Move) -> usize {
    m.from().map_or(0, usize::from)
}

/// Mate scores are stored relative to the position, not the root.
fn to_tt(score: i32, ply: usize) -> i32 {
    match score {
        s if s > MATE_NEAR => s + ply as i32,
        s if s < -MATE_NEAR => s - ply as i32,
        s => s,
    }
}

fn from_tt(score: i32, ply: usize) -> i32 {
    match score {
        s if s > MATE_NEAR => s - ply as i32,
        s if s < -MATE_NEAR => s + ply as i32,
        s => s,
    }
}

fn value(role: Role) -> i32 {
    match role {
        Role::Pawn => 100,
        Role::Knight => 320,
        Role::Bishop => 335,
        Role::Rook => 500,
        Role::Queen => 950,
        Role::King => 0,
    }
}

// Square bonuses for files a-d (e-h mirror them), rank 8 first, from White's side.
type Table = [i32; 32];
#[rustfmt::skip]
const PAWN: Table = [
     0,  0,  0,  0,   50, 50, 50, 50,   10, 10, 20, 30,    5,  5, 10, 25,
     0,  0,  0, 20,    5, -5,-10,  0,    5, 10, 10,-20,    0,  0,  0,  0,
];
#[rustfmt::skip]
const PAWN_END: Table = [
     0,  0,  0,  0,   90, 90, 90, 90,   55, 55, 55, 55,   30, 30, 30, 30,
    15, 15, 15, 15,    5,  5,  5,  5,    0,  0,  0,  0,    0,  0,  0,  0,
];
#[rustfmt::skip]
const KNIGHT: Table = [
   -50,-40,-30,-30,  -40,-20,  0,  0,  -30,  0, 10, 15,  -30,  5, 15, 20,
   -30,  0, 15, 20,  -30,  5, 10, 15,  -40,-20,  0,  5,  -50,-40,-30,-30,
];
#[rustfmt::skip]
const BISHOP: Table = [
   -20,-10,-10,-10,  -10,  0,  0,  0,  -10,  0,  5, 10,  -10,  5,  5, 10,
   -10,  0, 10, 10,  -10, 10, 10, 10,  -10,  8,  0,  0,  -20,-10,-10,-10,
];
#[rustfmt::skip]
const ROOK: Table = [
     0,  0,  0,  0,    8, 15, 15, 15,   -5,  0,  0,  0,   -5,  0,  0,  0,
    -5,  0,  0,  0,   -5,  0,  0,  0,   -5,  0,  0,  0,   -3,  0,  3,  8,
];
#[rustfmt::skip]
const QUEEN: Table = [
   -20,-10,-10, -5,  -10,  0,  0,  0,  -10,  0,  5,  5,   -5,  0,  5,  5,
    -5,  0,  5,  5,  -10,  3,  5,  5,  -10,  0,  3,  2,  -20,-10,-10, -5,
];
#[rustfmt::skip]
const KING: Table = [
   -30,-40,-40,-50,  -30,-40,-40,-50,  -30,-40,-40,-50,  -30,-40,-40,-50,
   -20,-30,-30,-40,  -10,-20,-20,-20,   15, 15, -5,-10,   20, 32, 10,  0,
];
#[rustfmt::skip]
const KING_END: Table = [
   -50,-35,-25,-20,  -30,-15,-10,  0,  -25,-10, 20, 30,  -25,-10, 30, 40,
   -25,-10, 30, 40,  -25,-10, 20, 30,  -30,-25,  0,  0,  -50,-30,-30,-30,
];

/// Static score in centipawns for the side to move.
fn evaluate(pos: &Chess) -> i32 {
    let board = pos.board();
    let occupied = board.occupied();
    let (mut mid, mut end, mut phase) = (0, 0, 0);
    for color in Color::ALL {
        let sign = if color == pos.turn() { 1 } else { -1 };
        let own = board.by_color(color);
        let own_pawns = own & board.pawns();
        let foe_pawns = board.pawns() & !own;
        let (mut m, mut e) = (0, 0);
        for role in Role::ALL {
            for sq in own & board.by_role(role) {
                let i = usize::from(sq);
                let (file, rank) = (i % 8, i / 8);
                let row = if color.is_white() { 7 - rank } else { rank };
                let at = row * 4 + file.min(7 - file);
                m += value(role);
                e += value(role);
                let mut both = |v: i32| {
                    m += v;
                    e += v;
                };
                match role {
                    Role::Pawn => {
                        let doubled = own_pawns & file_mask(file) & ahead(color, rank);
                        if !doubled.is_empty() {
                            both(-12);
                        }
                        if (own_pawns & beside(file)).is_empty() {
                            both(-12);
                        }
                        let guard = (file_mask(file) | beside(file)) & ahead(color, rank);
                        if (foe_pawns & guard).is_empty() {
                            let steps = 7 - row as i32;
                            m += 3 * steps;
                            e += 5 * steps * steps / 2;
                        }
                        m += PAWN[at];
                        e += PAWN_END[at];
                    }
                    Role::Knight => {
                        phase += 1;
                        both(KNIGHT[at]);
                    }
                    Role::Bishop => {
                        phase += 1;
                        let reach = shakmaty::attacks::bishop_attacks(sq, occupied).count() as i32;
                        both(BISHOP[at] + 4 * (reach - 6));
                    }
                    Role::Rook => {
                        phase += 2;
                        let reach = shakmaty::attacks::rook_attacks(sq, occupied).count() as i32;
                        both(ROOK[at] + 2 * (reach - 7));
                        if (own_pawns & file_mask(file)).is_empty() {
                            both(if (foe_pawns & file_mask(file)).is_empty() { 20 } else { 10 });
                        }
                    }
                    Role::Queen => {
                        phase += 4;
                        both(QUEEN[at]);
                    }
                    Role::King => {
                        m += KING[at];
                        e += KING_END[at];
                        let near = shakmaty::attacks::king_attacks(sq);
                        m += 10 * (near & own_pawns).count().min(3) as i32;
                    }
                }
            }
        }
        if (own & board.bishops()).count() >= 2 {
            m += 25;
            e += 45;
        }
        mid += sign * m;
        end += sign * e;
    }
    let phase = phase.min(24);
    (mid * phase + end * (24 - phase)) / 24 + 10
}

fn file_mask(file: usize) -> Bitboard {
    Bitboard(0x0101_0101_0101_0101 << file)
}

fn beside(file: usize) -> Bitboard {
    let mut b = Bitboard(0);
    if file > 0 {
        b |= file_mask(file - 1);
    }
    if file < 7 {
        b |= file_mask(file + 1);
    }
    b
}

/// Every rank in front of `rank` as `color` moves.
fn ahead(color: Color, rank: usize) -> Bitboard {
    if color.is_white() {
        Bitboard(if rank == 7 { 0 } else { u64::MAX << (8 * (rank + 1)) })
    } else {
        Bitboard((1u64 << (8 * rank)) - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shakmaty::{CastlingMode, fen::Fen, uci::UciMove};

    fn pos(fen: &str) -> Chess {
        fen.parse::<Fen>().unwrap().into_position(CastlingMode::Standard).unwrap()
    }

    fn best(fen: &str, level: Level) -> String {
        let p = pos(fen);
        // Pretend to be past the opening, where Hard adds no randomness.
        let mut history = vec![0; 20];
        history.push(hash(&p));
        UciMove::from_standard(choose(&p, &history, level).unwrap().0).to_string()
    }

    #[test]
    fn finds_mate_in_one_at_every_level() {
        for level in Level::ALL {
            assert_eq!(best("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1", level), "a1a8", "{level:?}");
        }
    }

    #[test]
    fn finds_mate_in_two() {
        let p = pos("7k/8/8/8/8/8/R7/1R4K1 w - - 0 1");
        let (_, score) = choose(&p, &[0, 0, 0, 0, 0, 0, 0, hash(&p)], Level::Hard).unwrap();
        assert!(score > MATE_NEAR, "{score}");
    }

    #[test]
    fn takes_a_free_queen() {
        for level in Level::ALL {
            assert_eq!(best("4k3/8/8/3q4/8/2N5/8/4K3 w - - 0 1", level), "c3d5", "{level:?}");
        }
    }

    #[test]
    fn avoids_repeating_when_winning() {
        let p = pos("7k/8/8/8/8/8/8/KQ6 w - - 8 20");
        let m: Move = "b1b2".parse::<UciMove>().unwrap().to_move(&p).unwrap();
        let mut after = p.clone();
        after.play_unchecked(m);
        let s = [0, 0, 0, 0, hash(&after), 0, 0, hash(&p)];
        let (_, score) = choose(&p, &s, Level::Hard).unwrap();
        assert!(score > 500);
    }

    #[test]
    fn evaluation_is_symmetric() {
        let a = pos("r1bqk2r/ppp2ppp/2n2n2/3pp3/1b2P3/2NP1N2/PPP2PPP/R1BQKB1R w KQkq - 0 1");
        let b = pos("r1bqkb1r/ppp2ppp/2np1n2/1B2p3/3PP3/2N2N2/PPP2PPP/R1BQK2R b KQkq - 0 1");
        assert_eq!(evaluate(&a), evaluate(&b));
    }

    #[test]
    fn no_move_when_mated() {
        let p = pos("R5k1/5ppp/8/8/8/8/8/6K1 b - - 0 1");
        assert!(choose(&p, &[hash(&p)], Level::Hard).is_none());
    }
}
