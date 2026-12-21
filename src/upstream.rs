use reqwest::header::{COOKIE, USER_AGENT};

use crate::activity_id::normalize_language;
use crate::error::AppError;
use crate::listing::AjaxResponse;
use crate::state::AppState;

pub const MAX_AJAX_RESPONSE_BYTES: usize = 1024 * 1024;

pub async fn fetch_ajax_illust(
    state: &AppState,
    clean_illust_id: &str,
    language: &str,
) -> Result<AjaxResponse, AppError> {
    let language = normalize_language(language);
    let key = (clean_illust_id.to_owned(), language.to_owned());

    if let Some(cached) = state.cache.get(&key) {
        return replay_cached(cached);
    }

    let url = format!(
        "https://www.pixiv.net/ajax/illust/{}?lang={}",
        clean_illust_id, language
    );

    let mut request = state
        .client
        .get(&url)
        .header(USER_AGENT, &state.config.user_agent);

    if let Some(cookie) = state.pick_pixiv_cookie() {
        request = request.header(COOKIE, format!("PHPSESSID={cookie}"));
    }

    let response = request.send().await?;
    let status = response.status().as_u16();
    let body = read_limited_body(response, MAX_AJAX_RESPONSE_BYTES).await?;

    if status == 200 {
        let parsed = serde_json::from_slice(&body).map_err(AppError::from)?;
        // Only validated successful responses are cached.
        state
            .cache
            .set(key, crate::state::CachedUpstream { status, body });
        return Ok(parsed);
    }

    Err(AppError::Upstream { status, body })
}

async fn read_limited_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, AppError> {
    if let Some(content_length) = response.content_length() {
        if content_length > limit as u64 {
            return Err(AppError::msg("upstream response body exceeds size limit"));
        }
    }

    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(AppError::msg("upstream response body exceeds size limit"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn replay_cached(cached: crate::state::CachedUpstream) -> Result<AjaxResponse, AppError> {
    if cached.status != 200 {
        return Err(AppError::Upstream {
            status: cached.status,
            body: cached.body,
        });
    }

    serde_json::from_slice(&cached.body).map_err(AppError::from)
}
