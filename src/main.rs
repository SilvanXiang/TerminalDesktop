mod apps;
mod archive;
mod desk;
mod dialog;
mod document;
mod drop_files;
mod editor;
mod fs;
mod highlight;
mod input;
mod jobs;
mod location;
mod media;
mod pair;
mod platform;
mod preview;
mod quick;
mod remote;
mod settings;
mod shell;
mod tasks;
mod theme;
mod transfer;
mod ui;
mod video;
mod zoom;

use anyhow::{Context, Result, bail, ensure};
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event,
    },
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use desk::{App, Desk, new_desk};
use fs::{Location, Remote, Store};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};
use ratatui_image::picker::{Picker, ProtocolType};
use std::{
    env,
    io::{IsTerminal, stdout},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

enum Msg {
    Input(std::io::Result<Event>),
    Output(u64, Vec<u8>),
    ShellReady(u64, Result<shell::Pty>),
    ShellError(u64, std::io::Error),
    Ended(u64),
    Video(video::Frame),
    Decoder(u64, std::sync::Weak<()>, Result<video::Decoder>),
    VideoReady(u64, Result<Box<video::Video>>),
    Changed(Result<()>),
    Loaded(u64, Result<App>),
    Loading(u64, String),
    Progress(String),
    Copied(Location, Result<String>),
    Conflict(Location, Option<fs::Stamp>),
    Archived(Location, Result<String>),
    AttachmentReady,
    Metrics(u64, std::sync::Weak<()>, Box<tasks::Snapshot>),
    Directory(desk::Directory),
    Connected(Result<remote::Connection>),
    Thumb(u64, Location, Option<image::DynamicImage>),
    FolderSize(u64, Result<u64>),
}
struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(
            stdout(),
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = terminal::disable_raw_mode();
    }
}
fn main() -> Result<()> {
    if remote::askpass() {
        return Ok(());
    }
    let mut args = env::args().skip(1);
    let mut host = None;
    let mut path = None;
    let mut protocol = None;
    let mut cell = None;
    let mut theme = env::var("TDESK_THEME").ok();
    while let Some(s) = args.next() {
        match s.as_str() {
            "-h" | "--help" => {
                println!(
                    "TerminalDesktop {}\nUsage: tdesk [--remote user@host] [directory] [--theme NAME] [--themes] [--notices]\n       [--graphics auto|kitty|sixel|iterm2|blocks] [--cell 8x16]\n{}",
                    env!("CARGO_PKG_VERSION"),settings::Preferences::load().unwrap_or_default().hint("F1 help   F2 files   F3 shell   F4 tile   F6 actions   F10 menu   Ctrl+Q quit")
                );
                return Ok(());
            }
            "--notices" => {
                println!("{}", include_str!("../THIRD_PARTY.txt"));
                return Ok(());
            }
            "--remote" => host = Some(args.next().context("Missing SSH destination")?),
            "--light" => theme = Some("paper".into()),
            "--theme" => theme = Some(args.next().context("Missing theme name")?),
            "--themes" => {
                for theme in theme::Theme::ALL {
                    println!("{}", theme.name())
                }
                return Ok(());
            }
            "--graphics" => {
                protocol = match args.next().as_deref() {
                    Some("kitty") => Some(ProtocolType::Kitty),
                    Some("sixel") => Some(ProtocolType::Sixel),
                    Some("iterm2") => Some(ProtocolType::Iterm2),
                    Some("blocks") => Some(ProtocolType::Halfblocks),
                    Some("auto") => None,
                    _ => bail!("Unknown graphics protocol"),
                }
            }
            "--cell" => {
                let v = args.next().context("Missing cell size")?;
                let (x, y) = v.split_once('x').context("Use WIDTHxHEIGHT")?;
                let dims = (x.parse::<u16>()?, y.parse::<u16>()?);
                ensure!(
                    (1..=128).contains(&dims.0) && (1..=256).contains(&dims.1),
                    "Invalid cell size"
                );
                cell = Some(dims)
            }
            _ if s.starts_with('-') || path.is_some() => {
                bail!("Unexpected argument {s} · see tdesk --help")
            }
            _ => path = Some(s),
        }
    }
    ensure!(
        stdout().is_terminal() && std::io::stdin().is_terminal(),
        "Run inside a terminal or use ssh -t"
    );
    let store = Store(
        host.map(|address| {
            Remote::connect(remote::Profile {
                address,
                ..Default::default()
            })
        })
        .transpose()?
        .map(std::sync::Arc::new),
    );
    let path = path.as_deref().unwrap_or(".");
    let base = Location {
        remote: store.0.is_some(),
        path: if let Some(r) = &store.0 {
            r.home(path)?
        } else {
            std::path::absolute(path)?
        },
    };
    #[allow(deprecated)]
    let mut picker = if let Some(dims) = cell {
        Picker::from_fontsize(dims)
    } else if protocol.is_some() || env::var("TERM").is_ok_and(|v| v == "dumb") {
        Picker::halfblocks()
    } else {
        Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks())
    };
    if let Some(p) = protocol {
        picker.set_protocol_type(p)
    }
    let (tx, rx) = mpsc::sync_channel(64);
    let (w, h) = terminal::size()?;
    let (prefs, settings_error) = match settings::Preferences::load() {
        Ok(prefs) => (prefs, None),
        Err(error) => (
            Default::default(),
            Some(format!("Settings unavailable · {error:#}")),
        ),
    };
    let mut d = new_desk(
        base,
        store,
        tx.clone(),
        picker,
        Rect::new(0, 0, w, h),
        theme
            .as_deref()
            .map(theme::Theme::parse)
            .transpose()?
            .unwrap_or(prefs.theme()),
    )?;
    d.apps.settings.prefs = prefs;
    if let Some(error) = settings_error {
        d.status = error;
    } else {
        d.status = d.apps.settings.prefs.hint("F6 Quick Actions   F1 Help");
    }
    if d.connection.base.remote {
        d.refresh(&d.connection.base.clone())?;
    }
    let dir = env::var_os("TDESK_PLUGIN_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| env::home_dir().map(|h| h.join(".config/tdesk/plugins")));
    if let Some(dir) = dir {
        match apps::Plugin::discover(&dir) {
            Ok(plugins) => d.apps.plugins = plugins,
            Err(e) => d.status = format!("Plugins disabled · {e:#}"),
        }
    }
    terminal::enable_raw_mode()?;
    let _restore = Restore;
    execute!(
        stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    let mut term = Terminal::new(CrosstermBackend::new(std::io::BufWriter::new(stdout())))?;
    #[cfg(windows)]
    let upload = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(windows)]
    let collect = upload.clone();
    thread::spawn(move || {
        loop {
            let e = event::read();
            #[cfg(windows)]
            if collect.load(std::sync::atomic::Ordering::Relaxed)
                && let Ok(Event::Key(_)) = &e
            {
                match drop_files::collect(e.unwrap()) {
                    Ok(events) => {
                        for event in events {
                            if tx.send(Msg::Input(Ok(event))).is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::Input(Err(e)));
                        return;
                    }
                }
                continue;
            }
            let failed = e.is_err();
            if tx.send(Msg::Input(e)).is_err() || failed {
                break;
            }
        }
    });
    let mut dirty = true;
    while !d.quit {
        if dirty {
            #[cfg(windows)]
            upload.store(
                d.upload_target().is_some(),
                std::sync::atomic::Ordering::Relaxed,
            );
            let mut state = Ok(());
            term.draw(|f| {
                if d.wm.area != f.area() {
                    d.resize(f.area().width, f.area().height)
                }
                state = d
                    .draw(f)
                    .and_then(|_| Ok(d.render.pixels.erase(f.area(), &mut stdout().lock())?));
            })?;
            state?;
            d.render.pixels.paint(&mut stdout().lock())?;
        }
        dirty = false;
        let first = rx.recv()?;
        let start = Instant::now();
        for msg in std::iter::once(first).chain(rx.try_iter()).take(64) {
            if let Msg::Input(Err(e)) = msg {
                return Err(e.into());
            }
            match d.handle(msg) {
                Ok(changed) => dirty |= changed,
                Err(e) => {
                    d.status = format!("{e:#}");
                    dirty = true
                }
            }
            if d.quit || start.elapsed() > Duration::from_millis(6) {
                break;
            }
        }
    }
    Ok(())
}
