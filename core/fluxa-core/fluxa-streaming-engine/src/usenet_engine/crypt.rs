use std::sync::{Arc, Mutex};

use aes::cipher::{BlockCipherDecrypt, KeyInit};
use aes::{Aes128, Aes256, Block};
use hmac::{Hmac, Mac};
use sha1::{Digest, Sha1};
use sha2::Sha256;

use super::UsenetError;

const MAX_RAR5_KDF: u8 = 20;
const MAX_SEVEN_KDF: u8 = 24;
const CACHED_KEYS: usize = 8;

pub enum Cipher {
    Aes128(Box<Aes128>),
    Aes256(Box<Aes256>),
}

impl Cipher {
    fn decrypt(&self, block: &mut Block) {
        match self {
            Self::Aes128(aes) => aes.decrypt_block(block),
            Self::Aes256(aes) => aes.decrypt_block(block),
        }
    }

    pub fn cbc(&self, iv: [u8; 16], data: &mut [u8]) {
        let mut previous = iv;
        for chunk in data.as_chunks_mut::<16>().0 {
            let mut block = Block::default();
            block.copy_from_slice(chunk.as_slice());
            let sealed: [u8; 16] = block.into();
            self.decrypt(&mut block);
            for ((out, byte), mask) in chunk.iter_mut().zip(block).zip(previous) {
                *out = byte ^ mask;
            }
            previous = sealed;
        }
    }
}

#[derive(Clone)]
pub struct Key {
    pub cipher: Arc<Cipher>,
    pub iv: [u8; 16],
}

#[derive(Clone, PartialEq, Eq)]
pub enum Recipe {
    Rar4 { salt: [u8; 8] },
    Rar5 { salt: [u8; 16], kdf: u8 },
    Seven { salt: Vec<u8>, power: u8 },
}

#[derive(Clone)]
struct Derived {
    cipher: Arc<Cipher>,
    iv: [u8; 16],
    check: [u8; 8],
}

pub struct Keyring {
    password: Option<String>,
    cache: Mutex<Vec<(Recipe, Derived)>>,
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn rar4(password: &str, salt: &[u8]) -> Derived {
    const ROUNDS: u32 = 0x40000;
    let mut seed = utf16le(password);
    seed.extend_from_slice(salt);
    let mut hash = Sha1::new();
    let mut iv = [0; 16];
    for round in 0..ROUNDS {
        hash.update(&seed);
        hash.update(&round.to_le_bytes()[..3]);
        if round % (ROUNDS / 16) == 0 {
            iv[(round / (ROUNDS / 16)) as usize] = hash.clone().finalize()[19];
        }
    }
    let digest = hash.finalize();
    let mut key = [0; 16];
    for (word, source) in key
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(digest.as_chunks::<4>().0)
    {
        *word = *source;
        word.reverse();
    }
    Derived {
        cipher: Arc::new(Cipher::Aes128(Box::new(Aes128::new(&key.into())))),
        iv,
        check: [0; 8],
    }
}

fn rar5(password: &str, salt: &[u8], kdf: u8) -> Result<Derived, UsenetError> {
    let prf = <Hmac<Sha256> as KeyInit>::new_from_slice(password.as_bytes())
        .map_err(|_| UsenetError::Password)?;
    let mut first = prf.clone();
    first.update(salt);
    first.update(&[0, 0, 0, 1]);
    let mut block: [u8; 32] = first.finalize().into_bytes().into();
    let mut total = block;
    let mut outputs = [[0; 32]; 3];
    for (output, rounds) in outputs.iter_mut().zip([(1u32 << kdf) - 1, 16, 16]) {
        for _ in 0..rounds {
            let mut next = prf.clone();
            next.update(&block);
            block = next.finalize().into_bytes().into();
            for (sum, byte) in total.iter_mut().zip(block) {
                *sum ^= byte;
            }
        }
        *output = total;
    }
    let mut check = [0; 8];
    for (i, byte) in outputs[2].iter().enumerate() {
        check[i % 8] ^= byte;
    }
    Ok(Derived {
        cipher: Arc::new(Cipher::Aes256(Box::new(Aes256::new(&outputs[0].into())))),
        iv: [0; 16],
        check,
    })
}

fn seven(password: &str, salt: &[u8], power: u8) -> Derived {
    let password = utf16le(password);
    let key: [u8; 32] = if power == 0x3f {
        let mut key = [0; 32];
        for (out, byte) in key.iter_mut().zip(salt.iter().chain(&password)) {
            *out = *byte;
        }
        key
    } else {
        let mut hash = Sha256::new();
        for round in 0..1u64 << power {
            hash.update(salt);
            hash.update(&password);
            hash.update(round.to_le_bytes());
        }
        hash.finalize().into()
    };
    Derived {
        cipher: Arc::new(Cipher::Aes256(Box::new(Aes256::new(&key.into())))),
        iv: [0; 16],
        check: [0; 8],
    }
}

impl Keyring {
    pub fn new(password: Option<String>) -> Self {
        Self {
            password,
            cache: Mutex::default(),
        }
    }

    async fn derive(&self, recipe: Recipe) -> Result<Derived, UsenetError> {
        let password = self.password.clone().ok_or(UsenetError::Password)?;
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(known, _)| *known == recipe)
            .map(|(_, derived)| derived.clone());
        if let Some(derived) = cached {
            return Ok(derived);
        }
        let too_slow = matches!(&recipe, Recipe::Rar5 { kdf, .. } if *kdf > MAX_RAR5_KDF)
            || matches!(&recipe, Recipe::Seven { power, .. } if *power > MAX_SEVEN_KDF && *power != 0x3f);
        if too_slow {
            return Err(UsenetError::UnsupportedArchive(
                "key derivation is too slow",
            ));
        }
        let work = recipe.clone();
        let derived = tokio::task::spawn_blocking(move || match work {
            Recipe::Rar4 { salt } => Ok(rar4(&password, &salt)),
            Recipe::Rar5 { salt, kdf } => rar5(&password, &salt, kdf),
            Recipe::Seven { salt, power } => Ok(seven(&password, &salt, power)),
        })
        .await
        .map_err(|_| UsenetError::Password)??;
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.truncate(CACHED_KEYS - 1);
        cache.insert(0, (recipe, derived.clone()));
        Ok(derived)
    }

    pub async fn key(
        &self,
        recipe: Recipe,
        iv: Option<[u8; 16]>,
        check: Option<[u8; 8]>,
    ) -> Result<Key, UsenetError> {
        let derived = self.derive(recipe).await?;
        if check.is_some_and(|check| check != derived.check) {
            return Err(UsenetError::Password);
        }
        Ok(Key {
            cipher: derived.cipher,
            iv: iv.unwrap_or(derived.iv),
        })
    }
}
