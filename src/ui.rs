pub(crate) mod icons;
#[cfg(target_arch = "wasm32")]
use crate::media;
use crate::{
    desk::*,
    input::{BAR, FileBar, TabStrip, dock_width, selection},
    theme::Theme,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    widgets::{Block, BorderType, Clear},
};

use anyhow::Result;
use unicode_width::UnicodeWidthStr;

pub(crate) fn paint(f: &mut Frame, r: Rect, bg: Color) {
    f.render_widget(Clear, r);
    f.render_widget(Block::default().style(Style::default().bg(bg)), r)
}
pub(crate) fn panel(f: &mut Frame, r: Rect, title: &str, edge: Color, bg: Color) {
    paint(f, r, bg);
    f.render_widget(
        Block::bordered()
            .title(title)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(edge)),
        r,
    );
}
pub(crate) fn text(f: &mut Frame, x: u16, y: u16, width: u16, s: &str, fg: Color, bg: Color) {
    if width == 0 || y >= f.area().bottom() || x >= f.area().right() {
        return;
    }
    let cleaned;
    let s = if s.chars().any(char::is_control) {
        cleaned = s.replace(char::is_control, "?");
        &cleaned
    } else {
        s
    };
    f.buffer_mut()
        .set_stringn(x, y, s, width as usize, Style::default().fg(fg).bg(bg));
}
fn middle(f: &mut Frame, r: Rect, y: u16, s: &str, fg: Color, bg: Color) {
    let dx = r
        .width
        .saturating_sub(s.width().min(u16::MAX as usize) as u16)
        / 2;
    text(f, r.x + dx, y, r.width - dx, s, fg, bg)
}
fn size(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / 1073741824.)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else if n >= 1024 {
        format!("{} KB", n / 1024)
    } else {
        format!("{n} B")
    }
}
const GUIDE: &[&str] = &[
    "Files     Ctrl+L path   Enter open   Backspace parent",
    "          Ctrl+F find files   G list/grid",
    "          F new file   D new folder   Del delete",
    "          Ctrl+T tab   Tab next           Ctrl+W close",
    "          Space mark   Ctrl+A all         Esc clear",
    "          Ctrl+C copy  Ctrl+V paste       F7 local/SFTP",
    "Mouse     Drag title to move, lower right to resize",
    "          Double-click to open or maximize title",
    "          Drag empty space to select, files to copy",
    "Windows   F2 files   F3 shell   F4 tile pair   F6 theme",
    "          Tile: choose 2–4 windows   tdesk menu",
    "          F8 hide    F9 zoom    Click dock to restore",
    "Files     O open with   R rename     F12 cancel copy",
    "Editor    Ctrl+S save   Ctrl+E save as   Ctrl+P preview",
    "          Ctrl+F find   Ctrl+H replace   Ctrl+G line",
    "          Ctrl+Z undo   Ctrl+Y redo      Ctrl+A all",
    "          Ctrl+X cut    Ctrl+C copy      Ctrl+V paste",
    "Images    Wheel or +/- zoom   Drag pan   0 fit",
    "Video     Space pause/play    ← → seek   Esc close",
];
impl Desk {
    pub fn draw(&mut self, f: &mut Frame) -> Result<()> {
        self.pixels.begin();
        let a = f.area();
        let p = self.theme.palette();
        paint(f, a, p.base);
        if a.width < 48 || a.height < 12 {
            middle(f, a, a.height / 2, "Resize to 48 × 12", p.accent, p.base);
            return Ok(());
        }
        let bottom = a.bottom() - 1;
        for y in [0, bottom] {
            paint(f, Rect::new(0, y, a.width, 1), p.bar)
        }
        for &(x, s, _) in BAR {
            text(
                f,
                x,
                0,
                s.len() as u16,
                s,
                if x == 0 { p.base } else { p.ink },
                if x == 0 { p.accent } else { p.bar },
            )
        }
        let mode = if cfg!(target_arch = "wasm32") {
            "DEMO"
        } else if self.store.0.is_some() {
            "SFTP"
        } else if self.slow {
            "SSH"
        } else {
            "LOCAL"
        };
        let label = format!("{mode}  ·  {:?}  ", self.picker.protocol_type());
        let &(last_x, last_label, _) = BAR.last().unwrap();
        if a.width > label.len() as u16 + last_x + last_label.len() as u16 {
            text(
                f,
                a.width - label.len() as u16,
                0,
                28,
                &label,
                p.accent,
                p.bar,
            )
        }
        let top = self.top();
        let dw = dock_width(self);
        if top.is_none() {
            middle(
                f,
                a,
                a.height / 2,
                "F2  Files    F3  Shell    F1  Help",
                p.dim,
                p.base,
            )
        }
        #[cfg(not(target_arch = "wasm32"))]
        let dialog = self.dialog.is_some();
        #[cfg(target_arch = "wasm32")]
        let dialog = false;
        let hover = self.dock_close_at(self.pointer).filter(|_| {
            !dialog
                && self.tiling.is_none()
                && !self.confirm_quit
                && self.deleting.is_none()
                && self.menu.is_none()
                && self.prompt.is_none()
                && self.chooser.is_none()
                && self.drag.is_none()
        });
        let mut dock_x = vec![0; self.wins.len()];
        for (slot, i) in self.dock_order().into_iter().enumerate() {
            dock_x[i] = slot as u16 * dw;
        }
        let rects: Vec<_> = self.wins.iter().map(|w| (w.rect, w.hidden)).collect();
        let mut jobs = Vec::new();
        for (i, w) in self.wins.iter_mut().enumerate() {
            let title = w.title();
            let active = top == Some(i);
            let bg = if active { p.sel } else { p.bar };
            let marker = if w.hidden {
                "-"
            } else if active {
                "●"
            } else {
                "·"
            };
            let dock_title = if dw < 12 && matches!(w.app, App::Terminal(_)) {
                format!("#{}", w.id)
            } else {
                title.clone()
            };
            text(
                f,
                dock_x[i],
                bottom,
                dw,
                &format!(" {marker} {dock_title:<16}"),
                if active { p.accent } else { p.ink },
                bg,
            );
            if hover == Some(i) {
                text(f, dock_x[i] + 1, bottom, 1, "×", p.hot, bg);
            }
            if w.hidden
                || rects[i + 1..]
                    .iter()
                    .any(|(r, hidden)| !hidden && r.intersection(w.rect) == w.rect)
            {
                continue;
            }
            let r = w.rect;
            let body = w.body();
            let over = rects[i + 1..].iter().any(|(rr, hidden)| {
                !hidden && Rect::new(rr.x, rr.y, rr.width + 1, rr.height + 1).intersects(body)
            }) || dialog
                || self.confirm_quit
                || self.tiling.is_some()
                || self.deleting.is_some()
                || self.chooser.is_some()
                || self.menu.is_some()
                || self.prompt.is_some()
                || matches!(self.drag, Some(Drag::Select(_)))
                || (active
                    && matches!(
                        self.drag,
                        Some(Drag::Move(..) | Drag::Resize | Drag::Pan(..))
                    ));
            let fixed = w.app.fixed_size().is_some();
            if !fixed && r.right() < a.width && r.bottom() < bottom {
                paint(
                    f,
                    Rect::new(r.x + 1, r.y + 1, r.width, r.height),
                    Color::from_u32(if self.theme.light() {
                        0xa5bac1
                    } else {
                        0x060e19
                    }),
                )
            }
            let edge = if active { p.accent } else { p.dim };
            let y = r.y;
            if fixed {
                panel(f, r, &format!(" {title} "), edge, p.panel);
                let close = w.close_button();
                text(
                    f,
                    close.x,
                    close.y,
                    close.width,
                    "  Close  ",
                    if active { p.panel } else { p.ink },
                    if active { p.accent } else { p.bar },
                );
            } else {
                panel(f, r, "", edge, p.panel);
                let right = r.right() - 1;
                let zoom = if w.restore.is_some() {
                    " 🗗 "
                } else {
                    " 🗖 "
                };
                for (x, s, color) in [(1, " × ", p.hot), (4, " − ", p.gold), (7, zoom, p.accent)]
                {
                    text(f, r.x + x, y, 3, s, color, p.panel)
                }
                middle(
                    f,
                    Rect::new(r.x + 10, y, r.width - 20, 1),
                    y,
                    &format!(" {} ", icons::label(&title, (r.width - 22) as usize)),
                    p.ink,
                    p.panel,
                );
                if w.restore.is_none() {
                    text(f, right, r.bottom() - 1, 1, "◢", edge, p.panel);
                }
            }
            let report = |f: &mut Frame, error: anyhow::Error| {
                let message = format!(" Draw failed · {error:#} ");
                text(
                    f,
                    body.x,
                    body.bottom(),
                    body.width,
                    &message,
                    p.hot,
                    p.panel,
                );
            };
            match &mut w.app {
                App::Files(b) => {
                    let tabs = TabStrip::new(b, r);
                    paint(f, Rect::new(body.x, y + 1, body.width, 1), p.bar);
                    for k in 0..tabs.count {
                        let i = tabs.first + k;
                        let x = body.x + k as u16 * tabs.width;
                        let selected = b.current == i;
                        let bg = if selected { p.panel } else { p.bar };
                        let fg = if selected { p.accent } else { p.dim };
                        let name = icons::label(&b.tabs[i].dir.name(), (tabs.width - 4) as usize);
                        paint(f, Rect::new(x, y + 1, tabs.width, 1), bg);
                        text(f, x + 1, y + 1, tabs.width - 4, &name, fg, bg);
                        text(f, x + tabs.width - 3, y + 1, 3, " × ", p.dim, bg);
                    }
                    text(f, tabs.plus, y + 1, 3, " + ", p.accent, p.bar);
                    let t = b.tab();
                    let parent = if cfg!(windows) && !t.dir.remote {
                        if t.dir.is_pc() { "   PC " } else { " ↑ PC " }
                    } else {
                        " ↑  │ "
                    };
                    text(f, body.x, y + 2, 6, parent, p.accent, p.panel);
                    let path = t.dir.display();
                    let bar = FileBar::new(r, t);
                    let width = bar.find.x - body.x - 6;
                    let path = if path.width() > width as usize {
                        let mut tail = String::new();
                        for c in path.chars().rev() {
                            if tail.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)
                                >= width as usize
                            {
                                break;
                            }
                            tail.insert(0, c)
                        }
                        format!("…{tail}")
                    } else {
                        path
                    };
                    let x = body.x + 6;
                    let field = if let Some(find) = &t.find {
                        Some((&find.field, active && find.editing))
                    } else {
                        self.address
                            .as_ref()
                            .filter(|_| active)
                            .map(|field| (field, true))
                    };
                    if let Some((field, editing)) = field {
                        let (shown, col, selected) = field.visible(width as usize);
                        paint(f, Rect::new(x, y + 2, width, 1), p.bar);
                        let (fg, bg) = if selected && editing {
                            (p.panel, p.accent)
                        } else {
                            (p.ink, p.bar)
                        };
                        text(f, x, y + 2, width, shown, fg, bg);
                        if t.find.is_some() && shown.is_empty() && col == 0 {
                            text(f, x + 1, y + 2, width - 1, "Find by name", p.dim, p.bar);
                        }
                        if editing
                            && !dialog
                            && self.prompt.is_none()
                            && self.menu.is_none()
                            && !self.confirm_quit
                            && self.deleting.is_none()
                            && self.tiling.is_none()
                            && self.chooser.is_none()
                        {
                            f.set_cursor_position((x + col, y + 2))
                        }
                    } else {
                        text(f, x, y + 2, width, &path, p.dim, p.panel)
                    }
                    for (button, label) in [
                        (bar.find, bar.find_label),
                        (bar.sort, bar.sort_label),
                        (bar.view, bar.view_label),
                    ] {
                        text(
                            f,
                            button.x,
                            button.y,
                            button.width,
                            label,
                            p.accent,
                            p.panel,
                        );
                    }
                    if t.len() == 0 {
                        middle(
                            f,
                            body,
                            body.y + body.height / 2,
                            if t.loading.is_some() {
                                "Loading…"
                            } else if t.find.is_some() {
                                "No matches"
                            } else {
                                "Empty folder"
                            },
                            p.dim,
                            p.panel,
                        )
                    }
                    for k in t.range(body) {
                        let c = t.cell(k, body);
                        let entry = t.item(k).unwrap();
                        let selected = t.selected.contains(&k);
                        let bg = if selected {
                            p.sel
                        } else if k == t.focus {
                            p.bar
                        } else {
                            p.panel
                        };
                        paint(f, c, bg);
                        #[cfg(windows)]
                        if t.dir.is_pc() {
                            let x = c.x + 2;
                            let width = c.width - 4;
                            let fg = if k == t.focus { p.accent } else { p.ink };
                            text(
                                f,
                                x,
                                c.y + 1,
                                width,
                                &icons::label(&entry.name, width as usize),
                                fg,
                                bg,
                            );
                            if let Some(free) = entry.free
                                && entry.size > 0
                            {
                                let used = entry.size.saturating_sub(free);
                                let filled =
                                    (used as f64 / entry.size as f64 * width as f64).round() as u16;
                                let color = if free < entry.size / 10 {
                                    p.hot
                                } else {
                                    p.accent
                                };
                                let bar = "━".repeat(width as usize);
                                text(f, x, c.y + 2, width, &bar, p.dim, bg);
                                text(f, x, c.y + 2, filled, &bar, color, bg);
                                text(
                                    f,
                                    x,
                                    c.y + 3,
                                    width,
                                    &format!("{} free of {}", size(free), size(entry.size)),
                                    p.ink,
                                    bg,
                                );
                            } else {
                                text(f, x, c.y + 3, width, "Space unavailable", p.dim, bg);
                            }
                            continue;
                        }
                        let img = photo(&entry.name);
                        let (icon, color) = if entry.dir {
                            ("▰", p.gold)
                        } else if img {
                            ("▧", p.accent)
                        } else {
                            ("≡", p.dim)
                        };
                        if t.grid {
                            let mut shown = false;
                            if img && !entry.loc.remote && entry.size <= 8 << 20 {
                                #[cfg(not(target_arch = "wasm32"))]
                                if jobs.len() < 192 {
                                    jobs.push(entry.loc.clone());
                                }
                                if let Some(Some(thumb)) = self.thumbs.get_mut(&entry.loc) {
                                    shown = thumb
                                        .draw(
                                            f,
                                            Rect::new(c.x + 1, c.y, c.width - 2, 4),
                                            &self.picker,
                                            over,
                                            &mut self.pixels,
                                        )
                                        .is_ok();
                                }
                                #[cfg(target_arch = "wasm32")]
                                if !self.thumbs.contains_key(&entry.loc) {
                                    jobs.push(entry.loc.clone())
                                }
                            }
                            if !shown {
                                icons::draw(f, c, entry, p, bg);
                            }
                            let label = icons::label(&entry.name, (c.width - 2) as usize);
                            middle(
                                f,
                                c,
                                c.y + 4,
                                &label,
                                if k == t.focus { p.accent } else { p.ink },
                                bg,
                            );
                            if selected {
                                text(f, c.x + 1, c.y, 1, "✓", p.accent, bg);
                            }
                        } else {
                            text(
                                f,
                                c.x,
                                c.y,
                                2,
                                if selected {
                                    " ✓"
                                } else if k == t.focus {
                                    " ›"
                                } else {
                                    "  "
                                },
                                p.accent,
                                bg,
                            );
                            text(f, c.x + 3, c.y, 2, icon, color, bg);
                            text(f, c.x + 6, c.y, c.width - 18, &entry.name, p.ink, bg);
                            let value = if entry.dir {
                                "folder".into()
                            } else {
                                size(entry.size)
                            };
                            text(
                                f,
                                c.right() - 11,
                                c.y,
                                10,
                                &format!("{value:>10}"),
                                p.dim,
                                bg,
                            )
                        }
                    }
                    let mut summary = if t.loading.is_some() {
                        " Loading… ".into()
                    } else if t.find.is_some() {
                        let noun = if t.len() == 1 { "match" } else { "matches" };
                        let mut label = format!(" {} {noun}  ·  Esc clear ", t.len());
                        if r.width >= 56 {
                            label.push_str(" ↑↓ select  Enter open ");
                        }
                        label
                    } else if t.dir.is_pc() {
                        format!(" Devices and drives ({}) ", t.len())
                    } else {
                        format!(" {} items  ·  {} marked ", t.len(), t.selected.len())
                    };
                    if t.grid
                        && !t.dir.is_pc()
                        && t.find.is_none()
                        && let Some(item) = t.item(t.focus)
                    {
                        let limit = (r.width - 6) as usize;
                        let avail = limit.saturating_sub(summary.width() + 3);
                        if avail < 16 {
                            summary = format!(" {} ", icons::label(&item.name, limit - 2))
                        } else {
                            summary.push_str(&format!("· {} ", icons::label(&item.name, avail)))
                        }
                    }
                    text(
                        f,
                        r.x + 2,
                        r.bottom() - 1,
                        r.width - 6,
                        &summary,
                        p.dim,
                        p.panel,
                    )
                }
                App::Text(loc, editor) => {
                    if !editor.readonly
                        && crate::preview::markdown(&crate::apps::extension(&loc.name()))
                        && let Some(preview) = &mut editor.preview
                    {
                        preview.prepare_images(
                            loc,
                            &editor.text,
                            &self.store,
                            body,
                            &self.picker,
                            self.theme,
                        );
                        #[cfg(not(target_arch = "wasm32"))]
                        if loc.remote {
                            preview.request_attachment(loc, &self.store, body, &self.tx);
                        }
                    }
                    editor.draw(
                        f,
                        body,
                        active && !dialog && self.prompt.is_none() && self.chooser.is_none(),
                        self.theme,
                    );
                    if let Some(preview) = &mut editor.preview
                        && let Err(e) =
                            preview.paint_images(f, body, &self.picker, over, &mut self.pixels)
                    {
                        report(f, e);
                    }
                }
                App::Image(_, media) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(task) = &media.opening {
                        middle(
                            f,
                            body,
                            body.y + body.height / 2,
                            &task.status,
                            p.ink,
                            p.panel,
                        );
                        continue;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(v) = &media.video {
                        let (bar, now, total) = v.timeline(body);
                        if v.audio_error {
                            text(
                                f,
                                r.x + 2,
                                r.bottom() - 1,
                                r.width - 6,
                                " Audio unavailable · ffplay ",
                                p.gold,
                                p.panel,
                            );
                        }
                        paint(f, Rect::new(body.x, bar.y, body.width, 1), p.bar);
                        text(
                            f,
                            body.x,
                            bar.y,
                            4,
                            if v.paused { " ▶ " } else { " Ⅱ " },
                            p.accent,
                            p.bar,
                        );
                        text(f, body.x + 4, bar.y, now.len() as u16, &now, p.ink, p.bar);
                        text(
                            f,
                            bar.right() + 1,
                            bar.y,
                            total.len() as u16,
                            &total,
                            p.ink,
                            p.bar,
                        );
                        text(
                            f,
                            bar.x,
                            bar.y,
                            bar.width,
                            &"─".repeat(bar.width as usize),
                            p.dim,
                            p.bar,
                        );
                        if let Some(duration) = v.duration
                            && bar.width > 0
                        {
                            let pos = (v.position.min(duration) / duration * (bar.width - 1) as f64)
                                .round() as u16;
                            text(
                                f,
                                bar.x,
                                bar.y,
                                pos + 1,
                                &format!("{}●", "━".repeat(pos as usize)),
                                p.accent,
                                p.bar,
                            );
                        }
                        let mut frame = body;
                        frame.height -= 1;
                        if let Err(e) = media.draw(f, frame, &self.picker, over, &mut self.pixels) {
                            report(f, e);
                        }
                        continue;
                    }
                    let label = format!(" −  +  Fit   {}% ", media.zoom.percent());
                    text(
                        f,
                        r.x + 2,
                        r.bottom() - 1,
                        r.width - 6,
                        &label,
                        p.accent,
                        p.panel,
                    );
                    if let Err(e) = media.draw(f, body, &self.picker, over, &mut self.pixels) {
                        report(f, e);
                    }
                }
                App::Terminal(sh) => {
                    if let Err(e) = sh.resize(body.width, body.height) {
                        report(f, e);
                        continue;
                    }
                    f.render_widget(
                        tui_term::widget::PseudoTerminal::new(sh.parser.screen())
                            .style(Style::default().fg(p.ink).bg(p.panel)),
                        body,
                    )
                }
                App::Properties(loc, info) => {
                    use unicode_segmentation::UnicodeSegmentation;
                    let amount = match info.size {
                        Some(n) if n >= 1024 => format!("{} ({n} bytes)", size(n)),
                        Some(n) => format!("{n} bytes"),
                        None if info.scan.is_some() => "Calculating…".into(),
                        None => "Unavailable".into(),
                    };
                    let name = loc.name();
                    let path = loc.address();
                    let values = [
                        ("Name", name.as_str()),
                        ("Type", info.kind),
                        ("Size", amount.as_str()),
                        ("Created", info.created.as_deref().unwrap_or("Unavailable")),
                        (
                            "Modified",
                            info.modified.as_deref().unwrap_or("Unavailable"),
                        ),
                        ("Path", path.as_str()),
                    ];
                    let width = body.width - 13;
                    let mut lines = Vec::new();
                    for (label, value) in values {
                        let mut key = label;
                        let mut start = 0;
                        let mut used = 0;
                        for (i, g) in value.grapheme_indices(true) {
                            if used + g.width() > width as usize {
                                lines.push((key, &value[start..i]));
                                key = "";
                                start = i;
                                used = 0;
                            }
                            used += g.width();
                        }
                        lines.push((key, &value[start..]));
                    }
                    let rows = body.height as usize - 2;
                    info.scroll = info.scroll.min(lines.len().saturating_sub(rows));
                    for (i, (key, value)) in lines.iter().skip(info.scroll).take(rows).enumerate() {
                        let y = body.y + 1 + i as u16;
                        text(f, body.x + 2, y, 9, key, p.dim, p.panel);
                        text(
                            f,
                            body.x + 12,
                            y,
                            width,
                            value,
                            if *key == "Name" { p.accent } else { p.ink },
                            p.panel,
                        );
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    text(
                        f,
                        body.right() - 17,
                        body.bottom() - 1,
                        16,
                        " Copy path  ^C ",
                        p.accent,
                        p.bar,
                    );
                    if lines.len() > rows {
                        text(
                            f,
                            r.x + 2,
                            r.bottom() - 1,
                            16,
                            " ↑↓ Scroll ",
                            p.accent,
                            p.panel,
                        );
                    }
                }
                App::Settings => {
                    let x = body.x + 1;
                    let width = body.width - 2;
                    for (k, theme) in Theme::ALL.into_iter().enumerate() {
                        let y = body.y + k as u16 + 1;
                        let selected = theme == self.theme;
                        let bg = if selected { p.sel } else { p.panel };
                        let swatch = theme.palette();
                        paint(f, Rect::new(x, y, width, 1), bg);
                        text(
                            f,
                            x,
                            y,
                            17,
                            &format!(" {} {}", if selected { "●" } else { " " }, theme.name()),
                            if selected { p.accent } else { p.ink },
                            bg,
                        );
                        for (j, color) in [
                            swatch.panel,
                            swatch.accent,
                            swatch.green,
                            swatch.gold,
                            swatch.hot,
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            text(f, x + width - 10 + 2 * j as u16, y, 2, "  ", color, color);
                        }
                    }
                    text(
                        f,
                        x,
                        body.bottom() - 1,
                        width - 11,
                        "↑ ↓  Change theme",
                        p.dim,
                        p.panel,
                    );
                }
                App::About => {
                    middle(f, body, body.y + 1, "TerminalDesktop", p.accent, p.panel);
                    middle(
                        f,
                        body,
                        body.y + 2,
                        env!("CARGO_PKG_VERSION"),
                        p.ink,
                        p.panel,
                    );
                    middle(
                        f,
                        body,
                        body.y + 4,
                        &format!("{mode}  ·  {:?}", self.picker.protocol_type()),
                        p.dim,
                        p.panel,
                    );
                    middle(f, body, body.y + 6, "Computerization", p.gold, p.panel);
                }
                App::Help(scroll) => {
                    let width = body.width - 2;
                    let rows = body.height as usize - 2;
                    let mut lines = Vec::with_capacity(GUIDE.len());
                    for &line in GUIDE {
                        if line.width() > width as usize {
                            let at = line
                                .char_indices()
                                .take(width as usize)
                                .filter(|(_, c)| *c == ' ')
                                .last()
                                .unwrap()
                                .0;
                            lines.push((0, line[..at].trim_end()));
                            lines.push((10, line[at..].trim_start()));
                        } else {
                            lines.push((0, line));
                        }
                    }
                    *scroll = (*scroll).min(lines.len().saturating_sub(rows));
                    for (k, &(indent, line)) in lines.iter().skip(*scroll).take(rows).enumerate() {
                        text(
                            f,
                            body.x + 1 + indent,
                            body.y + 1 + k as u16,
                            width - indent,
                            line,
                            if indent == 0 && !line.starts_with(' ') {
                                p.accent
                            } else {
                                p.ink
                            },
                            p.panel,
                        );
                    }
                    if lines.len() > rows {
                        text(
                            f,
                            body.x + 1,
                            body.bottom() - 1,
                            width - 11,
                            "↑ ↓  Scroll",
                            p.dim,
                            p.panel,
                        );
                    }
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        for loc in jobs {
            let img = self
                .store
                .read(&loc, 8 << 20)
                .and_then(media::picture)
                .ok()
                .map(media::Media::still);
            self.thumbs.insert(loc, img);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = self.load_thumbnail(jobs) {
            self.status = e.to_string();
        }
        if let Some(Drag::Select(start)) = self.drag
            && start != self.pointer
            && let Some(i) = top
        {
            let r = selection(start, self.pointer).intersection(self.wins[i].body());
            f.render_widget(
                Block::bordered().border_style(Style::default().fg(p.accent)),
                r,
            )
        }
        if let Some(m) = &self.menu {
            paint(f, m.rect, p.bar);
            for (i, (s, action)) in m.actions.iter().enumerate() {
                if let Action::Sort(order) = action
                    && let Some(iwin) = top
                    && let App::Files(b) = &self.wins[iwin].app
                    && b.tab().sort == *order
                {
                    text(
                        f,
                        m.rect.right() - 3,
                        m.rect.y + i as u16,
                        1,
                        "✓",
                        p.accent,
                        p.bar,
                    );
                }
                text(
                    f,
                    m.rect.x + 1,
                    m.rect.y + i as u16,
                    m.rect.width - 2,
                    s,
                    if matches!(*action, Action::Delete | Action::ConfirmQuit) {
                        p.hot
                    } else {
                        p.ink
                    },
                    p.bar,
                )
            }
        }
        if let Some(picker) = &self.tiling {
            let (r, start) = picker.layout(a);
            paint(f, r, p.bar);
            f.render_widget(
                Block::bordered()
                    .title(format!(" Tile windows   {}/4 ", picker.selected.len()))
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(p.accent)),
                r,
            );
            for (i, id) in picker
                .ids
                .iter()
                .enumerate()
                .skip(start)
                .take((r.height - 4) as usize)
            {
                let w = self.wins.iter().find(|w| w.id == *id).unwrap();
                let checked = picker.selected.contains(id);
                let bg = if i == picker.cursor { p.sel } else { p.bar };
                let y = r.y + 1 + (i - start) as u16;
                paint(f, Rect::new(r.x + 1, y, r.width - 2, 1), bg);
                text(
                    f,
                    r.x + 2,
                    y,
                    4,
                    if checked { "[×]" } else { "[ ]" },
                    if checked { p.accent } else { p.dim },
                    bg,
                );
                text(f, r.x + 6, y, r.width - 8, &w.title(), p.ink, bg);
            }
            text(
                f,
                r.x + 2,
                r.bottom() - 3,
                r.width - 4,
                &format!(
                    "Space  Select 2–4       {}/{}",
                    picker.cursor + 1,
                    picker.ids.len()
                ),
                p.dim,
                p.bar,
            );
            text(f, r.x + 2, r.bottom() - 2, 12, " Cancel Esc ", p.ink, p.sel);
            text(
                f,
                r.right() - 12,
                r.bottom() - 2,
                10,
                "  Apply   ",
                p.base,
                if picker.selected.len() >= 2 {
                    p.accent
                } else {
                    p.dim
                },
            );
        }
        if self.confirm_quit || self.deleting.is_some() {
            let (r, cancel, confirm) = confirmation_rects(a);
            paint(f, r, p.bar);
            f.render_widget(
                Block::bordered()
                    .title(if self.confirm_quit {
                        " Quit "
                    } else {
                        " Delete "
                    })
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(p.hot)),
                r,
            );
            if let Some(req) = &self.deleting {
                let question = if req.folder.remote {
                    "Permanently delete from SFTP?"
                } else if cfg!(target_arch = "wasm32") {
                    "Remove from demo files?"
                } else {
                    "Move to Trash?"
                };
                let target = if req.targets.len() == 1 {
                    req.targets[0].name()
                } else {
                    format!("{} items in {}", req.targets.len(), req.folder.display())
                };
                text(f, r.x + 2, r.y + 1, r.width - 4, question, p.ink, p.bar);
                text(
                    f,
                    r.x + 2,
                    r.y + 2,
                    r.width - 4,
                    &icons::label(&target, (r.width - 4) as usize),
                    p.accent,
                    p.bar,
                );
            } else {
                text(
                    f,
                    r.x + 2,
                    r.y + 1,
                    r.width - 4,
                    "Quit TerminalDesktop?",
                    p.ink,
                    p.bar,
                );
                text(
                    f,
                    r.x + 2,
                    r.y + 2,
                    r.width - 4,
                    "All windows and shells will close.",
                    p.dim,
                    p.bar,
                );
            }
            text(
                f,
                cancel.x,
                cancel.y,
                cancel.width,
                " Cancel N ",
                p.ink,
                p.sel,
            );
            text(
                f,
                confirm.x,
                confirm.y,
                confirm.width,
                if self.confirm_quit {
                    "  Quit Y  "
                } else {
                    " Delete Y "
                },
                p.panel,
                p.hot,
            );
        }
        if let Some(chooser) = &self.chooser {
            let r = chooser.rect(a);
            paint(f, r, p.bar);
            f.render_widget(
                Block::bordered()
                    .title(" Open with ")
                    .border_style(Style::default().fg(p.accent)),
                r,
            );
            let start = chooser.offset(r.height);
            for (i, (name, _)) in chooser
                .choices
                .iter()
                .enumerate()
                .skip(start)
                .take((r.height - 2) as usize)
            {
                let selected = i == chooser.index;
                text(
                    f,
                    r.x + 1,
                    r.y + 1 + (i - start) as u16,
                    r.width - 2,
                    &format!(" {name:<39}"),
                    if selected { p.panel } else { p.ink },
                    if selected { p.accent } else { p.bar },
                )
            }
        }
        if let Some((op, value)) = &self.prompt {
            let r = Rect::new((a.width - 42) / 2, a.height / 2 - 2, 42, 5);
            paint(f, r, p.bar);
            f.render_widget(
                Block::bordered().border_style(Style::default().fg(p.accent)),
                r,
            );
            text(
                f,
                r.x + 2,
                r.y + 1,
                38,
                match op {
                    Action::Discard => "Discard changes? Type yes to confirm",
                    Action::File => "New file",
                    Action::Rename => "Rename · Ctrl+U clears",
                    Action::SaveAs => "Save a new file · Ctrl+U clears",
                    _ => "New folder",
                },
                p.ink,
                p.bar,
            );
            text(
                f,
                r.x + 2,
                r.y + 3,
                38,
                &format!("> {value}█"),
                p.accent,
                p.bar,
            )
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(form) = &self.dialog {
            form.draw(self, f)
        }
        let status = if self.status.is_empty() {
            &self.transfer
        } else {
            &self.status
        };
        if !status.is_empty() && hover.is_none() {
            let width = (status.width() + 2).min(a.width as usize) as u16;
            text(
                f,
                a.width - width,
                bottom,
                width,
                &format!(" {status} "),
                p.gold,
                p.bar,
            )
        }
        Ok(())
    }
}
