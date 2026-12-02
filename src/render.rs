//! Conversion de la grille de l'émulateur en éléments à dessiner : blocs de fond (fonds, soulignés,
//! curseur) et séries de texte de même style, positionnés en pixels logiques.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Point;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};

/// Couleur résolue : les couleurs par défaut sont laissées au thème de l'interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Rgb(u8, u8, u8),
    DefaultFg,
    DefaultBg,
}

/// Couleur de sélection (identique à l'ancienne version Qt).
const SELECTION: Paint = Paint::Rgb(0x3c, 0x50, 0x8c);

/// Palette ANSI de base (16 couleurs).
const ANSI: [(u8, u8, u8); 16] = [
    (0x1d, 0x1f, 0x21),
    (0xcc, 0x66, 0x66),
    (0xb5, 0xbd, 0x68),
    (0xf0, 0xc6, 0x74),
    (0x81, 0xa2, 0xbe),
    (0xb2, 0x94, 0xbb),
    (0x8a, 0xbe, 0xb7),
    (0xc5, 0xc8, 0xc6),
    (0x66, 0x69, 0x6e),
    (0xd5, 0x4e, 0x53),
    (0xb9, 0xca, 0x4a),
    (0xe7, 0xc5, 0x47),
    (0x7a, 0xa6, 0xda),
    (0xc3, 0x97, 0xd8),
    (0x70, 0xc0, 0xb1),
    (0xea, 0xea, 0xea),
];

/// Dimensions d'une cellule, en pixels logiques.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub cell_width: f32,
    pub cell_height: f32,
}

/// Rectangle plein.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub paint: Paint,
}

/// Texte d'une seule couleur et d'un seul style, posé sur une ligne.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub paint: Paint,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Frame {
    pub blocks: Vec<Block>,
    pub runs: Vec<Run>,
}

fn rgb(color: Rgb) -> Paint {
    Paint::Rgb(color.r, color.g, color.b)
}

