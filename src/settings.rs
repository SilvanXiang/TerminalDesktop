use crate::{
    desk::Action,
    input::Address,
    theme::Theme,
    ui::{paint, text},
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Frame, layout::Rect};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

pub const KEYS: [(&str, Action); 10] = [
    ("Keyboard guide", Action::Help),
    ("New window", Action::New),
    ("Terminal", Action::Shell),
    ("Tile windows", Action::Tile),
    ("Refresh", Action::Refresh),
    ("Quick Actions", Action::Quick),
    ("Split view", Action::Other),
    ("Minimize", Action::Min),
    ("Maximize", Action::Max),
    ("Menu bar", Action::DesktopMenu),
];
const APPEARANCE: [&str; 3] = ["Theme", "Window controls", "Corners"];
const GROUPS: [&str; 2] = ["Appearance", "Shortcuts"];

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Preferences {
    pub right: bool,
    pub square: bool,
    theme_name: String,
    keys: [u8; 10],
    #[serde(skip)]
    path: Option<PathBuf>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            right: false,
            square: false,
            theme_name: Theme::default().name().into(),
            keys: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            path: None,
        }
    }
}
impl Preferences {
    pub fn theme(&self) -> Theme {
        Theme::parse(&self.theme_name).unwrap_or_default()
    }
    pub fn load() -> Result<Self> {
        let path = dirs::config_dir()
            .context("No settings directory")?
            .join("tdesk/settings.json");
        let mut prefs: Self = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        let mut sorted = prefs.keys;
        sorted.sort();
        ensure!(sorted == Self::default().keys, "Invalid shortcut settings");
        Theme::parse(&prefs.theme_name)?;
        prefs.path = Some(path);
        Ok(prefs)
    }
    fn save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
    pub fn hint(&self, s: &str) -> String {
        s.split(' ')
            .map(|word| {
                if let Some(index) = word
                    .strip_prefix('F')
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|n| (1..=10).contains(n))
                {
                    format!("F{}", self.keys[index - 1])
                } else {
                    word.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub fn key(&self, op: Action) -> Option<u8> {
        KEYS.iter()
            .position(|(_, a)| *a == op)
            .map(|i| self.keys[i])
    }
    pub fn action(&self, n: u8) -> Option<Action> {
        self.keys.iter().position(|v| *v == n).map(|i| KEYS[i].1)
    }
}

#[derive(Default)]
pub struct Settings {
    pub prefs: Preferences,
    group: usize,
    sidebar: bool,
    selected: usize,
    search: Option<Address>,
}
impl Settings {
    pub fn paste(&mut self, s: &str) {
        if let Some(q) = &mut self.search {
            q.insert(s.lines().next().unwrap_or_default());
            self.selected = 0;
        }
    }
    fn rows(&self) -> Vec<usize> {
        let term = self.search.as_ref().map(|q| q.text.to_lowercase());
        (0..APPEARANCE.len() + KEYS.len())
            .filter(|&i| {
                let group = usize::from(i >= 3);
                if let Some(t) = &term {
                    Self::name(i).to_lowercase().contains(t)
                        || GROUPS[group].to_lowercase().contains(t)
                } else {
                    group == self.group
                }
            })
            .collect()
    }
    fn name(i: usize) -> &'static str {
        if i < 3 { APPEARANCE[i] } else { KEYS[i - 3].0 }
    }
    fn change(&mut self, i: usize, back: bool, theme: &mut Theme) -> Result<()> {
        let mut next = self.prefs.clone();
        match i {
            0 => {
                let n = Theme::ALL.len();
                let t = Theme::ALL[(*theme as usize + if back { n - 1 } else { 1 }) % n];
                next.theme_name = t.name().into();
            }
            1 => next.right = !next.right,
            2 => next.square = !next.square,
            _ => {
                let k = i - 3;
                let n = (next.keys[k] + if back { 8 } else { 10 }) % 10 + 1;
                let other = next.keys.iter().position(|&v| v == n).unwrap();
                next.keys.swap(k, other)
            }
        }
        next.save()?;
        if i == 0 {
            *theme = next.theme()
        }
        self.prefs = next;
        Ok(())
    }
    pub fn key(&mut self, k: KeyEvent, theme: &mut Theme) -> Result<bool> {
        use KeyCode::*;
        if k.code == Char('f') && k.modifiers.contains(KeyModifiers::CONTROL) {
            self.search = Some(Address::new(String::new()));
            self.sidebar = false;
            self.selected = 0;
            return Ok(false);
        }
        if let Some(q) = &mut self.search {
            match k.code {
                Esc => {
                    self.search = None;
                    self.selected = 0;
                    return Ok(false);
                }
                Up | Down | Enter => (),
                _ => {
                    q.edit(k);
                    self.selected = 0;
                    return Ok(false);
                }
            }
        }
        let rows = self.rows();
        match k.code {
            Esc => return Ok(true),
            Tab | BackTab => self.sidebar = !self.sidebar,
            Up | Down if self.sidebar => {
                self.group = 1 - self.group;
                self.selected = 0
            }
            Enter | Right if self.sidebar => self.sidebar = false,
            Up => self.selected = self.selected.saturating_sub(1),
            Down => self.selected = (self.selected + 1).min(rows.len().saturating_sub(1)),
            Enter if self.search.is_some() => {
                if let Some(&i) = rows.get(self.selected) {
                    self.group = usize::from(i >= 3);
                    self.selected = if i < 3 { i } else { i - 3 };
                    self.search = None
                }
            }
            Enter | Left | Right | Char(' ') => {
                if let Some(&i) = rows.get(self.selected) {
                    self.change(i, k.code == Left, theme)?
                }
            }
            Delete if self.group == 1 => {
                let mut next = self.prefs.clone();
                next.keys = Preferences::default().keys;
                next.save()?;
                self.prefs = next;
            }
            _ => (),
        }
        Ok(false)
    }
    fn layout(&self, r: Rect) -> (u16, usize, usize) {
        let count = (r.height - 4) as usize;
        (
            if r.width >= 56 { 16 } else { 0 },
            count,
            (self.selected + 1).saturating_sub(count),
        )
    }
    pub fn mouse(&mut self, m: MouseEvent, r: Rect, theme: &mut Theme) -> Result<()> {
        let (side, _, start) = self.layout(r);
        let y = m.row - r.y;
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.key(
                    KeyEvent::new(
                        if m.kind == MouseEventKind::ScrollUp {
                            KeyCode::Up
                        } else {
                            KeyCode::Down
                        },
                        KeyModifiers::NONE,
                    ),
                    theme,
                )?;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if y == 0 {
                    self.search = Some(Address::new(String::new()));
                    self.sidebar = false;
                    self.selected = 0
                } else if (2..4).contains(&y) && m.column < r.x + side {
                    self.group = (y - 2) as usize;
                    self.sidebar = false;
                    self.search = None;
                    self.selected = 0;
                } else if side == 0 && y == 1 {
                    self.group = 1 - self.group;
                    self.selected = 0;
                    self.search = None;
                } else if (2..r.height - 2).contains(&y) && m.column >= r.x + side {
                    let idx = start + (y - 2) as usize;
                    if let Some(&i) = self.rows().get(idx) {
                        self.sidebar = false;
                        self.selected = idx;
                        if self.search.is_some() {
                            self.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), theme)?;
                        } else {
                            self.change(i, m.column < r.x + side + (r.width - side) / 2, theme)?
                        }
                    }
                }
            }
            _ => (),
        }
        Ok(())
    }
    pub fn draw(&self, f: &mut Frame, r: Rect, theme: Theme, active: bool) {
        let p = theme.palette();
        let (side, count, start) = self.layout(r);
        let x = r.x + side + 1;
        let w = r.width - side - 2;
        paint(f, Rect::new(r.x, r.y, r.width, 1), p.bar);
        if let Some(q) = &self.search {
            let (s, col, _) = q.visible((r.width - 5) as usize);
            text(f, r.x + 1, r.y, 2, "⌕ ", p.accent, p.bar);
            text(f, r.x + 3, r.y, r.width - 4, s, p.ink, p.bar);
            if active {
                f.set_cursor_position((r.x + 3 + col, r.y))
            }
        } else {
            text(
                f,
                r.x + 1,
                r.y,
                r.width - 2,
                "⌕ Search settings    Ctrl+F",
                p.dim,
                p.bar,
            )
        }
        if side > 0 {
            paint(f, Rect::new(r.x, r.y + 1, side - 1, r.height - 2), p.bar);
            for (i, label) in GROUPS.iter().enumerate() {
                let y = r.y + 2 + i as u16;
                let chosen = self.group == i && self.search.is_none();
                let bg = if chosen { p.sel } else { p.bar };
                paint(f, Rect::new(r.x, y, side - 1, 1), bg);
                text(
                    f,
                    r.x + 1,
                    y,
                    side - 2,
                    &format!("{} {label}", if chosen && self.sidebar { "›" } else { " " }),
                    if chosen { p.accent } else { p.ink },
                    bg,
                );
            }
        } else {
            text(
                f,
                x,
                r.y + 1,
                w,
                &format!("{}   ⇥", GROUPS[self.group]),
                p.accent,
                p.panel,
            )
        }
        let rows = self.rows();
        if rows.is_empty() {
            text(f, x, r.y + 2, w, "No matching settings", p.dim, p.panel)
        }
        for (n, &i) in rows.iter().enumerate().skip(start).take(count) {
            let y = r.y + 2 + (n - start) as u16;
            let selected = n == self.selected && !self.sidebar;
            let bg = if selected { p.sel } else { p.panel };
            let value = match i {
                0 => theme.name().into(),
                1 => if self.prefs.right { "Right" } else { "Left" }.to_string(),
                2 => if self.prefs.square {
                    "Square"
                } else {
                    "Rounded"
                }
                .to_string(),
                _ => format!("F{}", self.prefs.keys[i - 3]),
            };
            paint(f, Rect::new(x, y, w, 1), bg);
            let split = w - value.len() as u16 - 1;
            text(f, x + 1, y, split - 1, Self::name(i), p.ink, bg);
            text(f, x + split, y, w - split, &value, p.accent, bg);
        }
        if self.group == 0 && self.search.is_none() && r.height > 10 {
            for (i, color) in [p.accent, p.green, p.gold, p.hot, p.purple, p.cyan]
                .into_iter()
                .enumerate()
            {
                paint(f, Rect::new(x + 1 + i as u16 * 3, r.y + 6, 3, 1), color);
            }
        }
        let help = if self.search.is_some() {
            "↑↓ Select   Enter Go   Esc Clear"
        } else if self.group == 1 {
            "← → Swap keys   Del Reset   Tab Sections"
        } else {
            "← → Change   Tab Sections   Esc Close"
        };
        text(f, x, r.bottom() - 1, w, help, p.dim, p.panel)
    }
}
