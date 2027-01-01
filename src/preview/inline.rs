//! Native note attachments. The editor never receives the rendering copy.
use super::{Preview, markdown_options, render};
use crate::{
    apps::photo,
    fs::{Location, Store},
    media::{self, Media, Picker, Pixels},
    theme::Theme,
};
use anyhow::{Result, ensure};
use image::{DynamicImage, imageops::FilterType};
use pulldown_cmark::{Event, Parser, Tag};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
};
use std::{
    collections::HashMap,
    path::{Component, Path},
};

struct Picture {
    target: String,
    width: Option<u32>,
    height: Option<u32>,
    wiki: bool,
    size: Option<(u32, u32)>,
    full: Option<DynamicImage>,
    failed: bool,
    scaled: Option<DynamicImage>,
    cached: Option<(Rect, Media)>,
}
struct Placement {
    index: usize,
    row: usize,
    x: u16,
    w: u16,
    h: u16,
}
#[derive(Default)]
pub(super) struct Images {
    source: String,
    markers: HashMap<char, usize>,
    pictures: Vec<Picture>,
    placements: Vec<Placement>,
    pending: Vec<(usize, usize)>,
    relayout: bool,
    #[cfg(not(target_arch = "wasm32"))]
    loading: Option<Attachment>,
}
#[cfg(not(target_arch = "wasm32"))]
struct Attachment {
    index: usize,
    rx: std::sync::mpsc::Receiver<Option<DynamicImage>>,
    _owner: std::sync::Arc<()>,
}
const MAX_IMAGES: usize = 128;
const MAX_LINK: usize = 4096;
fn picture(link: &str, wiki: bool) -> Option<Picture> {
    if link.len() > MAX_LINK {
        return None;
    }
    let (target, size) = link.rsplit_once('|').unwrap_or((link, ""));
    let target = target.trim().replace("%20", " ");
    let (w, h) = size.split_once('x').unwrap_or((size, ""));
    let pixels = |s: &str| s.trim().parse().ok().filter(|n| *n > 0);
    if !photo(&target)
        || target.contains([':', '\\', '\0'])
        || Path::new(&target)
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(Picture {
        target,
        width: pixels(w),
        height: pixels(h),
        wiki,
        size: None,
        full: None,
        failed: false,
        scaled: None,
        cached: None,
    })
}
impl Picture {
    fn read(
        target: &str,
        wiki: bool,
        note: &Location,
        store: &Store,
        check: impl Fn() -> Result<()>,
    ) -> Result<DynamicImage> {
        let dir = note
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Missing note folder"))?;
        let canonical = |loc: &Location| -> Result<Location> {
            #[cfg(target_arch = "wasm32")]
            let path = store.attachment_path(&loc.path)?;
            #[cfg(not(target_arch = "wasm32"))]
            let path = if note.remote {
                store.0.as_ref().unwrap().attachment_path(&loc.address())?
            } else {
                loc.path.canonicalize()?
            };
            Ok(Location {
                path,
                remote: note.remote,
            })
        };
        let root = canonical(&dir)?;
        let mut options = vec![
            target
                .split('/')
                .filter(|part| *part != ".")
                .try_fold(dir.clone(), |loc, part| loc.join(part))?,
        ];
        if wiki && !target.contains('/') {
            for sub in ["Images", "images", "Attachments", "attachments", "assets"] {
                options.push(dir.join(sub)?.join(target)?);
            }
        }
        for candidate in options {
            check()?;
            let Ok(path) = canonical(&candidate) else {
                continue;
            };
            ensure!(path.starts_with(&root), "Image outside note folder");
            #[cfg(target_arch = "wasm32")]
            let bytes = store.read(&path, 8 << 20)?;
            #[cfg(not(target_arch = "wasm32"))]
            let bytes = store.prefix_until(&path, (8 << 20) + 1, |_| check())?;
            ensure!(bytes.len() <= 8 << 20, "Attachment exceeds 8 MiB");
            check()?;
            let img = media::picture(bytes)?;
            return Ok(if img.width() > 1400 || img.height() > 1400 {
                img.thumbnail(1400, 1400)
            } else {
                img
            });
        }
        anyhow::bail!("Attachment not found")
    }
    fn dimensions(&self, cell: (u16, u16), cols: u16) -> (u16, u16) {
        let (iw, ih) = self.size.unwrap();
        let w = self.width.unwrap_or(iw).min(2048) as f64;
        let h = self
            .height
            .map(f64::from)
            .unwrap_or_else(|| w * ih as f64 / iw as f64);
        let ratio = 1f64
            .min(f64::from(cols) * f64::from(cell.0) / w)
            .min(2048. / h);
        let cells = |dim: f64, unit: u16| ((dim * ratio / f64::from(unit)).ceil() as u16).max(1);
        (cells(w, cell.0).min(cols), cells(h, cell.1))
    }
}
impl Images {
    fn parse(input: &str) -> Self {
        let mut result = Self::default();
        let mut links = Vec::new();
        let mut cursor = 0;
        // Scan gaps between protected Markdown ranges once. Each run of nested
        // openers consumes a single closing delimiter, even for malformed input.
        let wiki = |mut at: usize, end: usize, links: &mut Vec<_>| {
            while links.len() < MAX_IMAGES && at < end {
                let Some(i) = input[at..end].find("![[") else {
                    break;
                };
                let start = at + i;
                let rest = &input[start + 3..end];
                let Some(j) = rest.find([']', '\n']) else {
                    break;
                };
                at = start + 3 + j + 1;
                if !rest[j..].starts_with("]]") {
                    continue;
                }
                at += 1;
                let start = input[start..at - 2].rfind("![[").unwrap() + start;
                if !input[..start].ends_with('\\')
                    && let Some(img) = picture(&input[start + 3..at - 2], true)
                {
                    links.push((start..at, img));
                }
            }
        };
        for (event, range) in Parser::new_ext(input, markdown_options()).into_offset_iter() {
            if links.len() == MAX_IMAGES {
                break;
            }
            if range.start < cursor {
                continue;
            }
            let image = match event {
                Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url),
                Event::Code(_)
                | Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(Tag::CodeBlock(_) | Tag::Link { .. }) => None,
                _ => continue,
            };
            wiki(cursor, range.start, &mut links);
            cursor = range.end;
            if links.len() < MAX_IMAGES
                && let Some(url) = image
                && let Some(img) = picture(&url, false)
            {
                links.push((range, img));
            }
        }
        wiki(cursor, input.len(), &mut links);
        let mut cursor = 0;
        let used: std::collections::HashSet<_> = input
            .chars()
            .filter(|c| ('\u{e000}'..='\u{f8ff}').contains(c))
            .collect();
        let mut codes = ('\u{e000}'..='\u{f8ff}').filter(|c| !used.contains(c));
        for (r, img) in links {
            let Some(marker) = codes.next() else { break };
            result.source.push_str(&input[cursor..r.start]);
            result.source.push(marker);
            cursor = r.end;
            result.markers.insert(marker, result.pictures.len());
            result.pictures.push(img)
        }
        result.source.push_str(&input[cursor..]);
        result
    }

    fn layout(
        &mut self,
        note: &Location,
        store: &Store,
        cols: u16,
        cell: (u16, u16),
        theme: Theme,
        visible: std::ops::Range<usize>,
    ) -> Vec<Line<'static>> {
        self.placements.clear();
        self.pending.clear();
        let mut rows = Vec::new();
        for line in render(&self.source, "md", cols as usize, theme) {
            if !line
                .spans
                .iter()
                .any(|s| s.content.chars().any(|c| self.markers.contains_key(&c)))
            {
                rows.push(line);
                continue;
            }
            let mut text = Line::default();
            let mut x = 0;
            let mut height = 0;
            for span in line.spans {
                let mut rest = span.content.as_ref();
                while let Some((at, idx)) = rest
                    .char_indices()
                    .find_map(|(i, c)| self.markers.get(&c).map(|idx| (i, *idx)))
                {
                    let left = &rest[..at];
                    if !left.trim().is_empty() {
                        text.push_span(Span::styled(left.to_owned(), span.style))
                    }
                    // Each private-use marker occupies three bytes in UTF-8.
                    rest = &rest[at + 3..];
                    if text.width() > 0 {
                        rows.resize_with(rows.len() + height, Line::default);
                        rows.push(std::mem::take(&mut text));
                        x = 0;
                        height = 0;
                    }
                    let pic = &mut self.pictures[idx];
                    if pic.size.is_none() && !pic.failed {
                        if !cfg!(target_arch = "wasm32") || !visible.contains(&rows.len()) {
                            self.pending.push((rows.len() + height, idx))
                        } else {
                            match Picture::read(&pic.target, pic.wiki, note, store, || Ok(())) {
                                Ok(img) => {
                                    pic.size = Some((img.width(), img.height()));
                                    pic.full = Some(img);
                                }
                                Err(_) => pic.failed = true,
                            }
                        }
                    }
                    if pic.size.is_none() {
                        rows.resize_with(rows.len() + height, Line::default);
                        height = 0;
                        x = 0;
                        let label = if pic.failed {
                            "Image unavailable"
                        } else {
                            "Image"
                        };
                        rows.push(Line::from(format!("[{label}] {}", pic.target)));
                        continue;
                    }
                    let (w, h) = pic.dimensions(cell, cols);
                    if x + w > cols {
                        rows.resize_with(rows.len() + height, Line::default);
                        x = 0;
                        height = 0
                    }
                    self.placements.push(Placement {
                        index: idx,
                        row: rows.len(),
                        x,
                        w,
                        h,
                    });
                    x += w + 1;
                    height = height.max(h as usize)
                }
                if !rest.trim().is_empty() {
                    text.push_span(Span::styled(rest.to_owned(), span.style))
                }
            }
            rows.resize_with(rows.len() + height, Line::default);
            if text.width() > 0 {
                rows.push(text)
            }
        }
        rows
    }
}
impl Preview {
    pub fn prepare_images(
        &mut self,
        note: &Location,
        text: &str,
        store: &Store,
        area: Rect,
        picker: &Picker,
        theme: Theme,
    ) {
        if self.images.is_none() && !text.contains("![") {
            return;
        }
        let images = self.images.get_or_insert_with(|| Images::parse(text));
        if images.pictures.is_empty() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(Attachment { index, rx, .. }) = &images.loading {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
                result => {
                    let pic = &mut images.pictures[*index];
                    pic.full = result.ok().flatten();
                    pic.failed = pic.full.is_none();
                    if let Some(img) = &pic.full {
                        pic.size = Some((img.width(), img.height()));
                    }
                    images.loading = None;
                    images.relayout = true;
                }
            }
        }
        let bottom = self.top + area.height as usize - 1;
        if images.relayout
            || self.theme != theme
            || self.width != area.width
            || (cfg!(target_arch = "wasm32")
                && images
                    .pending
                    .iter()
                    .any(|&(row, _)| row >= self.top && row < bottom))
        {
            if self.theme != theme || self.width != area.width {
                for picture in &mut images.pictures {
                    picture.scaled = None;
                    picture.cached = None;
                }
            }
            images.relayout = false;
            self.rows = images.layout(
                note,
                store,
                area.width,
                picker.font_size(),
                theme,
                self.top..bottom,
            );
            self.theme = theme;
            self.width = area.width;
        }
        // Retain dimensions for scrolling, but bound the off-screen bitmap cache.
        let mut budget = 16usize << 20;
        for p in &images.placements {
            let pic = &mut images.pictures[p.index];
            if p.row >= bottom || p.row + p.h as usize <= self.top {
                if let Some(img) = pic.full.as_ref() {
                    let bytes = img.as_bytes().len();
                    if bytes <= budget {
                        budget -= bytes
                    } else {
                        pic.full = None;
                    }
                }
            } else if cfg!(target_arch = "wasm32") && pic.full.is_none() && !pic.failed {
                match Picture::read(&pic.target, pic.wiki, note, store, || Ok(())) {
                    Ok(img) => pic.full = Some(img),
                    Err(_) => pic.failed = true,
                }
            }
        }
    }
    // The result channel belongs to this preview. Closing, editing or switching
    // sessions drops it, so a stale completion cannot update another document.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn request_attachment(
        &mut self,
        note: &Location,
        store: &Store,
        body: Rect,
        workers: &crate::jobs::Workers,
        tx: &std::sync::mpsc::SyncSender<crate::Msg>,
    ) -> Result<()> {
        let Some(images) = self.images.as_mut() else {
            return Ok(());
        };
        if images.loading.is_some() {
            return Ok(());
        }
        let end = self.top + body.height as usize - 1;
        let index = images
            .placements
            .iter()
            .find(|p| {
                let pic = &images.pictures[p.index];
                !pic.failed && pic.full.is_none() && p.row < end && p.row + p.h as usize > self.top
            })
            .map(|p| p.index)
            .or_else(|| {
                images
                    .pending
                    .iter()
                    .find(|(row, _)| (self.top..end).contains(row))
                    .map(|&(_, i)| i)
            });
        let Some(index) = index else { return Ok(()) };
        let pic = &images.pictures[index];
        let (target, wiki) = (pic.target.clone(), pic.wiki);
        let (note, store, tx) = (note.clone(), store.clone(), tx.clone());
        let (send, rx) = std::sync::mpsc::sync_channel(1);
        let owner = std::sync::Arc::new(());
        workers.submit(
            &owner,
            std::time::Duration::from_secs(60),
            move |task| {
                let image = Picture::read(&target, wiki, &note, &store, || task.check())?;
                task.check()?;
                Ok(image)
            },
            move |result| {
                if send.send(result.ok()).is_ok() {
                    let _ = tx.send(crate::Msg::AttachmentReady);
                }
            },
        )?;
        images.loading = Some(Attachment {
            index,
            rx,
            _owner: owner,
        });
        Ok(())
    }
    pub fn paint_images(
        &mut self,
        f: &mut Frame,
        body: Rect,
        picker: &Picker,
        covered: bool,
        pixels: &mut Pixels,
    ) -> Result<()> {
        let Some(images) = self.images.as_mut() else {
            return Ok(());
        };
        let (cw, ch) = picker.font_size();
        let end = self.top + body.height as usize - 1;
        for p in &images.placements {
            let bottom = p.row + p.h as usize;
            let pic = &mut images.pictures[p.index];
            if bottom <= self.top || p.row >= end {
                pic.scaled = None;
                pic.cached = None;
                continue;
            }
            if pic.failed {
                f.render_widget(
                    Line::from("[Image unavailable]"),
                    Rect::new(
                        body.x + p.x,
                        body.y + p.row.saturating_sub(self.top) as u16,
                        p.w,
                        1,
                    ),
                );
                continue;
            }
            if pic.full.is_none() {
                continue;
            }
            let cut = self.top.saturating_sub(p.row) as u16;
            let height = (bottom.min(end) - p.row.max(self.top)) as u16;
            let slice = Rect::new(0, cut, p.w, height);
            let area = Rect::new(
                body.x + p.x,
                body.y + p.row.saturating_sub(self.top) as u16,
                p.w,
                height,
            );
            if !pic.cached.as_ref().is_some_and(|(old, _)| *old == slice) {
                let w = u32::from(p.w) * u32::from(cw);
                let h = u32::from(p.h) * u32::from(ch);
                // Flatten alpha against the note background so a new pixel can
                // completely replace the old one even for transparent PNGs.
                if let Some((previous, media)) = pic.cached.take()
                    && previous.height == p.h
                {
                    pic.scaled = Some(media.img);
                }
                let scaled = pic.scaled.get_or_insert_with(|| {
                    let image = pic
                        .full
                        .as_ref()
                        .unwrap()
                        .resize_exact(w, h, FilterType::Triangle);
                    if image.color().has_alpha()
                        && let ratatui::style::Color::Rgb(r, g, b) = self.theme.palette().panel
                    {
                        let mut background =
                            image::RgbaImage::from_pixel(w, h, image::Rgba([r, g, b, 255]));
                        image::imageops::overlay(&mut background, &image.to_rgba8(), 0, 0);
                        DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(background).into_rgb8())
                    } else {
                        image
                    }
                });
                let image = if height == p.h {
                    pic.scaled.take().unwrap()
                } else {
                    scaled.crop_imm(
                        0,
                        u32::from(cut) * u32::from(ch),
                        w,
                        u32::from(height) * u32::from(ch),
                    )
                };
                pic.cached = Some((slice, Media::still(image)));
            }
            pic.cached
                .as_mut()
                .unwrap()
                .1
                .draw(f, area, picker, covered, pixels)?;
        }
        Ok(())
    }
}
