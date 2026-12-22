//! Draws the board as a PNG.

use crate::game::Table;
use resvg::{tiny_skia, usvg};
use shakmaty::{Color, File, Position, Rank, Role, Square};
use std::fmt::Write;

const SQ: f32 = 45.0;
const LEFT: f32 = 22.0;
const TOP: f32 = 8.0;
const WIDTH: f32 = LEFT + SQ * 8.0 + 8.0;
const HEIGHT: f32 = TOP + SQ * 8.0 + 24.0;
const SCALE: f32 = 2.0;

/// `view` is the side at the bottom. A `selected` piece also shows where it can go.
pub fn png(table: &Table, view: Color, selected: Option<Square>) -> Vec<u8> {
    let tree = usvg::Tree::from_str(&svg(table, view, selected), &usvg::Options::default())
        .expect("the board drawing is valid SVG");
    let mut map = tiny_skia::Pixmap::new((WIDTH * SCALE) as u32, (HEIGHT * SCALE) as u32).unwrap();
    resvg::render(&tree, tiny_skia::Transform::from_scale(SCALE, SCALE), &mut map.as_mut());
    map.encode_png().expect("PNG encoding works in memory")
}

fn corner(sq: Square, view: Color) -> (f32, f32) {
    let (f, r) = (usize::from(sq) % 8, usize::from(sq) / 8);
    let (col, row) = if view.is_white() { (f, 7 - r) } else { (7 - f, r) };
    (LEFT + col as f32 * SQ, TOP + row as f32 * SQ)
}

