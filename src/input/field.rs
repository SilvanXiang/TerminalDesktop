use super::*;
pub struct Address {
    pub(crate) text: String,
    pub(crate) at: usize,
    pub(super) selected: bool,
}
impl Address {
    pub(crate) fn new(text: String) -> Self {
        Self {
            at: text.len(),
            text,
            selected: true,
        }
    }
    pub fn insert(&mut self, s: &str) {
        if self.selected {
            self.text.clear();
            self.at = 0;
            self.selected = false
        }
        self.text.insert_str(self.at, s);
        self.at += s.len()
    }
    pub(crate) fn edit(&mut self, k: KeyEvent) {
        use crate::event::KeyCode::*;
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        let prev = self.text[..self.at]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.at
            + self.text[self.at..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        match k.code {
            Char('a' | 'l') if ctrl => {
                self.selected = true;
                self.at = self.text.len();
                return;
            }
            Char('u') if ctrl => {
                self.selected = true;
                self.insert("")
            }
            Char(c) if !ctrl => self.insert(&c.to_string()),
            Left => self.at = if self.selected { 0 } else { prev },
            Right => self.at = if self.selected { self.text.len() } else { next },
            Home => self.at = 0,
            End => self.at = self.text.len(),
            Backspace | Delete if self.selected => self.insert(""),
            Backspace => {
                self.text.drain(prev..self.at);
                self.at = prev
            }
            Delete => {
                self.text.drain(self.at..next);
            }
            _ => return,
        }
        self.selected = false;
    }
    pub fn visible(&self, width: usize) -> (&str, u16, bool) {
        use unicode_width::UnicodeWidthChar;
        let mut col = 0;
        let mut start = self.at;
        for (i, c) in self.text[..self.at].char_indices().rev() {
            let n = c.width().unwrap_or(1);
            if col + n >= width {
                break;
            }
            col += n;
            start = i;
        }
        (&self.text[start..], col as u16, self.selected)
    }
}
