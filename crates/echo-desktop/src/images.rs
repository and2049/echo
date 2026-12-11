//! [`Artwork`](echo_core::artwork::Artwork) → [`gpui::RenderImage`] conversion, cached.
//!
//! The worker delivers covers as raw RGBA pixels; gpui uploads `RenderImage`s (BGRA byte order)
//! to the GPU and caches the texture by image id, so each artwork must map to one stable
//! `RenderImage` — converting per frame would re-upload per frame. The cache keys by the
//! artwork's `Arc` address and retains the `Arc`, so an address can't be freed and reused by a
//! different image while its entry lives.
//!
//! gpui keeps an uploaded texture until `Window::drop_image` removes it; dropping the last
//! `Arc<RenderImage>` does not. So an evicted image is queued and handed to the window through
//! [`ImageCache::release`], one call late: an image evicted while a frame is being built may
//! still be painted in that frame, and painting a dropped image would upload it again.

use std::collections::HashMap;
use std::sync::Arc;

use echo_core::artwork::SharedArtwork;
use gpui::RenderImage;

/// Room for the ~300-entry thumbnail cache plus the large covers.
const CACHE_CAP: usize = 400;

struct Entry {
    _artwork: SharedArtwork,
    image: Arc<RenderImage>,
    last_used: u64,
}

pub struct ImageCache {
    capacity: usize,
    entries: HashMap<usize, Entry>,
    clock: u64,
    evicted: Vec<Arc<RenderImage>>,
    retired: Vec<Arc<RenderImage>>,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::with_capacity(CACHE_CAP)
    }
}

impl ImageCache {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::new(),
            clock: 0,
            evicted: Vec::new(),
            retired: Vec::new(),
        }
    }

    /// The GPU-renderable image for `artwork`, converted on first sight. When full, the least
    /// recently used entry makes room.
    pub fn get(&mut self, artwork: &SharedArtwork) -> Option<Arc<RenderImage>> {
        self.clock += 1;
        let key = Arc::as_ptr(artwork) as usize;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_used = self.clock;
            return Some(entry.image.clone());
        }
        let image = convert(artwork)?;
        if self.entries.len() >= self.capacity {
            self.evict_least_recent();
        }
        self.entries.insert(
            key,
            Entry {
                _artwork: artwork.clone(),
                image: image.clone(),
                last_used: self.clock,
            },
        );
        Some(image)
    }

    fn evict_least_recent(&mut self) {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| *key);
        if let Some(entry) = oldest.and_then(|key| self.entries.remove(&key)) {
            self.evicted.push(entry.image);
        }
    }

    /// Hands every image evicted before the previous call to `drop`, which should remove it from
    /// the window's atlas with `Window::drop_image`. Call once per frame.
    pub fn release(&mut self, drop: impl FnMut(Arc<RenderImage>)) {
        self.retired.drain(..).for_each(drop);
        self.retired.append(&mut self.evicted);
    }
}

fn convert(artwork: &SharedArtwork) -> Option<Arc<RenderImage>> {
    let mut pixels = artwork.pixels.clone();
    // gpui reads frames as BGRA (see its own decoders): swap in the copy.
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(artwork.width, artwork.height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::artwork::Artwork;

    fn artwork() -> SharedArtwork {
        Arc::new(Artwork {
            width: 1,
            height: 1,
            pixels: vec![1, 2, 3, 255],
        })
    }

    fn released(cache: &mut ImageCache) -> Vec<gpui::ImageId> {
        let mut ids = Vec::new();
        cache.release(|image| ids.push(image.id));
        ids
    }

    #[test]
    fn a_hit_returns_the_same_image() {
        let mut cache = ImageCache::with_capacity(2);
        let a = artwork();
        let first = cache.get(&a).unwrap();
        assert_eq!(cache.get(&a).unwrap().id, first.id);
    }

    #[test]
    fn a_full_cache_evicts_the_least_recently_used_entry() {
        let mut cache = ImageCache::with_capacity(2);
        let (a, b, c) = (artwork(), artwork(), artwork());
        let image_a = cache.get(&a).unwrap();
        let image_b = cache.get(&b).unwrap();
        cache.get(&a);
        cache.get(&c);

        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.get(&a).unwrap().id, image_a.id);
        assert_eq!(cache.evicted.len(), 1);
        assert_eq!(cache.evicted[0].id, image_b.id);
        assert_ne!(cache.get(&b).unwrap().id, image_b.id);
    }

    #[test]
    fn evicted_images_are_released_one_call_later_and_only_once() {
        let mut cache = ImageCache::with_capacity(1);
        let (a, b) = (artwork(), artwork());
        let image_a = cache.get(&a).unwrap();
        cache.get(&b);

        assert!(released(&mut cache).is_empty());
        assert_eq!(released(&mut cache), vec![image_a.id]);
        assert!(released(&mut cache).is_empty());
    }

    #[test]
    fn nothing_is_released_below_capacity() {
        let mut cache = ImageCache::with_capacity(3);
        for _ in 0..3 {
            cache.get(&artwork());
        }
        released(&mut cache);
        assert!(released(&mut cache).is_empty());
    }
}
