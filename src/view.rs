//! What people see: the board message, its menus and its buttons.

use crate::engine::Level;
use crate::game::{End, Game, Player, Table};
use crate::render;
use serenity::all::{
    ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, CreateSelectMenu,
    CreateSelectMenuKind, CreateSelectMenuOption,
};
use shakmaty::{Color, Position, Role, Square};

const GREEN: u32 = 0x7f_a6_50;
const GOLD: u32 = 0xe0_b0_3c;
const RED: u32 = 0xd8_3c_3c;
/// Discord allows this many options in one menu; a queen can have 27 moves.
const MENU_MAX: usize = 25;

pub struct View {
    /// Text above the board. Mentions here ping when the message is new.
    pub content: String,
    pub embed: CreateEmbed,
    pub png: Vec<u8>,
    pub rows: Vec<CreateActionRow>,
}

pub fn mention(p: Player) -> String {
    match p {
        Player::Human(id) => format!("<@{id}>"),
        Player::Engine(l) => format!("ZChess ({})", l.name()),
    }
}

pub fn board(game: &Game, end: Option<End>, selected: Option<Square>) -> View {
    let table = game.table();
    let turn = table.pos.turn();
    let bottom = Color::ALL
        .into_iter()
        .find(|&c| game.against_engine() && matches!(game.player(c), Player::Human(_)))
        .unwrap_or(turn);

    let mut text = format!("⚪ {}  vs  ⚫ {}\n", mention(game.white), mention(game.black));
    if let Some(san) = &table.last_san {
        text += &format!("{} played **{san}**\n", mention(game.player(turn.other())));
    }
    text += "\n";
    let (content, line, color) = match (end, game.to_move()) {
        (Some(end), _) => (String::new(), ending(game, end), GOLD),
        (None, Player::Engine(_)) => (String::new(), pick(game, &THINKING).to_string(), GREEN),
        (None, Player::Human(id)) => {
            let line = if table.pos.is_check() {
                format!("🔥 **Check!** {}", pick(game, &CHECK))
            } else if table.pos.legal_moves().len() == 1 {
                "😬 You have exactly one legal move.".into()
            } else {
                "**Your move!**".to_string()
            };
            let color = if table.pos.is_check() { RED } else { GREEN };
            (format!("<@{id}>, it's your turn."), line, color)
        }
    };
    text += &line;
    let taken = captured(&table);
    if !taken.is_empty() {
        text += &format!("\n\n{taken}");
    }

    let hint = match (end, selected) {
        (Some(_), _) => "Good game!".to_string(),
        (None, None) => format!("Move {} · Pick a piece below", table.pos.fullmoves()),
        (None, Some(sq)) => format!("Move {} · Now pick where {sq} goes", table.pos.fullmoves()),
    };
    View {
        content,
        embed: CreateEmbed::new()
            .description(text)
            .image("attachment://board.png")
            .color(color)
            .footer(CreateEmbedFooter::new(hint)),
        png: render::png(&table, bottom, selected),
        rows: match end {
            Some(_) => vec![rematch(game)],
            None => controls(game, &table, selected),
        },
    }
}

fn controls(game: &Game, table: &Table, selected: Option<Square>) -> Vec<CreateActionRow> {
    let mut rows = Vec::new();
    if matches!(game.to_move(), Player::Human(_)) {
        rows.extend(menus(game, table, selected).into_iter().map(CreateActionRow::SelectMenu));
    }
    rows.push(CreateActionRow::Buttons(vec![
        CreateButton::new(format!("draw:{}", game.id)).label("Draw").style(ButtonStyle::Secondary),
        CreateButton::new(format!("resign:{}", game.id)).label("Resign").style(ButtonStyle::Danger),
    ]));
    rows
}

/// The piece menu, then one or two destination menus once a piece is picked.
fn menus(game: &Game, table: &Table, selected: Option<Square>) -> Vec<CreateSelectMenu> {
    let choices = table.choices();
    let turn = table.pos.turn();
    // The turn number lets the bot spot a click on an out-of-date board.
    let tag = format!("{}:{}", game.id, game.moves.len());
    let pieces = choices
        .iter()
        .map(|c| {
            let mut squares: Vec<String> = c.targets.iter().map(|t| t.to.to_string()).collect();
            squares.dedup();
            CreateSelectMenuOption::new(
                format!("{} {} {}", icon(c.role, turn), role_name(c.role), c.from),
                c.from.to_string(),
            )
            .description(shorten(format!("Can go to {}", squares.join(", "))))
            .default_selection(selected == Some(c.from))
        })
        .collect();
    let mut menus = vec![
        CreateSelectMenu::new(format!("piece:{tag}"), CreateSelectMenuKind::String { options: pieces })
            .placeholder("1. Pick a piece"),
    ];
    let Some(choice) = choices.iter().find(|c| Some(c.from) == selected) else { return menus };
    let parts = choice.targets.chunks(MENU_MAX).count();
    for (i, part) in choice.targets.chunks(MENU_MAX).enumerate() {
        let options = part
            .iter()
            .map(|t| {
                let mut label = format!("{} → {}", choice.from, t.to);
                if t.castle {
                    label += " (castle)";
                }
                if let Some(r) = t.capture {
                    label += &format!(" takes {}", role_name(r).to_lowercase());
                }
                if let Some(r) = t.promotion {
                    label += &format!(", becomes a {}", role_name(r).to_lowercase());
                }
                CreateSelectMenuOption::new(label, t.uci.clone())
            })
            .collect();
        let more = if parts > 1 { format!(" ({} of {parts})", i + 1) } else { String::new() };
        menus.push(
            CreateSelectMenu::new(format!("move:{tag}:{i}"), CreateSelectMenuKind::String { options })
                .placeholder(format!("2. Move the {} to…{more}", role_name(choice.role).to_lowercase())),
        );
    }
    menus
}

