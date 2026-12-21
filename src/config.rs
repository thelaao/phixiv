use std::env;

pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/119.0.0.0 Safari/537.36";

/// Maximum number of images represented by the standard embed/activity.
/// Requests for more images (or explicit index lists) use the Discord
/// component embed instead.
pub const MAX_EMBED_ACTIVITY: usize = 4;

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub pximg_base: String,
    pub provider_name: String,
    pub provider_url: String,
    pub home_redirect: Option<String>,
    pub user_agent: String,
    pub ugoira_enabled: bool,
    pub bot_filtering: bool,
    pub thumbnail_type: Option<String>,
    pub pixiv_cookies: Vec<String>,
}

impl Config {
    pub fn from_env() -> Self {
        let port = env::var("PORT")
            .ok()
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(3000);

        let pixiv_cookies = env::var("PIXIV_COOKIE")
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Self {
            port,
            pximg_base: with_trailing_slash(
                env::var("PXIMG_BASE").unwrap_or_else(|_| "https://i.pximg.net/".to_owned()),
            ),
            provider_name: env::var("PROVIDER_NAME").unwrap_or_else(|_| "phixiv".to_owned()),
            provider_url: env::var("PROVIDER_URL")
                .unwrap_or_else(|_| "https://github.com/thelaao/phixiv".to_owned()),
            home_redirect: env::var("HOME_REDIRECT")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
            user_agent: env::var("USER_AGENT").unwrap_or_else(|_| DEFAULT_USER_AGENT.to_owned()),
            ugoira_enabled: env::var("UGOIRA_ENABLED")
                .map(|v| v == "true")
                .unwrap_or(false),
            bot_filtering: env::var("BOT_FILTERING")
                .map(|v| v == "true")
                .unwrap_or(false),
            thumbnail_type: env::var("THUMBNAIL_TYPE").ok(),
            pixiv_cookies,
        }
    }
}

fn with_trailing_slash(mut base: String) -> String {
    if !base.ends_with('/') {
        base.push('/');
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pximg_base_always_gets_a_trailing_slash() {
        assert_eq!(
            with_trailing_slash("https://i.pximg.net".to_owned()),
            "https://i.pximg.net/"
        );
        assert_eq!(
            with_trailing_slash("http://proxy:3000/i/".to_owned()),
            "http://proxy:3000/i/"
        );
    }
}
