use serde_json::{json, Value};

use crate::activity_id::ActivityId;
use crate::config::{Config, MAX_EMBED_ACTIVITY};
use crate::listing::Listing;
use crate::text::{escape_html, extract_inner_text, percent_encode_component};

const COMPONENT_EMBED_MAX_BYTES: usize = 3000;
const COMPONENT_GALLERY_PAGE_SIZE: usize = 10;
const COMPONENT_ACCENT_COLOR: u32 = 0x0096FA;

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

    let template = if listing.is_ugoira {
        include_str!("../templates/ugoira.html")
    } else {
        include_str!("../templates/artwork.html")
    };

    template
        .replace(
            "{{ author_name|urlencode_strict }}",
            &percent_encode_component(&listing.author_name),
        )
        .replace("{{ title }}", &escape_html(&listing.title))
        .replace("{{ site_name }}", &escape_html(&config.provider_name))
        .replace("{{ author_name }}", &escape_html(&listing.author_name))
        .replace("{{ description }}", &escape_html(&description))
        .replace("{{ url }}", &escape_html(&listing.url))
        .replace("{{ image_proxy_url }}", &escape_html(&image_proxy_url))
        .replace("{{ alt_text }}", &escape_html(&listing.tag_string))
        .replace("{{ host }}", &escape_html(host))
        .replace("{{ author_id }}", &escape_html(&listing.author_id))
        .replace("{{ activity_id }}", &activity_id.to_string())
}

