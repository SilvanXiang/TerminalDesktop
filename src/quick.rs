use crate::desk::Overlay;
use crate::{
    App, Desk, Location,
    desk::Action,
    input::Address,
    ui::{icons, paint, panel, text},
};
use anyhow::{Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Frame, layout::Rect};

const COMMANDS: &[(&str, &str, Action)] = &[
    ("Files", "files explorer folder 文件", Action::New),
    ("Split view", "dual pane split 双栏", Action::Other),
    ("Terminal", "terminal shell 终端", Action::Shell),
    (
        "Task Manager",
        "tasks processes performance cpu ram 任务管理器",
        Action::Tasks,
    ),
    (
        "Transfers",
        "transfer queue downloads uploads 传输",
        Action::Transfers,
    ),
    ("Connect via SSH", "ssh remote 连接", Action::Remote),
    (
        "Settings",
        "settings theme preferences 设置 主题",
        Action::Settings,
    ),
    ("Tile windows", "tile layout 平铺", Action::ChooseTiles),
    ("Keyboard guide", "help shortcuts 帮助", Action::Help),
    ("Minimize window", "minimize hide 最小化", Action::Min),
    (
        "Maximize / restore",
        "maximize restore zoom 最大化",
        Action::Max,
    ),
    ("Close window", "close window 关闭", Action::Close),
    ("About", "about 关于", Action::About),
    ("Quit TDesk", "quit exit 退出", Action::ConfirmQuit),
];

enum Target {
    Command(Action),
    Window(u64),
    File(u64, usize, Location),
    Number(String),
    Invalid,
}
struct Row {
    label: String,
    detail: String,
    target: Target,
}
pub struct Quick {
    field: Address,
    index: usize,
    rows: Vec<Row>,
}

fn calculate(s: &str) -> Option<String> {
    if s.len() > 256
        || !s
            .bytes()
            .all(|c| c.is_ascii_digit() || b" +-*/%^().".contains(&c))
    {
        return None;
    }
    let result = fasteval::ez_eval(s, &mut fasteval::EmptyNamespace).ok()?;
    result.is_finite().then(|| result.to_string())
}

impl Quick {
    fn results(&mut self, desk: &Desk) {
        self.index = 0;
        self.rows.clear();
        let query = self.field.text.trim().to_lowercase();
        if let Some(expr) = query.strip_prefix('=') {
            self.rows.push(match calculate(expr.trim()) {
                Some(value) => Row {
                    label: value.clone(),
                    detail: "Result".into(),
                    target: Target::Number(value),
                },
                None => Row {
                    label: "Enter an arithmetic expression".into(),
                    detail: "= (12 + 3) * 4".into(),
                    target: Target::Invalid,
                },
            });
            return;
        }
        let files = query.strip_prefix("files ");
        if files.is_none() {
            for &(name, keywords, op) in COMMANDS {
                if keywords.contains(&query) || name.to_lowercase().contains(&query) {
                    let detail = match op {
                        Action::Shell => desk.dir().display(),
                        Action::Remote => desk.connection.host().unwrap_or("Remote").to_owned(),
                        _ => desk
                            .apps
                            .settings
                            .prefs
                            .key(op)
                            .map_or_else(|| "Action".to_owned(), |n| format!("F{n}")),
                    };
                    self.rows.push(Row {
                        label: if op == Action::Remote && desk.connection.host().is_some() {
                            "SSH connection".into()
                        } else {
                            name.into()
                        },
                        detail,
                        target: Target::Command(op),
                    })
                }
            }
            if !query.is_empty() {
                for w in desk.wm.wins.iter().rev() {
                    let title = w.title();
                    if query == "window" || title.to_lowercase().contains(&query) {
                        self.rows.push(Row {
                            label: title,
                            detail: format!("Window #{}", w.id),
                            target: Target::Window(w.id),
                        });
                    }
                }
            }
        }
        if query.is_empty() || query == "window" {
            return;
        }
        let pattern = files.unwrap_or(&query).trim();
        for win in desk.wm.wins.iter().rev() {
            let App::Files(b) = &win.app else { continue };
            for i in (0..b.tabs.len()).map(|i| (i + b.current) % b.tabs.len()) {
                let tab = &b.tabs[i];
                for entry in tab.items.iter() {
                    if self.rows.len() >= 64 {
                        return;
                    }
                    if crate::apps::files::name_matches(&entry.name, pattern) {
                        let detail = if tab.dir.remote {
                            format!("{} {}", desk.connection.host().unwrap(), tab.dir.address())
                        } else {
                            tab.dir.address()
                        };
                        self.rows.push(Row {
                            label: entry.name.clone(),
                            detail,
                            target: Target::File(win.id, i, entry.loc.clone()),
                        });
                    }
                }
            }
        }
    }
    fn layout(&self, area: Rect) -> (Rect, usize) {
        let width = area.width.min(70) - 2;
        let count = self
            .rows
            .len()
            .clamp(1, 7)
            .min(area.height.saturating_sub(7) as usize);
        let h = count as u16 + 6;
        (
            Rect::new(
                (area.width - width) / 2,
                area.height.saturating_sub(h) / 2,
                width,
                h,
            ),
            (self.index + 1).saturating_sub(count),
        )
    }
    fn draw(&self, d: &Desk, f: &mut Frame) {
        let p = d.apps.theme.palette();
        let (r, start) = self.layout(f.area());
        let x = r.x + 2;
        let y = r.y + 1;
        let width = r.width - 4;
        panel(f, r, " Quick Actions ", p.accent, p.panel, d.border());
        paint(f, Rect::new(x, y, width, 1), p.bar);
        text(f, x, y, 2, "> ", p.accent, p.bar);
        let (value, cursor, selected) = self.field.visible((width - 3) as usize);
        let (fg, bg) = if selected {
            (p.panel, p.accent)
        } else {
            (p.ink, p.bar)
        };
        if value.is_empty() {
            text(
                f,
                x + 2,
                y,
                width - 2,
                "Search files, actions or = calculate",
                p.dim,
                p.bar,
            )
        } else {
            text(f, x + 2, y, width - 2, value, fg, bg)
        }
        f.set_cursor_position((x + 2 + cursor, y));
        if self.rows.is_empty() {
            text(f, x, y + 2, width, "No matches", p.dim, p.panel)
        }
        for (i, row) in self
            .rows
            .iter()
            .enumerate()
            .skip(start)
            .take((r.height - 6) as usize)
        {
            let row_y = y + 2 + (i - start) as u16;
            let active = i == self.index;
            let bg = if active { p.sel } else { p.panel };
            paint(f, Rect::new(x, row_y, width, 1), bg);
            if active {
                text(f, x, row_y, 2, "›", p.accent, bg)
            }
            let split = width / 2;
            text(
                f,
                x + 2,
                row_y,
                split - 3,
                &icons::label(&row.label, (split - 3) as usize),
                if active { p.accent } else { p.ink },
                bg,
            );
            text(
                f,
                x + split,
                row_y,
                width - split,
                &icons::label(&row.detail, (width - split) as usize),
                p.dim,
                bg,
            );
        }
        text(
            f,
            x,
            r.bottom() - 2,
            width,
            if matches!(
                self.rows.get(self.index).map(|r| &r.target),
                Some(Target::Number(_))
            ) {
                "Enter Copy    Esc Cancel"
            } else {
                "↑↓ Select    Enter Run    Esc Cancel"
            },
            p.dim,
            p.panel,
        );
    }
}

