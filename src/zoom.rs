use image::DynamicImage;
use ratatui::layout::{Position, Rect};

const LEVELS: [u16; 16] = [
    25, 33, 50, 67, 80, 100, 125, 150, 200, 250, 300, 400, 600, 800, 1200, 1600,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Zoom {
    level: usize,
    // Displacement from the image centre as a fraction of the source dimensions.
    centre: [f64; 2],
}
impl Default for Zoom {
    fn default() -> Self {
        Self {
            level: 5,
            centre: [0.; 2],
        }
    }
}
impl Zoom {
    pub fn percent(self) -> u16 {
        LEVELS[self.level]
    }
    fn span(self, img: &DynamicImage, r: Rect, cell: (u16, u16)) -> [f64; 2] {
        let w = img.width() as f64 / cell.0 as f64;
        let h = img.height() as f64 / cell.1 as f64;
        let factor = (r.width as f64 / w).min(r.height as f64 / h) * self.percent() as f64 / 100.;
        [w * factor, h * factor]
    }
    fn limit(self, span: [f64; 2], r: Rect) -> [f64; 2] {
        let mut centre = self.centre;
        for (i, n) in [r.width, r.height].into_iter().enumerate() {
            let edge = (0.5 - n as f64 / span[i] / 2.).max(0.);
            centre[i] = centre[i].clamp(-edge, edge);
        }
        centre
    }
    pub fn step(
        &mut self,
        img: &DynamicImage,
        r: Rect,
        cell: (u16, u16),
        more: bool,
        at: Option<Position>,
    ) {
        let old = self.span(img, r, cell);
        self.centre = self.limit(old, r);
        self.level = if more {
            (self.level + 1).min(LEVELS.len() - 1)
        } else {
            self.level.saturating_sub(1)
        };
        let new = self.span(img, r, cell);
        if let Some(p) = at {
            let anchor = [
                (p.x - r.x) as f64 + 0.5 - r.width as f64 / 2.,
                (p.y - r.y) as f64 + 0.5 - r.height as f64 / 2.,
            ];
            for i in 0..2 {
                self.centre[i] += anchor[i] * (1. / old[i] - 1. / new[i]);
            }
        }
        self.centre = self.limit(new, r);
    }
    pub fn pan(&mut self, img: &DynamicImage, r: Rect, cell: (u16, u16), dx: i32, dy: i32) {
        let span = self.span(img, r, cell);
        let [x, y] = self.limit(span, r);
        self.centre = [x + dx as f64 / span[0], y + dy as f64 / span[1]];
        self.centre = self.limit(span, r);
    }
    pub fn view(&self, img: &DynamicImage, mut r: Rect, cell: (u16, u16)) -> (DynamicImage, Rect) {
        if self.percent() <= 100 {
            let size = |n: u16| ((n as u32 * self.percent() as u32 + 50) / 100).max(1) as u16;
            r.width = size(r.width);
            r.height = size(r.height);
            return (img.clone(), r);
        }
        // Crop before scaling so even a 16× zoom only encodes one viewport.
        let span = self.span(img, r, cell);
        let centre = self.limit(span, r);
        let axis = |i: usize, len: u32, n: u16| {
            let size = ((n as f64 / span[i] * len as f64).round() as u32).clamp(1, len);
            let start = (((centre[i] + 0.5) * len as f64 - size as f64 / 2.).round() as u32)
                .min(len - size);
            (start, size)
        };
        let (x, w) = axis(0, img.width(), r.width);
        let (y, h) = axis(1, img.height(), r.height);
        (img.crop_imm(x, y, w, h), r)
    }
}
