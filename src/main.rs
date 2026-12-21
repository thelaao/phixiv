mod activity;
mod activity_id;
mod config;
mod error;
mod extractors;
mod listing;
mod render;
mod state;
mod text;
mod upstream;

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{OriginalUri, Path, Query, Request, State},
    http::{
        header::{CACHE_CONTROL, LOCATION, USER_AGENT},
        HeaderValue, StatusCode,
    },
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router, ServiceExt,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::ServiceBuilder;
use tower_http::{
    normalize_path::NormalizePathLayer,
    trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer},
};
use tracing::Level;
use tracing_subscriber::EnvFilter;
use url::Url;

use crate::activity::build_activity;
use crate::activity_id::{normalize_language, ActivityId, DEFAULT_LANGUAGE};
use crate::config::{Config, MAX_EMBED_ACTIVITY};
use crate::error::AppError;
use crate::extractors::{Host, UserAgent};
use crate::listing::Listing;
use crate::render::{render_component_html, render_html};
use crate::state::AppState;
use crate::text::percent_encode_component;
use crate::upstream::fetch_ajax_illust;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    dotenvy::dotenv().ok();

    let env_filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(env_filter).init();

    let config = Config::from_env();
    let port = config.port;
    let state = Arc::new(AppState::new(config));

    let app = Router::new()
        .route("/health", get(health))
        .route("/e", get(oembed_handler))
        .route("/api/info", get(api_info_handler))
        .route("/api/v1/statuses/{id}", get(activity_status_handler))
        .route("/artworks/{id}", get(artwork_handler))
        .route("/artworks/{id}/{image_index}", get(artwork_handler))
        .route("/{language}/artworks/{id}", get(artwork_handler))
        .route(
            "/{language}/artworks/{id}/{image_index}",
            get(artwork_handler),
        )
        .route("/i/{id}", get(artwork_handler))
        .route("/i/{path_first}/{*path_rest}", get(proxy_handler))
        .route("/member_illust.php", get(member_illust_handler))
        .fallback(redirect_fallback)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state);

    // Normalize paths before routing so trailing slashes still match routes.
    let app = ServiceBuilder::new()
        .layer(NormalizePathLayer::trim_trailing_slash())
        .service(app);

    let listener = match TcpListener::bind(format!("[::]:{port}")).await {
        Ok(listener) => listener,
        Err(_) => TcpListener::bind(format!("0.0.0.0:{port}")).await?,
    };

    axum::serve(listener, ServiceExt::<Request>::into_make_service(app))
        .with_graceful_shutdown(shutdown_signal())
        .await
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

async fn health() -> Json<Value> {
    Json(json!({ "health": "UP" }))
}

#[derive(Debug, Deserialize)]
struct EmbedRequest {
    #[serde(rename = "n")]
    author_name: String,
    #[serde(rename = "i")]
    author_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct EmbedResponse {
    version: &'static str,
    #[serde(rename = "type")]
    embed_type: &'static str,
    author_name: String,
    author_url: String,
    provider_name: String,
    provider_url: String,
}

async fn oembed_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<EmbedRequest>,
) -> Json<EmbedResponse> {
    let author_url = match query.author_id {
        Some(author_id) => format!(
            "https://www.pixiv.net/users/{}",
            percent_encode_component(&author_id)
        ),
        None => "https://www.pixiv.net/".to_owned(),
    };

    Json(EmbedResponse {
        version: "1.0",
        embed_type: "rich",
        author_name: query.author_name,
        author_url,
        provider_name: state.config.provider_name.clone(),
        provider_url: state.config.provider_url.clone(),
    })
}

#[derive(Debug, Deserialize)]
struct InfoQuery {
    id: String,
    language: Option<String>,
}

#[derive(Debug, Serialize)]
struct InfoResponse {
    message: String,
}

async fn api_info_handler(Query(query): Query<InfoQuery>) -> Json<InfoResponse> {
    let language = normalize_language(query.language.as_deref().unwrap_or(DEFAULT_LANGUAGE));
    let message = format!(
        "The phixiv API is no longer available, you can call the Pixiv API directly, it has the same information. Example: https://www.pixiv.net/ajax/illust/{}?lang={}",
        query.id, language
    );
    Json(InfoResponse { message })
}

