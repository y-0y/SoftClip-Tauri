/// Search results retain source character counts independently of UI ellipses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSummary {
    pub bytes: usize,
    pub snippet: String,
    pub character_count: usize,
    pub truncated: bool,
}

use unicode_segmentation::UnicodeSegmentation;

fn ordinal_upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    let first = upper.next().unwrap_or(c);
    if upper.next().is_none() { first } else { c }
}

fn match_at(original: &str, query: &str) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    if original.is_ascii() && query.is_ascii() {
        return original
            .to_ascii_lowercase()
            .find(&query.to_ascii_lowercase());
    }
    let needle: String = query.chars().map(ordinal_upper).collect();
    let mut folded = String::with_capacity(original.len());
    let mut offsets = Vec::new();
    for (original_at, c) in original.char_indices() {
        offsets.push((folded.len(), original_at));
        folded.push(ordinal_upper(c));
    }
    let hit = folded.find(&needle)?;
    offsets
        .binary_search_by_key(&hit, |offset| offset.0)
        .ok()
        .map(|i| offsets[i].1)
}

/// Match and count the untouched plaintext in the same query pass. The caller
/// retains the original bytes for preview and writeback, not this bounded snippet.
pub fn summarize(original: &str, query: &str) -> Option<TextSummary> {
    let hit = match_at(original, query)?;
    let character_count = original.graphemes(true).count();
    const MAX: usize = 180;
    let hit_index = original
        .grapheme_indices(true)
        .take_while(|(at, _)| *at < hit)
        .count();
    let start = if query.is_empty() {
        0
    } else {
        hit_index.saturating_sub(8)
    };
    let end = start.saturating_add(MAX).min(character_count);
    let truncated = start > 0 || end < character_count;
    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    snippet.extend(original.graphemes(true).skip(start).take(end - start));
    if end < character_count {
        snippet.push('…');
    }
    Some(TextSummary {
        bytes: original.len(),
        snippet,
        character_count,
        truncated,
    })
}

pub fn comma_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_row_counts_untrimmed_graphemes() {
        for (value, count) in [
            ("我该如何让AI重构一".to_owned(), 10),
            ("甲".repeat(34), 34),
            ("甲".repeat(35), 35),
            ("…正文…".to_owned(), 4),
            ("A\r\n中".to_owned(), 3),
            ("e\u{301}".to_owned(), 1),
            ("👨‍👩‍👧‍👦".to_owned(), 1),
            ("🇨🇳".to_owned(), 1),
            ("   ".to_owned(), 3),
            ("https://a.co".to_owned(), 12),
            ("h".repeat(65_536), 65_536),
        ] {
            assert_eq!(
                summarize(&value, "").unwrap().character_count,
                count,
                "{:?}",
                value.get(..40)
            );
        }
    }

    #[test]
    fn end_match_is_visible_without_recounting_the_snippet() {
        let value = "甲".repeat(200) + "尾部目标";
        let found = summarize(&value, "目标").unwrap();
        assert_eq!(found.character_count, 204);
        assert!(found.snippet.contains("目标") && found.truncated);
        assert!(summarize(&value, "无此目标").is_none());
        let literal = summarize("…正文…", "").unwrap();
        assert_eq!(literal.snippet, "…正文…");
        assert!(!literal.truncated);
    }

    #[test]
    fn unicode_case_matching_maps_back_to_the_original_snippet() {
        let text = "先写注释".repeat(100) + " été 𝄞 end ";
        let result = summarize(&text, "ÉTÉ").unwrap();
        assert!(result.snippet.contains("été 𝄞") && result.truncated);
        assert_eq!(result.character_count, 411);
    }
}
