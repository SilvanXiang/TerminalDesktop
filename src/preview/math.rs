// Adapted for TerminalDesktop from OpenAI Codex cfbdbdcc4a6308425c91e70d30fca332f1bdd530.
// Apache-2.0. See THIRD_PARTY.txt for origin, changes and notices.
//! Recognize math before Markdown consumes TeX escapes, retaining exact source offsets.
//!
//! Only the rendering copy is masked. Unsupported expressions are restored verbatim; code,
//! links, and HTML stay under the ordinary Markdown renderer. Standalone display tracking outlives
//! the conversion budget; rejected prose-prefixed openers have bounded pairing lookahead.

use itertools::Either;
use pulldown_cmark::Event;
use pulldown_cmark::Options;
use pulldown_cmark::Tag;
use render::MathMode;
use std::borrow::Cow;
use std::ops::Range;

mod render;

const MAX_MATH_BYTES: usize = 4096;

pub(super) struct MathMarkdown<'a> {
    pub(super) markdown: Cow<'a, str>,
    pub(super) pending_start: Option<usize>,
    pub(super) display_ranges: Vec<Range<usize>>,
    replacements: Vec<(Range<usize>, String)>,
}

impl<'a> MathMarkdown<'a> {
    pub(super) fn parse(
        input: &'a str,
        options: Options,
        width: Option<usize>,
        render_math: bool,
    ) -> Self {
        Self::scan(input, options, width, render_math, |_| {})
    }