#[derive(Debug, Default, Deserialize)]
struct ArtworkQuery {
    page: Option<String>,
    tl: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ArtworkPath {
    #[serde(default)]
    language: Option<String>,
    id: String,
    #[serde(default)]
    image_index: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MemberIllustParams {
    illust_id: String,
}

const MAX_INDEX_LIST_TOKENS: usize = 10;
const MAX_ARTWORK_ID_LEN: usize = 20;

fn validate_artwork_id(id: &str) -> Result<String, AppError> {
    let digits_end = id
        .bytes()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(id.len());
    let clean_id = &id[..digits_end];
    if clean_id.is_empty()
        || clean_id.len() > MAX_ARTWORK_ID_LEN
        || clean_id.bytes().all(|byte| byte == b'0')
    {
        return Err(AppError::msg("invalid artwork id"));
    }
    Ok(clean_id.to_owned())
}

/// Extract the first requested image index for redirect fragments, e.g.
/// `1,3,2` -> `1`, `1-4` -> `1`.
fn first_image_index(value: &str) -> Option<usize> {
    let token = value.split(',').next()?.trim();
    parse_image_index(token).ok().map(|(start, _)| start)
}

fn parse_image_index_prefix(input: &str) -> Result<(usize, Option<usize>, usize), AppError> {
    let bytes = input.as_bytes();
    let mut cursor = 0usize;
    while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
        cursor += 1;
    }
    if cursor == 0 {
        return Err(AppError::msg("invalid image index"));
    }
    let start = input[..cursor].parse::<usize>()?;

    let mut end = None;
    if cursor + 1 < bytes.len() && bytes[cursor] == b'-' && bytes[cursor + 1].is_ascii_digit() {
        let end_start = cursor + 1;
        cursor = end_start;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        end = Some(input[end_start..cursor].parse::<usize>()?);
    }
    Ok((start, end, cursor))
}

fn parse_image_index(input: &str) -> Result<(usize, Option<usize>), AppError> {
    let (start, end, _) = parse_image_index_prefix(input)?;
    Ok((start, end))
}

struct ParsedImageIndex {
    raw_start: usize,
    raw_end: Option<usize>,
    list_tokens: Option<Vec<(usize, Option<usize>)>>,
    force_component: bool,
    requested_count: usize,
}

impl ParsedImageIndex {
    fn default_single() -> Self {
        Self {
            raw_start: 0,
            raw_end: None,
            list_tokens: None,
            force_component: false,
            requested_count: 1,
        }
    }

    fn parse(input: &str) -> Self {
        if input.contains(',') {
            let mut list_tokens = Vec::new();
            let mut requested_count = 0usize;
            let mut first_start = None;
            for token in input.split(',') {
                if list_tokens.len() >= MAX_INDEX_LIST_TOKENS {
                    break;
                }
                let token = token.trim();
                if token.is_empty() {
                    break;
                }
                let Ok((start, end, consumed)) = parse_image_index_prefix(token) else {
                    break;
                };
                if first_start.is_none() {
                    first_start = Some(start);
                }
                let count = match end {
                    Some(end) if end >= start => end.saturating_sub(start).saturating_add(1),
                    _ => 1,
                };
                requested_count = requested_count.saturating_add(count);
                list_tokens.push((start, end));
                if consumed != token.len() {
                    break;
                }
            }
            if list_tokens.is_empty() {
                return Self::default_single();
            }
            Self {
                raw_start: first_start.unwrap_or(0),
                raw_end: None,
                list_tokens: Some(list_tokens),
                force_component: true,
                requested_count,
            }
        } else {
            let Ok((start, end)) = parse_image_index(input) else {
                return Self::default_single();
            };
            let requested_count = match end {
                Some(end) if end >= start => end.saturating_sub(start).saturating_add(1),
                _ => 1,
            };
            Self {
                raw_start: start,
                raw_end: end,
                list_tokens: None,
                force_component: false,
                requested_count,
            }
        }
    }

    fn uses_component_embed(&self) -> bool {
        self.force_component || self.requested_count > MAX_EMBED_ACTIVITY
    }

