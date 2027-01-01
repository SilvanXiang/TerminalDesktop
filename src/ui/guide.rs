use super::*;
struct GuideSection {
    title: &'static str,
    entries: &'static [(&'static str, &'static str)],
}

const GUIDE: &[GuideSection] = &[
    GuideSection {
        title: "Desktop",
        entries: &[
            #[cfg(not(target_arch = "wasm32"))]
            ("F6", "Quick Actions"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Ctrl+K", "Actions outside Shell"),
            #[cfg(target_arch = "wasm32")]
            ("F6", "Change theme"),
            ("F2", "New file window"),
            ("F3", "Open Shell"),
            ("F4", "Tile two windows"),
            ("F8", "Minimize"),
            ("F9", "Maximize or restore"),
            #[cfg(not(target_arch = "wasm32"))]
            ("F10", "Focus menu bar"),
            #[cfg(not(target_arch = "wasm32"))]
            ("F10 → Tab", "Focus dock"),
            ("Ctrl+W", "Close tab or window"),
            #[cfg(not(target_arch = "wasm32"))]
            ("F12", "Cancel file operation"),
        ],
    },
    GuideSection {
        title: "Files",
        entries: &[
            ("Ctrl+L", "Go to path"),
            ("Ctrl+F", "Find by name"),
            ("Enter", "Open"),
            ("Backspace", "Parent folder"),
            ("F / D", "New file / folder"),
            ("R / Del", "Rename / delete"),
            ("O", "Open with…"),
            ("G", "List or grid"),
            ("Ctrl+T", "New tab"),
            #[cfg(not(target_arch = "wasm32"))]
            ("F7", "Toggle split view"),
            (
                "Tab",
                if cfg!(target_arch = "wasm32") {
                    "Next tab"
                } else {
                    "Switch pane or tab"
                },
            ),
        ],
    },
    GuideSection {
        title: "Editor",
        entries: &[
            ("Ctrl+S", "Save"),
            ("Ctrl+E", "Save as"),
            ("Ctrl+P", "Toggle preview"),
            ("Ctrl+F", "Find"),
            ("Ctrl+H", "Replace"),
            ("Ctrl+G", "Go to line"),
            ("Ctrl+Z Ctrl+Y", "Undo / redo"),
            ("Ctrl+X", "Cut"),
        ],
    },
    GuideSection {
        title: "Selection & mouse",
        entries: &[
            ("Space", "Mark file"),
            ("Esc", "Clear selection"),
            ("Ctrl+A", "Select all"),
            ("Ctrl+C Ctrl+V", "Copy / paste"),
            ("Drag title", "Move window"),
            ("Drag corner", "Resize window"),
            ("Drag on blank", "Select files"),
            ("Drag files", "Copy to destination"),
        ],
    },
    GuideSection {
        title: "Images",
        entries: &[
            ("Wheel or +/−", "Zoom"),
            ("Drag", "Pan"),
            ("0", "Fit to window"),
        ],
    },
    #[cfg(not(target_arch = "wasm32"))]
    GuideSection {
        title: "Video",
        entries: &[
            ("Space", "Play or pause"),
            ("← / →", "Seek"),
            ("Esc", "Close player"),
        ],
    },
];

pub(super) fn guide(
    f: &mut Frame,
    body: Rect,
    scroll: &mut usize,
    p: crate::theme::Palette,
    key: impl Fn(&str) -> String,
) {
    let columns = if body.width >= 76 { 2 } else { 1 };
    let rows = body.height as usize - 2;
    let width = (body.width as usize - 2) / columns - 2;
    let height = |group: &[GuideSection]| group.iter().map(|s| s.entries.len()).max().unwrap() + 2;
    let total = GUIDE.chunks(columns).map(height).sum::<usize>() - 1;
    *scroll = (*scroll).min(total.saturating_sub(rows));
    let mut start = 0;
    for group in GUIDE.chunks(columns) {
        for (col, section) in group.iter().enumerate() {
            let x = body.x + 2 + (col * (width + 2)) as u16;
            for line in 0..=section.entries.len() {
                let row = start + line;
                if !(*scroll..*scroll + rows).contains(&row) {
                    continue;
                }
                let y = body.y + 1 + (row - *scroll) as u16;
                if line == 0 {
                    text(f, x, y, width as u16, section.title, p.accent, p.panel);
                } else {
                    let (shortcut, description) = section.entries[line - 1];
                    text(f, x, y, 13, &key(shortcut), p.dim, p.panel);
                    text(f, x + 14, y, width as u16 - 14, description, p.ink, p.panel);
                }
            }
        }
        start += height(group);
    }
    if total > rows {
        text(
            f,
            body.x + 2,
            body.bottom() - 1,
            body.width - 14,
            &format!(
                "↑↓ Scroll    {}–{} / {}",
                *scroll + 1,
                *scroll + rows,
                total
            ),
            p.dim,
            p.panel,
        );
    }
}
