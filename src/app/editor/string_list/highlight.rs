//! Highlighting a text cell's markup, its hover help, and Find's marks in it.

use super::*;

/// The colors a cell draws its text in.
pub(super) struct TokenColors {
    pub(super) text: Color32,
    pub(super) escape: Color32,
    pub(super) glyph: Color32,
    pub(super) code_point: Color32,
    pub(super) keyword: Color32,
    pub(super) tag: Color32,
    pub(super) comment: Color32,
    pub(super) warning: Color32,
    pub(super) error: Color32,
}

impl TokenColors {
    pub(super) fn new() -> Self {
        Self {
            text: text_dark(),
            escape: markup_warning_text(),
            glyph: foundation_blue(),
            code_point: good_news(),
            keyword: good_news(),
            tag: markup_tag_text(),
            comment: subtle_dark(),
            warning: markup_warning_text(),
            error: invalid_value_text(),
        }
    }
}

/// What the cell's hover says about its markup: warnings first, then what
/// each kind of markup does.
pub(super) fn markup_hover(shown: &str, analysis: &strings::Analysis) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut add = |line: String| {
        if !lines.contains(&line) {
            lines.push(line);
        }
    };
    for span in analysis.markup.iter().filter(|span| span.warning) {
        add(format!("⚠ {}: {}", &shown[span.range.clone()], span.note.as_deref().unwrap_or_default()));
    }
    for span in analysis.markup.iter().filter(|span| !span.warning) {
        if let Some(note) = &span.note {
            add(format!("{}: {note}", &shown[span.range.clone()]));
        }
    }
    lines.truncate(8);
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(super) fn string_find_job(
    ui: &Ui, shown: &str, base: egui::text::LayoutJob, scope: &str, key: &str,
    kind: FindTargetKind, syntax: &TextSyntax,
) -> egui::text::LayoutJob {
    let Some(snapshot) = string_find_snapshot(ui, scope, key) else { return base; };
    if !snapshot.matching_cells.contains(key, "", kind) { return base; }
    let ranges = if matches!(kind, FindTargetKind::StringId(_)) {
        find_text_ranges(shown, &snapshot.query, snapshot.match_case, snapshot.whole_word)
    } else {
        string_find_ranges(shown, &snapshot.query, syntax, snapshot.match_case, snapshot.whole_word)
    };
    let active = snapshot.active.as_ref().filter(|hit| hit.tag_key == key && hit.kind == kind && *hit.text == *shown).map(|hit| &hit.range);
    let mut job = egui::text::LayoutJob::default();
    for section in base.sections {
        let start = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        let mut cuts = vec![start, end];
        for range in &ranges {
            if start < range.start && range.start < end { cuts.push(range.start); }
            if start < range.end && range.end < end { cuts.push(range.end); }
        }
        cuts.sort_unstable(); cuts.dedup();
        for cut in cuts.windows(2) {
            let mut format = section.format.clone();
            if let Some(range) = ranges.iter().find(|range| range.contains(&cut[0])) {
                format.background = if active == Some(range) { search_active_match_bg() } else { search_match_bg() };
                format.color = Color32::BLACK;
            }
            job.append(&shown[cut[0]..cut[1]], if cut[0] == start { section.leading_space } else { 0.0 }, format);
        }
    }
    job
}

/// Documentation examples use the same tokenizer and theme colours as fields.
pub(in crate::app) fn highlighted_example(shown: &str, font: &FontId) -> egui::text::LayoutJob {
    let syntax = text_syntax(None, Some(GameId::Halo3));
    highlighted_job(shown, &strings::analyze(shown, &syntax), &syntax, font, &TokenColors::new())
}

pub(super) fn highlighted_job(
    shown: &str,
    analysis: &strings::Analysis,
    syntax: &TextSyntax,
    font_id: &egui::FontId,
    colors: &TokenColors,
) -> egui::text::LayoutJob {
    // Cut the text wherever a token or a piece of markup starts or ends,
    // and style each cut by what covers it.
    let mut cuts: Vec<usize> = vec![0, shown.len()];
    let unsupported = unsupported_keywords(shown, analysis, syntax);
    for range in &unsupported { cuts.extend([range.start, range.end]); }
    for token in &analysis.tokens {
        cuts.extend([token.range.start, token.range.end]);
    }
    for span in &analysis.markup {
        cuts.extend([span.range.start, span.range.end]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = egui::text::LayoutJob::default();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end || !shown.is_char_boundary(start) || !shown.is_char_boundary(end) {
            continue;
        }
        let mut format = egui::TextFormat::simple(font_id.clone(), colors.text);
        let token = analysis.tokens.iter().find(|token| token.range.start <= start && start < token.range.end);
        match token.map(|token| token.kind) {
            Some(TokenKind::Escape | TokenKind::Doubled) => format.color = colors.escape,
            Some(TokenKind::Glyph) => {
                format.color = if token.is_some_and(|token| shown[token.range.clone()].starts_with("%custom-") || shown[token.range.clone()].starts_with("%{custom-")) {
                    colors.keyword
                } else if token.is_some_and(|token| shown[token.range.clone()].starts_with("&U+")) {
                    colors.code_point
                } else {
                    colors.glyph
                };
            }
            _ => {}
        }
        if let Some(span) = analysis.markup.iter().find(|span| span.range.start <= start && start < span.range.end) {
            format.color = match span.kind {
                strings::MarkupKind::Escape | strings::MarkupKind::Color | strings::MarkupKind::Entity => colors.escape,
                strings::MarkupKind::Keyword | strings::MarkupKind::Placeholder | strings::MarkupKind::Binding => colors.keyword,
                strings::MarkupKind::Tag => colors.tag,
                strings::MarkupKind::Comment => colors.comment,
            };
            if span.kind == strings::MarkupKind::Comment {
                format.italics = true;
            }
            if span.warning {
                format.underline = Stroke::new(1.0, colors.warning);
            }
        }
        if token.is_some_and(|token| token.kind.is_error()) {
            format.color = colors.error;
            format.underline = Stroke::new(1.0, colors.error);
        }
        if unsupported.iter().any(|range| range.contains(&start)) {
            format.color = colors.error;
            format.underline = Stroke::new(1.0, colors.error);
        }
        let swatch = analysis.markup.iter().any(|span| span.color.is_some() && span.range.start == start);
        job.append(&shown[start..end], if swatch { SWATCH_SPACE } else { 0.0 }, format);
    }
    job
}

/// The `#word` runs marked as keywords the game doesn't have. A game with no
/// keywords at all (Halo CE) reads `#` as plain text, as the engine's own scan
/// does, so nothing is marked there.
pub(super) fn unsupported_keywords(shown: &str, analysis: &strings::Analysis, syntax: &TextSyntax) -> Vec<Range<usize>> {
    if syntax.markup().keywords().is_empty() {
        return Vec::new();
    }
    shown.match_indices('#').filter_map(|(start, _)| {
        if analysis.markup.iter().any(|span| span.range.contains(&start)) { return None; }
        let length = shown[start + 1..].chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').count();
        (length > 0).then_some(start..start + 1 + length)
    }).collect()
}
