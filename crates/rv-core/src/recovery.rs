//! Notfall-Code: 160 Bit Zufall, als Crockford-Base32 mit Prüfzeichen,
//! z. B. `7K3QD-M2XHA-...` (7 Gruppen à 5 Zeichen). Tippfehler-tolerant beim Einlesen.

use crate::crypto::{fill_random, sha256};
use crate::{Error, Result};
use zeroize::{Zeroize, ZeroizeOnDrop};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SECRET_LEN: usize = 20; // 160 Bit
const DATA_CHARS: usize = 32; // 160 / 5
const CHECK_CHARS: usize = 3;

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct RecoveryCode([u8; SECRET_LEN]);

impl RecoveryCode {
    pub fn generate() -> Self {
        let mut b = [0u8; SECRET_LEN];
        fill_random(&mut b);
        RecoveryCode(b)
    }

    pub fn secret(&self) -> &[u8] {
        &self.0
    }

    fn check_chars(data: &[u8; SECRET_LEN]) -> [u8; CHECK_CHARS] {
        let h = sha256(&[b"rv/recovery-check", data]);
        let v = u16::from_be_bytes([h[0], h[1]]) as usize; // 15 Bit genügen
        [
            ALPHABET[(v >> 10) & 31],
            ALPHABET[(v >> 5) & 31],
            ALPHABET[v & 31],
        ]
    }

    /// Formatiert als `XXXXX-XXXXX-...` (35 Zeichen in 7 Gruppen).
    pub fn to_display(&self) -> String {
        let mut chars = Vec::with_capacity(DATA_CHARS + CHECK_CHARS);
        let mut acc: u64 = 0;
        let mut bits = 0;
        for &byte in &self.0 {
            acc = (acc << 8) | byte as u64;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                chars.push(ALPHABET[((acc >> bits) & 31) as usize]);
            }
        }
        chars.extend_from_slice(&Self::check_chars(&self.0));
        let mut out = String::new();
        for (i, c) in chars.iter().enumerate() {
            if i > 0 && i % 5 == 0 {
                out.push('-');
            }
            out.push(*c as char);
        }
        out
    }

    /// Liest einen Code ein. Ignoriert Leerzeichen/Bindestriche, Groß/Klein,
    /// und verwechselbare Zeichen (O→0, I/L→1, U→V).
    pub fn parse(s: &str) -> Result<Self> {
        let mut vals = Vec::with_capacity(DATA_CHARS + CHECK_CHARS);
        for c in s.chars() {
            if c.is_whitespace() || c == '-' || c == '_' {
                continue;
            }
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                'U' => 'V',
                o => o,
            };
            let v = ALPHABET
                .iter()
                .position(|&a| a as char == c)
                .ok_or(Error::InvalidRecoveryCode)?;
            vals.push(v as u8);
        }
        if vals.len() != DATA_CHARS + CHECK_CHARS {
            return Err(Error::InvalidRecoveryCode);
        }
        let mut out = [0u8; SECRET_LEN];
        let mut acc: u64 = 0;
        let mut bits = 0;
        let mut idx = 0;
        for &v in &vals[..DATA_CHARS] {
            acc = (acc << 5) | v as u64;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                out[idx] = ((acc >> bits) & 0xff) as u8;
                idx += 1;
            }
        }
        let expected = Self::check_chars(&out);
        let got: Vec<u8> = vals[DATA_CHARS..]
            .iter()
            .map(|&v| ALPHABET[v as usize])
            .collect();
        if got != expected {
            return Err(Error::InvalidRecoveryCode);
        }
        Ok(RecoveryCode(out))
    }
}

impl std::fmt::Debug for RecoveryCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryCode(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for _ in 0..200 {
            let c = RecoveryCode::generate();
            let s = c.to_display();
            assert_eq!(s.len(), 35 + 6);
            assert_eq!(RecoveryCode::parse(&s).unwrap().secret(), c.secret());
        }
    }

    #[test]
    fn tolerant_input() {
        let c = RecoveryCode::generate();
        let s = c
            .to_display()
            .to_lowercase()
            .replace('-', " ")
            .replace('0', "o")
            .replace('1', "l");
        assert_eq!(RecoveryCode::parse(&s).unwrap().secret(), c.secret());
    }

    #[test]
    fn typo_detected() {
        let c = RecoveryCode::generate();
        let mut s: Vec<char> = c.to_display().chars().collect();
        s[2] = if s[2] == 'A' { 'B' } else { 'A' };
        let s: String = s.into_iter().collect();
        // Mit 15 Prüfbits wird ein einzelner Tippfehler fast immer erkannt.
        assert!(RecoveryCode::parse(&s).is_err());
    }
}
