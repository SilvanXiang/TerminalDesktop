use anyhow::Result;
use crossterm::event::{KeyCode::*, KeyEvent, KeyModifiers as Mod};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::Path,
    sync::mpsc::SyncSender,
    thread,
};

use crate::Msg;

pub struct Shell {
    pub parser: vt100::Parser,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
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
        let writer = pair.master.take_writer()?;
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
            self.send(&format!("\x1b[{};{}R", row + 1, col + 1))?;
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
    pub fn send(&mut self, s: &str) -> Result<()> {
        self.writer.write_all(s.as_bytes())?;
        self.writer.flush()?;
        Ok(())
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
        self.send(&s)
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
