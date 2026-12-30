use crate::{App, Desk, Location};
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;

impl Desk {
    pub fn upload_target(&self) -> Option<Location> {
        if self.store.0.is_none()
            || self.address.is_some()
            || self.prompt.is_some()
            || self.dialog.is_some()
            || self.confirm_quit
            || self.deleting.is_some()
            || self.tiling.is_some()
            || self.menu.is_some()
            || self.chooser.is_some()
        {
            return None;
        }
        let App::Files(b) = &self.wins[self.top()?].app else {
            return None;
        };
        let t = b.tab();
        (t.dir.remote && !t.find.as_ref().is_some_and(|f| f.editing)).then(|| t.dir.clone())
    }
}

pub fn paths(text: &str) -> Result<Vec<Location>> {
    let text = text.trim();
    let mut files = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let first = rest.chars().next().unwrap();
        let token;
        if matches!(first, '\'' | '"') {
            (token, rest) = rest[1..].split_once(first).context("Unclosed file name")?;
        } else {
            let end = rest
                .char_indices()
                .find_map(|(i, c)| (c.is_whitespace() && !rest[..i].ends_with('\\')).then_some(i))
                .unwrap_or(rest.len());
            (token, rest) = rest.split_at(end);
        }
        let path = PathBuf::from(if cfg!(windows) {
            token.to_owned()
        } else {
            token.replace("\\ ", " ")
        });
        ensure!(
            path.is_absolute() && path.is_file(),
            "Drop local files using absolute paths"
        );
        files.push(Location {
            remote: false,
            path,
        });
        rest = rest.trim_start();
    }
    ensure!(!files.is_empty(), "Drop a local file");
    Ok(files)
}

// ReadConsoleInputW reports a terminal drop as consecutive key records, not
// Event::Paste. Only collect bursts while a remote file list has focus.
#[cfg(windows)]
pub fn collect(first: crossterm::event::Event) -> std::io::Result<Vec<crossterm::event::Event>> {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use std::time::Duration;
    let mut events = vec![first];
    let mut text = String::new();
    let mut end = 0;
    loop {
        match events.last().unwrap() {
            Event::Key(k) if k.kind == KeyEventKind::Release => (),
            Event::Key(k)
                if !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let KeyCode::Char(c) = k.code else { break };
                if text.is_empty() && !(c.is_ascii_alphabetic() || matches!(c, '"' | '\'' | '\\')) {
                    break;
                }
                text.push(c);
                end = events.len();
                if text.len() == 2 && text.as_bytes()[0].is_ascii_alphabetic() && c != ':' {
                    break;
                }
            }
            _ => break,
        }
        if text.len() > 65536 || !event::poll(Duration::from_millis(24))? {
            break;
        }
        events.push(event::read()?);
    }
    let raw = text.trim_start_matches(['"', '\'']);
    if raw.as_bytes().get(1) == Some(&b':') || raw.starts_with("\\\\") {
        events.splice(..end, [Event::Paste(text)]);
    }
    Ok(events)
}