    fn resolve_selected_indices(&self, len: usize) -> Vec<usize> {
        if len == 0 {
            return Vec::new();
        }
        let last = len - 1;
        let mut indices = Vec::new();
        let mut push_unique = |index: usize| {
            if !indices.contains(&index) {
                indices.push(index);
            }
        };

        if let Some(tokens) = &self.list_tokens {
            for &(start, end) in tokens {
                match end {
                    Some(end) if end >= start => {
                        if start > len {
                            push_unique(last);
                        } else {
                            let upper = end.min(len);
                            let mut value = start;
                            loop {
                                push_unique(value.saturating_sub(1).min(last));
                                if value >= upper || value == usize::MAX {
                                    break;
                                }
                                value += 1;
                            }
                        }
                    }
                    _ => push_unique(start.saturating_sub(1).min(last)),
                }
            }
        } else {
            let start_index = self.raw_start.saturating_sub(1).min(last);
            let raw_end = self.raw_end.unwrap_or(0);
            let end_index = raw_end.saturating_sub(1).min(last).max(start_index);
            for index in start_index..=end_index {
                push_unique(index);
            }
        }

        indices
    }
}

fn temporary_redirect(location: &str) -> Response {
    Response::builder()
        .status(StatusCode::TEMPORARY_REDIRECT)
        .header(LOCATION, location)
        .body(Body::empty())
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn html_response(html: String) -> Response {
    let mut response = Html(html).into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

async fn artwork_handler(
    State(state): State<Arc<AppState>>,
    Path(path): Path<ArtworkPath>,
    Query(query): Query<ArtworkQuery>,
    Host(host): Host,
    UserAgent(user_agent): UserAgent,
) -> Result<Response, AppError> {
    artwork_embed(
        &state,
        &host,
        &user_agent,
        path.language,
        path.id,
        path.image_index,
        query.page,
        query.tl.is_some(),
    )
    .await
}

async fn artwork_embed(
    state: &AppState,
    host: &str,
    user_agent: &str,
    language: Option<String>,
    id: String,
    path_image_index: Option<String>,
    page: Option<String>,
    tl: bool,
) -> Result<Response, AppError> {
    let requested_language = language.as_deref().map(normalize_language);
    if state.config.bot_filtering {
        let bots = isbot::Bots::default();
        if !bots.is_bot(user_agent) {
            let prefix = requested_language
                .map(|language| format!("/{language}"))
                .unwrap_or_default();
            let mut location = format!("https://www.pixiv.net{prefix}/artworks/{id}");
            if let Some(raw_index) = path_image_index.as_deref().and_then(first_image_index) {
                location.push('#');
                location.push_str(&raw_index.to_string());
            }
            return Ok(temporary_redirect(&location));
        }
    }

    let raw_index_string = page.or(path_image_index);
    let language = requested_language.unwrap_or(DEFAULT_LANGUAGE);
    let parsed_index = match raw_index_string.as_deref() {
        Some(value) => ParsedImageIndex::parse(value),
        None => ParsedImageIndex::default_single(),
    };

    let clean_id = validate_artwork_id(&id)?;
    let response = fetch_ajax_illust(state, &clean_id, language).await?;
    let listing = Listing::from_response(
        &response,
        &clean_id,
        language,
        tl,
        parsed_index.raw_start,
        host,
        &state.config,
    )?;

    if parsed_index.uses_component_embed() && !listing.is_ugoira {
        let selected_indices =
            parsed_index.resolve_selected_indices(listing.image_proxy_urls.len());
        let html = render_component_html(&listing, &selected_indices, host, &state.config);
        return Ok(html_response(html));
    }

    let html = render_html(
        &listing,
        Some(parsed_index.raw_start),
        parsed_index.raw_end,
        host,
        &state.config,
    );
    Ok(html_response(html))
}

async fn member_illust_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<MemberIllustParams>,
    Host(host): Host,
    UserAgent(user_agent): UserAgent,
) -> Result<Response, AppError> {
    artwork_embed(
        &state,
        &host,
        &user_agent,
        None,
        params.illust_id,
        None,
        None,
        false,
    )
    .await
}

async fn activity_status_handler(
    State(state): State<Arc<AppState>>,
    Path(raw_id): Path<String>,
    Host(host): Host,
) -> Result<Response, AppError> {
    let numeric_id: u64 = raw_id.parse()?;
    let activity = ActivityId::decode(numeric_id);
    let language = activity.language();
    let clean_id = activity.illust_id.to_string();

    let response = fetch_ajax_illust(&state, &clean_id, language).await?;
    let listing = Listing::from_response(
        &response,
        &clean_id,
        language,
        activity.tl,
        activity.index as usize,
        &host,
        &state.config,
    )?;
    let body = build_activity(&listing, activity, &host);
    Ok(Json(body).into_response())
}

fn validate_proxy_path_component(component: &str) -> Result<(), AppError> {
    if component.is_empty()
        || component == "."
        || component == ".."
        || component
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | '?' | '#'))
    {
        return Err(AppError::msg("invalid proxy path"));
    }
    Ok(())
}