pub fn render_component_html(
    listing: &Listing,
    selected_indices: &[usize],
    requested_page: usize,
    host: &str,
    config: &Config,
) -> String {
    let total_pages = selected_indices
        .len()
        .div_ceil(COMPONENT_GALLERY_PAGE_SIZE)
        .max(1);
    let page = requested_page.clamp(1, total_pages);
    let page_start = (page - 1) * COMPONENT_GALLERY_PAGE_SIZE;
    let page_end = (page_start + COMPONENT_GALLERY_PAGE_SIZE).min(selected_indices.len());
    let page_indices = if page_start < selected_indices.len() {
        &selected_indices[page_start..page_end]
    } else {
        &[][..]
    };

    let description = build_description(listing, host);

    let page_image_urls: Vec<String> = page_indices
        .iter()
        .filter_map(|&index| listing.image_proxy_urls.get(index).cloned())
        .collect();

    let component_json = build_component_json(
        listing,
        &page_image_urls,
        page,
        total_pages,
        &description,
        config,
    );

    let og_images = selected_indices
        .iter()
        .filter_map(|&index| listing.image_proxy_urls.get(index))
        .map(|url| {
            format!(
                r#"    <meta property="og:image" content="{}" />"#,
                escape_html(url)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let image_proxy_url = page_image_urls
        .first()
        .or_else(|| {
            selected_indices
                .first()
                .and_then(|&index| listing.image_proxy_urls.get(index))
        })
        .cloned()
        .unwrap_or_default();

    let first_index = selected_indices.first().copied().unwrap_or(0);
    let last_index = selected_indices.last().copied().unwrap_or(first_index);
    let activity_id = activity_id_for(listing, first_index, last_index);

    let template = include_str!("../templates/component.html");

    template
        .replace(
            "{{ author_name|urlencode_strict }}",
            &percent_encode_component(&listing.author_name),
        )
        .replace("{{ title }}", &escape_html(&listing.title))
        .replace("{{ site_name }}", &escape_html(&config.provider_name))
        .replace("{{ author_name }}", &escape_html(&listing.author_name))
        .replace("{{ description }}", &escape_html(&description))
        .replace("{{ url }}", &escape_html(&listing.url))
        .replace("{{ image_proxy_url }}", &escape_html(&image_proxy_url))
        .replace("{{ alt_text }}", &escape_html(&listing.tag_string))
        .replace("{{ host }}", &escape_html(host))
        .replace("{{ author_id }}", &escape_html(&listing.author_id))
        .replace("{{ activity_id }}", &activity_id.to_string())
        .replace("{{ og_images }}", &og_images)
        .replace("{{ component_json }}", &component_json)
}

fn build_component_json(
    listing: &Listing,
    page_image_urls: &[String],
    page: usize,
    total_pages: usize,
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
            "{} by [{}](https://www.pixiv.net/users/{})",
            title_link,
            escape_markdown_link_text(&listing.author_name),
            listing.author_id
        )
    };
    let footer = format!("-# {}", config.provider_name);
    let page_text = if total_pages > 1 {
        let other_page = if page < total_pages {
            page + 1
        } else {
            page.saturating_sub(1).max(1)
        };
        Some(format!(
            "-# Page {}/{} - add /p{} to the link to see others",
            page, total_pages, other_page
        ))
    } else {
        None
    };

    let mut items: Vec<Value> = page_image_urls
        .iter()
        .map(|url| json!({ "media": { "url": url } }))
        .collect();

    let serialize = |items: &[Value], description: Option<&str>, footer: Option<&str>| {
        serialize_component_payload(&header, description, items, page_text.as_deref(), footer)
    };

    let description = Some(description);
    let full = serialize(&items, description, Some(&footer));
    if full.len() <= COMPONENT_EMBED_MAX_BYTES {
        return full;
    }

    let without_footer = serialize(&items, description, None);
    if without_footer.len() <= COMPONENT_EMBED_MAX_BYTES {
        return without_footer;
    }

    let without_description = serialize(&items, None, Some(&footer));
    if without_description.len() <= COMPONENT_EMBED_MAX_BYTES {
        return without_description;
    }

    let minimal = serialize(&items, None, None);
    if minimal.len() <= COMPONENT_EMBED_MAX_BYTES {
        return minimal;
    }

    while items.len() > 1 {
        items.pop();
        let truncated = serialize(&items, None, None);
        if truncated.len() <= COMPONENT_EMBED_MAX_BYTES {
            return truncated;
        }
    }

    serialize(&items, None, None)
}

fn serialize_component_payload(
    header: &str,
    description: Option<&str>,
    items: &[Value],
    page_text: Option<&str>,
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
    if let Some(page_text) = page_text {
        components.push(json!({ "type": 10, "content": page_text }));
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
            provider_url: "https://github.com/HazelTheWitch/phixiv".to_owned(),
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
    fn component_embed_paginates_gallery_by_ten() {
        let listing = test_listing(13, "desc");
        let indices: Vec<usize> = (0..13).collect();
        let config = test_config();

        let page1 = render_component_html(&listing, &indices, 1, "localhost:3000", &config);
        let (raw1, json1) = extract_component_payload(&page1);
        assert!(raw1.len() <= 3000);
        let comps1 = json1["component"]["components"].as_array().unwrap();
        assert_eq!(comps1[2]["type"], 12);
        assert_eq!(comps1[2]["items"].as_array().unwrap().len(), 10);
        assert!(page1.contains("Page 1/2 - add /p2"));

        let page2 = render_component_html(&listing, &indices, 2, "localhost:3000", &config);
        let (raw2, json2) = extract_component_payload(&page2);
        assert!(raw2.len() <= 3000);
        let comps2 = json2["component"]["components"].as_array().unwrap();
        assert_eq!(comps2[2]["items"].as_array().unwrap().len(), 3);
        assert!(page2.contains("Page 2/2 - add /p1"));
    }

    #[test]
    fn component_embed_header_links_title_and_author() {
        let listing = test_listing(5, "desc");
        let indices: Vec<usize> = (0..5).collect();
        let html = render_component_html(&listing, &indices, 1, "localhost:3000", &test_config());
        let (_, json) = extract_component_payload(&html);
        let header = json["component"]["components"][0]["content"]
            .as_str()
            .unwrap();
        assert_eq!(
            header,
            "**[Test title](https://www.pixiv.net/en/artworks/1)** by [Author](https://www.pixiv.net/users/123)"
        );
    }

    #[test]
    fn component_embed_stays_under_discord_payload_limit_and_escapes_html() {
        let listing = test_listing(10, &"long description ".repeat(500));
        let indices: Vec<usize> = (0..10).collect();
        let html = render_component_html(&listing, &indices, 1, "localhost:3000", &test_config());
        let (raw, json) = extract_component_payload(&html);
        assert!(raw.len() <= 3000);
        assert_eq!(json["component"]["type"], 17);
        let comps = json["component"]["components"].as_array().unwrap();
        assert!(comps.iter().any(|c| c["type"] == 12));
        assert!(!raw.contains('<'));
        assert!(!raw.contains('>'));
    }
}
