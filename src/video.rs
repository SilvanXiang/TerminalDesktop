use crate::{
    Msg,
    fs::{Location, Store},
};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, RgbImage};
use ratatui::layout::Rect;
use std::{
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    thread,
    time::{Duration, Instant},
};

pub struct Opening {
    cancel: Arc<AtomicBool>,
    pub status: String,
}

impl Opening {
    pub fn begin(
        source: Location,
        store: Store,
        id: u64,
        tx: SyncSender<Msg>,
        slow: bool,
    ) -> Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        thread::Builder::new().spawn(move || {
            let result = Video::prepare(&source, &store, id, tx.clone(), slow, &flag);
            if !flag.load(Ordering::Relaxed) {
                let _ = tx.send(Msg::VideoReady(id, result.map(Box::new)));
            }
        })?;
        Ok(Self {
            cancel,
            status: "Opening video…  Esc cancel".into(),
        })
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn probe_output(probe: Command, cancel: &AtomicBool, timeout: Duration) -> Result<Option<Vec<u8>>> {
    use tokio::io::AsyncReadExt;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let mut child = match tokio::process::Command::from(probe)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(child) => child,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let read = async {
            let mut output = Vec::new();
            child
                .stdout
                .take()
                .unwrap()
                .take((1 << 20) + 1)
                .read_to_end(&mut output)
                .await?;
            ensure!(output.len() <= 1 << 20, "Video metadata exceeds 1 MiB");
            Ok(child.wait().await?.success().then_some(output))
        };
        let deadline = Instant::now() + timeout;
        let mut read = std::pin::pin!(read);
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "Video opening cancelled");
            ensure!(Instant::now() < deadline, "ffprobe timed out");
            if let Ok(output) = tokio::time::timeout(Duration::from_millis(50), &mut read).await {
                return output;
            }
        }
    })
}

pub struct Video {
    source: PathBuf,
    _cache: Option<tempfile::NamedTempFile>,
    request: Arc<()>,
    decoder: Option<Decoder>,
    has_audio: bool,
    pub audio_error: bool,
    id: u64,
    tx: SyncSender<Msg>,
    pending: Arc<AtomicBool>,
    fps: u32,
    pub size: (u32, u32),
    pub position: f64,
    pub duration: Option<f64>,
    pub paused: bool,
    pub ended: bool,
}

pub struct Decoder {
    video: Option<Child>,
    audio: Option<Child>,
}
impl Drop for Decoder {
    fn drop(&mut self) {
        // Signal immediately, but never wait for a decoder on the event thread.
        let mut children = [self.video.take(), self.audio.take()];
        for child in children.iter_mut().flatten() {
            let _ = child.kill();
        }
        if children.iter().any(Option::is_some) {
            thread::spawn(move || {
                for mut child in children.into_iter().flatten() {
                    let _ = child.wait();
                }
            });
        }
    }
}
pub struct Frame {
    pub id: u64,
    stream: Arc<AtomicBool>,
    pub image: Option<DynamicImage>,
    time: f64,
}

