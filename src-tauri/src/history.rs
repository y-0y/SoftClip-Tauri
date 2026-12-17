use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn display_excerpt(snippet: &str) -> (String, bool) {
    let body = snippet.trim();
    if body.is_empty() {
        return ("空白文字".into(), false);
    }
    let normalized = body
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    let mut lines = normalized.split('\n');
    let first = lines.next().unwrap_or_default();
    let mut result = first.to_owned();
    for line in lines.by_ref().take(2) {
        result.push('\n');
        result.push_str(line);
    }
    if lines.next().is_some() {
        result.push('…');
    }
    let expanded = result.contains('\n') || result.graphemes(true).nth(44).is_some();
    (result, expanded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpts_keep_paragraph_structure_and_bound_lines() {
        assert_eq!(display_excerpt(" \r\n\t "), ("空白文字".into(), false));
        assert_eq!(display_excerpt("…正文…"), ("…正文…".into(), false));
        assert_eq!(
            display_excerpt("第一行\r\n\t第二行\n第三行\n第四行"),
            ("第一行\n    第二行\n第三行…".into(), true)
        );
        assert!(
            display_excerpt(&("甲".repeat(9) + "目标"))
                .0
                .contains("目标")
        );
        assert!(display_excerpt(&"甲".repeat(45)).1);
    }
}
