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

fn leading_numeric(input: &str) -> String {
    input.chars().take_while(|ch| ch.is_ascii_digit()).collect()
}

/// Extract the first requested image index for redirect fragments, e.g.
/// `1,3,2` -> `1`, `1-4` -> `1`.
fn first_image_index(value: &str) -> Option<usize> {
    let token = value.split(',').next()?.trim();
    leading_numeric(token).parse::<usize>().ok()
}

fn parse_image_index(input: &str) -> Result<(usize, Option<usize>), AppError> {
    let bytes = input.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    let start = input[..pos].parse::<usize>()?;

    let mut cursor = pos;
    while cursor < bytes.len() && bytes[cursor] == b'-' {
        cursor += 1;
    }
    let end_start = cursor;
    while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
        cursor += 1;
    }
    let end = if cursor > end_start {
        Some(input[end_start..cursor].parse::<usize>()?)
    } else {
        None
    };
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

    fn parse(input: &str) -> Result<Self, AppError> {
        if input.contains(',') {
            let mut list_tokens = Vec::new();
            let mut requested_count = 0usize;
            let mut first_start = None;
            for token in input.split(',') {
                let token = token.trim();
                if token.is_empty() {
                    continue;
                }
                let (start, end) = parse_image_index(token)?;
                if first_start.is_none() {
                    first_start = Some(start);
                }
                let count = match end {
                    Some(end) if end >= start => end.saturating_sub(start).saturating_add(1),
                    _ => 1,
                };
                requested_count = requested_count.saturating_add(count);
                list_tokens.push((start, end));
            }
            if list_tokens.is_empty() {
                return Err(parse_image_index("").unwrap_err());
            }
            Ok(Self {
                raw_start: first_start.unwrap_or(0),
                raw_end: None,
                list_tokens: Some(list_tokens),
                force_component: true,
                requested_count,
            })
        } else {
            let (start, end) = parse_image_index(input)?;
            let requested_count = match end {
                Some(end) if end >= start => end.saturating_sub(start).saturating_add(1),
                _ => 1,
            };
            Ok(Self {
                raw_start: start,
                raw_end: end,
                list_tokens: None,
                force_component: false,
                requested_count,
            })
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
        Some(value) => ParsedImageIndex::parse(value)?,
        None => ParsedImageIndex::default_single(),
    };

    let clean_id = leading_numeric(&id);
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

async fn proxy_handler(
    State(state): State<Arc<AppState>>,
    Path((path_first, path_rest)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let path_rest = path_rest.strip_prefix('/').unwrap_or(&path_rest);
    let url = format!("{}{}/{}", state.config.pximg_base, path_first, path_rest);
    let response = state
        .client
        .get(&url)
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
    fn comma_index_lists_skip_empty_tokens() {
        for input in ["1,3,", "1,,3", "1, , 3", ",1,3,", "1,3"] {
            let parsed = ParsedImageIndex::parse(input).unwrap();
            assert!(parsed.uses_component_embed());
            assert_eq!(
                parsed.resolve_selected_indices(5),
                vec![0, 2],
                "input={input}"
            );
        }
        assert!(ParsedImageIndex::parse(",,").is_err());
        assert!(ParsedImageIndex::parse("").is_err());
    }

    #[test]
    fn standard_and_component_ranges_select_expected_images() {
        let first = ParsedImageIndex::parse("1-10").unwrap();
        assert!(first.uses_component_embed());
        assert_eq!(
            first.resolve_selected_indices(20),
            (0..10).collect::<Vec<_>>()
        );

        let second = ParsedImageIndex::parse("11-20").unwrap();
        assert!(second.uses_component_embed());
        assert_eq!(
            second.resolve_selected_indices(20),
            (10..20).collect::<Vec<_>>()
        );
    }

    #[test]
    fn redirect_fragment_uses_first_image_index() {
        assert_eq!(first_image_index("1,3,2"), Some(1));
        assert_eq!(first_image_index("1-4"), Some(1));
        assert_eq!(first_image_index(" 2, 4"), Some(2));
        assert_eq!(first_image_index("abc"), None);
    }
}
