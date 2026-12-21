use askama::Template;
use serde_json::{json, Value};

use crate::activity_id::ActivityId;
use crate::config::{Config, MAX_EMBED_ACTIVITY};
use crate::listing::Listing;
use crate::text::{escape_html, extract_inner_text};

const COMPONENT_EMBED_MAX_BYTES: usize = 3000;
const COMPONENT_GALLERY_MAX_ITEMS: usize = 10;
const COMPONENT_ACCENT_COLOR: u32 = 0x0096FA;

#[derive(Template)]
#[template(path = "artwork.html")]
struct ArtworkTemplate<'a> {
    title: &'a str,
    site_name: &'a str,
    author_name: &'a str,
    description: &'a str,
    url: &'a str,
    image_proxy_url: &'a str,
    alt_text: &'a str,
    host: &'a str,
    author_id: &'a str,
    activity_id: u64,
}

#[derive(Template)]
#[template(path = "ugoira.html")]
struct UgoiraTemplate<'a> {
    title: &'a str,
    site_name: &'a str,
    author_name: &'a str,
    description: &'a str,
    url: &'a str,
    image_proxy_url: &'a str,
    host: &'a str,
    author_id: &'a str,
    activity_id: u64,
}

#[derive(Template)]
#[template(path = "component.html")]
struct ComponentTemplate<'a> {
    title: &'a str,
    site_name: &'a str,
    author_name: &'a str,
    description: &'a str,
    url: &'a str,
    og_images: &'a str,
    component_json: &'a str,
    host: &'a str,
    author_id: &'a str,
    activity_id: u64,
}

