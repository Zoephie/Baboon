//! Text cut with an ellipsis to fit a width, measured by the caller.

/// `text`, cut from the start with an ellipsis until `measure` says it fits.
pub(in crate::app) fn truncate_start(text: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }
    // Candidates are slices of `text` at character boundaries, written into
    // one reused buffer rather than a new string per probe.
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let suffix = |count: usize| &text[if count == 0 { text.len() } else { starts[starts.len() - count] }..];
    let mut probe = String::with_capacity(text.len() + '…'.len_utf8());
    let mut low = 0;
    let mut high = starts.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        probe.clear();
        probe.push('…');
        probe.push_str(suffix(mid));
        if measure(&probe) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    format!("…{}", suffix(low))
}

/// `text`, cut from the end with an ellipsis until `measure` says it fits.
pub(in crate::app) fn truncate_end(text: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }
    // As in `truncate_start`: boundary slices into one reused buffer.
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let prefix = |count: usize| &text[..starts.get(count).copied().unwrap_or(text.len())];
    let mut probe = String::with_capacity(text.len() + '…'.len_utf8());
    let mut low = 0;
    let mut high = starts.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        probe.clear();
        probe.push_str(prefix(mid));
        probe.push('…');
        if measure(&probe) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    format!("{}…", prefix(low))
}
