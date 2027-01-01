#[cfg(windows)]
mod gpu;
use crate::{
    Msg,
    input::Address,
    theme::Theme,
    ui::{icons, paint, size, text},
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Frame, layout::Rect};
use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use sysinfo::{Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};

struct Process {
    pid: u32,
    name: String,
    cpu: f32,
    mem: u64,
}
struct Drive {
    path: String,
    format: String,
    total: u64,
    free: u64,
}
pub struct Snapshot {
    host: String,
    processes: Vec<Process>,
    drives: Vec<Drive>,
    values: [f64; 7],
    ram: u64,
    used: u64,
    cores: usize,
}
fn sample(id: u64, tx: mpsc::SyncSender<Msg>, stop: mpsc::Receiver<()>, token: Arc<()>) {
    let mut system = System::new();
    let mut disks = Disks::new();
    let mut networks = Networks::new();
    let host = System::host_name().unwrap_or_else(|| "This host".into());
    #[cfg(windows)]
    let gpu = gpu::Counter::new();
    let mut last = None;
    let mut tick = 0;
    loop {
        let now = Instant::now();
        system.refresh_memory();
        system.refresh_cpu_usage();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        if tick % 5 == 0 {
            disks.refresh(true)
        } else {
            for d in disks.list_mut() {
                d.refresh();
            }
        }
        networks.refresh(true);
        let dt = last.map_or(0., |then| {
            1. / now.duration_since(then).as_secs_f64().max(0.01)
        });
        last = Some(now);
        let mut values = [0.; 7];
        #[cfg(windows)]
        let gpu_usage = gpu.as_ref().and_then(gpu::Counter::sample);
        #[cfg(not(windows))]
        let gpu_usage = None;
        values[6] = gpu_usage.unwrap_or(f64::NAN);
        values[0] = system.global_cpu_usage() as f64;
        values[1] = 100. * system.used_memory() as f64 / system.total_memory().max(1) as f64;
        for (_, net) in &networks {
            values[2] += net.received() as f64 * dt;
            values[3] += net.transmitted() as f64 * dt;
        }
        let drives = disks
            .iter()
            .map(|disk| {
                let usage = disk.usage();
                values[4] += usage.read_bytes as f64 * dt;
                values[5] += usage.written_bytes as f64 * dt;
                Drive {
                    path: disk.mount_point().display().to_string(),
                    format: disk.file_system().to_string_lossy().into_owned(),
                    total: disk.total_space(),
                    free: disk.available_space(),
                }
            })
            .collect();
        let cores = system.cpus().len().max(1);
        let processes = system
            .processes()
            .iter()
            .map(|(pid, p)| Process {
                pid: pid.as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                cpu: p.cpu_usage() / cores as f32,
                mem: p.memory(),
            })
            .collect();
        let snapshot = Snapshot {
            host: host.clone(),
            values,
            processes,
            drives,
            ram: system.total_memory(),
            used: system.used_memory(),
            cores,
        };
        if tx
            .send(Msg::Metrics(id, Arc::downgrade(&token), Box::new(snapshot)))
            .is_err()
        {
            break;
        }
        tick += 1;
        if !matches!(
            stop.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
}
#[derive(Default)]
pub struct Manager {
    worker: Option<(mpsc::Sender<()>, Arc<()>)>,
    snapshot: Option<Snapshot>,
    history: VecDeque<[f64; 7]>,
    chart: Option<Chart>,
    page: usize,
    metric: usize,
    offset: usize,
    sort: usize,
    filter: Option<Address>,
}
const PAGES: [&str; 3] = ["Performance", "Processes", "Storage"];
const METRICS: [&str; 7] = [
    "CPU", "Memory", "Download", "Upload", "Read", "Write", "GPU",
];

impl Manager {
    pub fn set_visible(&mut self, visible: bool, id: u64, events: &mpsc::SyncSender<Msg>) {
        if !visible {
            self.worker = None;
        } else if self.worker.is_none() {
            let (stop, rx) = mpsc::channel();
            let token = Arc::new(());
            let tx = events.clone();
            self.worker = Some((stop, token.clone()));
            std::thread::spawn(move || sample(id, tx, rx, token));
        }
    }
    pub fn update(&mut self, token: std::sync::Weak<()>, s: Snapshot) {
        if !self
            .worker
            .as_ref()
            .is_some_and(|(_, id)| token.ptr_eq(&Arc::downgrade(id)))
        {
            return;
        }
        if self.history.len() >= 60 {
            self.history.pop_front();
        }
        self.chart = None;
        self.history.push_back(s.values);
        self.snapshot = Some(s);
        self.reorder()
    }
    fn reorder(&mut self) {
        if let Some(s) = &mut self.snapshot {
            s.processes.sort_unstable_by(|a, b| {
                match self.sort {
                    0 => b.cpu.total_cmp(&a.cpu),
                    1 => b.mem.cmp(&a.mem),
                    _ => a.name.cmp(&b.name),
                }
                .then(a.pid.cmp(&b.pid))
            })
        }
    }
    pub fn paste(&mut self, s: &str) {
        if let Some(q) = &mut self.filter {
            q.insert(s.lines().next().unwrap_or_default());
            self.offset = 0
        }
    }
    fn page(&mut self, n: usize) {
        self.page = n;
        self.offset = 0;
        self.filter = None;
    }
    fn scroll(&mut self, down: bool) {
        let change = |old: usize| {
            if down {
                old.saturating_add(1)
            } else {
                old.saturating_sub(1)
            }
        };
        if self.page == 0 {
            self.metric = change(self.metric).min(METRICS.len() - 1)
        } else {
            self.offset = change(self.offset)
        }
    }
    pub fn key(&mut self, k: KeyEvent) -> bool {
        use KeyCode::*;
        match k.code {
            Char('f') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.page(1);
                self.filter = Some(Address::new(String::new()))
            }
            Esc if self.filter.is_some() => {
                self.filter = None;
                self.offset = 0
            }
            Esc => return true,
            Down | Up => self.scroll(k.code == Down),
            Tab => self.page((self.page + 1) % 3),
            BackTab => self.page((self.page + 2) % 3),
            _ if self.filter.is_some() => {
                self.filter.as_mut().unwrap().edit(k);
                self.offset = 0
            }
            Left => self.page((self.page + 2) % 3),
            Right => self.page((self.page + 1) % 3),
            Char('s') if self.page == 1 => {
                self.sort = (self.sort + 1) % 3;
                self.reorder();
                self.offset = 0
            }
            _ => (),
        }
        false
    }
    pub fn mouse(&mut self, m: MouseEvent, r: Rect) {
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.scroll(m.kind == MouseEventKind::ScrollDown)
            }
            MouseEventKind::Down(MouseButton::Left) if m.row == r.y => {
                self.page(((m.column - r.x) / (r.width / 3)).min(2) as usize)
            }
            MouseEventKind::Down(MouseButton::Left)
                if self.page == 0
                    && r.width >= 54
                    && m.column < r.x + 20
                    && (r.y + 2..r.y + 9).contains(&m.row) =>
            {
                self.metric = (m.row - r.y - 2) as usize
            }
            _ => (),
        }
    }
    pub fn draw(
        &mut self,
        f: &mut Frame,
        r: Rect,
        theme: Theme,
        active: bool,
        graphics: Option<(&crate::media::Picker, &mut crate::media::Pixels)>,
    ) {
        let p = theme.palette();
        let x = r.x;
        let y = r.y;
        let w = r.width;
        let tab = w / 3;
        for (i, label) in PAGES.iter().enumerate() {
            let left = x + i as u16 * tab;
            let width = if i == 2 { r.right() - left } else { tab };
            let bg = if i == self.page { p.sel } else { p.bar };
            paint(f, Rect::new(left, y, width, 1), bg);
            let title = if label.len() + 2 > width as usize {
                ["CPU", "Tasks", "Disks"][i]
            } else {
                label
            };
            text(
                f,
                left + (width - title.len() as u16) / 2,
                y,
                width,
                title,
                if i == self.page { p.accent } else { p.dim },
                bg,
            )
        }
        let Some(s) = &self.snapshot else {
            text(
                f,
                x + 1,
                y + 2,
                w - 2,
                "Reading system counters…",
                p.dim,
                p.panel,
            );
            return;
        };
        let rows = (r.height - 4) as usize;
        let footer = match self.page {
            0 => "↑↓ Metric    ← → Page",
            1 => "Ctrl+F Find    S Sort",
            _ => "↑↓ Scroll    ← → Page",
        };
        paint(f, Rect::new(x, r.bottom() - 1, w, 1), p.bar);
        text(
            f,
            x + 1,
            r.bottom() - 1,
            w - 2,
            &format!("{}  ·  {footer}", s.host),
            p.dim,
            p.bar,
        );
        match self.page {
            0 => {
                let side = if w >= 54 && r.height >= 10 { 21 } else { 0 };
                let color = [p.accent, p.purple, p.green, p.cyan, p.gold, p.hot, p.green];
                let value = |i: usize| {
                    if !s.values[i].is_finite() {
                        return "—".into();
                    }
                    if i < 2 || i == 6 {
                        format!("{:.1}%", s.values[i])
                    } else {
                        format!("{}/s", size(s.values[i] as u64))
                    }
                };
                if side > 0 {
                    for (i, name) in METRICS.iter().enumerate() {
                        let line = y + 2 + i as u16;
                        let bg = if i == self.metric { p.sel } else { p.panel };
                        paint(f, Rect::new(x, line, side - 1, 1), bg);
                        text(f, x + 1, line, 8, name, color[i], bg);
                        let v = value(i);
                        text(
                            f,
                            x + side - 2 - v.len().min(10) as u16,
                            line,
                            10,
                            &v,
                            p.ink,
                            bg,
                        )
                    }
                }
                let left = x + side + 1;
                let cw = w - side - 2;
                let metric = self.metric;
                let col = color[metric];
                let summary = match metric {
                    0 => format!("  {} cores", s.cores),
                    1 => format!("  {} / {}", size(s.used), size(s.ram)),
                    _ => String::new(),
                };
                text(
                    f,
                    left,
                    y + 1,
                    cw,
                    &format!("{}  {}{summary}", METRICS[metric], value(metric)),
                    col,
                    p.panel,
                );
                let graph = Rect::new(left, y + 2, cw, r.height - 5);
                if !s.values[metric].is_finite() {
                    text(
                        f,
                        left,
                        graph.y + 1,
                        cw,
                        "GPU counters unavailable",
                        p.dim,
                        p.panel,
                    );
                    return;
                }
                let max = if metric < 2 || metric == 6 {
                    100.
                } else {
                    self.history.iter().map(|v| v[metric]).fold(1., f64::max)
                };
                let mut points: Vec<_> = self
                    .history
                    .iter()
                    .rev()
                    .take_while(|v| v[metric].is_finite())
                    .map(|v| v[metric] / max)
                    .collect();
                points.reverse();
                let mut rendered = false;
                if let Some((picker, pixels)) = graphics {
                    let (cw, ch) = picker.font_size();
                    let dims = (
                        u32::from(cw) * u32::from(graph.width),
                        u32::from(ch) * u32::from(graph.height),
                    );
                    if dims.0 > 0
                        && dims.1 > 0
                        && u64::from(dims.0) * u64::from(dims.1) <= 1_500_000
                    {
                        if self.chart.as_ref().is_none_or(|cache| {
                            cache.dims != dims || cache.metric != metric || cache.theme != theme
                        }) {
                            self.chart = Some(Chart {
                                dims,
                                metric,
                                theme,
                                media: pixel_chart(&points, dims, col, p.panel),
                            });
                        }
                        rendered = self
                            .chart
                            .as_mut()
                            .unwrap()
                            .media
                            .draw(f, graph, picker, false, pixels)
                            .is_ok();
                    }
                }
                if !rendered {
                    for (i, line) in braille(&points, cw as usize, graph.height as usize)
                        .iter()
                        .enumerate()
                    {
                        text(f, left, graph.y + i as u16, cw, line, col, p.panel)
                    }
                }
                let scale = if metric < 2 || metric == 6 {
                    "100%".into()
                } else {
                    format!("{}/s", size(max as u64))
                };
                text(
                    f,
                    left,
                    r.bottom() - 3,
                    cw,
                    &format!("60 s   ·   scale {scale}"),
                    p.dim,
                    p.panel,
                );
            }
            1 => {
                let query = self
                    .filter
                    .as_ref()
                    .map(|q| q.text.to_lowercase())
                    .unwrap_or_default();
                let items: Vec<_> = s
                    .processes
                    .iter()
                    .filter(|e| {
                        query.is_empty()
                            || e.name.to_lowercase().contains(&query)
                            || e.pid.to_string().contains(&query)
                    })
                    .collect();
                if let Some(q) = &self.filter {
                    let (v, col, _) = q.visible((w - 5) as usize);
                    text(f, x + 1, y + 1, w - 2, &format!("⌕ {v}"), p.accent, p.panel);
                    if active {
                        f.set_cursor_position((x + 3 + col, y + 1))
                    }
                } else {
                    text(
                        f,
                        x + 1,
                        y + 1,
                        w - 2,
                        &format!(
                            "{} processes   ·   Sort by {}",
                            items.len(),
                            ["CPU", "Memory", "Name"][self.sort]
                        ),
                        p.dim,
                        p.panel,
                    )
                }
                let nw = w - 21;
                text(f, x + 1, y + 2, nw - 1, "Name", p.accent, p.panel);
                text(
                    f,
                    x + nw,
                    y + 2,
                    20,
                    "   PID    CPU    RAM",
                    p.accent,
                    p.panel,
                );
                self.offset = self.offset.min(items.len().saturating_sub(rows));
                for (i, e) in items.into_iter().skip(self.offset).take(rows).enumerate() {
                    let line = y + 3 + i as u16;
                    text(
                        f,
                        x + 1,
                        line,
                        nw - 1,
                        &icons::label(&e.name, (nw - 1) as usize),
                        p.ink,
                        p.panel,
                    );
                    text(
                        f,
                        x + nw,
                        line,
                        20,
                        &format!("{:>6} {:>5.1}% {:>6}", e.pid, e.cpu, size(e.mem)),
                        p.dim,
                        p.panel,
                    );
                }
            }
            _ => {
                let count = ((r.height - 2) / 3) as usize;
                self.offset = self.offset.min(s.drives.len().saturating_sub(count));
                if s.drives.is_empty() {
                    text(f, x + 1, y + 2, w - 2, "No mounted volumes", p.dim, p.panel)
                }
                for (i, d) in s.drives.iter().skip(self.offset).take(count).enumerate() {
                    let line = y + 2 + i as u16 * 3;
                    text(
                        f,
                        x + 1,
                        line,
                        w - 2,
                        &format!(
                            "{}  {}    {} free / {}",
                            d.path,
                            d.format,
                            size(d.free),
                            size(d.total)
                        ),
                        p.ink,
                        p.panel,
                    );
                    let used = (1. - d.free as f64 / d.total.max(1) as f64).clamp(0., 1.);
                    paint(f, Rect::new(x + 1, line + 1, w - 2, 1), p.bar);
                    let len = (used * f64::from(w - 2)).round() as u16;
                    if len > 0 {
                        paint(
                            f,
                            Rect::new(x + 1, line + 1, len, 1),
                            if used > 0.9 { p.hot } else { p.accent },
                        )
                    }
                }
            }
        }
    }
}

