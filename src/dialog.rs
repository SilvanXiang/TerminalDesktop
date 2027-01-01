use crate::desk::Overlay;
use crate::{
    desk::{Action, Desk, Tab},
    fs::Location,
    input::Address,
    remote::Profile,
    ui::{icons, paint, panel, text},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{Frame, layout::Rect};

enum Task {
    Connect,
    Connected {
        address: String,
        confirming: bool,
    },
    Archive {
        dir: Location,
        files: Vec<Location>,
        extract: bool,
    },
    Download {
        dir: Location,
        files: Vec<Location>,
    },
    Upload {
        dir: Location,
        files: Vec<Location>,
        host: String,
        index: usize,
    },
}
pub struct Dialog {
    task: Task,
    fields: Vec<(&'static str, Address)>,
    active: Option<usize>,
}
const FORMATS: [&str; 3] = ["zip", "rar", "7z"];

impl Dialog {
    pub fn download(dir: Location, files: Vec<Location>) -> Self {
        Self {
            task: Task::Download { dir, files },
            fields: Vec::new(),
            active: None,
        }
    }
    pub fn upload(dir: Location, files: Vec<Location>, host: String) -> Self {
        Self {
            task: Task::Upload {
                dir,
                files,
                host,
                index: 0,
            },
            fields: vec![],
            active: None,
        }
    }
    pub fn remote(address: Option<&str>) -> Result<Self> {
        if let Some(address) = address {
            return Ok(Self {
                task: Task::Connected {
                    address: address.to_owned(),
                    confirming: false,
                },
                fields: vec![],
                active: None,
            });
        }
        let profile = Profile::load()?;
        Ok(Self {
            task: Task::Connect,
            fields: vec![
                ("Address", Address::new(profile.address)),
                ("Private key", Address::new(profile.key)),
                ("Password", Address::new(profile.password)),
            ],
            active: None,
        })
    }
    pub fn files(action: Action, t: &Tab) -> Result<Self> {
        let files = t.files();
        ensure!(!files.is_empty(), "Select files first");
        if action == Action::Download {
            ensure!(t.dir.remote, "Select remote files");
            let path = dirs::download_dir()
                .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
                .context("No Downloads folder")?;
            return Ok(Self {
                task: Task::Download {
                    dir: Location {
                        remote: false,
                        path,
                    },
                    files,
                },
                fields: vec![],
                active: None,
            });
        }
        let extract = action == Action::Extract;
        ensure!(!extract || t.can_extract(), "Select one supported archive");
        let name = if files.len() > 1 {
            "Archive".into()
        } else {
            files[0]
                .path
                .file_stem()
                .context("Missing file name")?
                .to_string_lossy()
                .into_owned()
        };
        let field = if extract {
            ("Folder", Address::new(name))
        } else {
            ("Archive", Address::new(format!("{name}.zip")))
        };
        Ok(Self {
            task: Task::Archive {
                dir: t.dir.clone(),
                files,
                extract,
            },
            fields: vec![field],
            active: Some(0),
        })
    }
    fn layout(&self, area: Rect) -> Rect {
        let w = area.width.min(70) - 2;
        let h = match self.task {
            Task::Connect => 11,
            Task::Connected {
                confirming: false, ..
            } => 9,
            Task::Connected {
                confirming: true, ..
            } => 7,
            Task::Archive { .. } => 9,
            Task::Download { .. } => 7,
            Task::Upload { .. } => 9,
        };
        Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h)
    }
    fn reconnect_button(r: Rect) -> Rect {
        Rect::new(r.x + 2, r.bottom() - 2, 13, 1)
    }
    fn buttons(&self, r: Rect) -> (Rect, Rect) {
        let width = if matches!(
            self.task,
            Task::Connected {
                confirming: true,
                ..
            }
        ) {
            14
        } else {
            9
        };
        let primary = Rect::new(r.right() - width - 2, r.bottom() - 2, width, 1);
        (Rect::new(primary.x - 12, primary.y, 8, 1), primary)
    }
    fn edit(&mut self, f: impl FnOnce(&mut Address)) {
        if let Some(i) = self.active {
            let field = &mut self.fields[i].1;
            let previous = field.text.clone();
            f(field);
            if i < 2 && previous != field.text && matches!(self.task, Task::Connect) {
                self.fields[2].1 = Address::new(String::new());
            }
        }
    }
    pub fn paste(&mut self, s: &str) {
        self.edit(|a| a.insert(s.lines().next().unwrap_or_default()));
    }
    fn choose_format(&mut self, ext: &str) {
        let current = &self.fields[0].1.text;
        let stem = if crate::archive::supported(current) {
            current.rsplit_once('.').unwrap().0
        } else {
            current
        };
        self.fields[0].1 = Address::new(format!("{stem}.{ext}"));
    }
    pub fn draw(&self, d: &Desk, f: &mut Frame) {
        let p = d.apps.theme.palette();
        let r = self.layout(f.area());
        let (title, button) = match self.task {
            Task::Connect => (" Remote · SSH ", " Connect "),
            Task::Connected {
                confirming: false, ..
            } => (" Remote · SSH ", "  Local  "),
            Task::Connected {
                confirming: true, ..
            } => (" Disconnect ", " Disconnect Y "),
            Task::Archive { extract: true, .. } => (" Extract to… ", " Extract "),
            Task::Archive { .. } => (" Compress to… ", " Create  "),
            Task::Download { .. } => (" Send to my PC ", " Send  Y "),
            Task::Upload { .. } => (" Upload local files? ", "Upload  Y"),
        };
        panel(f, r, title, p.accent, p.panel, d.border());
        let x = r.x + 2;
        let width = r.width - 4;
        for (i, (label, field)) in self.fields.iter().enumerate() {
            let y = r.y + 2 + i as u16;
            text(f, x, y, 12, label, p.dim, p.panel);
            let w = width - 13;
            let focused = Some(i) == self.active && !d.connection.connecting();
            let (shown, col, selected) = field.visible(w as usize);
            let (fg, bg) = if selected && focused {
                (p.panel, p.accent)
            } else {
                (p.ink, p.bar)
            };
            paint(f, Rect::new(x + 13, y, w, 1), p.bar);
            if field.text.is_empty() {
                let hint = match i {
                    0 => "user@host[:port]",
                    1 => "Optional · ~/.ssh/id_ed25519",
                    _ => "Password or key passphrase",
                };
                if matches!(self.task, Task::Connect) {
                    text(f, x + 14, y, w - 1, hint, p.dim, p.bar)
                }
            } else if i == 2 {
                text(
                    f,
                    x + 13,
                    y,
                    w,
                    &"•".repeat(shown.chars().count().min(w as usize)),
                    fg,
                    bg,
                )
            } else {
                text(f, x + 13, y, w, shown, fg, bg);
            }
            if focused {
                f.set_cursor_position((x + 13 + col, y))
            }
        }
        let row = r.bottom() - 2;
        match &self.task {
            Task::Connect => {
                text(
                    f,
                    x,
                    r.y + 6,
                    width,
                    "Open the server alongside your local files.",
                    p.ink,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 7,
                    width,
                    if cfg!(windows) {
                        "Passwords saved in Windows Credential Manager."
                    } else {
                        "Address and key path saved on this device."
                    },
                    p.dim,
                    p.panel,
                );
            }
            Task::Connected {
                address,
                confirming: false,
            } => {
                text(f, x, r.y + 2, width, "SFTP session", p.accent, p.panel);
                if !d.connection.connecting() {
                    let button = Self::reconnect_button(r);
                    text(
                        f,
                        button.x,
                        button.y,
                        button.width,
                        " Reconnect R ",
                        p.ink,
                        p.bar,
                    );
                }
                let dir = d.dir();
                let path = if dir.remote {
                    dir.address()
                } else {
                    d.connection.base.address()
                };
                for (i, (label, value)) in
                    [("Address", address.as_str()), ("Folder", path.as_str())]
                        .into_iter()
                        .enumerate()
                {
                    let y = r.y + 4 + i as u16;
                    text(f, x, y, 10, label, p.dim, p.panel);
                    text(
                        f,
                        x + 11,
                        y,
                        width - 11,
                        &icons::label(value, (width - 11) as usize),
                        p.ink,
                        p.panel,
                    );
                }
            }
            Task::Connected {
                address,
                confirming: true,
            } => {
                text(
                    f,
                    x,
                    r.y + 1,
                    width,
                    "Disconnect and return to local?",
                    p.ink,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 2,
                    width,
                    &icons::label(address, width as usize),
                    p.accent,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 3,
                    width,
                    "Only remote windows and shells will close.",
                    p.dim,
                    p.panel,
                );
            }
            Task::Upload {
                dir,
                files,
                host,
                index,
            } => {
                let hint = if files.len() > 1 {
                    "  ↑ ↓ Review"
                } else {
                    ""
                };
                text(
                    f,
                    x,
                    r.y + 1,
                    width,
                    &format!("File {} of {}{hint}", index + 1, files.len()),
                    p.dim,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 2,
                    width,
                    &icons::label(&files[*index].address(), width as usize),
                    p.ink,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 4,
                    width,
                    &icons::label(host, width as usize),
                    p.accent,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 5,
                    width,
                    &icons::label(&dir.address(), width as usize),
                    p.ink,
                    p.panel,
                );
                text(
                    f,
                    x,
                    row,
                    width - 21,
                    &format!("{} selected", files.len()),
                    p.dim,
                    p.panel,
                );
            }
            Task::Download { dir, files } => {
                let label = if files.len() == 1 {
                    files[0].name()
                } else {
                    format!("{} files", files.len())
                };
                text(
                    f,
                    x,
                    r.y + 2,
                    width,
                    &format!("Save {label} to"),
                    p.ink,
                    p.panel,
                );
                text(
                    f,
                    x,
                    r.y + 3,
                    width,
                    &icons::label(&dir.address(), width as usize),
                    p.accent,
                    p.panel,
                );
            }
            Task::Archive { dir, extract, .. } => {
                if !extract {
                    for (i, ext) in FORMATS.iter().enumerate() {
                        let active = crate::apps::extension(&self.fields[0].1.text) == *ext;
                        text(
                            f,
                            x + 7 * i as u16,
                            r.y + 4,
                            6,
                            &format!(" {ext:^4} "),
                            if active { p.panel } else { p.ink },
                            if active { p.accent } else { p.bar },
                        );
                    }
                }
                text(
                    f,
                    x,
                    r.y + 5,
                    width,
                    &icons::label(&dir.display(), width as usize),
                    p.dim,
                    p.panel,
                );
            }
        }
        let disconnect = matches!(
            self.task,
            Task::Connected {
                confirming: true,
                ..
            }
        );
        if d.connection.connecting() {
            text(
                f,
                r.right() - 18,
                row,
                16,
                if disconnect {
                    "Disconnecting…"
                } else {
                    "Connecting…"
                },
                p.gold,
                p.panel,
            )
        } else {
            let (cancel, primary) = self.buttons(r);
            text(f, cancel.x, row, cancel.width, " Cancel ", p.ink, p.bar);
            text(
                f,
                primary.x,
                row,
                primary.width,
                button,
                p.panel,
                if disconnect { p.hot } else { p.accent },
            );
        }
    }
}

impl Desk {
    fn cancel_dialog(&mut self) {
        if let Overlay::Dialog(Dialog {
            task: Task::Connected { confirming, .. },
            ..
        }) = &mut self.overlay
            && *confirming
        {
            *confirming = false;
        } else {
            self.overlay = Overlay::None;
        }
    }
    fn submit_dialog(&mut self) -> Result<()> {
        if let Overlay::Dialog(Dialog {
            task: Task::Connected { confirming, .. },
            ..
        }) = &mut self.overlay
            && !*confirming
        {
            *confirming = true;
            return Ok(());
        }
        let Overlay::Dialog(dialog) = &self.overlay else {
            unreachable!()
        };
        match &dialog.task {
            Task::Connected { .. } => return self.disconnect(),
            Task::Connect => {
                let field = |i: usize| dialog.fields[i].1.text.clone();
                let profile = Profile {
                    address: field(0).trim().into(),
                    key: field(1),
                    password: field(2),
                };
                return self.connect(profile);
            }
            Task::Download { dir, files } => {
                std::fs::create_dir_all(&dir.path)?;
                self.copy(files.clone(), dir.clone())?;
            }
            Task::Upload { dir, files, .. } => self.copy(files.clone(), dir.clone())?,
            Task::Archive {
                dir,
                files,
                extract,
            } => self.archive(
                dir.clone(),
                files.clone(),
                dialog.fields[0].1.text.clone(),
                *extract,
            )?,
        }
        self.overlay = Overlay::None;
        Ok(())
    }
    pub fn dialog_key(&mut self, k: KeyEvent) -> Result<()> {
        use KeyCode::*;
        if self.connection.connecting() {
            return Ok(());
        }
        let Overlay::Dialog(form) = &mut self.overlay else {
            unreachable!()
        };
        if let Task::Upload { index, files, .. } = &mut form.task {
            match k.code {
                Up => *index = index.saturating_sub(1),
                Down => *index = (*index + 1).min(files.len() - 1),
                Char('y' | 'Y')
                    if k.kind != KeyEventKind::Press
                        || !KeyModifiers::SHIFT.contains(k.modifiers)
                        || self.wm.area.width < 48
                        || self.wm.area.height < 12 =>
                {
                    return Ok(());
                }
                _ => (),
            }
        }
        let confirm = matches!(
            form.task,
            Task::Download { .. }
                | Task::Upload { .. }
                | Task::Connected {
                    confirming: true,
                    ..
                }
        );
        match k.code {
            Char('r' | 'R')
                if matches!(
                    form.task,
                    Task::Connected {
                        confirming: false,
                        ..
                    }
                ) =>
            {
                return self.reconnect();
            }
            Esc => self.cancel_dialog(),
            Char('y' | 'Y') if confirm => return self.submit_dialog(),
            Char('n' | 'N') | Enter if confirm => self.cancel_dialog(),
            Enter => return self.submit_dialog(),
            Tab | BackTab if matches!(form.task, Task::Archive { extract: false, .. }) => {
                let ext = crate::apps::extension(&form.fields[0].1.text);
                let n = FORMATS.iter().position(|e| *e == ext).unwrap_or(0);
                form.choose_format(FORMATS[(n + if k.code == Tab { 1 } else { 2 }) % 3]);
            }
            Tab | Down | Up | BackTab if form.fields.len() > 1 => {
                let n = form.fields.len();
                form.active = Some(if matches!(k.code, Tab | Down) {
                    form.active.map_or(0, |i| (i + 1) % n)
                } else {
                    (form.active.unwrap_or(0) + n - 1) % n
                });
            }
            _ => form.edit(|a| a.edit(k)),
        }
        Ok(())
    }
    pub fn dialog_mouse(&mut self, m: MouseEvent) -> Result<()> {
        if self.connection.connecting() || m.kind != MouseEventKind::Down(MouseButton::Left) {
            return Ok(());
        }
        let Overlay::Dialog(form) = &mut self.overlay else {
            unreachable!()
        };
        let r = form.layout(self.wm.area);
        let (x, y) = (m.column, m.row);
        let p = (x, y).into();
        let (cancel, primary) = form.buttons(r);
        if matches!(
            form.task,
            Task::Connected {
                confirming: false,
                ..
            }
        ) && Dialog::reconnect_button(r).contains(p)
        {
            return self.reconnect();
        }
        if !r.contains(p) || cancel.contains(p) {
            self.cancel_dialog()
        } else if primary.contains(p) {
            return self.submit_dialog();
        } else if (r.y + 2..r.y + 2 + form.fields.len() as u16).contains(&y) {
            form.active = Some((y - r.y - 2) as usize);
        } else if y == r.y + 4
            && x >= r.x + 2
            && matches!(form.task, Task::Archive { extract: false, .. })
            && let Some(ext) = FORMATS.get(((x - r.x - 2) / 7) as usize)
        {
            form.choose_format(ext);
        }
        Ok(())
    }
}
