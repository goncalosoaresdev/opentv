use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::value::Value;

#[derive(Debug)]
struct TtlEntry {
    value: Value,
    expires_at: Instant,
}

/// Persistent, power-loss-safe KV store + Laravel-style TTL cache (`cx.store()`).
#[derive(Debug, Default)]
pub struct Store {
    path: Option<PathBuf>,
    data: BTreeMap<String, serde_json::Value>,
    ttl_cache: HashMap<String, TtlEntry>,
}

impl Store {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn open(path: impl AsRef<Path>) -> Self {
        let p = path.as_ref().to_path_buf();
        let data = fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeMap<String, serde_json::Value>>(&s).ok())
            .unwrap_or_default();
        Self {
            path: Some(p),
            data,
            ttl_cache: HashMap::new(),
        }
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        self.data.get(key)?.as_str().map(String::from)
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.data.get(key)?.as_bool()
    }

    pub fn get_value(&self, key: &str) -> Option<Value> {
        self.data.get(key).map(json_to_value)
    }

    pub fn set_str(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.data
            .insert(key.into(), serde_json::Value::String(value.into()));
        let _ = self.flush();
    }

    pub fn set_bool(&mut self, key: impl Into<String>, value: bool) {
        self.data.insert(key.into(), serde_json::Value::Bool(value));
        let _ = self.flush();
    }

    pub fn set_value(&mut self, key: impl Into<String>, value: &Value) {
        self.data.insert(key.into(), value_to_json(value));
        let _ = self.flush();
    }

    pub fn remove(&mut self, key: &str) {
        self.data.remove(key);
        let _ = self.flush();
    }

    /// Laravel-style `Cache::remember`: returns cached value if fresh, otherwise computes & caches.
    pub fn remember<F>(&mut self, key: &str, ttl: Duration, compute: F) -> Value
    where
        F: FnOnce() -> Value,
    {
        let now = Instant::now();
        if let Some(entry) = self.ttl_cache.get(key)
            && entry.expires_at > now
        {
            return entry.value.clone();
        }
        let val = compute();
        self.ttl_cache.insert(
            key.to_string(),
            TtlEntry {
                value: val.clone(),
                expires_at: now + ttl,
            },
        );
        val
    }

    pub fn forget_cache(&mut self, key: &str) {
        self.ttl_cache.remove(key);
    }

    /// Atomic write (`tmp` -> rename) so power-off on a TV stick never corrupts state.
    pub fn flush(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let serialized = serde_json::to_string_pretty(&self.data).unwrap_or_else(|_| "{}".into());
        fs::write(&tmp, serialized)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

fn json_to_value(j: &serde_json::Value) -> Value {
    match j {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(arr) => Value::List(arr.iter().map(json_to_value).collect()),
        serde_json::Value::Object(map) => Value::Map(
            map.iter()
                .map(|(k, v)| (k.clone(), json_to_value(v)))
                .collect(),
        ),
    }
}

fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::List(list) => serde_json::Value::Array(list.iter().map(value_to_json).collect()),
        Value::Map(map) => {
            let mut obj = serde_json::Map::new();
            for (k, val) in map {
                obj.insert(k.clone(), value_to_json(val));
            }
            serde_json::Value::Object(obj)
        }
    }
}