struct Chart {
    metric: usize,
    dims: (u32, u32),
    theme: Theme,
    media: crate::media::Media,
}

fn pixel_chart(
    samples: &[f64],
    (width, height): (u32, u32),
    color: ratatui::style::Color,
    bg: ratatui::style::Color,
) -> crate::media::Media {
    let rgb = |v| match v {
        ratatui::style::Color::Rgb(r, g, b) => [r, g, b],
        _ => [0, 0, 0],
    };
    let (fg, bg) = (rgb(color), rgb(bg));
    let blend = |amount: u16| {
        image::Rgb(std::array::from_fn(|n| {
            ((fg[n] as u16 * amount + bg[n] as u16 * (100 - amount)) / 100) as u8
        }))
    };
    let mut im = image::RgbImage::from_pixel(width, height, image::Rgb(bg));
    let grid = blend(12);
    for row in 0..=4 {
        for x in (0..width).step_by(3) {
            im.put_pixel(x, row * (height - 1) / 4, grid)
        }
    }
    let mut previous = None;
    for x in 0..width {
        let pos =
            x as f64 * 59. / width.saturating_sub(1).max(1) as f64 - (60 - samples.len()) as f64;
        if pos < 0. {
            continue;
        }
        let i = pos.floor() as usize;
        let a = samples[i];
        let b = samples.get(i + 1).copied().unwrap_or(a);
        let y =
            ((1. - (a + (b - a) * pos.fract()).clamp(0., 1.)) * (height - 1) as f64).round() as u32;
        let prior = previous.unwrap_or(y);
        previous = Some(y);
        for row in y..height {
            im.put_pixel(x, row, blend(5 + ((height - row) * 18 / height) as u16))
        }
        for row in y.min(prior).saturating_sub(1)..=y.max(prior) {
            im.put_pixel(x, row, image::Rgb(fg))
        }
    }
    crate::media::Media::still(image::DynamicImage::ImageRgb8(im))
}

fn braille(samples: &[f64], w: usize, h: usize) -> Vec<String> {
    let mut cells = vec![0u8; w * h];
    let mut last = None;
    for (i, &v) in samples.iter().enumerate() {
        let x = (60 - samples.len() + i) * (w * 2 - 1) / 59;
        let y = ((1. - v.clamp(0., 1.)) * (h * 4 - 1) as f64).round() as usize;
        let (a, b): (usize, usize) = last.unwrap_or((x, y));
        last = Some((x, y));
        let steps = (x - a).max(y.abs_diff(b)).max(1);
        for n in 0..=steps {
            let px = a + (x - a) * n / steps;
            let py = (b * (steps - n) + y * n) / steps;
            cells[(py / 4) * w + px / 2] |= [[1, 2, 4, 64], [8, 16, 32, 128]][px % 2][py % 4];
        }
    }
    cells
        .chunks(w)
        .map(|row| {
            row.iter()
                .map(|&b| char::from_u32(0x2800 + b as u32).unwrap())
                .collect()
        })
        .collect()
}
