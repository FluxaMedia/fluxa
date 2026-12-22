use std::hash::{BuildHasher, Hash};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(u64);

fn hash(value: impl Hash) -> u64 {
    ahash::RandomState::with_seeds(0x1d, 0x51f0, 0x7c15, 0x9e37).hash_one(value)
}

impl Id {
    pub fn new(source: impl Hash) -> Self {
        Self(hash(source))
    }

    pub fn with(self, child: impl Hash) -> Self {
        Self(hash((self.0, hash(child))))
    }
}
