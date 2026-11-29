use cached::{Cached, TimedSizedCache};
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A size-bounded cache whose entries age out, held by its store and shared by its clones.
/// Never process-wide: stores sharing a process (one per test, each on its own database, seeded
/// with the same ids) each read their own database.
pub struct TimedCache<K, V> {
    entries: Arc<Mutex<TimedSizedCache<K, V>>>,
    /// Moved by every removal, under the lock: a value read before one is not put back after it.
    generation: Arc<AtomicU64>,
}

impl<K, V> Clone for TimedCache<K, V> {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            generation: self.generation.clone(),
        }
    }
}

impl<K: Hash + Eq + Clone, V: Clone> TimedCache<K, V> {
    pub fn new(size: usize, lifespan: Duration) -> Self {
        Self {
            entries: Arc::new(Mutex::new(TimedSizedCache::with_size_and_lifespan(
                size, lifespan,
            ))),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn entries(&self) -> MutexGuard<'_, TimedSizedCache<K, V>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, key: &K) -> Option<V> {
        self.entries().cache_get(key).cloned()
    }

    pub fn insert(&self, key: K, value: V) {
        self.entries().cache_set(key, value);
    }

    /// Taken before reading the value to cache, for [`Self::insert_unless_removed`].
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Caches a value read since `generation`, unless an entry was removed meanwhile: the value
    /// may predate that change.
    pub fn insert_unless_removed(&self, key: K, value: V, generation: u64) {
        let mut entries = self.entries();
        if self.generation.load(Ordering::SeqCst) == generation {
            entries.cache_set(key, value);
        }
    }

    pub fn remove(&self, key: &K) {
        let mut entries = self.entries();
        entries.cache_remove(key);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn clear(&self) {
        let mut entries = self.entries();
        entries.cache_clear();
        self.generation.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::TimedCache;
    use std::time::Duration;

    #[test]
    fn caches_of_two_stores_are_apart_and_clones_share_one() {
        let a: TimedCache<u8, &str> = TimedCache::new(10, Duration::from_secs(60));
        let b: TimedCache<u8, &str> = TimedCache::new(10, Duration::from_secs(60));
        a.insert(1, "a");
        assert_eq!(a.clone().get(&1), Some("a"));
        assert_eq!(b.get(&1), None);
        a.clone().remove(&1);
        assert_eq!(a.get(&1), None);
    }

    #[test]
    fn a_value_read_before_a_removal_is_not_put_back() {
        let cache: TimedCache<u8, &str> = TimedCache::new(10, Duration::from_secs(60));
        let before = cache.generation();
        cache.remove(&2);
        cache.insert_unless_removed(1, "stale", before);
        assert_eq!(cache.get(&1), None);
        cache.insert_unless_removed(1, "fresh", cache.generation());
        assert_eq!(cache.get(&1), Some("fresh"));
    }
}
