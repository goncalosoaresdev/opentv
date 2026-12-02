use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
#[cfg(feature = "remote")]
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
#[cfg(feature = "remote")]
use std::time::SystemTime;

use image::imageops::FilterType;

/// Hard memory & disk ceilings enforced by OpenTV's Anti-Rot Asset Engine.
#[derive(Debug, Clone)]
pub struct AssetBudget {
    pub max_vram_bytes: usize,
    pub max_disk_bytes: usize,
    pub max_concurrent_decodes: usize,
    pub disk_cache_dir: PathBuf,
}

impl Default for AssetBudget {
    fn default() -> Self {
        let cache_dir = std::env::temp_dir().join("opentv-asset-cache");
        Self {
            max_vram_bytes: 96 * 1024 * 1024, // 96 MB strict GPU/RAM texture ceiling
            max_disk_bytes: 256 * 1024 * 1024, // 256 MB strict disk ceiling
            max_concurrent_decodes: 2,
            disk_cache_dir: cache_dir,
        }
    }
}

/// Decoded RGBA8 image resized to exact display target pixels.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl DecodedImage {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }
}

#[derive(Debug, Clone)]
pub enum AssetState {
    Ready(Arc<DecodedImage>),
    Loading,
    Failed,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AssetStats {
    pub used_bytes: usize,
    pub budget_bytes: usize,
    pub cached_count: usize,
    pub inflight_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    src: String,
    target_w: u32,
    target_h: u32,
}

struct CachedEntry {
    image: Arc<DecodedImage>,
    last_touch: u64,
}

struct SharedState {
    budget: AssetBudget,
    cache: HashMap<CacheKey, CachedEntry>,
    used_bytes: usize,
    touch_clock: u64,
    inflight: HashSet<CacheKey>,
    failed: HashSet<CacheKey>,
    queue: VecDeque<CacheKey>,
    shutdown: bool,
}

/// Off-thread async image fetcher/decoder with strict VRAM & disk LRU eviction.
pub struct AssetManager {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    workers: Vec<thread::JoinHandle<()>>,
}

impl AssetManager {
    pub fn new(budget: AssetBudget) -> Self {
        let _ = fs::create_dir_all(&budget.disk_cache_dir);
        let worker_count = budget.max_concurrent_decodes.clamp(1, 8);

        let shared = Arc::new((
            Mutex::new(SharedState {
                budget,
                cache: HashMap::new(),
                used_bytes: 0,
                touch_clock: 0,
                inflight: HashSet::new(),
                failed: HashSet::new(),
                queue: VecDeque::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let mut workers = Vec::with_capacity(worker_count);
        for idx in 0..worker_count {
            let shared_clone = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("opentv-asset-{idx}"))
                .spawn(move || worker_loop(shared_clone))
                .expect("spawn asset worker");
            workers.push(handle);
        }

        Self { shared, workers }
    }

    pub fn with_defaults() -> Self {
        Self::new(AssetBudget::default())
    }

    /// Request an image resized cleanly to `(target_w, target_h)`.
    /// Never blocks the render thread: returns `Loading` while worker threads fetch & decode.
    pub fn request(&self, src: &str, target_w: u32, target_h: u32) -> AssetState {
        if src.is_empty() {
            return AssetState::Failed;
        }
        // Quantize target size to 32px buckets so minor layout/scale variations reuse cache
        let qw = target_w.max(32).div_ceil(32) * 32;
        let qh = target_h.max(32).div_ceil(32) * 32;
        let key = CacheKey {
            src: src.to_string(),
            target_w: qw.min(1920),
            target_h: qh.min(1080),
        };

        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();

        st.touch_clock += 1;
        let now = st.touch_clock;

        if let Some(entry) = st.cache.get_mut(&key) {
            entry.last_touch = now;
            return AssetState::Ready(Arc::clone(&entry.image));
        }

        if st.failed.contains(&key) {
            return AssetState::Failed;
        }

        if !st.inflight.contains(&key) {
            st.inflight.insert(key.clone());
            st.queue.push_back(key);
            cvar.notify_one();
        }

        AssetState::Loading
    }

    /// Queue ahead-of-focus images in D-pad direction without blocking.
    pub fn prefetch(&self, items: &[(&str, u32, u32)]) {
        for &(src, w, h) in items {
            let _ = self.request(src, w, h);
        }
    }

    /// Invalidate a specific local path (e.g. when a user uploads a fresh wallpaper from their phone!).
    pub fn invalidate(&self, src: &str) {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap();
        let keys_to_remove: Vec<CacheKey> =
            st.cache.keys().filter(|k| k.src == src).cloned().collect();
        for k in keys_to_remove {
            if let Some(removed) = st.cache.remove(&k) {
                st.used_bytes = st.used_bytes.saturating_sub(removed.image.byte_len());
            }
        }
        st.failed.retain(|k| k.src != src);
    }

    pub fn stats(&self) -> AssetStats {
        let (lock, _) = &*self.shared;
        let st = lock.lock().unwrap();
        AssetStats {
            used_bytes: st.used_bytes,
            budget_bytes: st.budget.max_vram_bytes,
            cached_count: st.cache.len(),
            inflight_count: st.inflight.len(),
        }
    }
}

impl Drop for AssetManager {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.shutdown = true;
            cvar.notify_all();
        }
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

fn worker_loop(shared: Arc<(Mutex<SharedState>, Condvar)>) {
    let (lock, cvar) = &*shared;
    loop {
        let (key, disk_dir, max_disk_bytes) = {
            let mut st = lock.lock().unwrap();
            while st.queue.is_empty() && !st.shutdown {
                st = cvar.wait(st).unwrap();
            }
            if st.shutdown {
                return;
            }
            let Some(k) = st.queue.pop_front() else {
                continue;
            };
            (
                k,
                st.budget.disk_cache_dir.clone(),
                st.budget.max_disk_bytes,
            )
        };

        let decoded = load_and_resize(&key, &disk_dir, max_disk_bytes);

        let mut st = lock.lock().unwrap();
        st.inflight.remove(&key);
        match decoded {
            Some(img) => {
                let bytes = img.byte_len();
                st.touch_clock += 1;
                let now = st.touch_clock;
                st.used_bytes += bytes;
                st.cache.insert(
                    key,
                    CachedEntry {
                        image: Arc::new(img),
                        last_touch: now,
                    },
                );
                evict_lru_to_budget(&mut st);
            }
            None => {
                st.failed.insert(key);
            }
        }
    }
}

fn evict_lru_to_budget(st: &mut SharedState) {
    while st.used_bytes > st.budget.max_vram_bytes && st.cache.len() > 1 {
        let oldest = st
            .cache
            .iter()
            .min_by_key(|(_, e)| e.last_touch)
            .map(|(k, _)| k.clone());
        if let Some(k) = oldest {
            if let Some(removed) = st.cache.remove(&k) {
                st.used_bytes = st.used_bytes.saturating_sub(removed.image.byte_len());
            }
        } else {
            break;
        }
    }
}

fn load_and_resize(key: &CacheKey, disk_dir: &Path, max_disk_bytes: usize) -> Option<DecodedImage> {
    let raw_bytes = if key.src.starts_with("http://") || key.src.starts_with("https://") {
        fetch_with_disk_cache(&key.src, disk_dir, max_disk_bytes)?
    } else {
        fs::read(&key.src).ok()?
    };

    let dyn_img = image::load_from_memory(&raw_bytes).ok()?;
    // Resize down to exact display target pixels (never upscale blurry small thumbs unnecessarily)
    let resized = if dyn_img.width() > key.target_w || dyn_img.height() > key.target_h {
        dyn_img.resize_to_fill(key.target_w, key.target_h, FilterType::Triangle)
    } else {
        dyn_img
    };

    let rgba = resized.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(DecodedImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

#[cfg(feature = "remote")]
fn fetch_with_disk_cache(url: &str, disk_dir: &Path, max_disk_bytes: usize) -> Option<Vec<u8>> {
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    let cache_path = disk_dir.join(format!("{:016x}.img", hasher.finish()));

    if let Ok(bytes) = fs::read(&cache_path) {
        return Some(bytes);
    }

    let mut resp = ureq::get(url).call().ok()?;
    let bytes = resp.body_mut().read_to_vec().ok()?;
    let _ = fs::write(&cache_path, &bytes);
    enforce_disk_budget(disk_dir, max_disk_bytes);
    Some(bytes)
}

#[cfg(not(feature = "remote"))]
fn fetch_with_disk_cache(_url: &str, _disk_dir: &Path, _max_disk_bytes: usize) -> Option<Vec<u8>> {
    None
}

#[cfg(feature = "remote")]
fn enforce_disk_budget(disk_dir: &Path, max_disk_bytes: usize) {
    let Ok(entries) = fs::read_dir(disk_dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            let len = meta.len();
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total += len;
            files.push((entry.path(), len, mtime));
        }
    }

    if total <= max_disk_bytes as u64 {
        return;
    }

    // Evict oldest files first
    files.sort_by_key(|(_, _, t)| *t);
    for (path, len, _) in files {
        if total <= max_disk_bytes as u64 {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn loads_resizes_and_enforces_strict_vram_budget() {
        let tmp = std::env::temp_dir().join("opentv-assets-unit-test");
        let _ = fs::create_dir_all(&tmp);

        // Generate two 256x256 PNGs
        let p1 = tmp.join("a.png");
        let p2 = tmp.join("b.png");
        let img1: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(256, 256, Rgba([220, 40, 40, 255]));
        let img2: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(256, 256, Rgba([40, 120, 240, 255]));
        img1.save(&p1).unwrap();
        img2.save(&p2).unwrap();

        // Tight budget: fits only ONE 64x64 RGBA image (16 KB) at a time!
        let mgr = AssetManager::new(AssetBudget {
            max_vram_bytes: 20_000,
            max_disk_bytes: 1_000_000,
            max_concurrent_decodes: 1,
            disk_cache_dir: tmp.join("cache"),
        });

        let s1 = p1.to_string_lossy().to_string();
        let s2 = p2.to_string_lossy().to_string();

        // Wait briefly for worker thread
        let mut ready1 = None;
        for _ in 0..50 {
            if let AssetState::Ready(img) = mgr.request(&s1, 64, 64) {
                ready1 = Some(img);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let img1 = ready1.expect("first image should decode");
        assert_eq!(img1.width, 64);
        assert_eq!(img1.height, 64);

        let mut ready2 = None;
        for _ in 0..50 {
            if let AssetState::Ready(img) = mgr.request(&s2, 64, 64) {
                ready2 = Some(img);
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(ready2.is_some());

        // Strict LRU budget must have evicted image 1!
        let stats = mgr.stats();
        assert!(stats.used_bytes <= 20_000);
        assert_eq!(stats.cached_count, 1);

        let _ = fs::remove_dir_all(&tmp);
    }
}
