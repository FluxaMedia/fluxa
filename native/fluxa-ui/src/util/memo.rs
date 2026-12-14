use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, Default)]
pub struct Memo<T> {
    value: T,
    digest: OnceLock<u64>,
}

impl<T> Memo<T> {
    pub fn digest(&self, hash: impl FnOnce(&T) -> u64) -> u64 {
        *self.digest.get_or_init(|| hash(&self.value))
    }

    pub fn revision(&self) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.digest(|_| NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl<T> From<T> for Memo<T> {
    fn from(value: T) -> Self {
        Self {
            value,
            digest: OnceLock::new(),
        }
    }
}

impl<T> FromIterator<T> for Memo<Vec<T>> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self::from(Vec::from_iter(items))
    }
}

impl<T> Deref for Memo<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Memo<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.digest = OnceLock::new();
        &mut self.value
    }
}

impl<'a, T> IntoIterator for &'a Memo<Vec<T>> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.value.iter()
    }
}

impl<'a, T> IntoIterator for &'a mut Memo<Vec<T>> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.deref_mut().iter_mut()
    }
}

impl<T: serde::Serialize> serde::Serialize for Memo<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}

impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Memo<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::Memo;

    #[test]
    fn writing_through_the_value_forgets_the_digest() {
        let mut rows = Memo::from(vec![1u64]);
        let sum = |rows: &Vec<u64>| rows.iter().sum();
        assert_eq!(rows.digest(sum), 1);
        rows.push(2);
        assert_eq!(rows.digest(sum), 3);
    }
}