    pub(super) fn scan(
        input: &'a str,
        options: Options,
        width: Option<usize>,
        render_math: bool,
        mut on_standalone_display: impl FnMut(Range<usize>),
    ) -> Self {
        let mut result = Self {
            markdown: Cow::Borrowed(input),
            pending_start: None,
            display_ranges: Vec::new(),
            replacements: Vec::new(),
        };
        if !input.contains('$') && !input.contains("\\(") && !input.contains("\\[") {
            return result;
        }
        let mut containers = Vec::new();
        let protected = literal_ranges(input, options, |tag, range| {
            if matches!(tag, Tag::List(_) | Tag::BlockQuote) {
                containers.push(range);
            }
        });
        let mut protected = protected.iter().peekable();
        containers.sort_unstable_by_key(|range| range.start);
        let mut containers = containers.into_iter().peekable();
        let mut offset = 0;
        let mut scanned = 0;
        let mut line_start = 0;
        let mut line_has_text = false;
        while offset < input.len() {
            if let Some(index) = input[scanned..offset].rfind('\n') {
                line_start = scanned + index + 1;
                line_has_text = false;
            }
            line_has_text |= !input[scanned.max(line_start)..offset].trim().is_empty();
            scanned = offset;
            while protected.next_if(|range| range.end <= offset).is_some() {}
            while containers.next_if(|range| range.end <= offset).is_some() {}
            if let Some(range) = protected.peek()
                && range.contains(&offset)
            {
                offset = range.end;
                continue;
            }
            let rest = &input[offset..];
            let (open, close, display) = if rest.starts_with("$$") {
                ("$$", "$$", true)
            } else if rest.starts_with("\\[") {
                ("\\[", "\\]", true)
            } else if rest.starts_with("\\(") {
                ("\\(", "\\)", false)
            } else if rest.starts_with('$') {
                ("$", "$", false)
            } else {
                let Some(ch) = rest.chars().next() else {
                    break;
                };
                offset += ch.len_utf8();
                continue;
            };
            let start = offset;
            offset += open.len();
            if escaped(input, start) {
                continue;
            }
            let body = &input[offset..];
            if open == "$"
                && (body.starts_with(char::is_whitespace) || body.starts_with(['(', '{']))
            {
                continue;
            }
            let limit = body
                .char_indices()
                .map(|(i, _)| i)
                .find(|i| *i >= MAX_MATH_BYTES)
                .unwrap_or(body.len());
            let rejected_display = display && line_has_text;
            // Only standalone displays can retain an arbitrarily distant closer.
            let search = if display && !rejected_display {
                body
            } else {
                &body[..limit]
            };
            let mut multiline_close = false;
            let mut closing_protected = protected.clone();
            let mut rejected_close = false;
            let end = search.match_indices(&close[..1]).find_map(|(index, _)| {
                let end = offset + index;
                if !search[index..].starts_with(close) || escaped(input, end) {
                    return None;
                }
                if display {
                    while closing_protected
                        .next_if(|range| range.end <= end)
                        .is_some()
                    {}
                    if closing_protected
                        .peek()
                        .is_some_and(|range| range.start < end + close.len())
                    {
                        return None;
                    }
                    if !rejected_display
                        && input[end + close.len()..]
                            .chars()
                            .take_while(|ch| *ch != '\n')
                            .any(|ch| !ch.is_whitespace())
                    {
                        if multiline_close || input[offset..end].contains('\n') {
                            multiline_close = true;
                            return None;
                        }
                        rejected_close = true;
                    }
                }
                Some(end)
            });
            if display && (!rejected_display || end.is_some() || body.len() < MAX_MATH_BYTES) {
                let span = start..end.map_or(input.len(), |end| end + close.len());
                if !rejected_display && !rejected_close {
                    on_standalone_display(span.clone());
                }
                result.display_ranges.push(span);
            }
            // Retain rejected pairing only within the lookahead window, so shell PID dollars
            // cannot keep the entire streamed response mutable in the rendering cache.
            if rejected_display || rejected_close {
                if let Some(end) = end
                    && !input[offset..end].trim().is_empty()
                {
                    // A later line's opening $$ must remain available to its own equation.
                    if rejected_display
                        && open == "$$"
                        && input[offset..end]
                            .rsplit_once('\n')
                            .is_some_and(|(_, prefix)| prefix.trim().is_empty())
                        && input[end + close.len()..]
                            .chars()
                            .take_while(|ch| *ch != '\n')
                            .any(|ch| !ch.is_whitespace())
                    {
                        continue;
                    }
                    offset = end + close.len();
                } else if end.is_none() && open == "\\[" && body.len() < MAX_MATH_BYTES {
                    break;
                }
                continue;
            }
            let Some(end) = end else {
                if display {
                    if body.len() < MAX_MATH_BYTES {
                        result.pending_start.get_or_insert(line_start);
                    }
                    let span = start..input.len();
                    result
                        .markdown
                        .to_mut()
                        .replace_range(span.clone(), &"$".repeat(span.len()));
                    result.replacements.push((span, input[start..].to_owned()));
                    break;
                }
                continue;
            };
            let span = start..end + close.len();
            let formula = &input[offset..end];
            // Every matched display owns its closer, including rejected expressions.
            if display {
                offset = span.end;
            }
            if protected.peek().is_some_and(|range| range.start < span.end) {
                continue;
            }
            if !display && formula.contains('\n') {
                continue;
            }
            if open == "$" {
                let next = input[span.end..].chars().next();
                if formula.ends_with(char::is_whitespace)
                    || next.is_some_and(|c| {
                        if render_math {
                            c.is_alphanumeric()
                        } else {
                            c.is_ascii_alphanumeric()
                        }
                    })
                {
                    continue;
                }
                if formula != "0"
                    && formula.starts_with(|ch: char| ch.is_ascii_digit())
                    && !formula.contains(['\\', '^', '_', '=', '+', '-', '*', '/', '<', '>'])
                    || formula.len() > 1 && formula.chars().all(|ch| ch.is_ascii_uppercase())
                {
                    offset = span.end;
                    continue;
                }
            }
            let rendered = if render_math && formula.len() < MAX_MATH_BYTES {
                let mode = if !display {
                    MathMode::Inline
                } else if containers
                    .peek()
                    .is_some_and(|range| range.contains(&start))
                {
                    MathMode::NestedDisplay
                } else {
                    MathMode::Display
                };
                render::render(formula, mode).filter(|math| {
                    // Nested Markdown prefixes have their own width. Never wrap a spatial layout.
                    math.required_width.is_none_or(|required| {
                        mode == MathMode::Display
                            && width.is_none_or(|width| {
                                required <= width.saturating_sub(/*rhs*/ 4)
                            })
                    })
                })
            } else {
                None
            };
            let rendered = rendered
                .map(|math| math.text)
                .unwrap_or_else(|| input[span.clone()].to_owned());
            // Dollars are ordinary text in the Markdown parser and cannot form an HTML tag.
            result
                .markdown
                .to_mut()
                .replace_range(span.clone(), &"$".repeat(span.len()));
            offset = span.end;
            result.replacements.push((span, rendered));
        }
        result
    }