fn build_description(listing: &Listing, host: &str) -> String {
    let description_text = if host.starts_with("c.") {
        String::new()
    } else {
        extract_inner_text(&listing.description)
    };

    let mut description_parts = Vec::new();
    if listing.ai_generated {
        description_parts.push(format!("[AI Generated] {description_text}"));
    } else {
        description_parts.push(description_text);
    }
    description_parts.push(listing.tag_string.clone());
    description_parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn activity_id_for(listing: &Listing, first_index: usize, last_index: usize) -> u64 {
    let illust_id = listing.clean_illust_id.parse::<u64>().unwrap_or(0) as u32;
    let offset = last_index
        .saturating_sub(first_index)
        .min(MAX_EMBED_ACTIVITY.saturating_sub(1)) as u8;
    ActivityId::encode(
        &listing.language,
        illust_id,
        first_index as u16,
        offset,
        listing.tl,
    )
}

pub fn render_html(
    listing: &Listing,
    raw_image_index: Option<usize>,
    raw_image_index_end: Option<usize>,
    host: &str,
    config: &Config,
) -> String {
    let (idx, idx_end) = if listing.is_ugoira {
        (0usize, 0usize)
    } else {
        let len = listing.image_proxy_urls.len();
        let raw_index = raw_image_index.unwrap_or(0);
        let raw_end = raw_image_index_end.unwrap_or(0);
        let idx = raw_index.min(len).saturating_sub(1);
        let idx_end = raw_end.min(len).saturating_sub(1).max(idx);
        (idx, idx_end)
    };

    let image_proxy_url = listing
        .image_proxy_urls
        .get(idx)
        .cloned()
        .unwrap_or_default();
    let activity_id = activity_id_for(listing, idx, idx_end);
    let description = build_description(listing, host);

    if listing.is_ugoira {
        UgoiraTemplate {
            title: &listing.title,
            site_name: &config.provider_name,
            author_name: &listing.author_name,
            description: &description,
            url: &listing.url,
            image_proxy_url: &image_proxy_url,
            host,
            author_id: &listing.author_id,
            activity_id,
        }
        .render()
        .expect("failed to render ugoira template")
    } else {
        ArtworkTemplate {
            title: &listing.title,
            site_name: &config.provider_name,
            author_name: &listing.author_name,
            description: &description,
            url: &listing.url,
            image_proxy_url: &image_proxy_url,
            alt_text: &listing.tag_string,
            host,
            author_id: &listing.author_id,
            activity_id,
        }
        .render()
        .expect("failed to render artwork template")
    }
}

pub fn render_component_html(
    listing: &Listing,
    selected_indices: &[usize],
    host: &str,
    config: &Config,
) -> String {
    if listing.is_ugoira {
        return render_html(listing, Some(0), Some(0), host, config);
    }

    let gallery_indices =
        &selected_indices[..selected_indices.len().min(COMPONENT_GALLERY_MAX_ITEMS)];

    let description = build_description(listing, host);

    let gallery_image_urls: Vec<String> = gallery_indices
        .iter()
        .filter_map(|&index| listing.image_proxy_urls.get(index).cloned())
        .collect();

    let component_json = build_component_json(listing, &gallery_image_urls, &description, config);

    let og_images = gallery_image_urls
        .iter()
        .map(|url| {
            format!(
                r#"    <meta property="og:image" content="{}" />"#,
                escape_html(url)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let first_index = selected_indices.first().copied().unwrap_or(0);
    let last_index = selected_indices.last().copied().unwrap_or(first_index);
    let activity_id = activity_id_for(listing, first_index, last_index);

    ComponentTemplate {
        title: &listing.title,
        site_name: &config.provider_name,
        author_name: &listing.author_name,
        description: &description,
        url: &listing.url,
        og_images: &og_images,
        component_json: &component_json,
        host,
        author_id: &listing.author_id,
        activity_id,
    }
    .render()
    .expect("failed to render component template")
}

// Discord component embed payload reference:
// https://docs.discord.com/developers/link-previews/component-embeds.md
fn build_component_json(
    listing: &Listing,
    gallery_image_urls: &[String],
    description: &str,
    config: &Config,
) -> String {
    let title_link = format!(
        "**[{}]({})**",
        escape_markdown_link_text(&listing.title),
        listing.url
    );
    let header = if listing.author_name.is_empty() {
        title_link
    } else {
        format!(
            "{}\nby [{}](https://www.pixiv.net/users/{})",
            title_link,
            escape_markdown_link_text(&listing.author_name),
            listing.author_id
        )
    };
    let footer = format!(
        "-# [{}]({})",
        escape_markdown_link_text(&config.provider_name),
        config.provider_url
    );

    let items: Vec<Value> = gallery_image_urls
        .iter()
        .map(|url| json!({ "media": { "url": url } }))
        .collect();

    let serialize = |description: Option<&str>| {
        serialize_component_payload(&header, description, &items, Some(&footer))
    };

    let full = serialize(Some(description));
    if full.len() <= COMPONENT_EMBED_MAX_BYTES {
        return full;
    }

    // Truncate the description on a char boundary so the component payload fits
    // Discord's byte limit.
    let max_chars = description.chars().count();
    let mut lo = 0;
    let mut hi = max_chars;
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let prefix = description.chars().take(mid).collect::<String>();
        if serialize(Some(&prefix)).len() <= COMPONENT_EMBED_MAX_BYTES {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let prefix = description.chars().take(lo).collect::<String>();
    serialize(Some(&prefix))
}

fn serialize_component_payload(
    header: &str,
    description: Option<&str>,
    items: &[Value],
    footer: Option<&str>,
) -> String {
    let mut components = Vec::new();
    components.push(json!({ "type": 10, "content": header }));
    if let Some(description) = description.filter(|text| !text.is_empty()) {
        components.push(json!({ "type": 10, "content": description }));
    }
    if !items.is_empty() {
        components.push(json!({ "type": 12, "items": items }));
    }
    if let Some(footer) = footer {
        components.push(json!({ "type": 10, "content": footer }));
    }

    let payload = json!({
        "component": {
            "type": 17,
            "components": components,
            "accent_color": COMPONENT_ACCENT_COLOR
        }
    });

    escape_json_for_script(&serde_json::to_string(&payload).unwrap())
}

fn escape_markdown_link_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '\\' | '[' | ']' | '(' | ')' | '*') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn escape_json_for_script(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn test_config() -> Config {
        Config {
            port: 3000,
            pximg_base: "http://127.0.0.1:4010/".to_owned(),
            provider_name: "phixiv".to_owned(),
            provider_url: "https://github.com/thelaao/phixiv".to_owned(),
            home_redirect: None,
            user_agent: "test".to_owned(),
            ugoira_enabled: true,
            bot_filtering: false,
            thumbnail_type: None,
            pixiv_cookies: Vec::new(),
        }
    }

    fn test_listing(image_count: usize, description: &str) -> Listing {
        Listing {
            image_proxy_urls: (0..image_count)
                .map(|index| format!("https://example.test/i/img_{index}.jpg"))
                .collect(),
            title: "Test title".to_owned(),
            ai_generated: false,
            description: description.to_owned(),
            tag_string: "#tag".to_owned(),
            url: "https://www.pixiv.net/en/artworks/1".to_owned(),
            author_name: "Author".to_owned(),
            author_id: "123".to_owned(),
            profile_image_url: None,
            create_date: Utc::now(),
            language: "en".to_owned(),
            tl: false,
            clean_illust_id: "1".to_owned(),
            is_ugoira: false,
        }
    }

    fn extract_component_payload(html: &str) -> (String, serde_json::Value) {
        let marker = r#"<script id="discord:component-embed" type="application/json">"#;
        let start = html.find(marker).unwrap() + marker.len();
        let end = html[start..].find("</script>").unwrap() + start;
        let raw = html[start..end].to_owned();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        (raw, value)
    }

    #[test]
    fn component_embed_caps_gallery_at_ten_items() {
        let listing = test_listing(13, "desc");
        let indices: Vec<usize> = (0..13).collect();
        let config = test_config();

        let html = render_component_html(&listing, &indices, "localhost:3000", &config);
        let (raw, json) = extract_component_payload(&html);
        assert!(raw.len() <= 3000);
        let comps = json["component"]["components"].as_array().unwrap();
        assert_eq!(comps[2]["type"], 12);
        assert_eq!(comps[2]["items"].as_array().unwrap().len(), 10);
        assert_eq!(html.matches(r#"property="og:image""#).count(), 10);
        assert!(!html.contains("Page 1/"));
        assert!(!html.contains("add /p"));
    }

    #[test]
    fn template_values_are_not_reinterpreted_as_placeholders() {
        let mut listing = test_listing(
            5,
            "desc {{ title }} {{ url }} {{ image_proxy_url }} {{ og_images }} {{ component_json }}",
        );
        listing.title = "Title {{ site_name }}".to_owned();
        listing.author_name = "Author {{ author_id }}".to_owned();

        let standard = render_html(&listing, Some(1), None, "localhost:3000", &test_config());
        assert!(standard.contains(
            "content=\"desc {{ title }} {{ url }} {{ image_proxy_url }} {{ og_images }} {{ component_json }}"
        ));
        assert!(standard.contains("<title>Title {{ site_name }}</title>"));

        let component = render_component_html(&listing, &[0, 1], "localhost:3000", &test_config());
        let description_line = component
            .lines()
            .find(|line| line.contains(r#"property="og:description""#))
            .unwrap();
        assert!(description_line.contains(
            "{{ title }} {{ url }} {{ image_proxy_url }} {{ og_images }} {{ component_json }}"
        ));
        assert_eq!(description_line.matches("<meta").count(), 1);
        assert!(!description_line.contains("https://example.test/i/img_0.jpg"));
    }

    #[test]
    fn component_embed_uses_ugoira_template() {
        let mut listing = test_listing(2, "desc");
        listing.is_ugoira = true;
        listing.image_proxy_urls = vec![
            "https://example.test/i/ugoira/1.mp4".to_owned(),
            "https://example.test/i/img_1.jpg".to_owned(),
        ];

        let html = render_component_html(&listing, &[0, 1], "localhost:3000", &test_config());
        assert!(html.contains(
            r#"<meta property="og:video" content="https://example.test/i/ugoira/1.mp4" />"#
        ));
        assert!(!html.contains("discord:component-embed"));
        assert!(
            !html.contains(r#"property="og:image" content="https://example.test/i/ugoira/1.mp4""#)
        );
    }

    #[test]
    fn component_embed_header_links_title_and_author() {
        let listing = test_listing(5, "desc");
        let indices: Vec<usize> = (0..5).collect();
        let html = render_component_html(&listing, &indices, "localhost:3000", &test_config());
        let (_, json) = extract_component_payload(&html);
        let header = json["component"]["components"][0]["content"]
            .as_str()
            .unwrap();
        assert_eq!(
            header,
            "**[Test title](https://www.pixiv.net/en/artworks/1)**\nby [Author](https://www.pixiv.net/users/123)"
        );
    }

    #[test]
    fn component_embed_footer_links_provider() {
        let listing = test_listing(2, "desc");
        let html = render_component_html(&listing, &[0, 1], "localhost:3000", &test_config());
        let (_, json) = extract_component_payload(&html);
        let comps = json["component"]["components"].as_array().unwrap();
        let footer = comps.last().unwrap()["content"].as_str().unwrap();
        assert_eq!(footer, "-# [phixiv](https://github.com/thelaao/phixiv)");
    }

    #[test]
    fn component_embed_stays_under_discord_payload_limit_and_escapes_html() {
        let listing = test_listing(10, &"long description ".repeat(500));
        let indices: Vec<usize> = (0..10).collect();
        let html = render_component_html(&listing, &indices, "localhost:3000", &test_config());
        let (raw, json) = extract_component_payload(&html);
        assert!(raw.len() <= 3000);
        assert_eq!(json["component"]["type"], 17);
        let comps = json["component"]["components"].as_array().unwrap();
        assert!(comps.iter().any(|c| c["type"] == 12));
        assert_eq!(comps.len(), 4);
        assert!(comps[1]["content"].as_str().unwrap().len() > 0);
        assert_eq!(
            comps.last().unwrap()["content"],
            "-# [phixiv](https://github.com/thelaao/phixiv)"
        );
        assert!(!raw.contains('<'));
        assert!(!raw.contains('>'));
    }

    #[test]
    fn template_and_component_descriptions_strip_html_tags() {
        let listing = test_listing(
            2,
            r#"<strong>bold</strong><script>evil()</script><a href="/jump.php?javascript%3Aalert(1)">bad</a><a href="https://example.com/">good</a><img src=x onerror=alert(1)>"#,
        );
        let standard = render_html(&listing, Some(0), None, "localhost:3000", &test_config());
        let description_line = standard
            .lines()
            .find(|line| line.contains(r#"property="og:description""#))
            .unwrap();
        assert!(description_line.contains("bold"));
        assert!(description_line.contains("evil()"));
        assert!(description_line.contains("bad"));
        assert!(description_line.contains("good"));
        assert!(!description_line.contains("<strong"));
        assert!(!description_line.contains("<script"));
        assert!(!description_line.contains("<a "));
        assert!(!description_line.contains("<img"));
        assert!(!description_line.contains("javascript:"));

        let component = render_component_html(&listing, &[0, 1], "localhost:3000", &test_config());
        let (_, json) = extract_component_payload(&component);
        let description = json["component"]["components"][1]["content"]
            .as_str()
            .unwrap();
        assert!(description.contains("bold"));
        assert!(!description.contains("<strong"));
        assert!(!description.contains("<script"));
        assert!(!description.contains("javascript:"));
    }
}