fn rematch(game: &Game) -> CreateActionRow {
    let id = match (game.white, game.black) {
        // Colours swap for the next game.
        (Player::Human(u), Player::Engine(l)) => format!("again:{u}:{}:black", l.name()),
        (Player::Engine(l), Player::Human(u)) => format!("again:{u}:{}:white", l.name()),
        (Player::Human(a), Player::Human(b)) => format!("rematch:{a}:{b}"),
        _ => "none".into(),
    };
    CreateActionRow::Buttons(vec![
        CreateButton::new(id).label("Rematch").emoji('🔁').style(ButtonStyle::Success),
    ])
}

pub fn challenge(from: u64, to: u64) -> (String, Vec<CreateActionRow>) {
    let text = format!("⚔️ <@{to}>, <@{from}> challenges you to a game of chess!");
    let row = CreateActionRow::Buttons(vec![
        CreateButton::new(format!("yes:{from}:{to}")).label("Accept").style(ButtonStyle::Success),
        CreateButton::new(format!("no:{from}:{to}")).label("Decline").style(ButtonStyle::Secondary),
    ]);
    (text, vec![row])
}

pub fn draw_offer(id: u64, from: u64, to: u64) -> (String, Vec<CreateActionRow>) {
    let text = format!("🤝 <@{to}>, <@{from}> offers a draw.");
    let row = CreateActionRow::Buttons(vec![
        CreateButton::new(format!("drawyes:{id}")).label("Accept draw").style(ButtonStyle::Success),
        CreateButton::new(format!("drawno:{id}")).label("Keep playing").style(ButtonStyle::Secondary),
    ]);
    (text, vec![row])
}

pub fn help() -> (CreateEmbed, Vec<CreateActionRow>) {
    let embed = CreateEmbed::new()
        .title("♟️ How to play")
        .color(GREEN)
        .description(
            "**Start a game**\n\
             `/play` against ZChess\n\
             `/play @friend` against a friend\n\n\
             **Make a move**\n\
             Pick a piece in the menu, then pick where it goes. Only legal moves are listed.\n\
             Prefer typing? `/move e4` or `/move Nf3`\n\n\
             **Lost the board?**\n\
             `/board` brings it back\n\n\
             Want to jump straight in? Pick a level:",
        );
    let buttons = Level::ALL
        .into_iter()
        .map(|l| {
            CreateButton::new(format!("quick:{}", l.name()))
                .label(format!("Play {}", l.name()))
                .style(match l {
                    Level::Easy => ButtonStyle::Success,
                    Level::Medium => ButtonStyle::Primary,
                    Level::Hard => ButtonStyle::Danger,
                })
        })
        .collect();
    (embed, vec![CreateActionRow::Buttons(buttons)])
}

fn ending(game: &Game, end: End) -> String {
    let won = |winner: Color, how: &str| {
        let (w, l) = (game.player(winner), game.player(winner.other()));
        let quip = match w {
            Player::Engine(_) => pick(game, &ENGINE_WON),
            Player::Human(_) if game.against_engine() => pick(game, &ENGINE_LOST),
            Player::Human(_) => pick(game, &FRIEND_WON),
        };
        format!("🏆 **{} beats {}** {how}\n{quip}", mention(w), mention(l))
    };
    let draw = |why: &str| format!("🤝 **It's a draw**, {why}\n{}", pick(game, &DRAWN));
    match end {
        End::Checkmate { winner } => won(winner, "by checkmate!"),
        End::Resigned { winner } => won(winner, "by resignation."),
        End::Stalemate => draw("by stalemate."),
        End::Repetition => draw("the same position came up three times."),
        End::FiftyMoves => draw("fifty moves without a capture or pawn move."),
        End::Material => draw("nobody has enough pieces left to win."),
        End::Agreed => draw("by agreement."),
    }
}

const THINKING: [&str; 4] =
    ["🤔 ZChess is thinking…", "🤔 ZChess is plotting…", "🤔 ZChess squints at the board…", "🤔 Hmm, interesting…"];
