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
    extract::{OriginalUri, Path, Query, State},
    http::{
        header::{CACHE_CONTROL, LOCATION, USER_AGENT},
        HeaderValue, StatusCode,
    },
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing::Level;
use tracing_subscriber::EnvFilter;

use crate::activity::build_activity;
use crate::activity_id::ActivityId;
use crate::config::Config;
use crate::error::AppError;
use crate::extractors::{Host, UserAgent};
use crate::listing::Listing;
use crate::render::render_html;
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

    let listener = match TcpListener::bind(format!("[::]:{port}")).await {
        Ok(listener) => listener,
        Err(_) => TcpListener::bind(format!("0.0.0.0:{port}")).await?,
    };

    axum::serve(listener, app)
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
    let language = query.language.unwrap_or_else(|| "jp".to_owned());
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
    if state.config.bot_filtering {
        let bots = isbot::Bots::default();
        if !bots.is_bot(user_agent) {
            let prefix = language
                .as_deref()
                .map(|language| format!("/{language}"))
                .unwrap_or_default();
            let mut location = format!("https://www.pixiv.net{prefix}/artworks/{id}");
            if let Some(raw_index) = path_image_index.as_deref() {
                location.push('#');
                location.push_str(raw_index);
            }
            return Ok(temporary_redirect(&location));
        }
    }

    let raw_index_string = page.or(path_image_index);
    let language = language.unwrap_or_else(|| "jp".to_owned());
    let (raw_index, raw_index_end) = match raw_index_string.as_deref() {
        Some(value) => {
            let (start, end) = parse_image_index(value)?;
            (start, end)
        }
        None => (0, None),
    };

    let clean_id = leading_numeric(&id);
    let response = fetch_ajax_illust(state, &clean_id, &language).await?;
    let listing = Listing::from_response(
        &response,
        &clean_id,
        &language,
        tl,
        raw_index,
        host,
        &state.config,
    )?;
    let html = render_html(
        &listing,
        Some(raw_index),
        raw_index_end,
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
    let body = build_activity(&listing, activity, &host, state.config.max_images);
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
    let bytes = response.bytes().await?;

    Response::builder()
        .status(status)
        .header(CACHE_CONTROL, "public, max-age=86400")
        .body(Body::from(bytes))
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
        return temporary_redirect(&state.config.provider_url);
    }
    temporary_redirect(&format!("https://www.pixiv.net{path_and_query}"))
}
