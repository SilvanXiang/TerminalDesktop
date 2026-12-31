use anyhow::{Result, bail, ensure};
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers as Mod};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
};

use crate::Msg;

pub struct Shell {
    pub parser: vt100::Parser,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: InputQueue,
}

struct InputQueue {
    tx: SyncSender<String>,
    bytes: Arc<AtomicUsize>,
}

impl InputQueue {
    const LIMIT: usize = 2 << 20;

    fn new(mut writer: impl Write + Send + 'static, id: u64, events: SyncSender<Msg>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<String>(128);
        let queue = Self {
            tx,
            bytes: Arc::default(),
        };
        let bytes = queue.bytes.clone();
        thread::spawn(move || {
            for data in rx {
                let result = writer
                    .write_all(data.as_bytes())
                    .and_then(|_| writer.flush());
                bytes.fetch_sub(data.len(), Ordering::Relaxed);
                if let Err(error) = result {
                    let _ = events.send(Msg::ShellError(id, error));
                    break;
                }
            }
        });
        queue
    }

    fn enqueue(&self, data: String) -> Result<()> {
        let size = data.len();
        ensure!(size <= Self::LIMIT, "Shell input exceeds 2 MiB");
        // One producer, one consumer. Enqueue a whole paste or none of it.
        ensure!(
            self.bytes.load(Ordering::Relaxed) <= Self::LIMIT - size,
            "Shell input queue full"
        );
        self.bytes.fetch_add(size, Ordering::Relaxed);
        if let Err(e) = self.tx.try_send(data) {
            self.bytes.fetch_sub(size, Ordering::Relaxed);
            match e {
                TrySendError::Full(_) => bail!("Shell input queue full"),
                TrySendError::Disconnected(_) => bail!("Shell input closed"),
            }
        }
        Ok(())
    }
}

fn paste_input(screen: &vt100::Screen, text: String) -> Result<String> {
    if screen.bracketed_paste() {
        ensure!(
            !text.contains("\x1b[201~"),
            "Paste contains a terminal end marker"
        );
        Ok(format!("\x1b[200~{text}\x1b[201~"))
    } else {
        Ok(text)
    }
}

impl Shell {
    pub fn spawn(
        id: u64,
        cwd: &Path,
        host: Option<&crate::remote::Profile>,
        tx: SyncSender<Msg>,
    ) -> Result<Self> {
        let pair = native_pty_system().openpty(PtySize {
            rows: 20,
            cols: 70,
            ..Default::default()
        })?;
        let mut cmd = if let Some(dest) = host {
            let mut cmd = CommandBuilder::new("ssh");
            let (options, host) = dest.options()?;
            cmd.args(options);
            cmd.arg("-t");
            cmd.arg(host);
            cmd
        } else {
            let mut cmd = CommandBuilder::new_default_prog();
            cmd.cwd(cwd);
            cmd
        };
        cmd.env("TERM", "xterm-256color");
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = InputQueue::new(pair.master.take_writer()?, id, tx.clone());
        thread::spawn(move || {
            let mut buf = [0; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(Msg::Output(id, buf[..n].to_vec())).is_err() {
                    break;
                }
            }
            let _ = tx.send(Msg::Ended(id));
        });
        Ok(Self {
            parser: vt100::Parser::new(20, 70, 1000),
            master: pair.master,
            child,
            writer,
        })
    }
    pub fn output(&mut self, bytes: &[u8]) -> Result<()> {
        self.parser.process(bytes);
        if bytes.windows(4).any(|q| q == b"\x1b[6n") {
            let (row, col) = self.parser.screen().cursor_position();
            self.writer
                .enqueue(format!("\x1b[{};{}R", row + 1, col + 1))?;
        }
        Ok(())
    }
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        if self.parser.screen().size() != (rows, cols) {
            self.master.resize(PtySize {
                rows,
                cols,
                ..Default::default()
            })?;
            self.parser.screen_mut().set_size(rows, cols);
        }
        Ok(())
    }
    pub fn paste(&self, text: String) -> Result<()> {
        self.writer
            .enqueue(paste_input(self.parser.screen(), text)?)
    }
    pub fn key(&mut self, k: KeyEvent) -> Result<()> {
        let s = match k.code {
            Char(c) if k.modifiers.contains(Mod::CONTROL) && c.is_ascii() => {
                ((c as u8 & 31) as char).to_string()
            }
            Char(c) => c.to_string(),
            code => match code {
                Enter => "\r",
                Tab => "\t",
                Esc => "\x1b",
                Backspace => "\x7f",
                Delete => "\x1b[3~",
                Home => "\x1b[H",
                End => "\x1b[F",
                Up => "\x1b[A",
                Down => "\x1b[B",
                Right => "\x1b[C",
                Left => "\x1b[D",
                PageUp => "\x1b[5~",
                PageDown => "\x1b[6~",
                _ => return Ok(()),
            }
            .to_owned(),
        };
        self.writer.enqueue(s)
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
