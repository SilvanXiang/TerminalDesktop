use super::*;
use crate::Msg;
use anyhow::bail;
impl Desk {
    pub(crate) fn handle(&mut self, event: Msg) -> Result<bool> {
        match event {
            Msg::Input(e) => return self.input(e?),
            Msg::Output(id, bytes) => {
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == id)
                    && let App::Terminal(sh) = &mut w.app
                {
                    sh.output(&bytes)?;
                    return Ok(!w.hidden);
                }
            }
            Msg::ShellReady(id, result) => {
                let Some(i) = self.wm.index(id) else {
                    return Ok(false);
                };
                match result {
                    Ok(pty) => {
                        if let App::Terminal(sh) = &mut self.wm.wins[i].app {
                            sh.pty = Some(pty);
                        }
                    }
                    Err(e) => {
                        self.remove_window(i);
                        bail!("Shell #{id} · {e:#}");
                    }
                }
            }
            Msg::ShellError(id, e) => {
                if self.wm.wins.iter().any(|w| w.id == id) {
                    bail!("Shell #{id} · {e}");
                }
                return Ok(false);
            }
            Msg::Ended(id) => {
                if let Some(i) = self.wm.index(id) {
                    self.remove_window(i);
                }
            }
            Msg::VideoReady(id, result) => {
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == id)
                    && let App::Image(_, m) = &mut w.app
                {
                    m.video_ready(result, &self.workers);
                    return Ok(!w.hidden);
                }
                return Ok(false);
            }
            Msg::Decoder(id, request, result) => {
                if let Some(i) = self.wm.index(id)
                    && let App::Image(_, media) = &mut self.wm.wins[i].app
                    && let Some(player) = &mut media.video
                {
                    return player.ready(request, result);
                }
                return Ok(false);
            }
            Msg::Video(frame) => {
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == frame.id)
                    && let App::Image(_, m) = &mut w.app
                {
                    return Ok(m.update(frame)? && !w.hidden);
                }
                return Ok(false);
            }
            Msg::Changed(result) => self.change_finished(result)?,
            Msg::Loaded(id, result) => return self.loaded(id, result),
            Msg::Loading(id, label) => {
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == id)
                    && let App::Loading(_, pending) = &mut w.app
                {
                    pending.label = label;
                    return Ok(!w.hidden);
                }
                return Ok(false);
            }
            Msg::Directory(load) => return self.directory_ready(load),
            Msg::Connected(result) => {
                self.connection.connecting = false;
                self.attach(result?)?;
            }
            Msg::AttachmentReady => (),
            Msg::Metrics(id, token, sample) => {
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == id)
                    && let App::Tasks(t) = &mut w.app
                    && !w.hidden
                {
                    t.update(token, *sample);
                    return Ok(true);
                }
                return Ok(false);
            }
            Msg::Archived(dir, result) | Msg::Copied(dir, result) => {
                self.transfer_finished(dir, result)?
            }
            Msg::Conflict(loc, replace) => self.conflict(loc, replace)?,
            Msg::Progress(s) => self.files.queue.progress(s),
            Msg::FolderSize(id, result) => {
                if let Some(w) = self.wm.wins.iter_mut().find(|w| w.id == id)
                    && let App::Properties(_, info) = &mut w.app
                {
                    info.scan = None;
                    info.size = Some(result?);
                    return Ok(!w.hidden);
                }
                return Ok(false);
            }
            Msg::Thumb(session, loc, img) => {
                if self.connection.generation != session {
                    return Ok(false);
                }
                self.render.thumbnails.active = None;
                if let Some(im) = img
                    && let Some(slot) = self.render.thumbs.get_mut(&loc)
                {
                    *slot = Some(Media::still(im))
                }
            }
        }
        Ok(true)
    }
}
