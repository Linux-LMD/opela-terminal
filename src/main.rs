//! opela-terminal : émulateur de terminal d'Opela.

mod keys;
mod render;
mod session;

slint::include_modules!();

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::event_loop::{EventLoopSender, Msg};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use keys::Mods;
use render::{Metrics, Paint};
use session::{Session, Size};

/// Lignes parcourues par cran de molette.
const WHEEL_LINES: i32 = 3;

/// Pont entre le fil de lecture du PTY et le fil de l'interface.
#[derive(Clone)]
struct Bridge {
    window: Weak<MainWindow>,
    /// Un réveil est déjà en attente : les suivants sont regroupés.
    dirty: Arc<AtomicBool>,
    input: Arc<OnceLock<EventLoopSender>>,
}

impl EventListener for Bridge {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => {
                if !self.dirty.swap(true, Ordering::AcqRel) {
                    let _ = self.window.upgrade_in_event_loop(|window| window.invoke_redraw());
                }
            }
            Event::Title(title) => {
                let _ = self
                    .window
                    .upgrade_in_event_loop(move |window| window.set_terminal_title(title.into()));
            }
            Event::ResetTitle => {
                let _ = self
                    .window
                    .upgrade_in_event_loop(|window| window.set_terminal_title(SharedString::new()));
            }
            Event::PtyWrite(text) => {
                if let Some(sender) = self.input.get() {
                    let _ = sender.send(Msg::Input(text.into_bytes().into()));
                }
            }
            Event::ClipboardStore(_, text) => {
                let _ = slint::invoke_from_event_loop(move || clipboard_set(&text));
            }
            Event::ChildExit(_) | Event::Exit => {
                let _ = slint::invoke_from_event_loop(|| {
                    let _ = slint::quit_event_loop();
                });
            }
            _ => {}
        }
    }
}

thread_local! {
    /// Presse-papiers (fil de l'interface) ; conservé en vie pour que Wayland garde le contenu.
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

fn with_clipboard<R>(action: impl FnOnce(&mut arboard::Clipboard) -> Option<R>) -> Option<R> {
    CLIPBOARD.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            match arboard::Clipboard::new() {
                Ok(clipboard) => *slot = Some(clipboard),
                Err(error) => tracing::warn!("presse-papiers indisponible : {error}"),
            }
        }
        slot.as_mut().and_then(action)
    })
}

fn clipboard_set(text: &str) {
    with_clipboard(|clipboard| {
        clipboard
            .set_text(text)
            .map_err(|error| tracing::warn!("copie impossible : {error}"))
            .ok()
    });
}

fn clipboard_get() -> Option<String> {
    with_clipboard(|clipboard| clipboard.get_text().ok())
}

/// Texte collé prêt à envoyer : fins de ligne en `\r`, caractères de contrôle retirés (un texte
/// copié ne doit pas pouvoir sortir du mode « collage » et exécuter des commandes).
fn prepare_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let cleaned: String = text
        .replace("\r\n", "\r")
        .replace('\n', "\r")
        .chars()
        .filter(|c| !c.is_control() || *c == '\r' || *c == '\t')
        .collect();
    if cleaned.is_empty() {
        return Vec::new();
    }
    if bracketed {
        format!("\x1b[200~{cleaned}\x1b[201~").into_bytes()
    } else {
        cleaned.into_bytes()
    }
}

