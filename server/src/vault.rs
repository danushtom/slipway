//! Keeps the secrets of pipelines. They are encrypted before they reach the database, with a
//! key that is not in it, so a copy of the database alone gives nothing away.

use std::{io::Write, path::Path};

use chacha20poly1305::{
    Key, XChaCha20Poly1305, XNonce,
    aead::{Aead, AeadCore, KeyInit, OsRng, Payload},
};

use crate::error::{ApiError, ApiResult};

const NONCE: usize = 24;

pub struct Vault(XChaCha20Poly1305);

fn damaged(what: &str) -> std::io::Error {
    std::io::Error::other(format!("{what} must hold 64 hexadecimal digits"))
}

impl Vault {
    /// Takes the key from `given`, or from a file in the data folder that is made on the
    /// first start.
    pub fn open(data_dir: &Path, given: Option<&str>) -> std::io::Result<Self> {
        let read =
            |text: &str| -> Option<[u8; 32]> { hex::decode(text.trim()).ok()?.try_into().ok() };
        if let Some(given) = given {
            let key = read(given).ok_or_else(|| damaged("SLIPWAY_SECRET_KEY"))?;
            return Ok(Self::new(key));
        }
        let path = data_dir.join("secret.key");
        if !path.exists() {
            std::fs::create_dir_all(data_dir)?;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let key = XChaCha20Poly1305::generate_key(&mut OsRng);
            options
                .open(&path)?
                .write_all(hex::encode(key).as_bytes())?;
        }
        let key = read(&std::fs::read_to_string(&path)?);
        Ok(Self::new(key.ok_or_else(|| damaged("secret.key"))?))
    }

    fn new(key: [u8; 32]) -> Self {
        Self(XChaCha20Poly1305::new(Key::from_slice(&key)))
    }

    /// `place` says where the secret belongs. It cannot be read as if it were somewhere else.
    pub fn lock(&self, secret: &str, place: &str) -> ApiResult<Vec<u8>> {
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let payload = Payload {
            msg: secret.as_bytes(),
            aad: place.as_bytes(),
        };
        let sealed = self.0.encrypt(&nonce, payload);
        let sealed = sealed.map_err(|_| ApiError::Internal("could not encrypt".into()))?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn unlock(&self, sealed: &[u8], place: &str) -> ApiResult<String> {
        let wrong = || ApiError::Internal("a secret cannot be read with this key".into());
        let (nonce, sealed) = sealed.split_at_checked(NONCE).ok_or_else(wrong)?;
        let payload = Payload {
            msg: sealed,
            aad: place.as_bytes(),
        };
        let secret = self
            .0
            .decrypt(XNonce::from_slice(nonce), payload)
            .map_err(|_| wrong())?;
        String::from_utf8(secret).map_err(|_| wrong())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_open_only_with_their_key_and_in_their_place() {
        let (one, two) = (Vault::new([1; 32]), Vault::new([2; 32]));
        let sealed = one.lock("hunter2", "web/KEY").unwrap();
        assert!(!sealed.windows(7).any(|part| part == b"hunter2"));
        assert_ne!(sealed, one.lock("hunter2", "web/KEY").unwrap());
        assert_eq!(one.unlock(&sealed, "web/KEY").unwrap(), "hunter2");
        assert!(two.unlock(&sealed, "web/KEY").is_err());
        assert!(one.unlock(&sealed, "web/OTHER").is_err());
        assert!(one.unlock(&sealed[..10], "web/KEY").is_err());
    }
}