/// Couleur de l'indice 256 couleurs `index` : 16 ANSI, cube 6x6x6, niveaux de gris.
fn indexed(index: u8) -> Paint {
    match index {
        0..=15 => {
            let (r, g, b) = ANSI[usize::from(index)];
            Paint::Rgb(r, g, b)
        }
        16..=231 => {
            let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
            let n = index - 16;
            Paint::Rgb(level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        232..=255 => {
            let grey = 8 + 10 * (index - 232);
            Paint::Rgb(grey, grey, grey)
        }
    }
}

fn dim(paint: Paint) -> Paint {
    match paint {
        Paint::Rgb(r, g, b) => Paint::Rgb(r / 3 * 2, g / 3 * 2, b / 3 * 2),
        other => other,
    }
}

/// Résout une couleur de cellule, en tenant compte des redéfinitions du programme (OSC 4).
fn resolve(color: Color, overrides: &alacritty_terminal::term::color::Colors) -> Paint {
    match color {
        Color::Spec(c) => rgb(c),
        Color::Indexed(i) => overrides[usize::from(i)].map_or_else(|| indexed(i), rgb),
        Color::Named(named) => {
            if let Some(c) = overrides[named as usize] {
                return rgb(c);
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => {
                    Paint::DefaultFg
                }
                NamedColor::DimForeground => Paint::DefaultFg,
                NamedColor::Background => Paint::DefaultBg,
                n if (n as usize) < 16 => indexed(n as u8),
                n => dim(indexed(
                    u8::try_from(n as usize - NamedColor::DimBlack as usize).unwrap_or(7),
                )),
            }
        }
    }
}

fn flush(pending: &mut Option<Run>, frame: &mut Frame) {
    if let Some(run) = pending.take() {
        frame.runs.push(run);
    }
}

fn push_block(frame: &mut Frame, block: Block) {
    // Fusionne avec le bloc précédent s'il le prolonge exactement sur la même ligne.
    if let Some(last) = frame.blocks.last_mut() {
        if last.paint == block.paint
            && last.y == block.y
            && last.h == block.h
            && (last.x + last.w - block.x).abs() < 0.01
        {
            last.w += block.w;
            return;
        }
    }
    frame.blocks.push(block);
}

/// Construit les éléments à dessiner pour l'écran visible (défilement compris).
/// `focused` : sans focus, le curseur est dessiné en contour.
pub fn build<T: EventListener>(term: &Term<T>, metrics: Metrics, focused: bool) -> Frame {
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let rows = term.screen_lines() as i32;
    let cursor = content.cursor;
    let cursor_row = cursor.point.line.0 + offset;
    let Metrics {
        cell_width: cw,
        cell_height: ch,
    } = metrics;
    let mut frame = Frame::default();
    let mut pending: Option<Run> = None;
    let mut current_row = i32::MIN;

    for indexed_cell in content.display_iter {
        let cell = indexed_cell.cell;
        let point: Point = indexed_cell.point;
        let row = point.line.0 + offset;
        if row < 0 || row >= rows {
            continue;
        }
        if row != current_row {
            flush(&mut pending, &mut frame);
            current_row = row;
        }
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let span = if cell.flags.contains(Flags::WIDE_CHAR) {
            2.0
        } else {
            1.0
        };
        let column = point.column.0 as f32;
        let (x, y) = (column * cw, row as f32 * ch);

        let mut fg = resolve(cell.fg, content.colors);
        let mut bg = resolve(cell.bg, content.colors);
        if cell.flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if content.selection.is_some_and(|s| s.contains(point)) {
            bg = SELECTION;
        }
        let on_cursor = row == cursor_row && cursor.point.column == point.column;
        if on_cursor && focused && cursor.shape == CursorShape::Block {
            (fg, bg) = (Paint::DefaultBg, Paint::DefaultFg);
        }

        if bg != Paint::DefaultBg {
            push_block(
                &mut frame,
                Block {
                    x,
                    y,
                    w: span * cw,
                    h: ch,
                    paint: bg,
                },
            );
        }
        if cell.flags.intersects(Flags::ALL_UNDERLINES) {
            push_block(
                &mut frame,
                Block {
                    x,
                    y: y + ch - 1.0,
                    w: span * cw,
                    h: 1.0,
                    paint: fg,
                },
            );
        }
        if cell.flags.contains(Flags::STRIKEOUT) {
            push_block(
                &mut frame,
                Block {
                    x,
                    y: y + ch / 2.0,
                    w: span * cw,
                    h: 1.0,
                    paint: fg,
                },
            );
        }

        let bold = cell.flags.contains(Flags::BOLD);
        let italic = cell.flags.contains(Flags::ITALIC);
        let visible = cell.c != ' ' && cell.c != '\0' && !cell.flags.contains(Flags::HIDDEN);
        let ascii = cell.c.is_ascii();

        // Continue la série si le style est identique et la colonne contiguë.
        let continues = pending.as_ref().is_some_and(|run| {
            run.paint == fg
                && run.bold == bold
                && run.italic == italic
                && ascii
                && (run.x + (run.text.chars().count() as f32) * cw - x).abs() < 0.01
        });
        if !continues {
            flush(&mut pending, &mut frame);
        }
        if !visible {
            // Un espace n'est conservé qu'au milieu d'une série (alignement), jamais en bout.
            if let Some(run) = pending.as_mut() {
                run.text.push(' ');
            }
            continue;
        }
        let run = pending.get_or_insert_with(|| Run {
            x,
            y,
            text: String::new(),
            paint: fg,
            bold,
            italic,
        });
        run.text.push(cell.c);
        if let Some(extra) = cell.zerowidth() {
            run.text.extend(extra);
        }
        if !ascii {
            // Les caractères non ASCII peuvent avoir une chasse différente : une série chacun.
            flush(&mut pending, &mut frame);
        }
    }
    flush(&mut pending, &mut frame);
    // Retire les espaces ajoutés après le dernier caractère visible d'une série.
    for run in &mut frame.runs {
        run.text.truncate(run.text.trim_end_matches(' ').len());
    }

    add_cursor(
        &mut frame,
        term,
        metrics,
        focused,
        cursor.shape,
        cursor.point.column.0,
        cursor_row,
    );
    frame
}

/// Curseur autre qu'un bloc plein : contour (sans focus), barre ou soulignement.
fn add_cursor<T>(
    frame: &mut Frame,
    term: &Term<T>,
    metrics: Metrics,
    focused: bool,
    shape: CursorShape,
    column: usize,
    row: i32,
) {
    if shape == CursorShape::Hidden || row < 0 || row >= term.screen_lines() as i32 {
        return;
    }
    let Metrics {
        cell_width: w,
        cell_height: h,
    } = metrics;
    let (x, y) = (column as f32 * w, row as f32 * h);
    let paint = Paint::DefaultFg;
    let mut edge = |x, y, w, h| frame.blocks.push(Block { x, y, w, h, paint });
    match (focused, shape) {
        (true, CursorShape::Block) => {}
        (true, CursorShape::Underline) => edge(x, y + h - 2.0, w, 2.0),
        (true, CursorShape::Beam) => edge(x, y, 2.0, h),
        _ => {
            edge(x, y, w, 1.0);
            edge(x, y + h - 1.0, w, 1.0);
            edge(x, y, 1.0, h);
            edge(x + w - 1.0, y, 1.0, h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Size;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    const METRICS: Metrics = Metrics {
        cell_width: 10.0,
        cell_height: 20.0,
    };

    fn term_with(input: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &Size { columns: 20, rows: 5 }, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, input.as_bytes());
        term
    }

    fn line(term: &Term<VoidListener>, row: i32) -> String {
        let last = Column(term.columns() - 1);
        term.bounds_to_string(Point::new(Line(row), Column(0)), Point::new(Line(row), last))
            .trim_end()
            .to_owned()
    }

    #[test]
    fn plain_text_fills_the_grid() {
        let term = term_with("hello\r\nworld");
        assert_eq!(line(&term, 0), "hello");
        assert_eq!(line(&term, 1), "world");
        let frame = build(&term, METRICS, true);
        assert_eq!(frame.runs.len(), 2);
        assert_eq!(frame.runs[0].text, "hello");
        assert_eq!((frame.runs[1].x, frame.runs[1].y), (0.0, 20.0));
        assert_eq!(frame.runs[0].paint, Paint::DefaultFg);
    }

    #[test]
    fn sgr_colors_and_bold() {
        let term = term_with("\x1b[1;31mred\x1b[0m \x1b[38;5;21mblue\x1b[38;2;1;2;3mtc");
        let frame = build(&term, METRICS, false);
        assert_eq!(frame.runs[0].text, "red");
        assert!(frame.runs[0].bold);
        assert_eq!(frame.runs[0].paint, Paint::Rgb(0xcc, 0x66, 0x66));
        assert_eq!(frame.runs[1].text, "blue");
        assert_eq!(frame.runs[1].paint, Paint::Rgb(0, 0, 255));
        assert_eq!(frame.runs[1].x, 40.0);
        assert_eq!(frame.runs[2].paint, Paint::Rgb(1, 2, 3));
    }

    #[test]
    fn background_blocks_are_merged() {
        let term = term_with("\x1b[44mabc\x1b[0m");
        let frame = build(&term, METRICS, false);
        let blue: Vec<_> = frame.blocks.iter().filter(|b| b.paint == indexed(4)).collect();
        assert_eq!(blue.len(), 1);
        assert_eq!(blue[0].w, 30.0);
    }

    #[test]
    fn inverse_swaps_colors() {
        let term = term_with("\x1b[7mx");
        let frame = build(&term, METRICS, false);
        assert_eq!(frame.runs[0].paint, Paint::DefaultBg);
        assert_eq!(frame.blocks[0].paint, Paint::DefaultFg);
    }

    #[test]
    fn cursor_movement_and_erase() {
        let term = term_with("abc\x1b[2D\x1b[Kz\x1b[3;3Hq");
        assert_eq!(line(&term, 0), "az");
        assert_eq!(line(&term, 2), "  q");
    }

    #[test]
    fn scrollback_keeps_lines() {
        let mut input = String::new();
        for n in 0..8 {
            input.push_str(&format!("l{n}\r\n"));
        }
        let term = term_with(&input);
        assert_eq!(line(&term, -4), "l0");
        assert_eq!(term.history_size(), 4);
    }

    #[test]
    fn cursor_is_block_when_focused_and_outline_otherwise() {
        let term = term_with("ab");
        let focused = build(&term, METRICS, true);
        assert!(focused
            .blocks
            .iter()
            .any(|b| b.x == 20.0 && b.w == 10.0 && b.h == 20.0));
        let blurred = build(&term, METRICS, false);
        assert_eq!(blurred.blocks.len(), 4);
        let hidden = term_with("ab\x1b[?25l");
        assert!(build(&hidden, METRICS, true).blocks.is_empty());
    }

    #[test]
    fn non_ascii_characters_get_their_own_run() {
        let term = term_with("aéb");
        let frame = build(&term, METRICS, false);
        let texts: Vec<_> = frame.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["a", "é", "b"]);
        assert_eq!(frame.runs[2].x, 20.0);
    }

    #[test]
    fn indexed_palette() {
        assert_eq!(indexed(16), Paint::Rgb(0, 0, 0));
        assert_eq!(indexed(231), Paint::Rgb(255, 255, 255));
        assert_eq!(indexed(232), Paint::Rgb(8, 8, 8));
    }
}
