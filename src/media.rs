use crate::{
    Msg,
    fs::{Location, Store},
    video::Video,
    zoom::Zoom,
};
use anyhow::Result;
use image::DynamicImage;
use ratatui::{Frame, buffer::CellDiffOption, layout::Rect};
pub use ratatui_image::picker::Picker;
use ratatui_image::{Image, Resize, protocol::Protocol};
use std::{
    io::Write,
    sync::{Arc, mpsc::SyncSender},
};
pub fn picture(bytes: Vec<u8>) -> Result<DynamicImage> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 << 20);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    r.limits(limits);
    Ok(r.decode()?)
}

#[derive(Default)]
pub struct Thumbnails {
    worker: Option<SyncSender<Location>>,
    pub active: Option<Location>,
}

impl crate::Desk {
    pub fn load_thumbnail(&mut self, visible: Vec<Location>) -> Result<()> {
        // Recompute the next job from the current frame on each completion.
        // No batch of requests can outlive a scroll or a directory change.
        if let Some(loc) = &self.render.thumbnails.active {
            if !visible.contains(loc) {
                self.render.thumbs.remove(loc);
            }
            return Ok(());
        }
        let Some(loc) = visible
            .iter()
            .find(|loc| !self.render.thumbs.contains_key(*loc))
        else {
            return Ok(());
        };
        if self.render.thumbs.len() >= 192 {
            self.render.thumbs.retain(|key, _| visible.contains(key));
        }
        let tx = self.render.thumbnails.worker.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let events = self.tx.clone();
            let session = self.connection.generation;
            std::thread::spawn(move || {
                for loc in rx {
                    let img = Store(None)
                        .read(&loc, 8 << 20)
                        .and_then(picture)
                        .map(|im| im.thumbnail(96, 54));
                    if events.send(Msg::Thumb(session, loc, img.ok())).is_err() {
                        break;
                    }
                }
            });
            tx
        });
        tx.try_send(loc.clone())?;
        self.render.thumbnails.active = Some(loc.clone());
        self.render.thumbs.insert(loc.clone(), None);
        Ok(())
    }
}
// SIXEL and OSC 1337 paint pixels at the cursor. Their bytes have no character width.
struct Placement {
    area: Rect,
    image: Arc<Protocol>,
    opaque: bool,
}
impl Placement {
    // During vertical scroll the old and new images share complete rows. Leave
    // those pixels intact until the terminal receives their replacement.
    fn covers_row(&self, r: Rect, y: u16) -> bool {
        self.opaque
            && self.area.x <= r.x
            && self.area.right() >= r.right()
            && (self.area.y..self.area.bottom()).contains(&y)
    }
    fn clear_edges(
        &self,
        r: Rect,
        others: &[Placement],
        out: &mut impl Write,
    ) -> std::io::Result<()> {
        let mut saved = false;
        for y in r.y..r.bottom() {
            if self.opaque && others.iter().any(|p| p.covers_row(r, y)) {
                continue;
            }
            if !saved {
                write!(out, "\x1b7")?;
                saved = true;
            }
            write!(out, "\x1b[{};{}H\x1b[{}X", y + 1, r.x + 1, r.width)?;
        }
        if saved {
            write!(out, "\x1b8")?;
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Pixels {
    previous: Vec<Placement>,
    current: Vec<Placement>,
}
impl Pixels {
    pub fn begin(&mut self) {
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.clear();
    }
    pub fn erase(&self, screen: Rect, out: &mut impl Write) -> std::io::Result<()> {
        for old in &self.previous {
            if self.current.iter().any(|p| p.area == old.area) {
                continue;
            }
            let r = old.area.intersection(screen);
            if r.is_empty() {
                continue;
            }
            old.clear_edges(r, &self.current, out)?;
        }
        out.flush()
    }
    pub fn paint(&self, out: &mut impl Write) -> std::io::Result<()> {
        for frame in &self.current {
            let r = frame.area;
            let old = self.previous.iter().find(|p| p.area == r);
            if old.is_some_and(|p| Arc::ptr_eq(&p.image, &frame.image)) {
                continue;
            }
            let (data, marker) = match frame.image.as_ref() {
                Protocol::Sixel(s) => (s.data.as_str(), "\x1bP"),
                Protocol::ITerm2(s) => (s.data.as_str(), "\x1b]1337;"),
                _ => unreachable!(),
            };
            // Strip ratatui-image's full ECH preamble only for opaque replacements.
            let (prefix, data) = if frame.opaque
                && self
                    .previous
                    .iter()
                    .any(|p| p.opaque && p.area.intersects(r))
            {
                frame.clear_edges(r, &self.previous, out)?;
                let tmux = "\x1bPtmux;\x1b";
                let (prefix, body) = match data.strip_prefix(tmux) {
                    Some(body) => (tmux, body),
                    None => ("", data),
                };
                (prefix, &body[body.find(marker).unwrap_or(0)..])
            } else {
                ("", data)
            };
            write!(out, "\x1b7\x1b[{};{}H{prefix}{data}\x1b8", r.y + 1, r.x + 1)?;
        }
        out.flush()
    }
}
type RenderKey = (u16, u16, bool, Zoom);
pub struct Media {
    pub img: DynamicImage,
    pub zoom: Zoom,
    cache: Option<(RenderKey, Arc<Protocol>)>,
    pub video: Option<Box<Video>>,
    pub opening: Option<crate::video::Opening>,
}
impl Media {
    pub fn still(img: DynamicImage) -> Self {
        Self {
            img,
            zoom: Zoom::default(),
            cache: None,
            video: None,
            opening: None,
        }
    }
    pub fn video(
        loc: &Location,
        store: &Store,
        id: u64,
        tx: SyncSender<Msg>,
        slow: bool,
    ) -> Result<Self> {
        let mut media = Self::still(DynamicImage::new_rgb8(1, 1));
        media.opening = Some(crate::video::Opening::begin(
            loc.clone(),
            store.clone(),
            id,
            tx,
            slow,
        )?);
        Ok(media)
    }
    pub fn video_ready(&mut self, result: Result<Box<Video>>, workers: &crate::jobs::Workers) {
        match result.and_then(|mut player| {
            player.start(0., workers)?;
            Ok(player)
        }) {
            Ok(player) => {
                self.img = DynamicImage::new_rgb8(player.size.0, player.size.1);
                self.video = Some(player);
                self.opening = None;
            }
            Err(e) => self.opening.as_mut().unwrap().status = format!("Video unavailable · {e:#}"),
        }
    }
    pub fn update(&mut self, frame: crate::video::Frame) -> Result<bool> {
        if !self.video.as_mut().unwrap().receive(&frame)? {
            return Ok(false);
        }
        if let Some(img) = frame.image {
            self.img = img;
            self.cache = None;
        }
        Ok(true)
    }
    pub fn draw(
        &mut self,
        f: &mut Frame,
        r: Rect,
        picker: &Picker,
        covered: bool,
        pixels: &mut Pixels,
    ) -> Result<()> {
        use ratatui_image::{
            picker::ProtocolType,
            protocol::{ImageSource, halfblocks::Halfblocks},
        };
        let covered = covered && picker.protocol_type() != ProtocolType::Halfblocks;
        let key = (r.width, r.height, covered, self.zoom);
        if !self.cache.as_ref().is_some_and(|(old, _)| *old == key) {
            let (img, target) = self.zoom.view(&self.img, r, picker.font_size());
            let picker = if covered {
                &Picker::halfblocks()
            } else {
                picker
            };
            let bounds = Rect::new(0, 0, target.width, target.height);
            let resize = if r.height > 3 {
                Resize::Scale(None)
            } else {
                Resize::Fit(None)
            };
            let p = if self.video.is_some() && picker.protocol_type() == ProtocolType::Halfblocks {
                // The block encoder already downsamples to two pixels per cell.
                let cell = picker.font_size();
                let source = ImageSource::new(img, cell, image::Rgba([0; 4]));
                let area = resize.render_area(&source, cell, bounds);
                Protocol::Halfblocks(Halfblocks::new(source.image, area)?)
            } else {
                picker.new_protocol(img, bounds, resize)?
            };
            self.cache = Some((key, Arc::new(p)));
        }
        let p = &self.cache.as_ref().unwrap().1;
        let mut a = p.area();
        a.x = r.x + r.width.saturating_sub(a.width) / 2;
        a.y = r.y + r.height.saturating_sub(a.height) / 2;
        anyhow::ensure!(a.intersection(r) == a, "Image exceeds its window");
        match p.as_ref() {
            Protocol::Sixel(_) | Protocol::ITerm2(_) => {
                for y in a.y..a.bottom() {
                    for x in a.x..a.right() {
                        f.buffer_mut()[(x, y)].set_diff_option(CellDiffOption::Skip);
                    }
                }
                pixels.current.push(Placement {
                    area: a,
                    image: p.clone(),
                    opaque: self.video.is_some()
                        || (!self.img.color().has_alpha()
                            && self.zoom.percent() == 100
                            && self.img.width()
                                == u32::from(a.width) * u32::from(picker.font_size().0)
                            && self.img.height()
                                == u32::from(a.height) * u32::from(picker.font_size().1)),
                })
            }
            Protocol::Kitty(_) => {
                f.render_widget(Image::new(p), a);
                for y in a.y..a.bottom() {
                    f.buffer_mut()[(a.x, y)]
                        .set_diff_option(CellDiffOption::ForcedWidth(std::num::NonZeroU16::MIN));
                }
            }
            Protocol::Halfblocks(_) => f.render_widget(Image::new(p), a),
        }
        Ok(())
    }
}