    pub(super) fn is_formula(&self, start: usize) -> bool {
        self.replacements
            .binary_search_by_key(&start, |(range, _)| range.start)
            .is_ok()
    }

    pub(super) fn events<'s>(
        &'s self,
        events: impl Iterator<Item = (Event<'s>, Range<usize>)>,
    ) -> impl Iterator<Item = (Event<'s>, Range<usize>)> {
        let mut replacements = self.replacements.iter().peekable();
        events.flat_map(move |(event, range)| {
            while replacements
                .next_if(|(span, _)| span.end <= range.start)
                .is_some()
            {}
            let Event::Text(text) = event else {
                return Either::Left(std::iter::once((event, range)));
            };
            if replacements
                .peek()
                .is_none_or(|(span, _)| span.start >= range.end)
            {
                return Either::Left(std::iter::once((Event::Text(text), range)));
            }
            let mut output = Vec::new();
            let mut offset = range.start;
            while let Some((span, text)) = replacements.next_if(|(span, _)| span.end <= range.end) {
                if offset < span.start {
                    output.push((
                        Event::Text(self.markdown[offset..span.start].into()),
                        offset..span.start,
                    ));
                }
                output.push((Event::Text(text.as_str().into()), span.clone()));
                offset = span.end;
            }
            if offset < range.end {
                output.push((
                    Event::Text(self.markdown[offset..range.end].into()),
                    offset..range.end,
                ));
            }
            Either::Right(output.into_iter())
        })
    }
}

fn escaped(input: &str, offset: usize) -> bool {
    input[..offset]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count()
        % 2
        == 1
}

fn literal_ranges(
    input: &str,
    options: Options,
    mut on_container: impl FnMut(Tag<'_>, Range<usize>),
) -> Vec<Range<usize>> {
    // RefDefs keeps only the first definition per label. All definitions, even
    // duplicates, are omitted from the event stream, including inside lists.
    let definition_gap = |start: usize, end: usize| {
        let mut gap = input.get(start..end)?;
        // The next text event can omit a leading escape such as the '\' in '\['.
        // Only protect whole lines, including an unterminated final definition.
        if end != input.len() {
            gap = gap.rsplit_once(['\r', '\n'])?.0;
        }
        gap.contains("]:").then_some(start..start + gap.len())
    };
    let mut literals = Vec::new();
    let mut covered = 0;
    for (event, range) in pulldown_cmark::Parser::new_ext(input, options).into_offset_iter() {
        // Only lists and quotes can contain definitions. Other blocks cover
        // even source the parser omits, such as extra cells in a table row.
        let (start, end) = match event {
            Event::Start(Tag::List(_) | Tag::Item | Tag::BlockQuote) => (range.start, range.start),
            Event::End(_) => (range.end, range.end),
            _ => (range.start, range.end),
        };
        literals.extend(definition_gap(covered, start));
        covered = covered.max(end);
        match event {
            Event::Code(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. }) => {
                literals.push(range);
            }
            Event::Start(tag) => on_container(tag, range),
            _ => {}
        }
    }
    literals.extend(definition_gap(covered, input.len()));
    literals.sort_unstable_by_key(|range| range.start);
    literals
}
pub(super) fn formula(s: &str, width: usize) -> Option<String> {
    if s.len() >= MAX_MATH_BYTES {
        return None;
    }
    render::render(s, MathMode::Display)
        .filter(|m| m.required_width.is_none_or(|n| n <= width))
        .map(|m| m.text)
}