impl Video {
    fn prepare(
        source: &Location,
        store: &Store,
        id: u64,
        tx: SyncSender<Msg>,
        slow: bool,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        // A seekable cache lets both decoders share the same SFTP download.
        let cache = if source.remote {
            let mut file = tempfile::NamedTempFile::new()?;
            let deadline = Instant::now() + Duration::from_secs(300);
            let downloaded = store.download(source, &mut file, 64 << 20, || {
                cancel.load(Ordering::Relaxed) || Instant::now() >= deadline
            });
            ensure!(Instant::now() < deadline, "Video download timed out");
            downloaded?;
            Some(file)
        } else {
            None
        };
        let mut player = Self {
            source: cache
                .as_ref()
                .map_or_else(|| source.path.clone(), |f| f.path().to_owned()),
            _cache: cache,
            request: Arc::new(()),
            decoder: None,
            has_audio: false,
            audio_error: false,
            id,
            tx,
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
        if let Some(out) = probe_output(probe, cancel, Duration::from_secs(15))? {
            let meta: serde_json::Value = serde_json::from_slice(&out)?;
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
        Ok(player)
    }
    fn input(&self, cmd: &mut Command) {
        cmd.args(["-protocol_whitelist", "file,pipe", "-i"])
            .arg(&self.source)
            .stdin(Stdio::null());
    }
    fn stop(&mut self) {
        self.request = Arc::new(());
        self.pending = Arc::default();
        self.decoder = None;
    }
    pub(crate) fn start(&mut self, seconds: f64, workers: &crate::jobs::Workers) -> Result<()> {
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
        let audio = if self.has_audio && !self.paused {
            let mut audio = Command::new("ffplay");
            audio
                .args(["-nodisp", "-vn", "-autoexit", "-loglevel", "error", "-ss"])
                .arg(format!("{start:.3}"));
            // ffplay seeks to the preceding keyframe, unlike ffmpeg's accurate video seek.
            if start > 0. {
                audio.arg("-af").arg(format!("atrim=start={start:.3}"));
            }
            self.input(&mut audio);
            Some(audio)
        } else {
            None
        };
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let tx = self.tx.clone();
        let id = self.id;
        workers.submit(
            &owner,
            Duration::from_secs(20),
            move |task| {
                let video = cmd
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .context("Install ffmpeg for video playback")?;
                let mut decoder = Decoder {
                    video: Some(video),
                    audio: None,
                };
                task.check()?;
                if let Some(mut cmd) = audio {
                    decoder.audio = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
                }
                task.check()?;
                Ok(decoder)
            },
            move |result| {
                let _ = tx.send(Msg::Decoder(id, request, result));
            },
        )?;
        self.stop();
        self.request = owner;
        self.position = start;
        self.ended = false;
        self.audio_error = false;
        Ok(())
    }
    pub fn ready(&mut self, request: std::sync::Weak<()>, result: Result<Decoder>) -> Result<bool> {
        if !request.ptr_eq(&Arc::downgrade(&self.request)) {
            return Ok(false);
        }
        let mut decoder = match result {
            Ok(decoder) => decoder,
            Err(err) => {
                self.paused = true;
                return Err(err);
            }
        };
        let mut out = decoder.video.as_mut().unwrap().stdout.take().unwrap();
        self.audio_error = self.has_audio && !self.paused && decoder.audio.is_none();
        self.decoder = Some(decoder);
        let (w, h) = self.size;
        let fps = self.fps;
        let start = self.position;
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
        Ok(true)
    }
    pub fn receive(&mut self, frame: &Frame) -> Result<bool> {
        if !Arc::ptr_eq(&self.pending, &frame.stream) {
            return Ok(false);
        }
        self.pending.store(false, Ordering::Release);
        if frame.image.is_some() {
            self.position = frame.time;
            let decoder = self.decoder.as_mut().unwrap();
            if let Some(audio) = &mut decoder.audio
                && let Some(status) = audio.try_wait()?
            {
                self.audio_error =
                    !status.success() || frame.time < 0.1 && self.duration.is_some_and(|d| d > 1.);
                decoder.audio = None;
            }
        } else {
            let mut decoder = self.decoder.take().unwrap();
            let mut child = decoder.video.take().unwrap();
            let tx = self.tx.clone();
            let id = self.id;
            let request = Arc::downgrade(&self.request);
            thread::spawn(move || {
                let until = Instant::now() + Duration::from_secs(2);
                let result = loop {
                    match child.try_wait() {
                        Ok(Some(status)) if status.success() => return,
                        Ok(Some(_)) => break anyhow::anyhow!("FFmpeg could not decode this video"),
                        Err(err) => break err.into(),
                        Ok(None) if Instant::now() >= until => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break anyhow::anyhow!("FFmpeg did not exit");
                        }
                        Ok(None) => thread::sleep(Duration::from_millis(20)),
                    }
                };
                let _ = tx.send(Msg::Decoder(id, request, Err(result)));
            });
            if !self.paused {
                self.position = self.duration.unwrap_or(frame.time);
                self.paused = true;
                self.ended = true;
            }
        }
        Ok(true)
    }
    pub fn toggle(&mut self, workers: &crate::jobs::Workers) -> Result<()> {
        if self.paused {
            self.paused = false;
            if let Err(err) = self.start(if self.ended { 0. } else { self.position }, workers) {
                self.paused = true;
                return Err(err);
            }
        } else {
            self.stop();
            self.paused = true;
        }
        Ok(())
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
