//! Persist immutable snapshots. The event loop alone updates open windows.
use super::*;
use anyhow::Context;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};

enum Change {
    Save {
        id: u64,
        dest: Location,
        text: String,
        expected: Option<String>,
    },
    Rename {
        old: Location,
        new: Location,
    },
    Create {
        loc: Location,
        file: bool,
        source: u64,
    },
    Delete(DeleteRequest),
}

impl Change {
    fn run(&self, store: &Store, check: impl Fn() -> Result<()>) -> Result<()> {
        check()?;
        match self {
            Self::Save {
                dest,
                text,
                expected,
                ..
            } => {
                #[cfg(not(target_arch = "wasm32"))]
                return store.save_editor(
                    dest,
                    text.as_bytes(),
                    expected.as_deref().map(str::as_bytes),
                    check,
                );
                #[cfg(target_arch = "wasm32")]
                {
                    if let Some(old) = expected {
                        ensure!(
                            store.read(dest, 2 << 20)? == old.as_bytes(),
                            "File changed on disk · save cancelled"
                        );
                    }
                    store.write(dest, text.as_bytes(), expected.is_none())
                }
            }
            Self::Rename { old, new } => store.rename(old, new),
            Self::Create { loc, file, .. } => {
                if *file {
                    store.write(loc, &[], true)
                } else {
                    store.mkdir(loc)
                }
            }
            Self::Delete(req) => {
                for (count, loc) in req.targets.iter().enumerate() {
                    check()
                        .and_then(|_| store.delete(loc))
                        .with_context(|| format!("{} · {count} deleted", loc.name()))?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct PendingChange {
    change: Arc<Change>,
    _owner: Arc<()>,
    stop: Arc<AtomicBool>,
    label: String,
}
#[cfg(not(target_arch = "wasm32"))]
impl PendingChange {
    fn touches(&self, queue: &crate::transfer::Queue) -> bool {
        match self.change.as_ref() {
            Change::Save { dest, .. } | Change::Create { loc: dest, .. } => queue.uses(dest),
            Change::Rename { old, new } => queue.uses(old) || queue.uses(new),
            Change::Delete(req) => req.targets.iter().any(|loc| queue.uses(loc)),
        }
    }
}
#[cfg(not(target_arch = "wasm32"))]
impl FileOps {
    pub fn changing(&self) -> bool {
        self.pending.is_some()
    }
    pub fn ensure_idle(&self) -> Result<()> {
        ensure!(
            !self.changing() && !self.queue.busy(),
            "File operation in progress · F12 cancel"
        );
        Ok(())
    }
    // The operation named in the dock owns F12, including while cancellation is pending.
    fn foreground(&self) -> Option<(&str, &AtomicBool)> {
        self.pending
            .as_ref()
            .map(|p| (p.label.as_str(), p.stop.as_ref()))
            .or_else(|| self.queue.active())
    }
    pub fn hint(&self) -> &str {
        match self.foreground() {
            Some((_, stop)) if stop.load(Ordering::Relaxed) => "Cancelling…",
            Some((label, _)) => label,
            None => "",
        }
    }
    pub fn cancel(&self) -> bool {
        let Some((_, stop)) = self.foreground() else {
            return false;
        };
        stop.store(true, Ordering::Relaxed);
        true
    }
}

impl Desk {
    fn change(&mut self, change: Change) -> Result<()> {
        #[cfg(target_arch = "wasm32")]
        {
            let result = change.run(&self.connection.store, || Ok(()));
            self.apply_change(&change, result)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            ensure!(
                !self.files.changing(),
                "File operation in progress · F12 cancel"
            );
            self.connection.ensure_ready()?;
            ensure!(
                !self.files.queue.waiting(),
                "Resolve name conflict in Transfers first"
            );
            let label = match &change {
                Change::Save { dest, .. } => format!("Saving {}", dest.name()),
                Change::Rename { old, .. } => format!("Renaming {}", old.name()),
                Change::Create { loc, .. } => format!("Creating {}", loc.name()),
                Change::Delete(req) => format!("Deleting {} item(s)", req.targets.len()),
            };
            let pending = PendingChange {
                change: Arc::new(change),
                _owner: Default::default(),
                stop: Default::default(),
                label: format!("F12 cancel · {label}"),
            };
            ensure!(
                !pending.touches(&self.files.queue),
                "Path in use by Transfers"
            );
            let (store, tx) = (self.connection.store.clone(), self.tx.clone());
            let (work, stop) = (pending.change.clone(), pending.stop.clone());
            self.workers.submit(
                &pending._owner,
                std::time::Duration::from_secs(120),
                move |task| {
                    work.run(&store, || {
                        ensure!(
                            !stop.load(std::sync::atomic::Ordering::Relaxed),
                            "Cancelled"
                        );
                        task.check()
                    })
                },
                move |result| {
                    let _ = tx.send(Msg::Changed(result));
                },
            )?;
            self.files.pending = Some(pending);
            Ok(())
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn change_finished(&mut self, result: Result<()>) -> Result<()> {
        let pending = self
            .files
            .pending
            .take()
            .context("Unexpected file operation result")?;
        let result = self.apply_change(&pending.change, result);
        self.start_queued()?;
        result
    }
    fn apply_change(&mut self, change: &Change, result: Result<()>) -> Result<()> {
        if let Change::Delete(req) = change {
            // A partial delete can invalidate any selected descendant.
            self.files
                .clipboard
                .retain(|p| !req.targets.iter().any(|loc| p.starts_with(loc)));
            let refreshed = self.refresh(&req.folder);
            result?;
            refreshed?;
            self.status = format!("Deleted {} item(s)", req.targets.len());
            return Ok(());
        }
        result?;
        match change {
            Change::Save {
                id,
                dest,
                text,
                expected,
            } => {
                self.status = format!("Saved {}", dest.name());
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == *id)
                    && let App::Text(loc, ed) = &mut w.app
                    && !ed.readonly
                {
                    ed.saved.clone_from(text);
                    if expected.is_none() {
                        ed.set_ext(crate::apps::extension(&dest.name()));
                        loc.clone_from(dest);
                    }
                    if ed.text != *text {
                        self.status.push_str(" · newer edits unsaved");
                    }
                }
                if let Some(dir) = dest.parent() {
                    self.refresh(&dir)?;
                }
            }
            Change::Rename { old, new } => {
                for w in &mut self.wm.wins {
                    if let App::Text(loc, e) = &mut w.app
                        && *loc == *old
                    {
                        loc.clone_from(new);
                        if !e.readonly {
                            e.set_ext(crate::apps::extension(&new.name()))
                        }
                    }
                }
                for loc in &mut self.files.clipboard {
                    if loc == old {
                        loc.clone_from(new)
                    }
                }
                self.status = format!("Renamed {} to {}", old.name(), new.name());
                self.refresh_dir(
                    &old.parent().context("Missing parent directory")?,
                    Some((old, new)),
                )?;
            }
            Change::Create { loc, file, source } => {
                let dir = loc.parent().context("Missing parent directory")?;
                self.refresh(&dir)?;
                if *file
                    && self.overlay.idle()
                    && self.interaction.drag.is_none()
                    && self.interaction.bar_focus.is_none()
                    && self.wm.top().is_some_and(|i| self.wm.wins[i].id == *source)
                    && self.dir() == dir
                {
                    self.open(loc.clone(), false)?
                }
            }
            Change::Delete(_) => unreachable!(),
        }
        Ok(())
    }
    pub fn finish_delete(&mut self, confirm: bool) -> Result<()> {
        let Overlay::Delete(req) = self.overlay.take() else {
            unreachable!()
        };
        if confirm {
            self.change(Change::Delete(req))?
        }
        Ok(())
    }
    pub(super) fn save_editor(&mut self, index: Option<usize>, name: Option<String>) -> Result<()> {
        let Some(i) = index else {
            return Ok(());
        };
        let w = &self.wm.wins[i];
        let App::Text(loc, e) = &w.app else {
            return Ok(());
        };
        let (dest, expected) = if let Some(name) = name {
            ensure!(
                !e.readonly || crate::apps::extension(&name) == "txt",
                "Export read-only content as .txt"
            );
            (
                loc.parent()
                    .context("Missing parent directory")?
                    .join(&name)?,
                None,
            )
        } else {
            ensure!(!e.readonly, "Read only · Ctrl+E exports text");
            if e.saved == e.text {
                return Ok(());
            }
            ensure!(e.text.len() <= 2 << 20, "Editor limit is 2 MiB");
            (loc.clone(), Some(e.saved.clone()))
        };
        self.change(Change::Save {
            id: w.id,
            dest,
            text: e.text.clone(),
            expected,
        })
    }
    pub(super) fn submit(&mut self, prompt: Prompt, value: String) -> Result<()> {
        match prompt {
            Prompt::SaveAs(id) => self.save_editor(self.wm.index(id), Some(value)),
            Prompt::Rename(old) => {
                let new = old
                    .parent()
                    .context("Missing parent directory")?
                    .join(&value)?;
                if old != new {
                    self.change(Change::Rename { old, new })?
                }
                Ok(())
            }
            Prompt::Discard(id) => {
                if value == "yes"
                    && let Some(i) = self.wm.index(id)
                {
                    self.remove_window(i);
                }
                Ok(())
            }
            Prompt::Create { dir, source, file } => self.change(Change::Create {
                loc: dir.join(&value)?,
                file,
                source,
            }),
        }
    }
}
