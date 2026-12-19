use serde_json::{json, Value};

use crate::activity_id::ActivityId;
use crate::config::MAX_EMBED_ACTIVITY;
use crate::listing::Listing;

pub fn build_activity(listing: &Listing, activity: ActivityId, host: &str) -> Value {
    let len = listing.image_proxy_urls.len();
    let last_index = len.saturating_sub(1);
    let index = (activity.index as usize).min(last_index);
    let max_offset = MAX_EMBED_ACTIVITY.saturating_sub(1);
    let offset_end = (activity.offset_end as usize).min(max_offset);
    let index_end = index.saturating_add(offset_end).min(last_index);

    let attachments: Vec<Value> = if len == 0 {
        Vec::new()
    } else {
        (index..=index_end)
            .map(|i| {
                let url = listing.image_proxy_urls[i].clone();
                let is_video = url.contains("ugoira");
                let (attachment_type, preview_url) = if is_video {
                    (
                        "video",
                        listing
                            .image_proxy_urls
                            .get(1)
                            .cloned()
                            .unwrap_or_else(|| url.clone()),
                    )
                } else {
                    ("image", url.clone())
                };

                json!({
                    "id": listing.clean_illust_id,
                    "type": attachment_type,
                    "url": url,
                    "preview_url": preview_url,
                    "remote_url": null,
                    "preview_remote_url": null,
                    "text_url": null,
                    "description": "",
                    "meta": {}
                })
            })
            .collect()
    };

    let created_at = listing
        .create_date
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string();

    let mut parts = vec![
        format!(
            r#"<strong><a href="{}">{}</a></strong>"#,
            listing.url, listing.title
        ),
        format!(
            r#"by <a href="https://www.pixiv.net/users/{}">{}</a>"#,
            listing.author_id, listing.author_name
        ),
    ];
    if listing.ai_generated {
        parts.push("<strong>AI Generated</strong><br />".to_owned());
    } else {
        parts.push(String::new());
    }
    if host.starts_with("c.") {
        parts.push(String::new());
    } else {
        parts.push(listing.description.clone());
    }
    parts.push(listing.tag_string.clone());

    let content = parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("<br />");

    json!({
        "id": listing.clean_illust_id,
        "url": listing.url,
        "uri": listing.url,
        "created_at": created_at,
        "edited_at": null,
        "reblog": null,
        "language": "en",
        "content": content,
        "spoiler_text": "",
        "visibility": "public",
        "application": {
            "name": "Pixiv",
            "website": null
        },
        "media_attachments": attachments,
        "account": {
            "id": listing.author_id,
            "display_name": listing.author_name,
            "username": "",
            "acct": "",
            "url": listing.url,
            "uri": listing.url,
            "created_at": created_at,
            "locked": false,
            "bot": false,
            "discoverable": true,
            "indexable": false,
            "group": false,
            "avatar": listing.profile_image_url,
            "avatar_static": listing.profile_image_url,
            "header": null,
            "header_static": null,
            "followers_count": 0,
            "following_count": 0,
            "statuses_count": 0,
            "hide_collections": false,
            "noindex": false,
            "emojis": [],
            "roles": [],
            "fields": []
        },
        "mentions": [],
        "tags": [],
        "emojis": [],
        "card": null,
        "poll": null
    })
}
