//! Session de terminal : pseudo-terminal, shell et émulateur, pilotés par la boucle d'événements
//! d'`alacritty_terminal` (un fil dédié lit le PTY et alimente la grille).

use std::borrow::Cow;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use alacritty_terminal::event::{EventListener, Notify, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, Notifier};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty::{self, Options, Shell};

/// Lignes d'historique conservées.
pub const SCROLLBACK_LINES: usize = 5000;

/// Taille de la grille en cellules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: usize,
    pub rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

fn window_size(size: Size, cell: (u16, u16)) -> WindowSize {
    WindowSize {
        num_lines: u16::try_from(size.rows).unwrap_or(u16::MAX),
        num_cols: u16::try_from(size.columns).unwrap_or(u16::MAX),
        cell_width: cell.0,
        cell_height: cell.1,
    }
}

/// Shell de l'utilisateur : `$SHELL` s'il est exécutable, sinon `/bin/bash`, sinon `/bin/sh`.
pub fn default_shell() -> String {
    pick_shell(std::env::var("SHELL").ok().as_deref(), is_executable)
}

fn pick_shell(preferred: Option<&str>, executable: impl Fn(&str) -> bool) -> String {
    [preferred.unwrap_or(""), "/bin/bash"]
        .into_iter()
        .find(|path| !path.is_empty() && executable(path))
        .unwrap_or("/bin/sh")
        .to_owned()
}

fn is_executable(path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Options de lancement : shell de l'utilisateur dans son dossier personnel, `TERM=xterm-256color`.
pub fn default_options() -> Options {
    let mut options = shell_options(Shell::new(default_shell(), Vec::new()));
    options.working_directory = std::env::var_os("HOME").map(PathBuf::from);
    options
}

/// Options pour un programme donné (environnement du terminal, sortie vidée avant la fermeture).
pub fn shell_options(shell: Shell) -> Options {
    let mut options = Options {
        shell: Some(shell),
        drain_on_exit: true,
        ..Options::default()
    };
    options.env.insert("TERM".into(), "xterm-256color".into());
    options.env.insert("COLORTERM".into(), "truecolor".into());
    options
}

pub struct Session<L: EventListener + Send + 'static> {
    term: Arc<FairMutex<Term<L>>>,
    sender: EventLoopSender,
    size: Size,
    _thread: JoinHandle<(EventLoop<tty::Pty, L>, alacritty_terminal::event_loop::State)>,
}

impl<L: EventListener + Clone + Send + 'static> Session<L> {
    /// Lance le programme décrit par `options` dans un nouveau PTY de `size` cellules.
    pub fn spawn(options: &Options, size: Size, cell: (u16, u16), listener: L) -> io::Result<Self> {
        let pty = tty::new(options, window_size(size, cell), 0)?;
        let config = Config {
            scrolling_history: SCROLLBACK_LINES,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener.clone())));
        let event_loop = EventLoop::new(term.clone(), listener, pty, options.drain_on_exit, false)?;
        let sender = event_loop.channel();
        Ok(Self {
            term,
            sender,
            size,
            _thread: event_loop.spawn(),
        })
    }

    pub fn term(&self) -> &Arc<FairMutex<Term<L>>> {
        &self.term
    }

    pub fn sender(&self) -> EventLoopSender {
        self.sender.clone()
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// Envoie des octets au programme (clavier, collage).
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        Notifier(self.sender.clone()).notify(bytes);
    }

    /// Redimensionne la grille et le PTY (`TIOCSWINSZ`, donc `SIGWINCH` pour le programme).
    pub fn resize(&mut self, size: Size, cell: (u16, u16)) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.term.lock().resize(size);
        if self.sender.send(Msg::Resize(window_size(size, cell))).is_err() {
            tracing::warn!("redimensionnement du PTY impossible : boucle d'événements arrêtée");
        }
    }
}

impl<L: EventListener + Send + 'static> Drop for Session<L> {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::Event;
    use alacritty_terminal::index::{Column, Line, Point};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Clone)]
    struct Events(Arc<Mutex<Sender<Event>>>);

    impl EventListener for Events {
        fn send_event(&self, event: Event) {
            if let Ok(sender) = self.0.lock() {
                let _ = sender.send(event);
            }
        }
    }

    /// Lance `/bin/sh -c script`, attend la fin du processus et rend la première ligne de l'écran.
    fn run_script(script: &str) -> String {
        let (tx, rx) = channel();
        let options = shell_options(Shell::new("/bin/sh".into(), vec!["-c".into(), script.into()]));
        let size = Size { columns: 40, rows: 5 };
        let session = Session::spawn(&options, size, (8, 16), Events(Arc::new(Mutex::new(tx)))).expect("pty");
        loop {
            match rx
                .recv_timeout(Duration::from_secs(10))
                .expect("le processus doit se terminer")
            {
                Event::ChildExit(_) | Event::Exit => break,
                _ => {}
            }
        }
        let term = session.term().lock();
        let last = Column(size.columns - 1);
        term.bounds_to_string(Point::new(Line(0), Column(0)), Point::new(Line(0), last))
            .trim_end()
            .to_owned()
    }

    #[test]
    fn shell_output_reaches_the_grid() {
        assert_eq!(run_script("printf hello"), "hello");
    }

    #[test]
    fn child_sees_terminal_environment_and_size() {
        assert_eq!(
            run_script("printf '%s %s' \"$TERM\" \"$(stty size)\""),
            "xterm-256color 5 40"
        );
    }

    #[test]
    fn shell_choice_falls_back() {
        let all = |_: &str| true;
        let none = |_: &str| false;
        assert_eq!(pick_shell(Some("/usr/bin/zsh"), all), "/usr/bin/zsh");
        assert_eq!(pick_shell(None, all), "/bin/bash");
        assert_eq!(pick_shell(Some(""), none), "/bin/sh");
        assert_eq!(pick_shell(Some("/nope"), |p| p == "/bin/bash"), "/bin/bash");
    }
}