impl Desk {
    pub fn open_quick(&mut self) {
        self.interaction.bar_focus = None;
        let mut q = Quick {
            field: Address::new(String::new()),
            index: 0,
            rows: Vec::new(),
        };
        q.results(self);
        self.overlay = Overlay::Quick(q)
    }
    pub fn quick_paste(&mut self, text: &str) {
        let Overlay::Quick(mut q) = self.overlay.take() else {
            unreachable!()
        };
        q.field.insert(text.lines().next().unwrap_or_default());
        q.results(self);
        self.overlay = Overlay::Quick(q);
    }
    pub fn quick_key(&mut self, k: KeyEvent) -> Result<()> {
        use KeyCode::*;
        let Overlay::Quick(mut q) = self.overlay.take() else {
            unreachable!()
        };
        match k.code {
            Esc => return Ok(()),
            Char('k') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(()),
            F(n) if self.apps.settings.prefs.action(n) == Some(Action::Quick) => return Ok(()),
            Up => q.index = q.index.saturating_sub(1),
            Down | Tab => q.index = (q.index + 1).min(q.rows.len().saturating_sub(1)),
            Enter
                if q.index < q.rows.len() && !matches!(q.rows[q.index].target, Target::Invalid) =>
            {
                let row = q.rows.swap_remove(q.index);
                match row.target {
                    Target::Command(op) => self.action(op)?,
                    Target::Number(value) => self.copy_string(value, "Result copied")?,
                    Target::Window(id) => {
                        let i = self
                            .wm
                            .wins
                            .iter()
                            .position(|w| w.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Window closed"))?;
                        self.wm.bring(i);
                    }
                    Target::File(id, tab, loc) => {
                        let i = self
                            .wm
                            .wins
                            .iter()
                            .position(|w| w.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Window closed"))?;
                        let body = self.wm.wins[i].body();
                        if let App::Files(b) = &mut self.wm.wins[i].app {
                            ensure!(tab < b.tabs.len(), "Tab closed");
                            let t = &mut b.tabs[tab];
                            let pos = t
                                .items
                                .iter()
                                .position(|e| e.loc == loc)
                                .ok_or_else(|| anyhow::anyhow!("File no longer listed"))?;
                            b.current = tab;
                            t.find = None;
                            t.selected.clear();
                            t.focus = pos;
                            t.reveal(body);
                        }
                        self.wm.bring(i)
                    }
                    Target::Invalid => unreachable!(),
                }
                return Ok(());
            }
            _ => {
                q.field.edit(k);
                q.results(self);
            }
        }
        self.overlay = Overlay::Quick(q);
        Ok(())
    }
    pub fn quick_mouse(&mut self, m: MouseEvent) -> Result<()> {
        use MouseEventKind::*;
        let Overlay::Quick(q) = &mut self.overlay else {
            unreachable!()
        };
        let (r, start) = q.layout(self.wm.area);
        let key = match m.kind {
            ScrollDown => KeyCode::Down,
            ScrollUp => KeyCode::Up,
            Down(_) if !r.contains((m.column, m.row).into()) => KeyCode::Esc,
            Down(MouseButton::Left) if (r.y + 3..r.bottom() - 3).contains(&m.row) => {
                q.index = start + (m.row - r.y - 3) as usize;
                KeyCode::Enter
            }
            _ => return Ok(()),
        };
        self.quick_key(KeyEvent::new(key, KeyModifiers::NONE))
    }
    pub fn draw_quick(&self, f: &mut Frame) {
        if let Overlay::Quick(q) = &self.overlay {
            q.draw(self, f)
        }
    }
}
