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
mod location;
mod media;
mod preview;
mod remote;
mod shell;
mod theme;
mod ui;
mod video;
mod zoom;

use anyhow::{Context, Result, bail, ensure};
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyEventKind, MouseEventKind,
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
    ShellError(u64, std::io::Error),
    Ended(u64),
    Video(video::Frame),
    VideoReady(u64, Result<Box<video::Video>>),
    Plugin(u64, Location, Result<App>),
    Progress(String),
    Copied(Location, Result<usize>),
    Archived(Location, Result<String>),
    AttachmentReady,
    Directory(desk::Directory),
    Restarted(Result<Box<Desk>>),
    Thumb(u64, Location, Option<image::DynamicImage>),
    FolderSize(u64, Result<u64>),
}
impl Desk {
    fn handle(&mut self, event: Msg) -> Result<bool> {
        match event {
            Msg::Input(e) => match e? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    self.status.clear();
                    self.key(k)?
                }
                Event::Mouse(m) => {
                    if m.kind == MouseEventKind::Moved {
                        let old = self.dock_close_at(self.pointer);
                        self.pointer = (m.column, m.row).into();
                        return Ok(old != self.dock_close_at(self.pointer));
                    }
                    if matches!(m.kind, MouseEventKind::Down(_)) {
                        self.status.clear()
                    }
                    self.mouse(m)?
                }
                Event::Resize(w, h) => self.resize(w, h),
                Event::Paste(s) => {
                    if let Some(dir) = self.upload_target() {
                        self.dialog = Some(dialog::Dialog::upload(
                            dir,
                            drop_files::paths(&s)?,
                            self.store.0.as_ref().unwrap().profile.address.clone(),
                        ));
                        return Ok(true);
                    }
                    if let Some(form) = &mut self.dialog {
                        if !self.connecting {
                            form.paste(&s)
                        }
                        return Ok(true);
                    }
                    if self.confirm_quit || self.deleting.is_some() || self.tiling.is_some() {
                        return Ok(false);
                    }
                    if let Some(field) = &mut self.address {
                        field.insert(s.lines().next().unwrap_or(""));
                        return Ok(true);
                    }
                    if let Some((_, value)) = &mut self.prompt {
                        value.push_str(s.lines().next().unwrap_or(""));
                        return Ok(true);
                    }
                    if self.chooser.is_some() {
                        return Ok(false);
                    }
                    if let Some(i) = self.top() {
                        match &mut self.wins[i].app {
                            App::Files(b) => b.active().paste_find(&s),
                            App::Text(_, editor) => editor.paste(&s)?,
                            App::Terminal(sh) => sh.paste(s)?,
                            _ => (),
                        }
                    }
                }
                _ => return Ok(false),
            },
            Msg::Output(id, bytes) => {
                if let Some(w) = self.wins.iter_mut().find(|w| w.id == id)
                    && let App::Terminal(sh) = &mut w.app
                {
                    sh.output(&bytes)?;
                    return Ok(!w.hidden);
                }
            }
            Msg::ShellError(id, e) => {
                if self.wins.iter().any(|w| w.id == id) {
                    bail!("Shell #{id} · {e}");
                }
                return Ok(false);
            }
            Msg::Ended(id) => {
                self.wins.retain(|w| w.id != id);
                if self
                    .tiling
                    .as_ref()
                    .is_some_and(|picker| picker.ids.contains(&id))
                {
                    self.tiling = None;
                }
            }
            Msg::VideoReady(id, result) => {
                if let Some(w) = self.wins.iter_mut().find(|w| w.id == id)
                    && let App::Image(_, m) = &mut w.app
                {
                    m.video_ready(result);
                    return Ok(!w.hidden);
                }
                return Ok(false);
            }
            Msg::Video(frame) => {
                if let Some(w) = self.wins.iter_mut().find(|w| w.id == frame.id)
                    && let App::Image(_, m) = &mut w.app
                {
                    return Ok(m.update(frame)? && !w.hidden);
                }
                return Ok(false);
            }
            Msg::Plugin(session, loc, app) => {
                if self.session != session {
                    return Ok(false);
                }
                let app = app.map_err(|e| anyhow::anyhow!("Plugin · {} · {e:#}", loc.name()))?;
                let background = self.dialog.is_some()
                    || self.confirm_quit
                    || self.deleting.is_some()
                    || self.tiling.is_some()
                    || self.chooser.is_some()
                    || self.prompt.is_some()
                    || self.drag.is_some()
                    || self.address.is_some();
                self.push(app);
                self.wins.last_mut().unwrap().hidden = background;
                self.status = if background {
                    "Plugin ready · open from dock".into()
                } else {
                    String::new()
                };
            }
            Msg::Directory(load) => return self.directory_ready(load),
            Msg::Restarted(result) => {
                self.connecting = false;
                let mut fresh = result?;
                fresh.plugins = std::mem::take(&mut self.plugins);
                fresh.serial = self.serial + 1;
                fresh.session = self.session + 1;
                fresh.wins[0].id = fresh.serial;
                fresh.pixels = std::mem::take(&mut self.pixels);
                *self = *fresh;
                if self.base.remote {
                    self.refresh(&self.base.clone())?;
                }
            }
            Msg::AttachmentReady => (),
            Msg::Archived(dir, result) => {
                self.copying = None;
                self.transfer.clear();
                self.refresh(&dir)?;
                self.status = result?;
            }
            Msg::Progress(s) => self.transfer = s,
            Msg::Copied(dir, result) => {
                self.copying = None;
                self.transfer.clear();
                self.refresh(&dir)?;
                self.status = format!("Copied {} file(s)", result?);
            }
            Msg::FolderSize(id, result) => {
                if let Some(w) = self.wins.iter_mut().find(|w| w.id == id)
                    && let App::Properties(_, info) = &mut w.app
                {
                    info.scan = None;
                    info.size = Some(result?);
                    return Ok(!w.hidden);
                }
                return Ok(false);
            }
            Msg::Thumb(session, loc, img) => {
                if self.session != session {
                    return Ok(false);
                }
                self.thumbnails.active = None;
                if let Some(im) = img
                    && let Some(slot) = self.thumbs.get_mut(&loc)
                {
                    *slot = Some(media::Media::still(im))
                }
            }
        }
        Ok(true)
    }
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
                    "TerminalDesktop {}\nUsage: tdesk [--remote user@host] [directory] [--theme NAME] [--themes] [--notices]\n       [--graphics auto|kitty|sixel|iterm2|blocks] [--cell 8x16]\nF1 help   F2 files   F3 shell   F4 tile   Ctrl+Q quit",
                    env!("CARGO_PKG_VERSION")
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
            .unwrap_or_default(),
    )?;
    if d.base.remote {
        d.refresh(&d.base.clone())?;
    }
    let dir = env::var_os("TDESK_PLUGIN_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| env::home_dir().map(|h| h.join(".config/tdesk/plugins")));
    if let Some(dir) = dir {
        match apps::Plugin::discover(&dir) {
            Ok(plugins) => d.plugins = plugins,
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
                if d.area != f.area() {
                    d.resize(f.area().width, f.area().height)
                }
                state = d
                    .draw(f)
                    .and_then(|_| Ok(d.pixels.erase(f.area(), &mut stdout().lock())?));
            })?;
            state?;
            d.pixels.paint(&mut stdout().lock())?;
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