/// Lettre d'un raccourci : la lettre elle-même, ou celle dont le clavier a déjà fait un
/// caractère de contrôle (Ctrl+C donne U+0003).
fn shortcut_letter(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    match c {
        '\u{1}'..='\u{1a}' => Some(char::from(b'a' + (c as u8 - 1))),
        c if c.is_ascii_alphabetic() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// Cellule sous un point de la grille (limitée à la grille) et côté de la cellule touché.
fn cell_at(x: f32, y: f32, metrics: Metrics, size: Size, offset: usize) -> (Point, Side) {
    let fx = (x / metrics.cell_width).max(0.0);
    let column = (fx as usize).min(size.columns.saturating_sub(1));
    let row = ((y / metrics.cell_height).max(0.0) as usize).min(size.rows.saturating_sub(1));
    let side = if fx.fract() < 0.5 { Side::Left } else { Side::Right };
    (Point::new(Line(row as i32 - offset as i32), Column(column)), side)
}

fn paint_parts(paint: Paint) -> (i32, slint::Color) {
    match paint {
        Paint::DefaultFg => (1, slint::Color::default()),
        Paint::DefaultBg => (2, slint::Color::default()),
        Paint::Rgb(r, g, b) => (0, slint::Color::from_rgb_u8(r, g, b)),
    }
}

struct App {
    window: Weak<MainWindow>,
    bridge: Bridge,
    session: Option<Session<Bridge>>,
    /// Début d'une sélection à la souris, tant que le bouton est enfoncé.
    anchor: Option<(Point, Side)>,
}

impl App {
    fn metrics(window: &MainWindow) -> Metrics {
        Metrics {
            cell_width: window.get_cell_width(),
            cell_height: window.get_cell_height(),
        }
    }

    /// Recalcule la grille d'après la taille de la fenêtre ; lance le shell au premier calcul valide.
    fn geometry_changed(&mut self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let metrics = Self::metrics(&window);
        if metrics.cell_width < 1.0 || metrics.cell_height < 1.0 {
            return;
        }
        let columns = (window.get_grid_width() / metrics.cell_width) as usize;
        let rows = (window.get_grid_height() / metrics.cell_height) as usize;
        if columns < 2 || rows < 2 {
            return;
        }
        let size = Size { columns, rows };
        let cell = (metrics.cell_width as u16, metrics.cell_height as u16);
        match self.session.as_mut() {
            Some(session) => session.resize(size, cell),
            None => match Session::spawn(&session::default_options(), size, cell, self.bridge.clone()) {
                Ok(session) => {
                    let _ = self.bridge.input.set(session.sender());
                    self.session = Some(session);
                }
                Err(error) => {
                    tracing::error!("impossible de lancer le shell : {error}");
                    let _ = slint::quit_event_loop();
                }
            },
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        self.bridge.dirty.store(false, Ordering::Release);
        let (Some(window), Some(session)) = (self.window.upgrade(), self.session.as_ref()) else {
            return;
        };
        let metrics = Self::metrics(&window);
        let frame = render::build(&session.term().lock(), metrics, window.get_terminal_focused());
        let blocks: Vec<Block> = frame
            .blocks
            .iter()
            .map(|block| {
                let (kind, color) = paint_parts(block.paint);
                Block {
                    x: block.x,
                    y: block.y,
                    w: block.w,
                    h: block.h,
                    kind,
                    color,
                }
            })
            .collect();
        let runs: Vec<Run> = frame
            .runs
            .into_iter()
            .map(|run| {
                let (kind, color) = paint_parts(run.paint);
                Run {
                    x: run.x,
                    y: run.y,
                    text: run.text.into(),
                    kind,
                    color,
                    bold: run.bold,
                    italic: run.italic,
                }
            })
            .collect();
        window.set_blocks(ModelRc::new(VecModel::from(blocks)));
        window.set_runs(ModelRc::new(VecModel::from(runs)));
    }

    /// Touche pressée. Rend vrai si elle est consommée.
    fn key(&mut self, text: &str, mods: Mods) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };

        if mods.ctrl && mods.shift {
            match shortcut_letter(text) {
                Some('c') => {
                    self.copy();
                    return true;
                }
                Some('v') => {
                    self.paste();
                    return true;
                }
                _ => {}
            }
        }
        if mods.shift && !mods.ctrl && !mods.alt {
            let page = i32::try_from(session.size().rows / 2).unwrap_or(1);
            let scroll = if text == char::from(slint::platform::Key::PageUp).to_string() {
                Some(page)
            } else if text == char::from(slint::platform::Key::PageDown).to_string() {
                Some(-page)
            } else {
                None
            };
            if let Some(lines) = scroll {
                session.term().lock().scroll_display(Scroll::Delta(lines));
                self.redraw();
                return true;
            }
        }

        let application = session.term().lock().mode().contains(TermMode::APP_CURSOR);
        let Some(bytes) = keys::encode(text, mods, application) else {
            return false;
        };
        {
            let mut term = session.term().lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        session.write(bytes);
        self.redraw();
        true
    }

    fn copy(&self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let text = session.term().lock().selection_to_string();
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            clipboard_set(&text);
        }
    }

    fn paste(&mut self) {
        let Some(text) = clipboard_get() else { return };
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let bracketed = {
            let mut term = session.term().lock();
            term.scroll_display(Scroll::Bottom);
            term.mode().contains(TermMode::BRACKETED_PASTE)
        };
        let bytes = prepare_paste(&text, bracketed);
        if !bytes.is_empty() {
            session.write(bytes);
        }
        self.redraw();
    }

    /// Souris : 0 appui, 1 déplacement (bouton enfoncé), 2 relâchement.
    fn pointer(&mut self, kind: i32, x: f32, y: f32) {
        let (Some(window), Some(session)) = (self.window.upgrade(), self.session.as_ref()) else {
            return;
        };
        let metrics = Self::metrics(&window);
        let mut term = session.term().lock();
        let target = cell_at(x, y, metrics, session.size(), term.grid().display_offset());
        match kind {
            0 => {
                term.selection = None;
                self.anchor = Some(target);
            }
            1 => {
                if let Some((point, side)) = self.anchor {
                    let selection = term
                        .selection
                        .get_or_insert_with(|| Selection::new(SelectionType::Simple, point, side));
                    selection.update(target.0, target.1);
                }
            }
            _ => self.anchor = None,
        }
        drop(term);
        self.redraw();
    }

    fn wheel(&mut self, delta: f32) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        if delta == 0.0 {
            return;
        }
        let up = delta > 0.0;
        let mut term = session.term().lock();
        let mode = *term.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            // Éditeurs, pagineurs : pas d'historique, on envoie des flèches.
            drop(term);
            let letter = if up { 'A' } else { 'B' };
            let arrow = if mode.contains(TermMode::APP_CURSOR) {
                format!("\x1bO{letter}")
            } else {
                format!("\x1b[{letter}")
            };
            session.write(arrow.repeat(WHEEL_LINES as usize).into_bytes());
        } else {
            term.scroll_display(Scroll::Delta(if up { WHEEL_LINES } else { -WHEEL_LINES }));
            drop(term);
            self.redraw();
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    // Le programme lance doit calculer lui-même sa taille d'après le PTY.
    std::env::remove_var("COLUMNS");
    std::env::remove_var("LINES");

    let window = MainWindow::new()?;
    window.on_quit_requested(|| {
        let _ = slint::quit_event_loop();
    });

    let app = Rc::new(RefCell::new(App {
        window: window.as_weak(),
        bridge: Bridge {
            window: window.as_weak(),
            dirty: Arc::new(AtomicBool::new(false)),
            input: Arc::new(OnceLock::new()),
        },
        session: None,
        anchor: None,
    }));
    window.on_geometry_changed({
        let app = app.clone();
        move || app.borrow_mut().geometry_changed()
    });
    window.on_redraw({
        let app = app.clone();
        move || app.borrow_mut().redraw()
    });
    window.on_key_typed({
        let app = app.clone();
        move |text, ctrl, alt, shift| app.borrow_mut().key(&text, Mods { ctrl, alt, shift })
    });
    window.on_pointer({
        let app = app.clone();
        move |kind, x, y| app.borrow_mut().pointer(kind, x, y)
    });
    window.on_wheel({
        let app = app.clone();
        move |delta| app.borrow_mut().wheel(delta)
    });

    let weak = window.as_weak();
    // Thème et accent suivent les réglages ; la minuterie doit vivre autant que la fenêtre.
    let _theme = opela::follow_settings(move |_, palette| {
        if let Some(window) = weak.upgrade() {
            opela::apply_theme!(window, Theme, palette);
        }
    });
    window.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_strips_control_characters() {
        assert_eq!(prepare_paste("a\r\nb\nc\x1b[31m\x07", false), b"a\rb\rc[31m");
        assert_eq!(prepare_paste("\x1b\x03", false), b"");
        assert_eq!(prepare_paste("x\ty", false), b"x\ty");
    }

    #[test]
    fn paste_is_bracketed_on_request() {
        assert_eq!(prepare_paste("ls", true), b"\x1b[200~ls\x1b[201~");
    }

    #[test]
    fn shortcut_letters() {
        assert_eq!(shortcut_letter("C"), Some('c'));
        assert_eq!(shortcut_letter("\u{3}"), Some('c'));
        assert_eq!(shortcut_letter("\u{16}"), Some('v'));
        assert_eq!(shortcut_letter("é"), None);
        assert_eq!(shortcut_letter("ab"), None);
    }

    #[test]
    fn pixel_to_cell() {
        let metrics = Metrics {
            cell_width: 10.0,
            cell_height: 20.0,
        };
        let size = Size {
            columns: 80,
            rows: 24,
        };
        let (point, side) = cell_at(25.0, 45.0, metrics, size, 0);
        assert_eq!((point.line.0, point.column.0, side), (2, 2, Side::Right));
        let (point, side) = cell_at(-5.0, 9999.0, metrics, size, 3);
        assert_eq!((point.line.0, point.column.0, side), (20, 0, Side::Left));
        let (point, _) = cell_at(9999.0, 0.0, metrics, size, 0);
        assert_eq!(point.column.0, 79);
    }
}