const CHECK: [&str; 3] = ["Your king is in danger.", "Protect the king!", "Someone is after your king."];
const ENGINE_WON: [&str; 4] = [
    "Good fight. Want another go?",
    "Beep boop. Revenge is one tap away.",
    "You had me worried for a moment.",
    "The pieces are ready for round two.",
];
const ENGINE_LOST: [&str; 4] = [
    "Well played! I need a moment.",
    "Ouch. I demand a rematch.",
    "Brilliant. Try a harder level next?",
    "My circuits did not see that coming.",
];
const FRIEND_WON: [&str; 4] = [
    "What a finish! Who's next?",
    "Bragging rights secured.",
    "Rematch, or let that one sink in?",
    "Somebody screenshot this board.",
];
const DRAWN: [&str; 3] = ["Settle it with a rematch?", "Too evenly matched!", "Honour is shared."];

/// The same position always gets the same line, so redrawing doesn't change it.
fn pick<'a>(game: &Game, lines: &[&'a str]) -> &'a str {
    lines[(game.id as usize * 7 + game.moves.len()) % lines.len()]
}

fn captured(table: &Table) -> String {
    let board = table.pos.board();
    let full = [(Role::Queen, 1), (Role::Rook, 2), (Role::Bishop, 2), (Role::Knight, 2), (Role::Pawn, 8)];
    let mut lines = Vec::new();
    for color in Color::ALL {
        let foe = board.by_color(color.other());
        let taken: String = full
            .into_iter()
            .flat_map(|(role, n)| {
                let left = (foe & board.by_role(role)).count();
                std::iter::repeat_n(icon(role, color.other()), n - left.min(n))
            })
            .collect();
        if !taken.is_empty() {
            let who = if color.is_white() { "White" } else { "Black" };
            lines.push(format!("{who} took {taken}"));
        }
    }
    lines.join("\n")
}

fn icon(role: Role, color: Color) -> &'static str {
    // U+FE0E asks for the plain symbol, since only the black pawn has an emoji form.
    match (color, role) {
        (Color::White, Role::Pawn) => "♙",
        (Color::White, Role::Knight) => "♘",
        (Color::White, Role::Bishop) => "♗",
        (Color::White, Role::Rook) => "♖",
        (Color::White, Role::Queen) => "♕",
        (Color::White, Role::King) => "♔",
        (Color::Black, Role::Pawn) => "♟\u{fe0e}",
        (Color::Black, Role::Knight) => "♞",
        (Color::Black, Role::Bishop) => "♝",
        (Color::Black, Role::Rook) => "♜",
        (Color::Black, Role::Queen) => "♛",
        (Color::Black, Role::King) => "♚",
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Pawn => "Pawn",
        Role::Knight => "Knight",
        Role::Bishop => "Bishop",
        Role::Rook => "Rook",
        Role::Queen => "Queen",
        Role::King => "King",
    }
}

/// Option descriptions may hold 100 characters.
fn shorten(s: String) -> String {
    if s.chars().count() <= 100 { s } else { s.chars().take(99).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::tests::after;
    use serde_json::Value;
    use shakmaty::{CastlingMode, Chess, fen::Fen};

    fn check_limits(rows: &Value) {
        let rows = rows.as_array().unwrap();
        assert!((1..=5).contains(&rows.len()));
        let mut ids = std::collections::HashSet::new();
        for part in rows.iter().flat_map(|r| r["components"].as_array().unwrap()) {
            let id = part["custom_id"].as_str().unwrap();
            assert!(id.len() <= 100 && ids.insert(id.to_string()), "{id}");
            if let Some(options) = part["options"].as_array() {
                assert!((1..=25).contains(&options.len()), "{}", options.len());
                for o in options {
                    assert!(o["label"].as_str().unwrap().chars().count() <= 100);
                    assert!(o["description"].as_str().unwrap_or("").chars().count() <= 100);
                }
            }
        }
    }

    #[test]
    fn a_queen_with_27_moves_fits_discord() {
        let pos: Chess = "8/7k/8/3Q4/8/8/8/6K1 w - - 0 1"
            .parse::<Fen>().unwrap().into_position(CastlingMode::Standard).unwrap();
        let t = Table { pos, hashes: vec![0], last: None, last_san: None };
        let g = after("");
        let rows = controls(&g, &t, Some(Square::D5));
        let json = serde_json::to_value(&rows).unwrap();
        check_limits(&json);
        assert_eq!(json.as_array().unwrap().len(), 4);
    }

    #[test]
    fn every_position_of_a_game_fits_discord() {
        let moves = "e4 d5 exd5 Qxd5 Nc3 Qa5 d4 c6 Nf3 Bg4 Bf4 e6 h3 Bxf3 Qxf3 Bb4 Be2 Nd7 a3 O-O-O axb4 Qxa1+ Kd2 Qxh1 Qxc6+ bxc6 Ba6#";
        let all: Vec<&str> = moves.split(' ').collect();
        for n in 0..all.len() {
            let g = after(&all[..n].join(" "));
            for c in g.table().choices() {
                check_limits(&serde_json::to_value(controls(&g, &g.table(), Some(c.from))).unwrap());
            }
        }
        let g = after(moves);
        let v = board(&g, g.table().end(), None);
        let text = serde_json::to_string(&v.embed).unwrap();
        assert!(text.contains("<@10> beats <@20>") && text.contains("checkmate"), "{text}");
        check_limits(&serde_json::to_value(&v.rows).unwrap());
    }
}
