use std::sync::OnceLock;

use percent_encoding::percent_decode_str;
use regex::Regex;

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn safe_http_url(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(parsed.to_string())
}

pub fn fix_jump_links(input: &str) -> String {
    static JUMP_RE: OnceLock<Regex> = OnceLock::new();
    let re = JUMP_RE
        .get_or_init(|| Regex::new(r#"(?i)href\s*=\s*["']/jump\.php\?([^"']*)["']"#).unwrap());
    re.replace_all(input, |caps: &regex::Captures| {
        let decoded = percent_decode_str(&caps[1]).decode_utf8_lossy();
        match safe_http_url(&decoded) {
            Some(url) => format!(r#"href="{}""#, escape_html(&url)),
            None => r#"href="""#.to_owned(),
        }
    })
    .into_owned()
}

fn drop_hrefless_anchors(html: &str) -> String {
    static ANCHOR_RE: OnceLock<Regex> = OnceLock::new();
    let re = ANCHOR_RE.get_or_init(|| Regex::new(r#"(?s)<a(\s[^>]*)?>(.*?)</a>"#).unwrap());
    re.replace_all(html, |caps: &regex::Captures| {
        let attrs = caps.get(1).map_or("", |attr| attr.as_str());
        if attrs.contains(r#"href=""#) {
            caps[0].to_owned()
        } else {
            caps.get(2)
                .map_or(String::new(), |inner| inner.as_str().to_owned())
        }
    })
    .into_owned()
}

/// Sanitize a Pixiv artwork description for use as HTML.
///
/// Preserves only `a`, `strong`, `i`, `s`, and `br` tags. Other tags are
/// removed while keeping their text content. Links must point to an absolute
/// `http://` or `https://` URL; otherwise the anchor tag is removed and only
/// its content is kept.
pub fn sanitize_html(input: &str) -> String {
    use std::collections::{HashMap, HashSet};

    let fixed = fix_jump_links(input);
    let mut builder = ammonia::Builder::default();
    builder
        .tags(HashSet::from(["a", "strong", "i", "s", "br"]))
        .generic_attributes(HashSet::new())
        .tag_attributes(HashMap::from([("a", HashSet::from(["href"]))]))
        .url_schemes(HashSet::from(["http", "https"]))
        .url_relative(ammonia::UrlRelative::Deny)
        .link_rel(None)
        .clean_content_tags(HashSet::new());
    let cleaned = builder.clean(&fixed).to_string();
    drop_hrefless_anchors(&cleaned)
}

pub fn extract_inner_text(html: &str) -> String {
    static BR_RE: OnceLock<Regex> = OnceLock::new();
    static ANCHOR_RE: OnceLock<Regex> = OnceLock::new();
    static TAG_RE: OnceLock<Regex> = OnceLock::new();

    let br_re = BR_RE.get_or_init(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
    let anchor_re = ANCHOR_RE.get_or_init(|| Regex::new(r"(?i)</?a(?:\s[^>]*)?>").unwrap());
    let tag_re = TAG_RE.get_or_init(|| Regex::new(r"(?i)</?[a-z][^>]*>").unwrap());

    let with_breaks = br_re.replace_all(html, "\n");
    let with_anchor_spaces = anchor_re.replace_all(&with_breaks, " ");
    let without_tags = tag_re.replace_all(&with_anchor_spaces, "");
    let trimmed = without_tags
        .split('\n')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    html_escape::decode_html_entities(&trimmed).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_text_from_sanitized_html() {
        assert_eq!(
            extract_inner_text(&sanitize_html(
                "<strong>bold</strong><br /><i>italic</i> &amp; <s>strike</s>"
            )),
            "bold\nitalic & strike"
        );
        assert_eq!(
            extract_inner_text(&sanitize_html(
                r#"<a href="/jump.php?https%3A%2F%2Fexample.com%2F">link</a>"#
            )),
            "link"
        );
    }

    #[test]
    fn decodes_numeric_and_named_entities() {
        assert_eq!(
            extract_inner_text(&sanitize_html(
                "a&#44; b&#x2F;c &amp; &lt; &gt; &quot; &apos;"
            )),
            "a, b/c & < > \" '"
        );
    }

    #[test]
    fn fixes_jump_links_and_escapes_html() {
        assert_eq!(
            fix_jump_links(r#"<a href="/jump.php?https%3A%2F%2Fexample.com%2F">x</a>"#),
            r#"<a href="https://example.com/">x</a>"#
        );
        assert_eq!(
            fix_jump_links(r#"<a href="/jump.php?javascript%3Aalert(1)">x</a>"#),
            r#"<a href="">x</a>"#
        );
        assert_eq!(
            escape_html("<a href='x'>&\"</a>"),
            "&lt;a href=&#x27;x&#x27;&gt;&amp;&quot;&lt;/a&gt;"
        );
        assert_eq!(percent_encode_component("a b&c/d"), "a%20b%26c%2Fd");
    }

    #[test]
    fn sanitizes_description_html_and_links() {
        let sanitized = sanitize_html(
            r#"<b>bold</b><script>alert("x")</script><a href="/jump.php?javascript%3Aalert(1)">bad</a><a href="https://example.com/?a=1&amp;b=2" onclick="x">good</a><img src=x onerror=alert(1)><span style="color:#f5ca53;background:url(javascript:alert(1))">c</span>"#,
        );
        assert_eq!(
            sanitized,
            r#"boldalert("x")bad<a href="https://example.com/?a=1&amp;b=2">good</a>c"#
        );

        let escaped = sanitize_html(
            r#"<a href="/jump.php?https%3A%2F%2Fexample.com%2F%3Fq%3D%22x" target="_blank">link</a>"#,
        );
        assert!(escaped.contains(r#"href="https://example.com/?q="#));
        assert!(!escaped.contains("\"x\""));
        assert!(!escaped.contains("target"));
        assert!(!escaped.contains("<script"));
    }

    #[test]
    fn preserves_pixiv_description_tags() {
        let description = r#"I Love Ran samaaa<br /><br /><strong><span style="color:#f5ca53;"> Please support me &#39;~&#39;...<br /><br /></span></strong>&#9733;Patreon / <strong><a href="/jump.php?https%3A%2F%2Fwww.patreon.com%2FOwner1657" target="_blank">https://www.patreon.com/Owner1657</a></strong>"#;
        let sanitized = sanitize_html(description);
        assert!(!sanitized.contains("<span"));
        assert!(!sanitized.contains("style"));
        assert!(sanitized.contains(
            r#"<a href="https://www.patreon.com/Owner1657">https://www.patreon.com/Owner1657</a>"#
        ));
        assert!(sanitized.contains("<br"));
        assert!(!sanitized.contains("jump.php"));
        assert_eq!(sanitize_html(&sanitized), sanitized);
    }
}
