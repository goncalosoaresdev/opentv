use std::sync::Arc;
use std::time::Duration;

use crate::store::Store;
use crate::value::Value;

/// A single playable item exposed by an OpenTV `Channel` provider.
#[derive(Debug, Clone)]
pub struct ChannelItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub poster: String,
    pub accent: String,
    pub stream_url: Option<String>,
}

impl ChannelItem {
    pub fn to_value(&self) -> Value {
        Value::object([
            ("id", Value::from(self.id.as_str())),
            ("title", Value::from(self.title.as_str())),
            ("subtitle", Value::from(self.subtitle.as_str())),
            ("poster", Value::from(self.poster.as_str())),
            ("accent", Value::from(self.accent.as_str())),
        ])
    }
}

/// A curated shelf/row returned by a `Channel`.
#[derive(Debug, Clone)]
pub struct ChannelShelf {
    pub id: String,
    pub title: String,
    pub items: Vec<ChannelItem>,
}

impl ChannelShelf {
    pub fn to_value(&self) -> Value {
        Value::object([
            ("id", Value::from(self.id.as_str())),
            ("title", Value::from(self.title.as_str())),
            (
                "items",
                Value::List(self.items.iter().map(ChannelItem::to_value).collect()),
            ),
        ])
    }
}

/// Laravel-style pluggable media/content source (Jellyfin, IPTV, YouTube, Local NAS).
pub trait Channel: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn icon(&self) -> &str {
        "jellyfin"
    }
    fn shelves(&self, store: &Store) -> Vec<ChannelShelf>;
    fn resolve_stream(&self, item_id: &str) -> Option<String> {
        let _ = item_id;
        None
    }
}

/// Registry holding all active OpenTV Channels with automatic TTL shelf caching.
#[derive(Default)]
pub struct ChannelRegistry {
    channels: Vec<Arc<dyn Channel>>,
}

impl ChannelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<C: Channel + 'static>(&mut self, channel: C) {
        self.channels.push(Arc::new(channel));
    }

    pub fn list(&self) -> &[Arc<dyn Channel>] {
        &self.channels
    }

    /// Fetch all shelves across registered channels, cached for `ttl` in `Store`.
    pub fn cached_shelves(&self, store: &mut Store, ttl: Duration) -> Value {
        let channels = self.channels.clone();
        // Snapshot shelves only when cache expires
        let computed: Vec<Value> = channels
            .iter()
            .flat_map(|ch| ch.shelves(store))
            .map(|sh| sh.to_value())
            .collect();
        store.remember("channels:all_shelves", ttl, || Value::List(computed))
    }

    /// Expose registered channels metadata to Blade views (`$channels`).
    pub fn channels_as_value(&self) -> Value {
        Value::List(
            self.channels
                .iter()
                .map(|c| {
                    Value::object([
                        ("id", Value::from(c.id())),
                        ("name", Value::from(c.name())),
                        ("icon", Value::from(c.icon())),
                    ])
                })
                .collect(),
        )
    }

    pub fn resolve_stream(&self, item_id: &str) -> Option<String> {
        for ch in &self.channels {
            if let Some(url) = ch.resolve_stream(item_id) {
                return Some(url);
            }
        }
        None
    }
}
