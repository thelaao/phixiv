use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cached::ShardedLruCache;
use reqwest::Client;

use crate::config::Config;

pub const CACHE_CAPACITY: usize = 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub struct CachedUpstream {
    pub status: u16,
    pub body: Vec<u8>,
}

pub struct AppState {
    pub config: Config,
    pub client: Client,
    pub cache: ShardedLruCache<(String, String), CachedUpstream>,
    cookie_cursor: AtomicUsize,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("failed to construct HTTP client");

        Self {
            config,
            client,
            // In-memory bounded LRU cache from the `cached` crate. Keys are
            // only (clean illust id, normalized language).
            cache: ShardedLruCache::new(CACHE_CAPACITY),
            cookie_cursor: AtomicUsize::new(0),
        }
    }

    pub fn pick_pixiv_cookie(&self) -> Option<&str> {
        let entries = &self.config.pixiv_cookies;
        if entries.is_empty() {
            return None;
        }
        if entries.len() == 1 {
            return Some(entries[0].as_str());
        }

        let counter = self.cookie_cursor.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos() as usize)
            .unwrap_or(0);
        let index = nanos.wrapping_add(counter) % entries.len();
        Some(entries[index].as_str())
    }
}