fn svg(table: &Table, view: Color, selected: Option<Square>) -> String {
    let mut s = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}"><defs><radialGradient id="check"><stop offset="0" stop-color="#ff2020"/><stop offset=".45" stop-color="#e81c1c" stop-opacity=".9"/><stop offset="1" stop-color="#b00000" stop-opacity="0"/></radialGradient></defs><rect width="{WIDTH}" height="{HEIGHT}" rx="8" fill="#2b2d31"/>"##
    );
    let board = table.pos.board();
    let king = table.pos.is_check().then(|| board.king_of(table.pos.turn())).flatten();

    for sq in Square::ALL {
        let (x, y) = corner(sq, view);
        let light = (usize::from(sq) % 8 + usize::from(sq) / 8) % 2 == 1;
        let moved = table.last.is_some_and(|(a, b)| a == sq || b == sq);
        let fill = match (selected == Some(sq), moved, light) {
            (true, _, _) => "#7fa650",
            (_, true, true) => "#f2dc7c",
            (_, true, false) => "#d6b44c",
            (_, _, true) => "#eed9b7",
            (_, _, false) => "#b08561",
        };
        write!(s, r#"<rect x="{x}" y="{y}" width="{SQ}" height="{SQ}" fill="{fill}"/>"#).unwrap();
        if king == Some(sq) {
            write!(s, r#"<rect x="{x}" y="{y}" width="{SQ}" height="{SQ}" fill="url(#check)"/>"#).unwrap();
        }
        if let Some(p) = board.piece_at(sq) {
            write!(s, r#"<g transform="translate({x} {y})">{}</g>"#, piece(p.role, p.color)).unwrap();
        }
    }
    if let Some(from) = selected {
        for m in table.pos.legal_moves().into_iter().filter(|m| m.from() == Some(from)) {
            let uci = shakmaty::uci::UciMove::from_standard(m);
            let Some(to) = uci.to() else { continue };
            let (x, y) = corner(to, view);
            let (cx, cy) = (x + SQ / 2.0, y + SQ / 2.0);
            if m.is_capture() {
                write!(s, r##"<circle cx="{cx}" cy="{cy}" r="19.5" fill="none" stroke="#3f7d20" stroke-opacity=".8" stroke-width="4"/>"##).unwrap();
            } else {
                write!(s, r##"<circle cx="{cx}" cy="{cy}" r="7" fill="#3f7d20" fill-opacity=".75"/>"##).unwrap();
            }
        }
    }
    for i in 0..8u32 {
        let (_, y) = corner(Square::from_coords(File::A, Rank::new(i)), view);
        glyph(&mut s, RANKS[i as usize], 8.0, y + SQ / 2.0 - 5.0);
        let (x, _) = corner(Square::from_coords(File::new(i), Rank::First), view);
        glyph(&mut s, FILES[i as usize], x + SQ / 2.0 - 2.5, TOP + SQ * 8.0 + 6.0);
    }
    s.push_str("</svg>");
    s
}

fn glyph(s: &mut String, path: &str, x: f32, y: f32) {
    write!(s, r##"<path transform="translate({x} {y})" d="{path}" fill="none" stroke="#dcddde" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"##).unwrap();
}

// Drawn as strokes, so the server needs no fonts.
const FILES: [&str; 8] = [
    "M5 4.2V10M5 7.1a2.5 2.9 0 1 1-5 0a2.5 2.9 0 1 1 5 0",
    "M0 0V10M0 7.1a2.5 2.9 0 1 0 5 0a2.5 2.9 0 1 0-5 0",
    "M4.8 5.2A2.6 2.9 0 1 0 4.8 9",
    "M5 0V10M5 7.1a2.5 2.9 0 1 1-5 0a2.5 2.9 0 1 1 5 0",
    "M0 7H5A2.5 2.9 0 1 0 4.5 8.9",
    "M4 .4C2.5-.3 1.5.6 1.5 2V10M0 4.2H3.7",
    "M5 4.2V10.5C5 13.5 1.5 13.5 .4 12.3M5 7.1a2.5 2.9 0 1 1-5 0a2.5 2.9 0 1 1 5 0",
    "M0 0V10M0 6.5C.5 3.5 5 3.2 5 6.5V10",
];
const RANKS: [&str; 8] = [
    "M.8 2L3 .2V10",
    "M.3 2.6C.3-.8 5-.8 5 2.6 5 5 1.5 7 .2 10H5.2",
    "M.4 1.4C1.5-.6 5-.3 4.8 2.4 4.7 4.2 3.2 4.7 2 4.7 3.6 4.7 5.2 5.4 5.2 7.2 5.2 10.5 1 10.8 .1 8.5",
    "M4 10V.2L0 7H5.6",
    "M4.8 .2H.9L.5 4.6C2 3.5 5.2 3.7 5.2 6.8 5.2 10.4 1.2 10.8 .1 8.7",
    "M4.4 .3C1.5 1.5 .1 4 .1 7a2.55 3 0 1 0 5.1 0a2.55 3 0 1 0-5.1 0",
    "M.2 .2H5.2L1.8 10",
    "M2.6 4.6a2.1 2.2 0 1 1 .01 0a2.5 2.7 0 1 1-.01 0",
];

/// The classic Colin M.L. Burnett pieces, on a 45 by 45 square.
fn piece(role: Role, color: Color) -> String {
    let (fill, line) = if color.is_white() { ("#fff", "#000") } else { ("#1f1f1f", "#ececec") };
    let shape = match role {
        Role::Pawn => r#"<path d="M22.5 9c-2.21 0-4 1.79-4 4 0 .89.29 1.71.78 2.38C17.33 16.5 16 18.59 16 21c0 2.03.94 3.84 2.41 5.03-3 1.06-7.41 5.55-7.41 13.47h23c0-7.92-4.41-12.41-7.41-13.47 1.47-1.19 2.41-3 2.41-5.03 0-2.41-1.33-4.5-3.28-5.62.49-.67.78-1.49.78-2.38 0-2.21-1.79-4-4-4z"/>"#.to_string(),
        Role::Knight => format!(r#"<path d="M22 10c10.5 1 16.5 8 16 29H15c0-9 10-6.5 8-21"/><path d="M24 18c.38 2.91-5.55 7.37-8 9-3 2-2.82 4.34-5 4-1.042-.94 1.41-3.04 0-3-1 0 .19 1.23-1 2-1 0-4.003 1-4-4 0-2 6-12 6-12s1.89-1.9 2-3.5c-.73-.994-.5-2-.5-3 1-1 3 2.5 3 2.5h2s.78-1.992 2.5-3c1 0 1 3 1 3"/><path d="M9.5 25.5a.5.5 0 1 1-1 0 .5.5 0 1 1 1 0zm5.433-9.75a.5 1.5 30 1 1-.866-.5.5 1.5 30 1 1 .866.5z" fill="{line}" stroke="{line}"/>"#),
        Role::Bishop => format!(r#"<path d="M9 36c3.39-.97 10.11.43 13.5-2 3.39 2.43 10.11 1.03 13.5 2 0 0 1.65.54 3 2-.68.97-1.65.99-3 .5-3.39-.97-10.11.46-13.5-1-3.39 1.46-10.11.03-13.5 1-1.354.49-2.323.47-3-.5 1.354-1.94 3-2 3-2zm6-4c2.5 2.5 12.5 2.5 15 0 .5-1.5 0-2 0-2 0-2.5-2.5-4-2.5-4 5.5-1.5 6-11.5-5-15.5-11 4-10.5 14-5 15.5 0 0-2.5 1.5-2.5 4 0 0-.5.5 0 2zM25 8a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0z"/><path d="M17.5 26h10M15 30h15m-7.5-14.5v5M20 18h5" stroke="{line}"/>"#),
        Role::Rook => format!(r#"<path d="M9 39h27v-3H9v3zM12.5 32l1.5-2.5h17l1.5 2.5h-20zM12 36v-4h21v4H12z"/><path d="M14 29.5v-13h17v13H14z"/><path d="M14 16.5L11 14h23l-3 2.5H14zM11 14V9h4v2h5V9h5v2h5V9h4v5H11z"/><path d="M12 35.5h21M13 31.5h19M14 29.5h17M14 16.5h17M11 14h23" fill="none" stroke="{line}" stroke-width="1"/>"#),
        Role::Queen => format!(r#"<circle cx="6" cy="12" r="2.4"/><circle cx="14" cy="9" r="2.4"/><circle cx="22.5" cy="8" r="2.4"/><circle cx="31" cy="9" r="2.4"/><circle cx="39" cy="12" r="2.4"/><path d="M9 26c8.5-1.5 21-1.5 27 0l2.5-12.5L31 25l-.3-14.1-5.2 13.6-3-14.5-3 14.5-5.2-13.6L14 25 6.5 13.5 9 26zM9 26c0 2 1.5 2 2.5 4 1 1.5 1 1 .5 3.5-1.5 1-1.5 2.5-1.5 2.5-1.5 1.5.5 2.5.5 2.5 6.5 1 16.5 1 23 0 0 0 1.5-1 0-2.5 0 0 .5-1.5-1-2.5-.5-2.5-.5-2 .5-3.5 1-2 2.5-2 2.5-4-8.5-1.5-18.5-1.5-27 0z"/><path d="M11.5 30c3.5-1 18.5-1 22 0M12 33.5c6-1 15-1 21 0" fill="none" stroke="{line}"/>"#),
        Role::King => format!(r##"<path d="M22.5 11.63V6M20 8h5" stroke="#000"/><path d="M22.5 25s4.5-7.5 3-10.5c0 0-1-2.5-3-2.5s-3 2.5-3 2.5c-1.5 3 3 10.5 3 10.5"/><path d="M11.5 37c5.5 3.5 15.5 3.5 21 0v-7s9-4.5 6-10.5c-4-6.5-13.5-3.5-16 4V27v-3.5c-3.5-7.5-13-10.5-16-4-3 6 5 10 5 10V37z"/><path d="M11.5 30c5.5-3 15.5-3 21 0m-21 3.5c5.5-3 15.5-3 21 0m-21 3.5c5.5-3 15.5-3 21 0" fill="none" stroke="{line}"/>"##),
    };
    format!(r##"<g fill="{fill}" stroke="#000" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{shape}</g>"##)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::tests::after;

    #[test]
    fn draws_boards() {
        // Set ZCHESS_SHOTS to a folder to look at the results.
        let shots = std::env::var("ZCHESS_SHOTS").ok();
        for (name, moves, view, sel) in [
            ("start", "", Color::White, None),
            ("select", "e4 e5 Nf3 Nc6 Bb5 a6", Color::White, Some(Square::B5)),
            ("check", "e4 e5 Qh5 Nc6 Qxf7", Color::Black, None),
        ] {
            let png = png(&after(moves).table(), view, sel);
            assert!(png.len() > 10_000 && png.len() < 500_000, "{}", png.len());
            if let Some(dir) = &shots {
                std::fs::write(format!("{dir}/{name}.png"), png).unwrap();
            }
        }
    }
}
