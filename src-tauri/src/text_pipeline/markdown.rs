//! A deliberately small markdown subset for snippet expansions: `**bold**`,
//! `[links](https://...)`, `- ` / `* ` bullet lists and `1. ` numbered lists.
//! Rendered to HTML (for rich clipboard paste) and to plain text (the
//! fallback and the text recorded in history).

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Numbered,
}

fn bullet_item(line: &str) -> Option<&str> {
    line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
}

fn numbered_item(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    line[digits..]
        .strip_prefix(". ")
        .or_else(|| line[digits..].strip_prefix(") "))
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn is_safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// Find the next `[label](url)` in `text`: (start, end, label, url).
fn next_link(text: &str) -> Option<(usize, usize, &str, &str)> {
    let mut from = 0;
    while let Some(rel) = text[from..].find('[') {
        let open = from + rel;
        if let Some(mid_rel) = text[open..].find("](") {
            let mid = open + mid_rel;
            if let Some(close_rel) = text[mid + 2..].find(')') {
                let close = mid + 2 + close_rel;
                let label = &text[open + 1..mid];
                let url = &text[mid + 2..close];
                if !label.contains('[')
                    && !url.trim().is_empty()
                    && !url.contains(char::is_whitespace)
                {
                    return Some((open, close + 1, label, url));
                }
            }
        }
        from = open + 1;
    }
    None
}

/// Render links in a run of text (no bold markers inside).
fn render_links(text: &str, html: bool) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((start, end, label, url)) = next_link(rest) {
        let before = &rest[..start];
        if html {
            out.push_str(&escape_html(before));
            if is_safe_url(url) {
                out.push_str(&format!(
                    "<a href=\"{}\">{}</a>",
                    escape_html(url.trim()),
                    escape_html(label)
                ));
            } else {
                out.push_str(&escape_html(label));
            }
        } else {
            out.push_str(before);
            out.push_str(label);
            if label.trim() != url.trim() && is_safe_url(url) {
                out.push_str(&format!(" ({})", url.trim()));
            }
        }
        rest = &rest[end..];
    }
    if html {
        out.push_str(&escape_html(rest));
    } else {
        out.push_str(rest);
    }
    out
}

/// Render one line's inline markup. A `**` without a partner stays literal.
fn render_inline(line: &str, html: bool) -> String {
    let mut parts: Vec<String> = line.split("**").map(str::to_string).collect();
    if parts.len() % 2 == 0 {
        // Odd number of markers: the last one is literal.
        if let Some(last) = parts.pop() {
            if let Some(prev) = parts.last_mut() {
                prev.push_str("**");
                prev.push_str(&last);
            }
        }
    }
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        let rendered = render_links(part, html);
        if i % 2 == 1 && html {
            out.push_str("<strong>");
            out.push_str(&rendered);
            out.push_str("</strong>");
        } else {
            out.push_str(&rendered);
        }
    }
    out
}

/// True when `md` uses any markup, i.e. HTML would differ from plain text.
pub fn has_formatting(md: &str) -> bool {
    md.lines().any(|line| {
        let line = line.trim();
        bullet_item(line).is_some()
            || numbered_item(line).is_some()
            || line.split("**").count() > 2
            || next_link(line).is_some()
    })
}

/// Render to HTML. Paragraphs are `<p>` with `<br>` for single line breaks.
pub fn to_html(md: &str) -> String {
    let mut out = String::new();
    let mut paragraph: Vec<String> = Vec::new();
    let mut list: Option<ListKind> = None;

    fn flush_paragraph(out: &mut String, paragraph: &mut Vec<String>) {
        if !paragraph.is_empty() {
            out.push_str("<p>");
            out.push_str(&paragraph.join("<br>"));
            out.push_str("</p>");
            paragraph.clear();
        }
    }
    fn close_list(out: &mut String, list: &mut Option<ListKind>) {
        match list.take() {
            Some(ListKind::Bullet) => out.push_str("</ul>"),
            Some(ListKind::Numbered) => out.push_str("</ol>"),
            None => {}
        }
    }

    for raw in md.lines() {
        let line = raw.trim();
        let item = bullet_item(line)
            .map(|t| (ListKind::Bullet, t))
            .or_else(|| numbered_item(line).map(|t| (ListKind::Numbered, t)));
        match item {
            Some((kind, text)) => {
                flush_paragraph(&mut out, &mut paragraph);
                if list != Some(kind) {
                    close_list(&mut out, &mut list);
                    out.push_str(if kind == ListKind::Bullet {
                        "<ul>"
                    } else {
                        "<ol>"
                    });
                    list = Some(kind);
                }
                out.push_str("<li>");
                out.push_str(&render_inline(text, true));
                out.push_str("</li>");
            }
            None => {
                close_list(&mut out, &mut list);
                if line.is_empty() {
                    flush_paragraph(&mut out, &mut paragraph);
                } else {
                    paragraph.push(render_inline(line, true));
                }
            }
        }
    }
    flush_paragraph(&mut out, &mut paragraph);
    close_list(&mut out, &mut list);
    out
}

/// Render to plain text: markers removed, links as "label (url)", list
/// prefixes kept so the structure survives.
pub fn to_plain(md: &str) -> String {
    md.lines()
        .map(|raw| {
            let indent_len = raw.len() - raw.trim_start().len();
            let line = raw.trim_start();
            if let Some(text) = bullet_item(line) {
                format!("{}- {}", &raw[..indent_len], render_inline(text, false))
            } else {
                format!("{}{}", &raw[..indent_len], render_inline(line, false))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_bold_links_and_lists_to_html() {
        let md = "Hi **there**, see [docs](https://example.com/a?b=1&c=2).\n\n- one\n- **two**\n1. first\n2. second";
        assert_eq!(
            to_html(md),
            "<p>Hi <strong>there</strong>, see <a href=\"https://example.com/a?b=1&amp;c=2\">docs</a>.</p><ul><li>one</li><li><strong>two</strong></li></ul><ol><li>first</li><li>second</li></ol>"
        );
    }

    #[test]
    fn plain_text_drops_markers_and_keeps_structure() {
        let md = "Hi **there**, see [docs](https://example.com).\n* one\n1. first";
        assert_eq!(
            to_plain(md),
            "Hi there, see docs (https://example.com).\n- one\n1. first"
        );
        assert_eq!(to_plain("[https://x.io](https://x.io)"), "https://x.io");
    }

    #[test]
    fn escapes_html_and_rejects_unsafe_links() {
        assert_eq!(
            to_html("<b>x</b> [click](javascript:void)"),
            "<p>&lt;b&gt;x&lt;/b&gt; click</p>"
        );
        assert_eq!(to_plain("[click](javascript:void)"), "click");
    }

    #[test]
    fn unmatched_bold_marker_is_literal() {
        assert_eq!(to_html("2 ** 3"), "<p>2 ** 3</p>");
        assert_eq!(to_plain("a **b** c ** d"), "a b c ** d");
    }

    #[test]
    fn detects_formatting() {
        assert!(!has_formatting("Just plain text.\nTwo lines."));
        assert!(has_formatting("**bold**"));
        assert!(has_formatting("- item"));
        assert!(has_formatting("[a](https://b.c)"));
        assert!(!has_formatting("2 ** 3"));
    }

    #[test]
    fn line_breaks_become_br() {
        assert_eq!(to_html("Line one\nLine two"), "<p>Line one<br>Line two</p>");
    }
}
