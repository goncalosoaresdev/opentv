use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct RouteMatch {
    pub screen: String,
    pub path: String,
    pub params: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct RouteEntry {
    pattern: String,
    screen: String,
}

#[derive(Debug, Clone)]
struct HistoryEntry {
    path: String,
    saved_focus_key: Option<String>,
}

/// Laravel-style TV Router with automatic Back-stack and D-pad focus memory.
#[derive(Debug, Default)]
pub struct Router {
    routes: Vec<RouteEntry>,
    fallback: Option<String>,
    history: Vec<HistoryEntry>,
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn screen(&mut self, pattern: impl Into<String>, screen: impl Into<String>) -> &mut Self {
        self.routes.push(RouteEntry {
            pattern: pattern.into(),
            screen: screen.into(),
        });
        self
    }

    pub fn fallback(&mut self, screen: impl Into<String>) -> &mut Self {
        self.fallback = Some(screen.into());
        self
    }

    pub fn current_path(&self) -> &str {
        self.history.last().map(|h| h.path.as_str()).unwrap_or("/")
    }

    pub fn go(&mut self, path: impl Into<String>, current_focus_key: Option<String>) {
        if let Some(last) = self.history.last_mut() {
            last.saved_focus_key = current_focus_key;
        }
        self.history.push(HistoryEntry {
            path: path.into(),
            saved_focus_key: None,
        });
    }

    /// Pop the current route and return the previously focused node key on the prior screen.
    pub fn back(&mut self) -> Option<Option<String>> {
        if self.history.len() <= 1 {
            return None;
        }
        self.history.pop();
        Some(self.history.last().and_then(|h| h.saved_focus_key.clone()))
    }

    pub fn resolve_current(&self) -> Option<RouteMatch> {
        self.resolve(self.current_path())
    }

    pub fn resolve(&self, path: &str) -> Option<RouteMatch> {
        let path_segs: Vec<&str> = path
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        for entry in &self.routes {
            let pat_segs: Vec<&str> = entry
                .pattern
                .trim_matches('/')
                .split('/')
                .filter(|s| !s.is_empty())
                .collect();
            if pat_segs.len() != path_segs.len() {
                continue;
            }
            let mut params = HashMap::new();
            let mut matched = true;
            for (p, a) in pat_segs.iter().zip(path_segs.iter()) {
                if let Some(var) = p.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                    params.insert(var.to_string(), (*a).to_string());
                } else if p != a {
                    matched = false;
                    break;
                }
            }
            if matched {
                return Some(RouteMatch {
                    screen: entry.screen.clone(),
                    path: path.to_string(),
                    params,
                });
            }
        }
        self.fallback.as_ref().map(|screen| RouteMatch {
            screen: screen.clone(),
            path: path.to_string(),
            params: HashMap::new(),
        })
    }
}
