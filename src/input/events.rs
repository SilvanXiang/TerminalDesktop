use super::*;
use crate::event::{Event, KeyEventKind};
impl Desk {
    pub(crate) fn input(&mut self, event: Event) -> Result<bool> {
        match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                self.status.clear();
                self.key(k)?
            }
            Event::Mouse(m) => {
                if m.kind == MouseEventKind::Moved {
                    let old = self.dock_close_at(self.interaction.pointer);
                    self.interaction.pointer = (m.column, m.row).into();
                    return Ok(old != self.dock_close_at(self.interaction.pointer));
                }
                if matches!(m.kind, MouseEventKind::Down(_)) {
                    self.status.clear()
                }
                self.mouse(m)?
            }
            Event::Resize(w, h) => self.resize(w, h),
            Event::Paste(s) => return self.paste(s),
            _ => return Ok(false),
        }
        Ok(true)
    }
    fn paste(&mut self, s: String) -> Result<bool> {
        if self.interaction.bar_focus.is_some() {
            return Ok(false);
        }
        match &mut self.overlay {
            Overlay::Quick(_) => self.quick_paste(&s),
            Overlay::Dialog(form) if !self.connection.connecting() => form.paste(&s),
            Overlay::Address(field) => field.insert(s.lines().next().unwrap_or("")),
            Overlay::Prompt((_, value)) => value.push_str(s.lines().next().unwrap_or("")),
            Overlay::None => {
                if let Some(dir) = self.upload_target() {
                    self.overlay = Overlay::Dialog(crate::dialog::Dialog::upload(
                        dir,
                        crate::drop_files::paths(&s)?,
                        self.connection.host().unwrap().to_owned(),
                    ));
                } else if let Some(i) = self.wm.top() {
                    match &mut self.wm.wins[i].app {
                        App::Files(b) => b.active().paste_find(&s),
                        App::Settings => self.apps.settings.paste(&s),
                        App::Tasks(t) => t.paste(&s),
                        App::Text(_, editor) => editor.paste(&s)?,
                        App::Terminal(sh) => sh.paste(s)?,
                        _ => return Ok(false),
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
