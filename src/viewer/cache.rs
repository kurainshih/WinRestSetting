//! 只留最近用過的幾筆，超過就把最舊的交還給呼叫端（要釋放顯示卡貼圖）。

use std::path::{Path, PathBuf};

pub struct Recent<V> {
    limit: usize,
    /// 舊的在前、新的在後。筆數少，直接找就好。
    entries: Vec<(PathBuf, V)>,
}

impl<V> Recent<V> {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Vec::new(),
        }
    }

    pub fn get(&self, path: &Path) -> Option<&V> {
        let (_, value) = self.entries.iter().find(|(key, _)| key == path)?;
        Some(value)
    }

    /// 標成剛用過，不會先被丟掉。
    pub fn touch(&mut self, path: &Path) {
        if let Some(at) = self.entries.iter().position(|(key, _)| key == path) {
            let entry = self.entries.remove(at);
            self.entries.push(entry);
        }
    }

    /// 放進一筆，回傳被擠掉（或被換掉）的內容。
    #[must_use]
    pub fn insert(&mut self, path: PathBuf, value: V) -> Vec<V> {
        let mut removed = Vec::new();
        if let Some(at) = self.entries.iter().position(|(key, _)| *key == path) {
            removed.push(self.entries.remove(at).1);
        }
        self.entries.push((path, value));
        while self.entries.len() > self.limit {
            removed.push(self.entries.remove(0).1);
        }
        removed
    }

    /// 全部清掉並交還。
    #[must_use]
    pub fn take_all(&mut self) -> Vec<V> {
        self.entries.drain(..).map(|(_, value)| value).collect()
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, value)| value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_the_least_recently_used() {
        let path = |name: &str| PathBuf::from(name);
        let mut cache = Recent::new(2);
        assert!(cache.insert(path("a"), 1).is_empty());
        assert!(cache.insert(path("b"), 2).is_empty());
        cache.touch(Path::new("a"));
        assert_eq!(cache.insert(path("c"), 3), [2]);
        assert_eq!(cache.insert(path("a"), 4), [1]);
        assert_eq!(
            (cache.get(Path::new("a")), cache.get(Path::new("b"))),
            (Some(&4), None)
        );
        assert_eq!(cache.take_all(), [3, 4]);
    }
}
