use crate::theme::Theme;
mod inline;
mod math;
use crate::event::KeyCode;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn display_width(s: &str) -> usize {
    s.width()
}
pub fn supports(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "markdown" | "mdown" | "tex" | "latex" | "ltx" | "docx" | "docm"
    )
}
use ratatui::{Frame, layout::Rect};
pub struct Preview {
    images: Option<inline::Images>,
    rows: Vec<Line<'static>>,
    top: usize,
    width: u16,
    theme: Theme,
}
impl Preview {
    pub fn new() -> Self {
        Self {
            images: None,
            rows: vec![],
            top: 0,
            width: 0,
            theme: Theme::default(),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn reset_attachments(&mut self) {
        self.images = None;
        self.width = 0;
    }
    pub fn scroll(&mut self, key: KeyCode, h: u16) {
        use KeyCode::*;
        let max = self.rows.len().saturating_sub(h as usize);
        self.top = match key {
            Home => 0,
            End => max,
            Down | Char('j') => self.top + 1,
            Up | Char('k') => self.top.saturating_sub(1),
            PageDown | Char(' ') => self.top + h as usize,
            PageUp => self.top.saturating_sub(h as usize),
            _ => self.top,
        }
        .min(max)
    }
    pub fn draw(&mut self, f: &mut Frame, r: Rect, theme: Theme, text: &str, ext: &str) -> String {
        if (r.width, theme) != (self.width, self.theme) {
            self.rows = render(text, ext, r.width as usize, theme);
            self.width = r.width;
            self.theme = theme;
        }
        self.top = self
            .top
            .min(self.rows.len().saturating_sub(r.height as usize));
        for (n, row) in self
            .rows
            .iter()
            .skip(self.top)
            .take(r.height as usize)
            .enumerate()
        {
            f.render_widget(row, Rect::new(r.x, r.y + n as u16, r.width, 1))
        }
        format!(
            " Preview  {}/{}   Ctrl+P {}   Ctrl+F Find",
            self.top + 1,
            self.rows.len().max(1),
            if crate::apps::word_document(ext) {
                "Text"
            } else {
                "Edit"
            }
        )
    }
}

struct Page {
    rows: Vec<Line<'static>>,
    line: Line<'static>,
    used: usize,
    width: usize,
}
impl Page {
    fn newline(&mut self) {
        self.rows.push(std::mem::take(&mut self.line));
        self.used = 0
    }
    fn flush(&mut self) {
        if self.used > 0 {
            self.newline()
        }
    }
    fn write(&mut self, s: &str, style: Style) {
        let mut run = String::new();
        for g in s.graphemes(true) {
            let g = match g {
                "\t" => "    ",
                "\n" | "\r\n" => "\n",
                _ if g.chars().any(char::is_control) => "�",
                _ => g,
            };
            let width = g.width();
            if g == "\n" || self.used + width > self.width {
                if !run.is_empty() {
                    self.line
                        .push_span(Span::styled(std::mem::take(&mut run), style))
                }
                self.newline();
                if g == "\n" {
                    continue;
                }
            }
            run.push_str(g);
            self.used += width;
        }
        if !run.is_empty() {
            self.line.push_span(Span::styled(run, style))
        }
    }
    fn table(&mut self, rows: Vec<Vec<Line<'static>>>, accent: Style) {
        let n = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0; n];
        for row in &rows {
            for (i, cell) in row.iter().enumerate() {
                widths[i] = widths[i].max(cell.width())
            }
        }
        let aligned = widths.iter().sum::<usize>() + n.saturating_sub(1) * 3 <= self.width;
        for (k, row) in rows.iter().enumerate() {
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    self.write(" │ ", accent)
                }
                for span in &cell.spans {
                    let base = if k == 0 { accent } else { Style::default() };
                    self.write(&span.content, base.patch(span.style))
                }
                if aligned {
                    self.write(&" ".repeat(widths[i] - cell.width()), Style::default())
                }
            }
            self.newline();
            if k == 0 && aligned {
                self.write(
                    &widths
                        .iter()
                        .map(|n| "─".repeat(*n))
                        .collect::<Vec<_>>()
                        .join("─┼─"),
                    accent,
                );
                self.newline()
            }
        }
    }
}
fn markdown_options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}
fn block_language(
    kind: &pulldown_cmark::CodeBlockKind<'_>,
    theme: Theme,
) -> crate::highlight::Highlighter {
    let lang = match kind {
        pulldown_cmark::CodeBlockKind::Fenced(s) => s.split_whitespace().next().unwrap_or_default(),
        _ => "",
    };
    crate::highlight::Highlighter::new(lang, theme)
}
fn markup(tag: &Tag<'_>, theme: Theme) -> Style {
    let p = theme.palette();
    let base = Style::default();
    match tag {
        Tag::Strong => base.fg(p.gold).add_modifier(Modifier::BOLD),
        Tag::Heading { .. } => base.fg(p.accent).add_modifier(Modifier::BOLD),
        Tag::Emphasis => base.add_modifier(Modifier::ITALIC),
        Tag::Strikethrough => base.add_modifier(Modifier::CROSSED_OUT),
        Tag::Link { .. } => base.fg(p.accent).add_modifier(Modifier::UNDERLINED),
        Tag::BlockQuote | Tag::TableHead => base.fg(p.accent),
        Tag::Image { .. } => base.fg(p.gold),
        _ => base,
    }
}
pub fn markdown(ext: &str) -> bool {
    matches!(ext, "md" | "markdown" | "mdown")
}

