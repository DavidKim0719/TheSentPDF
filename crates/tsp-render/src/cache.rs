//! 바이트 상한이 있는 LRU 캐시.

use std::hash::Hash;

use lru::LruCache;

pub struct ByteLru<K: Hash + Eq, V: Clone> {
    inner: LruCache<K, (V, usize)>,
    bytes: usize,
    limit: usize,
}

impl<K: Hash + Eq + Clone, V: Clone> ByteLru<K, V> {
    pub fn new(limit: usize) -> Self {
        Self {
            inner: LruCache::unbounded(),
            bytes: 0,
            limit,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<V> {
        self.inner.get(key).map(|(v, _)| v.clone())
    }

    /// 넣은 뒤 상한을 넘으면 오래된 항목부터 버린다. 상한보다 큰 항목은 넣지 않는다.
    pub fn put(&mut self, key: K, value: V, size: usize) {
        if size > self.limit {
            return;
        }
        if let Some((_, old)) = self.inner.put(key, (value, size)) {
            self.bytes -= old;
        }
        self.bytes += size;
        while self.bytes > self.limit {
            match self.inner.pop_lru() {
                Some((_, (_, s))) => self.bytes -= s,
                None => break,
            }
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        let drop: Vec<K> = self
            .inner
            .iter()
            .filter(|(k, _)| !keep(k))
            .map(|(k, _)| k.clone())
            .collect();
        for k in drop {
            if let Some((_, s)) = self.inner.pop(&k) {
                self.bytes -= s;
            }
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_oldest_over_limit() {
        let mut c = ByteLru::new(10);
        c.put(1, 'a', 4);
        c.put(2, 'b', 4);
        assert_eq!(c.get(&1), Some('a')); // 1을 최근으로
        c.put(3, 'c', 4); // 12 > 10 → 가장 오래된 2를 버림
        assert_eq!(c.get(&2), None);
        assert_eq!(c.get(&1), Some('a'));
        assert_eq!(c.bytes(), 8);
    }

    #[test]
    fn replace_updates_size_and_skips_oversized() {
        let mut c = ByteLru::new(10);
        c.put(1, 'a', 4);
        c.put(1, 'b', 6);
        assert_eq!(c.bytes(), 6);
        c.put(2, 'x', 11);
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn retain_drops_matching_keys() {
        let mut c = ByteLru::new(100);
        c.put((1, 0), 'a', 5);
        c.put((2, 0), 'b', 5);
        c.retain(|(d, _)| *d != 1);
        assert_eq!(c.len(), 1);
        assert_eq!(c.bytes(), 5);
    }
}
