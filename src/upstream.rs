use reqwest::header::{COOKIE, USER_AGENT};

use crate::error::AppError;
use crate::listing::AjaxResponse;
use crate::state::AppState;

pub async fn fetch_ajax_illust(
    state: &AppState,
    clean_illust_id: &str,
    language: &str,
) -> Result<AjaxResponse, AppError> {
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
    let body = response.bytes().await?.to_vec();

    let cached = crate::state::CachedUpstream { status, body };

    // Cache only successful responses and 404s; other upstream errors are not cached.
    if status == 200 || status == 404 {
        state.cache.set(key, cached.clone());
    }

    replay_cached(cached)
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
