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

pub fn fix_jump_links(input: &str) -> String {
    static JUMP_RE: OnceLock<Regex> = OnceLock::new();
    let re = JUMP_RE.get_or_init(|| Regex::new(r#"href="/jump\.php\?([^"]*)""#).unwrap());
    re.replace_all(input, |caps: &regex::Captures| {
        let decoded = percent_decode_str(&caps[1]).decode_utf8_lossy();
        format!(r#"href="{decoded}""#)
    })
    .into_owned()
}

struct PairedMatch {
    tag: String,
    before: String,
    inner: String,
    after: String,
}

pub fn extract_inner_text(html: &str) -> String {
    let mut output = String::new();
    let mut stack = vec![html.to_owned()];

    while let Some(segment) = stack.pop() {
        if let Some(found) = find_paired_tag(&segment) {
            output.push_str(&found.before);
            // LIFO: push `after` first, then `inner`, so `inner` is processed next.
            stack.push(found.after);
            if found.tag == "a" {
                stack.push(format!(" {} ", found.inner));
            } else {
                stack.push(found.inner);
            }
        } else {
            output.push_str(&segment);
        }
    }

    static BR_RE: OnceLock<Regex> = OnceLock::new();
    let br_re = BR_RE.get_or_init(|| Regex::new(r"<br\s*/?>").unwrap());
    let joined = br_re
        .split(&output)
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");

    decode_html_entities(&joined)
}

fn find_paired_tag(input: &str) -> Option<PairedMatch> {
    let mut search_from = 0usize;
    while let Some(relative) = input[search_from..].find('<') {
        let open_start = search_from + relative;
        if let Some((tag, open_end)) = parse_open_tag(input, open_start) {
            if let Some((close_start, close_end)) = find_close_tag(input, open_end, &tag) {
                return Some(PairedMatch {
                    before: input[..open_start].to_owned(),
                    inner: input[open_end..close_start].to_owned(),
                    after: input[close_end..].to_owned(),
                    tag,
                });
            }
        }
        search_from = open_start + 1;
    }
    None
}

fn parse_open_tag(input: &str, start: usize) -> Option<(String, usize)> {
    let rest = input.get(start + 1..)?;
    let mut tag_end = None;
    for (offset, ch) in rest.char_indices() {
        if ch.is_whitespace() || ch == '>' {
            tag_end = Some(start + 1 + offset);
            break;
        }
    }
    let tag_end = tag_end?;
    if tag_end == start + 1 {
        return None;
    }
    let tag = input[start + 1..tag_end].to_owned();
    if tag.contains('>') {
        return None;
    }
    let gt_offset = input[tag_end..].find('>')?;
    Some((tag, tag_end + gt_offset + 1))
}

fn find_close_tag(input: &str, from: usize, tag: &str) -> Option<(usize, usize)> {
    let mut search_from = from;
    while let Some(relative) = input[search_from..].find("</") {
        let close_start = search_from + relative;
        let after_slash = close_start + 2;
        let Some(remaining) = input.get(after_slash..) else {
            break;
        };
        if let Some(after_tag) = remaining.strip_prefix(tag) {
            let tag_end = after_slash + tag.len();
            let mut cursor = tag_end;
            while let Some(ch) = input[cursor..].chars().next() {
                if ch.is_whitespace() {
                    cursor += ch.len_utf8();
                } else {
                    break;
                }
            }
            // Ensure `after_tag` starts with either whitespace or `>` (not a
            // longer tag name such as `</abbr>` when looking for `</a>`).
            let next_ok = after_tag.is_empty()
                || after_tag
                    .chars()
                    .next()
                    .map(|ch| ch.is_whitespace() || ch == '>')
                    .unwrap_or(false);
            if next_ok {
                if let Some(gt) = input[cursor..].find('>') {
                    if gt == 0 {
                        return Some((close_start, cursor + 1));
                    }
                }
            }
        }
        search_from = close_start + 1;
    }
    None
}

fn decode_html_entities(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'&' {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if let Some((decoded, consumed)) = parse_entity(input, i) {
            out.push_str(&decoded);
            i += consumed;
        } else {
            out.push('&');
            i += 1;
        }
    }

    out
}

fn parse_entity(input: &str, amp: usize) -> Option<(String, usize)> {
    let rest = &input[amp + 1..];

    if let Some(named) = [
        ("amp;", "&"),
        ("lt;", "<"),
        ("gt;", ">"),
        ("quot;", "\""),
        ("apos;", "'"),
        ("nbsp;", " "),
    ]
    .iter()
    .find(|(name, _)| rest.starts_with(name))
    {
        return Some((named.1.to_owned(), 1 + named.0.len()));
    }

    let after_hash = rest.strip_prefix('#')?;

    let (body, is_hex, prefix_after_amp) = if let Some(stripped) = after_hash
        .strip_prefix('x')
        .or_else(|| after_hash.strip_prefix('X'))
    {
        (stripped, true, 2usize)
    } else {
        (after_hash, false, 1usize)
    };

    let digits_len = if is_hex {
        body.bytes().take_while(|b| b.is_ascii_hexdigit()).count()
    } else {
        body.bytes().take_while(|b| b.is_ascii_digit()).count()
    };

    let after_digits = &body[digits_len..];
    if !after_digits.starts_with(';') {
        return None;
    }

    let total = 1 + prefix_after_amp + digits_len + 1;
    let digits = &body[..digits_len];
    let decoded = if digits.is_empty() {
        String::new()
    } else {
        let parsed = if is_hex {
            u32::from_str_radix(digits, 16)
        } else {
            digits.parse::<u32>()
        };
        match parsed.ok().and_then(char::from_u32) {
            Some(ch) => ch.to_string(),
            None => String::new(),
        }
    };

    Some((decoded, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_inner_text_like_legacy_implementation() {
        let expected = vec![
            "Caption: https://example.com/ a<NOT A TAG>",
            "b_STRONG  I<x>I",
            "S0",
            "S1",
            "https://example.com/",
            "A More Com<>ple<x> One",
        ]
        .join("\n");
        let result = extract_inner_text(
            &[
                "    Caption:",
                r#"<a href="/jump.php?https%3A%2F%2Fexample.com%2F" target="_blank">https://example.com/</a>"#,
                "a<NOT A TAG><br />b",
                r#"<span style="color:#fff;">_</span >"#,
                "<strong>STRONG</strong  >",
                "<i>  I<x>I  </i>",
                "<br >",
                "<s>S0<br>S1</s>",
                "<empty></empty    >",
                r#"<br  /><a>https://example.com/</a><br  />"#,
                "<strong>A<i> More </i>Com<>ple<x> <s>One</s></strong>",
                "    ",
            ]
            .join(""),
        );
        assert_eq!(expected, result);
    }

    #[test]
    fn decodes_numeric_and_named_entities() {
        assert_eq!(
            extract_inner_text("a&#44; b&#x2F;c &amp; &lt; &gt; &quot; &apos; x&nbsp;y &#x110000;"),
            "a, b/c & < > \" ' x y "
        );
    }

    #[test]
    fn fixes_jump_links_and_escapes_html() {
        assert_eq!(
            fix_jump_links(r#"<a href="/jump.php?https%3A%2F%2Fexample.com%2F">x</a>"#),
            r#"<a href="https://example.com/">x</a>"#
        );
        assert_eq!(
            escape_html("<a href='x'>&\"</a>"),
            "&lt;a href=&#x27;x&#x27;&gt;&amp;&quot;&lt;/a&gt;"
        );
        assert_eq!(percent_encode_component("a b&c/d"), "a%20b%26c%2Fd");
    }
}
