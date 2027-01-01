use crate::desk::Overlay;
use crate::{
    Desk, Location, Msg, Store, archive,
    desk::Action,
    dialog::Dialog,
    theme::Theme,
    ui::{icons, paint, text},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent};
use ratatui::{Frame, layout::Rect};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    time::Instant,
};

#[derive(Clone)]
enum Operation {
    Copy(Location),
    Archive {
        files: Vec<Location>,
        name: String,
        unpack: bool,
    },
}
#[derive(Clone)]
struct Job {
    op: Operation,
    dir: Location,
}
impl Job {
    fn name(&self) -> String {
        match &self.op {
            Operation::Copy(src) => src.name(),
            Operation::Archive { name, .. } => name.clone(),
        }
    }
    fn label(&self) -> String {
        let kind = match &self.op {
            Operation::Archive { unpack: true, .. } => "Extract",
            Operation::Archive { .. } => "Compress",
            Operation::Copy(src) if src.remote != self.dir.remote => {
                if src.remote {
                    "↓ Download"
                } else {
                    "↑ Upload"
                }
            }
            _ => "Copy",
        };
        format!("{kind}  {} → {}", self.name(), self.dir.display())
    }
    fn remote(&self) -> bool {
        self.dir.remote || matches!(&self.op,Operation::Copy(src) if src.remote)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Ask,
    Skip,
    Rename,
    Replace(crate::fs::Stamp),
}
struct Conflict {
    path: Location,
    stamp: Option<crate::fs::Stamp>,
    index: usize,
}
#[derive(Default)]
pub struct Queue {
    jobs: VecDeque<Job>,
    recent: VecDeque<(Job, String, bool)>,
    conflict: Option<Conflict>,
    running: Option<(String, Arc<AtomicBool>)>,
    selected: usize,
}
impl Queue {
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
    pub fn active(&self) -> Option<(&str, &AtomicBool)> {
        self.running.as_ref().map(|(s, f)| (s.as_str(), f.as_ref()))
    }
    pub fn progress(&mut self, label: String) {
        if let Some((s, _)) = &mut self.running {
            *s = label;
        }
    }
    pub fn uses(&self, path: &Location) -> bool {
        let overlaps = |p: &Location| p.starts_with(path) || path.starts_with(p);
        self.jobs.iter().any(|job| {
            job.dir.starts_with(path)
                || job.dir.join(&job.name()).is_ok_and(|dest| overlaps(&dest))
                || match &job.op {
                    Operation::Copy(src) => overlaps(src),
                    Operation::Archive { files, .. } => files.iter().any(overlaps),
                }
        })
    }
    pub fn waiting(&self) -> bool {
        self.conflict.is_some()
    }
    pub fn clear_remote(&mut self) {
        self.recent.retain(|(j, _, _)| !j.remote());
        self.selected = 0;
    }
    fn len(&self) -> usize {
        self.jobs.len() + self.recent.len()
    }
    fn record(&mut self, job: Job, message: String, retry: bool) {
        self.recent.push_front((job, message, retry));
        self.recent.truncate(32);
        self.selected = 0;
    }
    pub fn draw(&self, f: &mut Frame, r: Rect, theme: Theme) {
        let status = match self.active() {
            Some((_, flag)) if flag.load(Ordering::Relaxed) => "Cancelling…",
            Some((s, _)) => s,
            None => "Queued",
        };
        let p = theme.palette();
        let x = r.x + 1;
        let y = r.y;
        let width = r.width - 2;
        if let Some(c) = &self.conflict {
            text(
                f,
                x,
                y + 1,
                width,
                "Destination already exists",
                p.gold,
                p.panel,
            );
            text(
                f,
                x,
                y + 2,
                width,
                &icons::label(&c.path.display(), width as usize),
                p.ink,
                p.panel,
            );
            for (i, opt) in ["Skip", "Auto rename", "Overwrite"]
                .iter()
                .take(if c.stamp.is_some() { 3 } else { 2 })
                .enumerate()
            {
                let line = y + 4 + i as u16;
                let bg = if i == c.index { p.sel } else { p.panel };
                paint(f, Rect::new(x, line, width, 1), bg);
                text(
                    f,
                    x + 1,
                    line,
                    width - 2,
                    opt,
                    if i == 2 { p.hot } else { p.ink },
                    bg,
                )
            }
            text(
                f,
                x,
                r.bottom() - 1,
                width,
                "↑↓ Select   Enter Confirm",
                p.dim,
                p.panel,
            );
            return;
        }
        text(
            f,
            x,
            y,
            width,
            &format!(
                "{} pending   ·   {} recent",
                self.jobs.len(),
                self.recent.len()
            ),
            p.accent,
            p.panel,
        );
        let count = ((r.height - 2) / 2) as usize;
        let first = (self.selected + 1).saturating_sub(count);
        for (i, (job, msg, failed)) in self
            .jobs
            .iter()
            .enumerate()
            .map(|(i, j)| (j, if i == 0 { status } else { "Queued" }, false))
            .chain(self.recent.iter().map(|(j, s, b)| (j, s.as_str(), *b)))
            .enumerate()
            .skip(first)
            .take(count)
        {
            let line = y + 1 + 2 * (i - first) as u16;
            let bg = if i == self.selected { p.sel } else { p.panel };
            paint(f, Rect::new(x, line, width, 2), bg);
            text(
                f,
                x + 1,
                line,
                width - 2,
                &icons::label(&job.label(), (width - 2) as usize),
                p.ink,
                bg,
            );
            text(
                f,
                x + 1,
                line + 1,
                width - 2,
                msg,
                if failed {
                    p.hot
                } else if i >= self.jobs.len() {
                    p.green
                } else {
                    p.accent
                },
                bg,
            );
        }
        text(
            f,
            x,
            r.bottom() - 1,
            width,
            "Del Cancel   R Retry   C Clear   Esc Close",
            p.dim,
            p.panel,
        )
    }
}

impl Desk {
    pub fn transfer_to(&mut self, files: Vec<Location>, dest: Location) -> Result<()> {
        if let Some(src) = files.first()
            && src.remote != dest.remote
        {
            self.overlay = Overlay::Dialog(if dest.remote {
                Dialog::upload(dest, files, self.connection.host().unwrap().to_owned())
            } else {
                Dialog::download(dest, files)
            });
            return Ok(());
        }
        self.copy(files, dest)
    }
    pub fn copy(&mut self, files: Vec<Location>, dir: Location) -> Result<()> {
        ensure!(!files.is_empty(), "Select files first");
        self.connection.ensure_ready()?;
        self.files
            .queue
            .jobs
            .extend(files.into_iter().map(|src| Job {
                op: Operation::Copy(src),
                dir: dir.clone(),
            }));
        self.next_transfer(Choice::Ask)
    }
    pub fn archive(
        &mut self,
        dir: Location,
        files: Vec<Location>,
        name: String,
        unpack: bool,
    ) -> Result<()> {
        self.connection.ensure_ready()?;
        dir.join(&name)?;
        ensure!(
            !files.is_empty() && (unpack || archive::supported(&name)),
            "Select files and choose .zip, .rar or .7z"
        );
        self.files.queue.jobs.push_back(Job {
            op: Operation::Archive {
                files,
                name,
                unpack,
            },
            dir,
        });
        self.next_transfer(Choice::Ask)
    }
    pub(crate) fn start_queued(&mut self) -> Result<()> {
        if self.files.queue.running.is_some() || !self.files.queue.busy() {
            return Ok(());
        }
        self.next_transfer(Choice::Ask)
    }
    fn next_transfer(&mut self, choice: Choice) -> Result<()> {
        if self.files.queue.running.is_some() || self.files.changing() {
            self.status = format!("{} pending · Transfers", self.files.queue.jobs.len());
            return Ok(());
        }
        let Some(job) = self.files.queue.jobs.front().cloned() else {
            return Ok(());
        };
        let (store, tx) = (self.connection.store.clone(), self.tx.clone());
        let flag = Arc::new(AtomicBool::new(false));
        self.files.queue.running = Some((format!("F12 cancel · {}", job.name()), flag.clone()));
        let spawn = std::thread::Builder::new().spawn(move || {
            let msg = match job.op {
                Operation::Copy(src) => {
                    match transfer(&store, &src, &job.dir, choice, &flag, &tx) {
                        Ok(None) => return,
                        result => Msg::Copied(job.dir, result.map(Option::unwrap)),
                    }
                }
                Operation::Archive {
                    files,
                    name,
                    unpack,
                } => {
                    let result = archive::run(&store, &job.dir, files, &name, unpack, &flag)
                        .map(|_| format!("Created {name}"));
                    Msg::Archived(job.dir, result)
                }
            };
            let _ = tx.send(msg);
        });
        if let Err(e) = spawn {
            let q = &mut self.files.queue;
            q.running = None;
            while let Some(job) = q.jobs.pop_front() {
                q.record(job, e.to_string(), true);
            }
            return Err(e.into());
        }
        Ok(())
    }
    pub fn conflict(&mut self, path: Location, stamp: Option<crate::fs::Stamp>) -> Result<()> {
        if self
            .files
            .queue
            .active()
            .is_some_and(|(_, flag)| flag.load(Ordering::Relaxed))
        {
            return self.skip_transfer("Cancelled");
        }
        self.files.queue.conflict = Some(Conflict {
            path,
            stamp,
            index: 0,
        });
        self.files
            .queue
            .progress("Name conflict · Open Transfers · F12 cancel".into());
        if self.overlay.idle()
            && !self.files.changing()
            && self.interaction.drag.is_none()
            && self.interaction.bar_focus.is_none()
        {
            self.action(Action::Transfers)?;
        }
        Ok(())
    }
    pub fn skip_transfer(&mut self, reason: &str) -> Result<()> {
        self.files.queue.conflict = None;
        let dest = self.files.queue.jobs[0].dir.clone();
        self.transfer_finished(dest, Ok(reason.into()))
    }
    pub fn transfer_finished(&mut self, dir: Location, result: Result<String>) -> Result<()> {
        self.files.queue.running = None;
        let job = self.files.queue.jobs.pop_front().unwrap();
        let msg = match &result {
            Ok(s) => s.clone(),
            Err(e) => format!("{e:#}"),
        };
        self.files
            .queue
            .record(job, msg.clone(), result.is_err() || msg == "Cancelled");
        self.next_transfer(Choice::Ask)?;
        let refreshed = self.refresh(&dir);
        if !self.files.queue.busy() {
            self.status = msg
        }
        result?;
        refreshed
    }
    pub fn transfer_key(&mut self, k: KeyEvent) -> Result<()> {
        use KeyCode::*;
        if k.code == Esc {
            return self.action(Action::Close);
        }
        if let Some(c) = &mut self.files.queue.conflict {
            match k.code {
                Up => c.index = c.index.saturating_sub(1),
                Down => c.index = (c.index + 1).min(if c.stamp.is_some() { 2 } else { 1 }),
                Enter => {
                    let choice = match c.index {
                        0 => Choice::Skip,
                        1 => Choice::Rename,
                        _ => Choice::Replace(c.stamp.unwrap()),
                    };
                    ensure!(!self.files.changing(), "Wait for the file operation");
                    if choice == Choice::Skip {
                        return self.skip_transfer("Skipped");
                    }
                    self.files.queue.conflict = None;
                    self.files.queue.running = None;
                    return self.next_transfer(choice);
                }
                _ => (),
            }
            return Ok(());
        }
        let i = self.files.queue.selected;
        let pending = self.files.queue.jobs.len();
        match k.code {
            Up => self.files.queue.selected = i.saturating_sub(1),
            Down => {
                self.files.queue.selected = (i + 1).min(self.files.queue.len().saturating_sub(1))
            }
            Delete if i < pending => {
                if i == 0
                    && let Some((_, flag)) = self.files.queue.active()
                {
                    flag.store(true, Ordering::Relaxed)
                } else {
                    let job = self.files.queue.jobs.remove(i).unwrap();
                    self.files.queue.record(job, "Cancelled".into(), true);
                }
            }
            Char('r')
                if i >= pending
                    && self
                        .files
                        .queue
                        .recent
                        .get(i - pending)
                        .is_some_and(|row| row.2) =>
            {
                self.connection.ensure_ready()?;
                let job = self.files.queue.recent.remove(i - pending).unwrap().0;
                self.files.queue.jobs.push_back(job);
                self.files.queue.selected = 0;
                return self.next_transfer(Choice::Ask);
            }
            Char('c') => {
                self.files.queue.recent.clear();
                self.files.queue.selected = 0
            }
            _ => (),
        }
        Ok(())
    }
    pub fn transfer_mouse(&mut self, m: MouseEvent, r: Rect) -> Result<()> {
        let y = (m.row - r.y) as usize;
        if let Some(c) = &mut self.files.queue.conflict {
            if (4..if c.stamp.is_some() { 7 } else { 6 }).contains(&y) {
                c.index = y - 4;
                if c.index != 2 {
                    return self.transfer_key(KeyEvent::new(
                        KeyCode::Enter,
                        crossterm::event::KeyModifiers::NONE,
                    ));
                }
            }
        } else if y > 0 && y + 1 < r.height as usize {
            let start =
                (self.files.queue.selected + 1).saturating_sub(((r.height - 2) / 2) as usize);
            self.files.queue.selected =
                (start + (y - 1) / 2).min(self.files.queue.len().saturating_sub(1));
        }
        Ok(())
    }
}

fn transfer(
    store: &Store,
    src: &Location,
    dir: &Location,
    choice: Choice,
    cancel: &Arc<AtomicBool>,
    tx: &SyncSender<Msg>,
) -> Result<Option<String>> {
    let name = src.name();
    let mut dest = dir.join(&name)?;
    let folder = store.archive_dir(src)?;
    let check = || {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        Ok::<_, anyhow::Error>(())
    };
    check()?;
    if folder && src.remote == dir.remote {
        ensure!(
            !store
                .canonical_dir(dir)?
                .starts_with(&store.canonical_dir(src)?),
            "Cannot copy a folder into itself"
        );
    }
    let replace = if let Choice::Replace(stamp) = choice {
        ensure!(
            !folder && dest != *src && store.overwrite_stamp(&dest)? == Some(stamp),
            "Destination changed · overwrite cancelled"
        );
        Some(stamp)
    } else {
        None
    };
    if replace.is_none() && store.target_exists(&dest)? {
        match choice {
            Choice::Rename => {
                let (stem, ext) = if !folder
                    && let Some((stem, _)) = name.rsplit_once('.')
                    && !stem.is_empty()
                {
                    (stem, &name[stem.len()..])
                } else {
                    (name.as_str(), "")
                };
                for n in 2..=10000 {
                    check()?;
                    dest = dir.join(&format!("{stem} ({n}){ext}"))?;
                    if !store.target_exists(&dest)? {
                        break;
                    }
                }
                ensure!(!store.target_exists(&dest)?, "No free file name")
            }
            _ => {
                let stamp = if !folder && dest != *src {
                    store.overwrite_stamp(&dest)?
                } else {
                    None
                };
                tx.send(Msg::Conflict(dest, stamp))
                    .map_err(|_| anyhow::anyhow!("Desktop closed"))?;
                return Ok(None);
            }
        }
    }
    check()?;
    if folder {
        let mut builder = tempfile::Builder::new();
        builder.prefix(".tdesk-").rand_bytes(16);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        if dir.remote {
            let tmp = builder.tempdir()?;
            let stage = tmp
                .path()
                .file_name()
                .and_then(|p| p.to_str())
                .context("Invalid staging path")?;
            archive::publish_tree(store, src, dir, &dest.name(), stage, cancel)?;
        } else {
            let tmp = builder.tempdir_in(&dir.path)?;
            let stage = Location {
                remote: false,
                path: tmp.path().to_path_buf(),
            };
            archive::copy_tree(store, src, &stage, cancel, &mut Vec::new())?;
            check()?;
            store.rename(&stage.join(&name)?, &dest)?;
        }
    } else {
        let mut last = Instant::now();
        store.copy_to(src, &dest, replace, |done, total| {
            check()?;
            if last.elapsed().as_millis() >= 120 {
                tx.send(Msg::Progress(format!(
                    "F12 cancel · {}  {:.0}%",
                    dest.name(),
                    100. * done as f64 / total.max(1) as f64
                )))
                .map_err(|_| anyhow::anyhow!("Desktop closed"))?;
                last = Instant::now();
            }
            Ok(())
        })?;
    }
    Ok(Some(format!("Copied {}", dest.name())))
}
