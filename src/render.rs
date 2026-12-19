use crate::activity_id::ActivityId;
use crate::config::Config;
use crate::listing::Listing;
use crate::text::{escape_html, extract_inner_text, percent_encode_component};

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

    let illust_id = listing.clean_illust_id.parse::<u64>().unwrap_or(0) as u32;
    let activity_id = ActivityId::encode(
        &listing.language,
        illust_id,
        idx as u16,
        (idx_end - idx) as u8,
        listing.tl,
    );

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
    let description = description_parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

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
