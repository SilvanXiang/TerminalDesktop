use crate::{
    Msg,
    fs::{Location, Store},
};
use anyhow::{Context, Result};
use image::{DynamicImage, RgbImage};
use ratatui::layout::Rect;
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    thread,
};

pub struct Video {
    source: PathBuf,
    _cache: Option<tempfile::NamedTempFile>,
    audio: Option<Child>,
    has_audio: bool,
    pub audio_error: bool,
    id: u64,
    tx: SyncSender<Msg>,
    child: Option<Child>,
    pending: Arc<AtomicBool>,
    fps: u32,
    pub size: (u32, u32),
    pub position: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    pub ended: bool,
}

pub struct Frame {
    pub id: u64,
    stream: Arc<AtomicBool>,
    pub image: Option<DynamicImage>,
    time: f64,
}

impl Video {
    pub fn new(
        source: &Location,
        store: &Store,
        id: u64,
        tx: SyncSender<Msg>,
        slow: bool,
    ) -> Result<Self> {
        // A seekable cache lets both decoders share the same SFTP download.
        let cache = if source.remote {
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(&store.read(source, 64 << 20)?)?;
            Some(file)
        } else {
            None
        };
        let mut player = Self {
            source: cache
                .as_ref()
                .map_or_else(|| source.path.clone(), |f| f.path().to_owned()),
            _cache: cache,
            audio: None,
            has_audio: false,
            audio_error: false,
            id,
            tx,
            child: None,
            pending: Arc::default(),
            fps: if slow { 8 } else { 24 },
            size: if slow { (320, 180) } else { (800, 450) },
            position: 0.,
            duration: None,
            paused: false,
            ended: false,
        };
        let mut probe = Command::new("ffprobe");
        probe.args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=codec_type,width,height,duration:stream_side_data=rotation",
            "-of",
            "json",
        ]);
        player.input(&mut probe);
        match probe.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            Ok(child) => {
                let out = child.wait_with_output()?;
                if out.status.success() {
                    let meta: serde_json::Value = serde_json::from_slice(&out.stdout)?;
                    let streams = meta["streams"].as_array().context("No media streams")?;
                    player.has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
                    let stream = streams
                        .iter()
                        .find(|s| s["codec_type"] == "video")
                        .context("No video stream")?;
                    player.duration = [&meta["format"]["duration"], &stream["duration"]]
                        .into_iter()
                        .find_map(|s| {
                            s.as_str()?
                                .parse::<f64>()
                                .ok()
                                .filter(|d| d.is_finite() && *d > 0.)
                        });
                    if let (Some(mut w), Some(mut h)) =
                        (stream["width"].as_u64(), stream["height"].as_u64())
                        && w > 0
                        && h > 0
                    {
                        if stream["side_data_list"][0]["rotation"]
                            .as_i64()
                            .is_some_and(|r| r % 180 != 0)
                        {
                            std::mem::swap(&mut w, &mut h);
                        }
                        let scale = (player.size.0 as f64 / w as f64)
                            .min(player.size.1 as f64 / h as f64)
                            .min(1.);
                        player.size = (
                            (w as f64 * scale).round().max(1.) as u32,
                            (h as f64 * scale).round().max(1.) as u32,
                        );
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        player.start(0.)?;
        Ok(player)
    }
    fn input(&self, cmd: &mut Command) {
        cmd.args(["-protocol_whitelist", "file,pipe", "-i"])
            .arg(&self.source)
            .stdin(Stdio::null());
    }
    fn stop_audio(&mut self) {
        if let Some(mut audio) = self.audio.take() {
            let _ = audio.kill();
            let _ = audio.wait();
        }
    }
    fn stop(&mut self) {
        // An old decoder can still have a frame in the UI queue after seeking.
        self.pending = Arc::default();
        self.stop_audio();
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn start(&mut self, seconds: f64) -> Result<()> {
        let (w, h) = self.size;
        let fps = self.fps;
        let start = seconds.max(0.).min(
            self.duration
                .map_or(f64::INFINITY, |d| (d - 1. / fps as f64).max(0.)),
        );
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-nostdin", "-v", "error"]);
        if !self.paused {
            cmd.arg("-re");
        }
        if start > 0. {
            cmd.arg("-ss").arg(format!("{start:.3}"));
        }
        self.input(&mut cmd);
        if self.paused {
            cmd.args(["-frames:v", "1"]);
        }
        let filter = format!(
            "fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
        );
        cmd.args([
            "-map", "0:v:0", "-an", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1",
        ]);
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Install ffmpeg for video playback")?;
        let mut out = child.stdout.take().unwrap();
        self.stop();
        self.child = Some(child);
        self.position = start;
        self.ended = false;
        self.audio_error = false;
        if self.has_audio && !self.paused {
            let mut audio = Command::new("ffplay");
            audio
                .args(["-nodisp", "-vn", "-autoexit", "-loglevel", "error", "-ss"])
                .arg(format!("{start:.3}"));
            // ffplay seeks to the preceding keyframe, unlike ffmpeg's accurate video seek.
            if start > 0. {
                audio.arg("-af").arg(format!("atrim=start={start:.3}"));
            }
            self.input(&mut audio);
            match audio.stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(child) => self.audio = Some(child),
                Err(_) => self.audio_error = true,
            }
        }
        let stream = self.pending.clone();
        let tx = self.tx.clone();
        let id = self.id;
        thread::spawn(move || {
            let mut buf = vec![0; (w * h * 3) as usize];
            let mut index = 0u64;
            while out.read_exact(&mut buf).is_ok() {
                let time = start + index as f64 / fps as f64;
                index += 1;
                if !stream.swap(true, Ordering::AcqRel) {
                    let image =
                        DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, buf.clone()).unwrap());
                    if tx
                        .send(Msg::Video(Frame {
                            id,
                            stream: stream.clone(),
                            image: Some(image),
                            time,
                        }))
                        .is_err()
                    {
                        return;
                    }
                }
            }
            let _ = tx.send(Msg::Video(Frame {
                id,
                stream,
                image: None,
                time: start + index as f64 / fps as f64,
            }));
        });
        Ok(())
    }
    pub fn receive(&mut self, frame: &Frame) -> Result<bool> {
        if !Arc::ptr_eq(&self.pending, &frame.stream) {
            return Ok(false);
        }
        self.pending.store(false, Ordering::Release);
        if frame.image.is_some() {
            self.position = frame.time;
            if let Some(audio) = &mut self.audio
                && let Some(status) = audio.try_wait()?
            {
                self.audio_error =
                    !status.success() || frame.time < 0.1 && self.duration.is_some_and(|d| d > 1.);
                self.audio = None;
            }
        } else {
            self.stop_audio();
            let status = self.child.take().unwrap().wait()?;
            anyhow::ensure!(status.success(), "FFmpeg could not decode this video");
            if !self.paused {
                self.position = self.duration.unwrap_or(frame.time);
                self.paused = true;
                self.ended = true;
            }
        }
        Ok(true)
    }
    pub fn toggle(&mut self) -> Result<()> {
        if self.paused {
            self.paused = false;
            self.start(if self.ended { 0. } else { self.position })?;
        } else {
            self.stop();
            self.paused = true;
        }
        Ok(())
    }
    pub fn seek(&mut self, seconds: f64) -> Result<()> {
        self.start(seconds)
    }
    pub fn timeline(&self, r: Rect) -> (Rect, String, String) {
        fn time(s: f64) -> String {
            let n = s as u64;
            if n >= 3600 {
                format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
            } else {
                format!("{:02}:{:02}", n / 60, n % 60)
            }
        }
        let now = time(self.position);
        let total = self.duration.map_or("--:--".into(), time);
        let x = r.x + 5 + now.len() as u16;
        let width = (r.right() - x).saturating_sub(total.len() as u16 + 2);
        (Rect::new(x, r.bottom() - 1, width, 1), now, total)
    }
}
impl Drop for Video {
    fn drop(&mut self) {
        self.stop();
    }
}
