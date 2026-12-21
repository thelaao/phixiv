use serde_json::{json, Value};

use crate::activity_id::ActivityId;
use crate::config::MAX_EMBED_ACTIVITY;
use crate::listing::Listing;
use crate::text::{escape_html, sanitize_html};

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
            escape_html(&listing.url),
            escape_html(&listing.title)
        ),
        format!(
            r#"by <a href="https://www.pixiv.net/users/{}">{}</a>"#,
            escape_html(&listing.author_id),
            escape_html(&listing.author_name)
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
        parts.push(sanitize_html(&listing.description));
    }
    parts.push(escape_html(&listing.tag_string));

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity_id::ActivityId;
    use chrono::Utc;

    #[test]
    fn activity_content_escapes_metadata_and_sanitizes_description() {
        let listing = Listing {
            image_proxy_urls: vec!["https://example.test/i/img_0.jpg".to_owned()],
            title: r#""><script>alert(1)</script>"#.to_owned(),
            ai_generated: false,
            description: r#"<strong>ok</strong><script>evil()</script><a href="/jump.php?javascript%3Aalert(1)">bad</a><a href="https://example.com/" target="_blank">good</a>"#.to_owned(),
            tag_string: r#"#<img src=x onerror=alert(1)>"#.to_owned(),
            url: r#"https://www.pixiv.net/en/artworks/1" onclick="alert(1)"#.to_owned(),
            author_name: r#"A & <b>B</b>"#.to_owned(),
            author_id: r#"12" onmouseover="alert(1)"#.to_owned(),
            profile_image_url: None,
            create_date: Utc::now(),
            language: "en".to_owned(),
            tl: false,
            clean_illust_id: "1".to_owned(),
            is_ugoira: false,
        };
        let activity = ActivityId {
            offset_end: 0,
            tl: false,
            language_id: 1,
            illust_id: 1,
            index: 0,
        };

        let body = build_activity(&listing, activity, "localhost:3000");
        let content = body["content"].as_str().unwrap();
        assert!(!content.contains("<script"));
        assert!(!content.contains("javascript:"));
        assert!(!content.contains(r#"" onclick=""#));
        assert!(!content.contains(r#"" onmouseover=""#));
        assert!(content.contains("&quot; onclick=&quot;"));
        assert!(content.contains("&quot; onmouseover=&quot;"));
        assert!(content.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(content.contains("evil()"));
        assert!(content.contains("bad"));
        assert!(content.contains("<strong>ok</strong>"));
        assert!(content.contains(r#"<a href="https://example.com/">good</a>"#));
        assert!(!content.contains("target="));
        assert!(content.contains("&amp;"));
        assert!(content.contains("&lt;img"));
    }
}
