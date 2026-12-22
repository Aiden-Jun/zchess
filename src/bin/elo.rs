//! Measures ZChess's levels against Stockfish at set Elo ratings.
//!
//!     cargo run --release --bin elo -- <stockfish> <level> <elo,elo,...> <games each> [ms per move]

use shakmaty::{Chess, Color, Move, Position, uci::UciMove};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}};
use zchess::engine::{self, Level};
use zchess::game::{End, Game, Player};

/// Each is played twice, once with each colour.
const OPENINGS: [&str; 12] = [
    "e2e4 e7e5 g1f3 b8c6", "e2e4 c7c5 g1f3 d7d6", "e2e4 e7e6 d2d4 d7d5", "e2e4 c7c6 d2d4 d7d5",
    "d2d4 d7d5 c2c4 e7e6", "d2d4 g8f6 c2c4 g7g6", "d2d4 g8f6 c2c4 e7e6", "c2c4 e7e5 b1c3 g8f6",
    "g1f3 d7d5 g2g3 g8f6", "e2e4 d7d5 e4d5 d8d5", "d2d4 d7d5 c1f4 g8f6", "e2e4 g7g6 d2d4 f8g7",
];

struct Stockfish {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Stockfish {
    fn start(path: &str) -> Stockfish {
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("Stockfish starts");
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut s = Stockfish { child, input, output };
        s.ask("uci", "uciok");
        s.tell("setoption name Threads value 1");
        s.tell("setoption name UCI_LimitStrength value true");
        s
    }

    fn tell(&mut self, line: &str) {
        writeln!(self.input, "{line}").expect("Stockfish is running");
    }

    fn ask(&mut self, line: &str, until: &str) -> String {
        self.tell(line);
        loop {
            let mut reply = String::new();
            assert!(self.output.read_line(&mut reply).unwrap() > 0, "Stockfish stopped");
            if reply.starts_with(until) {
                return reply;
            }
        }
    }

    fn new_game(&mut self, elo: u32) {
        self.tell(&format!("setoption name UCI_Elo value {elo}"));
        self.tell("ucinewgame");
        self.ask("isready", "readyok");
    }

    fn choose(&mut self, game: &Game, pos: &Chess, ms: u32) -> Move {
        self.tell(&format!("position startpos moves {}", game.moves.join(" ")));
        let reply = self.ask(&format!("go movetime {ms}"), "bestmove");
        let uci: UciMove = reply.split_whitespace().nth(1).unwrap().parse().unwrap();
        uci.to_move(pos).unwrap()
    }
}

impl Drop for Stockfish {
    fn drop(&mut self) {
        let _ = writeln!(self.input, "quit");
        let _ = self.child.wait();
    }
}

/// ZChess's score: 1 for a win, 0.5 for a draw, 0 for a loss.
fn play(sf: &mut Stockfish, level: Level, elo: u32, n: usize, ms: u32) -> f64 {
    sf.new_game(elo);
    let ours = if n.is_multiple_of(2) { Color::White } else { Color::Black };
    let mut game = Game::new(1, Player::Human(1), Player::Human(2));
    game.moves = OPENINGS[n / 2 % OPENINGS.len()].split(' ').map(String::from).collect();
    loop {
        let table = game.table();
        let m = if table.pos.turn() == ours {
            engine::choose(&table.pos, &table.hashes, level).unwrap().0
        } else {
            sf.choose(&game, &table.pos, ms)
        };
        match game.play(m) {
            Some(End::Checkmate { winner }) => return if winner == ours { 1.0 } else { 0.0 },
            Some(_) => return 0.5,
            None => {}
        }
    }
}

fn expected(ours: f64, theirs: u32) -> f64 {
    1.0 / (1.0 + 10f64.powf((theirs as f64 - ours) / 400.0))
}

/// The most likely rating given every game, with a 95% margin.
fn fit(results: &[(u32, f64)]) -> (f64, f64) {
    let (mut lo, mut hi) = (-1000.0, 4000.0);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        let surplus: f64 = results.iter().map(|&(e, s)| s - expected(mid, e)).sum();
        if surplus > 0.0 { lo = mid } else { hi = mid }
    }
    let info: f64 = results
        .iter()
        .map(|&(e, _)| expected(lo, e) * (1.0 - expected(lo, e)))
        .sum::<f64>()
        * (10f64.ln() / 400.0).powi(2);
    (lo, 1.96 / info.sqrt())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: elo <stockfish> <easy|medium|hard> <elo,elo,...> <games each> [ms per move]";
    let [path, level, elos, games, rest @ ..] = &args[..] else { panic!("{usage}") };
    let level = Level::parse(level).expect(usage);
    let elos: Vec<u32> = elos.split(',').map(|e| e.parse().expect(usage)).collect();
    let games: usize = games.parse().expect(usage);
    let ms: u32 = rest.first().map_or(100, |m| m.parse().expect(usage));

    let jobs: Vec<(u32, usize)> = elos.iter().flat_map(|&e| (0..games).map(move |n| (e, n))).collect();
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    // Two cores stay free, so neither engine is starved.
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2).max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut sf = Stockfish::start(path);
                while let Some(&(elo, n)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let score = play(&mut sf, level, elo, n, ms);
                    results.lock().unwrap().push((elo, score));
                }
            });
        }
    });

    let results = results.into_inner().unwrap();
    for &elo in &elos {
        let s: Vec<f64> = results.iter().filter(|r| r.0 == elo).map(|r| r.1).collect();
        let count = |x: f64| s.iter().filter(|&&v| v == x).count();
        println!(
            "{} vs Stockfish {elo}: +{} ={} -{}  {:.0}%",
            level.name(), count(1.0), count(0.5), count(0.0),
            100.0 * s.iter().sum::<f64>() / s.len() as f64
        );
    }
    let (elo, margin) = fit(&results);
    println!("{}: {elo:.0} +/- {margin:.0} ({} games)", level.name(), results.len());
}
