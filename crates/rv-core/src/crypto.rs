//! Kleine, gut getestete Bausteine über RustCrypto. Keine selbst gebauten Primitive.

use crate::{Error, Result};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 24;
pub const TAG_LEN: usize = 16;

/// 256-Bit-Schlüssel, der beim Verwerfen überschrieben wird.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretKey(pub [u8; KEY_LEN]);

impl SecretKey {
    pub fn random() -> Self {
        let mut k = [0u8; KEY_LEN];
        fill_random(&mut k);
        SecretKey(k)
    }
    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
    /// Leitet einen Unterschlüssel für einen Zweck ab (HKDF-SHA256).
    pub fn derive(&self, info: &[u8]) -> SecretKey {
        let hk = Hkdf::<Sha256>::new(None, &self.0);
        let mut out = [0u8; KEY_LEN];
        hk.expand(info, &mut out)
            .expect("32 Byte sind gültige HKDF-Länge");
        SecretKey(out)
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(***)")
    }
}

pub fn fill_random(buf: &mut [u8]) {
    rand::fill(buf);
}

pub fn random_array<const N: usize>() -> [u8; N] {
    let mut a = [0u8; N];
    fill_random(&mut a);
    a
}

/// Argon2id: speicherharte Schlüsselableitung.
pub fn argon2id(secret: &[u8], salt: &[u8], m_kib: u32, t: u32, p: u32) -> Result<SecretKey> {
    use argon2::{Algorithm, Argon2, Params, Version};
    let params =
        Params::new(m_kib, t, p, Some(KEY_LEN)).map_err(|e| Error::Params(e.to_string()))?;
    let a = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; KEY_LEN];
    a.hash_password_into(secret, salt, &mut out)
        .map_err(|e| Error::Params(e.to_string()))?;
    Ok(SecretKey(out))
}

/// Verschlüsselt mit zufälliger Nonce. Ausgabe: nonce || ciphertext || tag.
pub fn seal(key: &SecretKey, plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let nonce: [u8; NONCE_LEN] = random_array();
    let mut out = Vec::with_capacity(NONCE_LEN + plaintext.len() + TAG_LEN);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&seal_with_nonce(key, &nonce, plaintext, aad));
    out
}

pub fn open(key: &SecretKey, data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if data.len() < NONCE_LEN + TAG_LEN {
        return Err(Error::Decrypt);
    }
    let (nonce, ct) = data.split_at(NONCE_LEN);
    open_with_nonce(key, nonce.try_into().unwrap(), ct, aad)
}

pub fn seal_with_nonce(key: &SecretKey, nonce: &[u8; NONCE_LEN], pt: &[u8], aad: &[u8]) -> Vec<u8> {
    let c = XChaCha20Poly1305::new(key.as_bytes().into());
    c.encrypt(&XNonce::from(*nonce), Payload { msg: pt, aad })
        .expect("Verschlüsselung schlägt bei gültiger Länge nicht fehl")
}

pub fn open_with_nonce(
    key: &SecretKey,
    nonce: &[u8; NONCE_LEN],
    ct: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let c = XChaCha20Poly1305::new(key.as_bytes().into());
    c.decrypt(&XNonce::from(*nonce), Payload { msg: ct, aad })
        .map_err(|_| Error::Decrypt)
}

/// SHA-256 als Hilfsfunktion (z. B. für Header-Bindung).
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    use sha2::Digest;
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip() {
        let k = SecretKey::random();
        let ct = seal(&k, b"hallo", b"aad");
        assert_eq!(open(&k, &ct, b"aad").unwrap(), b"hallo");
    }

    #[test]
    fn wrong_aad_or_key_fails() {
        let k = SecretKey::random();
        let ct = seal(&k, b"hallo", b"aad");
        assert!(open(&k, &ct, b"xxx").is_err());
        assert!(open(&SecretKey::random(), &ct, b"aad").is_err());
    }

    #[test]
    fn tampering_detected() {
        let k = SecretKey::random();
        let mut ct = seal(&k, b"hallo welt", b"");
        let n = ct.len();
        ct[n - 20] ^= 1;
        assert!(open(&k, &ct, b"").is_err());
    }

    #[test]
    fn argon2_deterministic() {
        let a = argon2id(b"pw", b"saltsaltsalt1234", 64, 1, 1).unwrap();
        let b = argon2id(b"pw", b"saltsaltsalt1234", 64, 1, 1).unwrap();
        let c = argon2id(b"pw2", b"saltsaltsalt1234", 64, 1, 1).unwrap();
        assert_eq!(a.as_bytes(), b.as_bytes());
        assert_ne!(a.as_bytes(), c.as_bytes());
    }

    #[test]
    fn derive_differs_per_info() {
        let k = SecretKey::random();
        assert_ne!(k.derive(b"a").as_bytes(), k.derive(b"b").as_bytes());
    }
}
