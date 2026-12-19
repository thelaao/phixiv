use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::config::Config;
use crate::error::AppError;
use crate::text::fix_jump_links;

#[derive(Debug, Deserialize)]
pub struct AjaxResponse {
    pub body: AjaxBody,
}

#[derive(Debug, Deserialize)]
pub struct AjaxBody {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub tags: Tags,
    pub urls: Urls,
    #[serde(rename = "userId")]
    pub user_id: String,
    #[serde(rename = "userName")]
    pub user_name: String,
    #[serde(rename = "extraData")]
    pub extra_data: ExtraData,
    #[serde(rename = "illustType", default)]
    pub illust_type: i64,
    #[serde(rename = "createDate")]
    pub create_date: String,
    #[serde(rename = "userIllusts", default)]
    pub user_illusts: Map<String, Value>,
    #[serde(rename = "pageCount", default)]
    pub page_count: usize,
    #[serde(rename = "aiType", default)]
    pub ai_type: i64,
    #[serde(rename = "titleCaptionTranslation", default)]
    pub title_caption_translation: Option<TitleCaptionTranslation>,
    #[serde(default)]
    pub translation: Option<Translation>,
}

#[derive(Debug, Deserialize)]
pub struct Tags {
    #[serde(default)]
    pub tags: Vec<Tag>,
}

#[derive(Debug, Deserialize)]
pub struct Tag {
    pub tag: String,
    #[serde(default)]
    pub translation: Option<HashMap<String, Option<String>>>,
}

#[derive(Debug, Deserialize)]
pub struct Urls {
    #[serde(default)]
    pub regular: Option<String>,
    #[serde(default)]
    pub original: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ExtraData {
    pub meta: ExtraMeta,
}

#[derive(Debug, Deserialize)]
pub struct ExtraMeta {
    pub canonical: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct TitleCaptionTranslation {
    #[serde(rename = "workTitle", default)]
    pub work_title: Option<String>,
    #[serde(rename = "workCaption", default)]
    pub work_caption: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Translation {
    #[serde(default)]
    pub title: Option<TextBlock>,
    #[serde(default)]
    pub caption: Option<TextBlock>,
}

#[derive(Debug, Default, Deserialize)]
pub struct TextBlock {
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Listing {
    pub image_proxy_urls: Vec<String>,
    pub title: String,
    pub ai_generated: bool,
    pub description: String,
    pub tag_string: String,
    pub url: String,
    pub author_name: String,
    pub author_id: String,
    pub profile_image_url: Option<String>,
    pub create_date: DateTime<Utc>,
    pub language: String,
    pub tl: bool,
    pub clean_illust_id: String,
    pub is_ugoira: bool,
}

impl Listing {
    pub fn from_response(
        response: &AjaxResponse,
        clean_illust_id: &str,
        language: &str,
        tl: bool,
        raw_image_index: usize,
        host: &str,
        config: &Config,
    ) -> Result<Self, AppError> {
        let body = &response.body;

        let source_url = body
            .urls
            .regular
            .as_deref()
            .or(body.urls.original.as_deref())
            .ok_or_else(|| AppError::msg("missing image URL"))?;
        let parsed_source =
            url::Url::parse(source_url).map_err(|e| AppError::msg(e.to_string()))?;
        let image_path = parsed_source.path().to_owned();

        let is_ugoira = body.illust_type == 2;

        let image_proxy_urls = if is_ugoira && config.ugoira_enabled {
            vec![
                format!("https://{host}/i/ugoira/{clean_illust_id}.mp4"),
                format!("https://{host}/i{image_path}"),
            ]
        } else {
            (0..body.page_count)
                .map(|page| {
                    let mut path = if page == 0 {
                        image_path.clone()
                    } else {
                        image_path.replace("_p0_", &format!("_p{page}_"))
                    };
                    if let Some(thumbnail_type) = config.thumbnail_type.as_deref() {
                        path = path.replace("img-master", thumbnail_type);
                    }
                    format!("https://{host}/i{path}")
                })
                .collect()
        };

        let tags: Vec<String> = body
            .tags
            .tags
            .iter()
            .map(|tag| {
                let name = tag
                    .translation
                    .as_ref()
                    .and_then(|translations| translations.get(language))
                    .and_then(|value| value.as_deref())
                    .unwrap_or(tag.tag.as_str());
                format!("#{name}")
            })
            .collect();
        let tag_string = tags.join(", ");

        let translation_title = body
            .translation
            .as_ref()
            .and_then(|translation| translation.title.as_ref())
            .and_then(|block| block.text.as_deref());
        let work_title = body
            .title_caption_translation
            .as_ref()
            .and_then(|translation| translation.work_title.as_deref());
        let title = if tl {
            translation_title
                .or(work_title)
                .unwrap_or(body.title.as_str())
                .to_owned()
        } else if language == "en" {
            work_title.unwrap_or(body.title.as_str()).to_owned()
        } else {
            body.title.clone()
        };

        let translation_caption = body
            .translation
            .as_ref()
            .and_then(|translation| translation.caption.as_ref())
            .and_then(|block| block.text.as_deref());
        let work_caption = body
            .title_caption_translation
            .as_ref()
            .and_then(|translation| translation.work_caption.as_deref());
        let raw_description = if tl {
            translation_caption
                .or(work_caption)
                .unwrap_or(body.description.as_str())
        } else if language == "en" {
            work_caption.unwrap_or(body.description.as_str())
        } else {
            body.description.as_str()
        };
        let description = fix_jump_links(raw_description);

        let mut url = body.extra_data.meta.canonical.clone();
        if raw_image_index != 0 {
            url.push('#');
            url.push_str(&raw_image_index.to_string());
        }

        let mut profile_image_url = None;
        for value in body.user_illusts.values() {
            let Some(profile_url) = value.get("profileImageUrl").and_then(Value::as_str) else {
                continue;
            };
            profile_image_url = url::Url::parse(profile_url)
                .ok()
                .map(|parsed| format!("https://{host}/i{}", parsed.path()));
            break;
        }

        let create_date = DateTime::parse_from_rfc3339(&body.create_date)
            .map_err(|e| AppError::msg(e.to_string()))?
            .with_timezone(&Utc);

        Ok(Self {
            image_proxy_urls,
            title,
            ai_generated: body.ai_type == 2,
            description,
            tag_string,
            url,
            author_name: body.user_name.clone(),
            author_id: body.user_id.clone(),
            profile_image_url,
            create_date,
            language: language.to_owned(),
            tl,
            clean_illust_id: clean_illust_id.to_owned(),
            is_ugoira,
        })
    }
}