fn build_proxy_url(pximg_base: &str, path_first: &str, path_rest: &str) -> Result<Url, AppError> {
    validate_proxy_path_component(path_first)?;

    let path_rest = path_rest.strip_prefix('/').unwrap_or(path_rest);
    if path_rest.is_empty() {
        return Err(AppError::msg("invalid proxy path"));
    }
    let rest_segments = path_rest.split('/').collect::<Vec<_>>();
    for segment in &rest_segments {
        validate_proxy_path_component(segment)?;
    }

    let mut url = Url::parse(pximg_base).map_err(|error| AppError::msg(error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(AppError::msg("invalid PXIMG_BASE"));
    }
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| AppError::msg("invalid PXIMG_BASE"))?;
        segments.pop_if_empty();
        segments.push(path_first);
        for segment in rest_segments {
            segments.push(segment);
        }
    }
    Ok(url)
}

async fn proxy_handler(
    State(state): State<Arc<AppState>>,
    Path((path_first, path_rest)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let url = build_proxy_url(&state.config.pximg_base, &path_first, &path_rest)?;
    let response = state
        .client
        .get(url)
        .header("App-Os", "iOS")
        .header("App-Os-Version", "14.6")
        .header(USER_AGENT, "PixivIOSApp/7.13.3 (iOS 14.6; iPhone13,2)")
        .header("Referer", "https://www.pixiv.net/")
        .send()
        .await?;

    let status = StatusCode::from_u16(response.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);

    let body_stream = futures_util::stream::unfold(Some(response), |state| async move {
        let mut response = state?;
        match response.chunk().await {
            Ok(Some(chunk)) => Some((Ok(chunk), Some(response))),
            Ok(None) => None,
            Err(error) => Some((Err(error), None)),
        }
    });

    Response::builder()
        .status(status)
        .header(CACHE_CONTROL, "public, max-age=86400")
        .body(Body::from_stream(body_stream))
        .map_err(|error| AppError::msg(error.to_string()))
}

async fn redirect_fallback(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path_and_query = uri
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("/");
    if uri.path() == "/" {
        let target = state
            .config
            .home_redirect
            .as_deref()
            .unwrap_or(&state.config.provider_url);
        return temporary_redirect(target);
    }
    temporary_redirect(&format!("https://www.pixiv.net{path_and_query}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comma_index_lists_stop_at_invalid_or_empty_tokens() {
        for input in ["1,3,", "1,3"] {
            let parsed = ParsedImageIndex::parse(input);
            assert!(parsed.uses_component_embed());
            assert_eq!(
                parsed.resolve_selected_indices(5),
                vec![0, 2],
                "input={input}"
            );
        }
        for input in ["1,,3", "1, , 3"] {
            let parsed = ParsedImageIndex::parse(input);
            assert!(parsed.uses_component_embed());
            assert_eq!(parsed.resolve_selected_indices(5), vec![0], "input={input}");
        }
        let parsed = ParsedImageIndex::parse("1,2a,3");
        assert_eq!(parsed.resolve_selected_indices(5), vec![0, 1]);
        for input in [",,", ",1,3,", ""] {
            let parsed = ParsedImageIndex::parse(input);
            assert_eq!(parsed.raw_start, 0, "input={input}");
            assert_eq!(parsed.raw_end, None, "input={input}");
            assert_eq!(parsed.resolve_selected_indices(5), vec![0], "input={input}");
        }
    }

    #[test]
    fn comma_index_lists_limit_tokens_to_ten() {
        let input = (1..=12)
            .map(|index| index.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let parsed = ParsedImageIndex::parse(&input);
        assert_eq!(
            parsed.resolve_selected_indices(20),
            (0..10).collect::<Vec<_>>()
        );
    }

    #[test]
    fn index_tokens_stop_at_trailing_or_malformed_characters() {
        assert_eq!(parse_image_index("3-4a").unwrap(), (3, Some(4)));
        assert_eq!(parse_image_index("1abc").unwrap(), (1, None));
        assert_eq!(parse_image_index("1-2-3").unwrap(), (1, Some(2)));
        assert_eq!(parse_image_index("1---2").unwrap(), (1, None));
        assert_eq!(parse_image_index("1-").unwrap(), (1, None));
        for input in ["-2", "abc", ""] {
            let parsed = ParsedImageIndex::parse(input);
            assert_eq!(parsed.raw_start, 0, "input={input}");
            assert_eq!(parsed.raw_end, None, "input={input}");
            assert_eq!(parsed.resolve_selected_indices(5), vec![0], "input={input}");
        }
        assert_eq!(parse_image_index("1-2").unwrap(), (1, Some(2)));
    }

    #[test]
    fn artwork_ids_stop_at_trailing_characters_and_are_validated() {
        assert_eq!(validate_artwork_id("12345").unwrap(), "12345");
        assert_eq!(validate_artwork_id("153518173a").unwrap(), "153518173");
        assert_eq!(validate_artwork_id("123abc").unwrap(), "123");
        for input in ["", "0", "000", "abc"] {
            assert!(validate_artwork_id(input).is_err(), "input={input}");
        }
        assert!(validate_artwork_id(&"1".repeat(21)).is_err());
    }

    #[test]
    fn standard_and_component_ranges_select_expected_images() {
        let first = ParsedImageIndex::parse("1-10");
        assert!(first.uses_component_embed());
        assert_eq!(
            first.resolve_selected_indices(20),
            (0..10).collect::<Vec<_>>()
        );

        let second = ParsedImageIndex::parse("11-20");
        assert!(second.uses_component_embed());
        assert_eq!(
            second.resolve_selected_indices(20),
            (10..20).collect::<Vec<_>>()
        );
    }

    #[test]
    fn listed_artwork_and_index_cases_parse_without_error() {
        let list = ParsedImageIndex::parse("1,2,3-4a");
        assert_eq!(list.resolve_selected_indices(10), vec![0, 1, 2, 3]);

        let range = ParsedImageIndex::parse("3-4a");
        assert_eq!(range.raw_start, 3);
        assert_eq!(range.raw_end, Some(4));
        assert_eq!(range.resolve_selected_indices(10), vec![2, 3]);

        assert_eq!(validate_artwork_id("153518173a").unwrap(), "153518173");
    }

    #[test]
    fn documented_artwork_and_index_cases_parse_without_error() {
        assert_eq!(validate_artwork_id("96083890||").unwrap(), "96083890");

        let range = ParsedImageIndex::parse("1-4||");
        assert_eq!(range.raw_start, 1);
        assert_eq!(range.raw_end, Some(4));
        assert_eq!(range.resolve_selected_indices(10), vec![0, 1, 2, 3]);

        let tokens = ParsedImageIndex::parse("1,3,5||");
        assert_eq!(tokens.resolve_selected_indices(10), vec![0, 2, 4]);

        let ranges = ParsedImageIndex::parse("1-4,7-8||");
        assert_eq!(ranges.resolve_selected_indices(10), vec![0, 1, 2, 3, 6, 7]);
    }

    #[test]
    fn redirect_fragment_uses_first_image_index() {
        assert_eq!(first_image_index("1,3,2"), Some(1));
        assert_eq!(first_image_index("1-4"), Some(1));
        assert_eq!(first_image_index(" 2, 4"), Some(2));
        assert_eq!(first_image_index("abc"), None);
        assert_eq!(first_image_index("1abc"), Some(1));
        assert_eq!(first_image_index("3-4a"), Some(3));
    }

    #[test]
    fn proxy_url_preserves_origin_path_prefix_and_rejects_traversal() {
        let base = "http://proxy:3000/i/";
        let url = build_proxy_url(base, "c", "600x1200_90/img-master/img/a.jpg").unwrap();
        assert_eq!(
            url.as_str(),
            "http://proxy:3000/i/c/600x1200_90/img-master/img/a.jpg"
        );

        let url = build_proxy_url("https://i.pximg.net", "img-master", "img/a.jpg").unwrap();
        assert_eq!(url.as_str(), "https://i.pximg.net/img-master/img/a.jpg");

        for (first, rest) in [
            ("", "a"),
            (".", "a"),
            ("..", "a"),
            ("c", ""),
            ("c", "../a"),
            ("c", "img/../a"),
            ("c", "img/./a"),
            ("c", "img//a"),
            ("c", "img\\a"),
            ("c", "img?a=1"),
            ("c", "img#frag"),
        ] {
            assert!(
                build_proxy_url(base, first, rest).is_err(),
                "first={first:?} rest={rest:?}"
            );
        }
    }
}