// Use the delimiter scanner's original offsets, even for TeX commands without a preview glyph.
fn math_tokens(
    source: &str,
    start: usize,
    theme: Theme,
    mut emit: impl FnMut(usize, usize, Style),
) {
    let p = theme.palette();
    let mut chars = source.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let color = match c {
            '\\' => {
                if chars.peek().is_some_and(|(_, ch)| ch.is_ascii_alphabetic()) {
                    while chars.next_if(|(_, ch)| ch.is_ascii_alphabetic()).is_some() {}
                } else {
                    chars.next();
                }
                p.purple
            }
            '$' => p.gold,
            '{' | '}' | '(' | ')' | '[' | ']' => p.accent,
            '_' | '^' | '+' | '-' | '=' | '*' | '/' | '<' | '>' => p.hot,
            '0'..='9' => p.gold,
            _ => p.cyan,
        };
        let end = chars.peek().map_or(source.len(), |(i, _)| *i);
        emit(start + i, start + end, Style::default().fg(color))
    }
}

// Color original byte ranges so neither delimiters nor escaped text change during editing.
pub fn source_lines(
    text: &str,
    visible: std::ops::Range<usize>,
    theme: Theme,
) -> Vec<Line<'static>> {
    let palette = theme.palette();
    let marker = Style::default().fg(palette.dim);
    let body = Style::default().fg(palette.ink);
    let mut stack = vec![body];
    let mut block = None;
    let mut lines = vec![Line::default()];
    let mut offset = visible.start;
    let mut emit = |from: usize, to: usize, style: Style| {
        let start = from.max(visible.start).max(offset);
        let end = to.min(visible.end);
        if start >= end {
            return;
        }
        for (chunk, style) in [(&text[offset..start], marker), (&text[start..end], style)] {
            for (n, s) in chunk.split('\n').enumerate() {
                if n > 0 {
                    lines.push(Line::default())
                }
                let s = s.trim_end_matches('\r');
                if !s.is_empty() {
                    lines.last_mut().unwrap().push_span(Span::styled(
                        s.replace('\t', "    ").replace(char::is_control, "�"),
                        style,
                    ))
                }
            }
        }
        offset = end;
    };
    let options = markdown_options();
    let math = math::MathMarkdown::parse(text, options, None, false);
    let events = Parser::new_ext(&math.markdown, options).into_offset_iter();
    for (event, r) in math.events(events) {
        if r.start >= visible.end {
            break;
        }
        let style = *stack.last().unwrap();
        match event {
            Event::Start(tag) => {
                if let Tag::CodeBlock(kind) = &tag
                    && r.end > visible.start
                {
                    block = Some(block_language(kind, theme))
                }
                let tint = match &tag {
                    Tag::Emphasis => markup(&tag, theme).fg(palette.purple),
                    Tag::Strikethrough => markup(&tag, theme).fg(palette.dim),
                    Tag::Heading { .. } if text[r.clone()].starts_with('#') => {
                        let n = text[r.clone()].bytes().take_while(|b| *b == b'#').count();
                        emit(r.start, r.start + n, markup(&tag, theme));
                        markup(&tag, theme)
                    }
                    Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(_)) => {
                        let opening = text[r.clone()].split('\n').next().unwrap_or_default();
                        emit(
                            r.start,
                            r.start + opening.len(),
                            Style::default().fg(palette.gold),
                        );
                        style
                    }
                    Tag::Item => {
                        let marker = text[r.clone()]
                            .split_whitespace()
                            .next()
                            .unwrap_or_default();
                        if matches!(marker, "-" | "*" | "+") || marker.ends_with(['.', ')']) {
                            emit(
                                r.start,
                                r.start + marker.len(),
                                Style::default().fg(palette.accent),
                            );
                        }
                        style
                    }
                    _ => markup(&tag, theme),
                };
                stack.push(style.patch(tint))
            }
            Event::End(tag) => {
                stack.pop();
                if tag == TagEnd::CodeBlock {
                    block = None
                }
            }
            Event::Text(_) if block.is_some() => {
                let mut at = r.start;
                for line in text[r].split_inclusive('\n') {
                    let content = line.trim_end_matches(['\n', '\r']);
                    let mut pos = at;
                    for (st, part) in block.as_mut().unwrap().line(content) {
                        emit(pos, pos + part.len(), st);
                        pos += part.len()
                    }
                    at += line.len();
                    if at >= visible.end {
                        break;
                    }
                }
            }
            Event::Text(_) if math.is_formula(r.start) => {
                if r.end > visible.start {
                    math_tokens(&text[r.clone()], r.start, theme, &mut emit);
                }
            }
            Event::TaskListMarker(done) => emit(
                r.start,
                r.end,
                style.fg(if done { palette.green } else { palette.gold }),
            ),
            Event::Html(_) | Event::InlineHtml(_) => emit(r.start, r.end, style.fg(palette.dim)),
            Event::Text(_) => emit(r.start, r.end, style),
            Event::Code(_) => {
                let s = &text[r.clone()];
                let n = s.bytes().take_while(|b| *b == 96).count();
                if s.len() >= n * 2 {
                    emit(r.start + n, r.end - n, style.fg(palette.gold))
                }
            }
            _ => (),
        }
    }
    emit(visible.start, visible.end, marker);
    lines
}
pub(crate) fn render(source: &str, ext: &str, width: usize, theme: Theme) -> Vec<Line<'static>> {
    let mut page = Page {
        rows: vec![],
        line: Line::default(),
        used: 0,
        width,
    };
    let palette = theme.palette();
    let accent = Style::default().fg(palette.accent);
    let code = Style::default().fg(palette.gold);
    if crate::apps::word_document(ext) {
        page.write(source, Style::default());
        page.flush();
        return page.rows;
    }
    let tex = matches!(ext, "tex" | "latex" | "ltx");
    let mut tex_source = String::new();
    if tex {
        if !source.contains(['$', '\n'])
            && !source.contains("\\[")
            && !source.contains("\\(")
            && let Some(formula) = math::formula(source, width)
        {
            page.write(&formula, accent);
            page.flush();
            return page.rows;
        }
        let mut equation = None;
        for line in source.lines() {
            let trimmed = line.trim();
            if let Some(buf) = &mut equation {
                if matches!(trimmed, "\\end{equation}" | "\\end{equation*}") {
                    tex_source.push_str(&format!("\n$$\n{}\n$$\n\n", equation.take().unwrap()));
                } else {
                    *buf += line;
                    *buf += "\n"
                }
            } else if matches!(trimmed, "\\begin{equation}" | "\\begin{equation*}") {
                equation = Some(String::new())
            } else if let Some(t) = trimmed
                .strip_prefix("\\section{")
                .and_then(|s| s.strip_suffix('}'))
            {
                tex_source.push_str(&format!("\n# {t}\n\n"))
            } else if !matches!(trimmed, "\\begin{document}" | "\\end{document}")
                && !trimmed.starts_with("\\documentclass")
            {
                tex_source.push_str(line);
                tex_source.push('\n');
            }
        }
        if equation.is_some() {
            tex_source = source.to_string()
        }
    }
    let input = if tex { tex_source.as_str() } else { source };
    let options = markdown_options();
    let math = math::MathMarkdown::parse(input, options, Some(width), true);
    let events = Parser::new_ext(&math.markdown, options).into_offset_iter();
    let mut stack = vec![Style::default()];
    let mut lists = Vec::new();
    let mut table = Vec::<Vec<Line<'static>>>::new();
    let mut cell = None::<Line<'static>>;
    let mut in_code = None;
    for (event, range) in math.events(events) {
        let style = *stack.last().unwrap();
        match event {
            Event::Start(tag) => {
                let common = markup(&tag, theme);
                let extra = match tag {
                    Tag::Heading { .. } => {
                        page.flush();
                        common
                    }
                    Tag::Image { .. } => {
                        page.write("[image] ", code);
                        code
                    }
                    Tag::BlockQuote => {
                        page.flush();
                        page.write("│ ", accent);
                        accent
                    }
                    Tag::CodeBlock(kind) => {
                        page.flush();
                        in_code = Some(block_language(&kind, theme));
                        code
                    }
                    Tag::List(start) => {
                        lists.push(start);
                        Style::default()
                    }
                    Tag::Item => {
                        page.flush();
                        let mut prefix = "  ".repeat(lists.len().saturating_sub(1).min(width / 2));
                        if let Some(Some(n)) = lists.last_mut() {
                            prefix.push_str(&format!("{n}. "));
                            *n = n.saturating_add(1)
                        } else {
                            prefix.push_str("• ")
                        }
                        page.write(&prefix, accent);
                        Style::default()
                    }
                    Tag::TableHead | Tag::TableRow => {
                        table.push(vec![]);
                        common
                    }
                    Tag::TableCell => {
                        cell = Some(Line::default());
                        Style::default()
                    }
                    _ => common,
                };
                stack.push(style.patch(extra));
            }
            Event::End(t) => {
                stack.pop();
                match t {
                    TagEnd::Paragraph | TagEnd::Heading(_) => {
                        page.flush();
                        if lists.is_empty() {
                            page.newline()
                        }
                    }
                    TagEnd::Item | TagEnd::BlockQuote => page.flush(),
                    TagEnd::List(_) => {
                        lists.pop();
                        page.flush()
                    }
                    TagEnd::CodeBlock => {
                        in_code = None;
                        page.flush();
                        page.newline()
                    }
                    TagEnd::TableCell => table.last_mut().unwrap().push(cell.take().unwrap()),
                    TagEnd::Table => {
                        page.flush();
                        page.table(std::mem::take(&mut table), accent)
                    }
                    _ => (),
                }
            }
            Event::Text(s) if cell.is_some() => cell
                .as_mut()
                .unwrap()
                .push_span(Span::styled(s.into_string(), style)),
            Event::Code(s) if cell.is_some() => cell
                .as_mut()
                .unwrap()
                .push_span(Span::styled(s.into_string(), style.patch(code))),
            Event::Text(s) if in_code.is_some() => {
                for line in s.split_inclusive('\n') {
                    for (style, t) in in_code.as_mut().unwrap().line(line.trim_end_matches('\n')) {
                        page.write(t, style)
                    }
                    if line.ends_with('\n') {
                        page.newline()
                    }
                }
            }
            Event::Text(s) => page.write(&s, if s.contains('\n') { accent } else { style }),
            Event::Code(s) => page.write(&s, style.patch(code)),
            Event::TaskListMarker(done) => page.write(if done { "☑ " } else { "☐ " }, accent),
            Event::SoftBreak => page.flush(),
            Event::HardBreak => {
                // Markdown consumes a final backslash as a hard break, including drive roots.
                let prefix = &input.as_bytes()[..range.start];
                if input[range].starts_with('\\')
                    && prefix.len() >= 2
                    && prefix[prefix.len() - 1] == b':'
                    && prefix[prefix.len() - 2].is_ascii_alphabetic()
                {
                    page.write("\\", style)
                }
                page.newline()
            }
            Event::Rule => {
                page.flush();
                page.write(&"─".repeat(width), accent);
                page.newline()
            }
            Event::Html(s) | Event::InlineHtml(s) => page.write(&s, code),
            Event::FootnoteReference(s) => page.write(&s, accent),
        }
    }
    page.flush();
    page.rows
}
