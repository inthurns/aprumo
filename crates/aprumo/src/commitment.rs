//! Salted commitments for the event chain.
//!
//! The chain of Events never hashes values directly. It hashes a commitment:
//!
//! `SHA-256(domain ‖ len(domain) ‖ salt ‖ len(value) ‖ value)`
//!
//! with a fresh 128-bit salt for every occurrence (every Event and field).
//! The value and its salt are stored together, outside the chain. Deleting
//! both (redaction) leaves the commitment in the chain, which no longer
//! reveals anything: without the salt, even low-entropy values such as a
//! national ID number cannot be brute-forced from the commitment.

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Length of the salt in bytes (128 bits).
pub const SALT_LEN: usize = 16;

/// Random salt for one occurrence of a value.
#[derive(Clone, PartialEq, Eq)]
pub struct Salt([u8; SALT_LEN]);

impl Salt {
    /// Generates a fresh random salt from the operating system.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; SALT_LEN];
        getrandom::fill(&mut bytes)?;
        Ok(Self(bytes))
    }

    /// Rebuilds a salt read from storage.
    pub const fn from_bytes(bytes: [u8; SALT_LEN]) -> Self {
        Self(bytes)
    }

    /// Bytes, for storage next to the value.
    pub const fn as_bytes(&self) -> &[u8; SALT_LEN] {
        &self.0
    }
}

impl core::fmt::Debug for Salt {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Salt(<redacted>)")
    }
}

/// A commitment to a value. Safe to keep forever in the event chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Commitment([u8; 32]);

impl Commitment {
    /// Commits to `value` under `domain` (e.g. `"aprumo/event/Account.balance"`).
    pub fn new(domain: &str, salt: &Salt, value: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(domain.as_bytes());
        hasher.update((domain.len() as u64).to_be_bytes());
        hasher.update(salt.0);
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value);
        Self(hasher.finalize().into())
    }

    /// Checks, in constant time, that `value` and `salt` match this commitment.
    pub fn verify(&self, domain: &str, salt: &Salt, value: &[u8]) -> bool {
        let candidate = Self::new(domain, salt, value);
        self.0.ct_eq(&candidate.0).into()
    }

    /// Rebuilds a commitment read from storage.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Bytes, for storage in the chain.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOMAIN: &str = "aprumo/test/Person.cpf";

    fn salt(byte: u8) -> Salt {
        Salt::from_bytes([byte; SALT_LEN])
    }

    #[test]
    fn verifies_the_committed_value() {
        let s = salt(7);
        let c = Commitment::new(DOMAIN, &s, b"12345678900");
        assert!(c.verify(DOMAIN, &s, b"12345678900"));
    }

    #[test]
    fn rejects_another_value() {
        let s = salt(7);
        let c = Commitment::new(DOMAIN, &s, b"12345678900");
        assert!(!c.verify(DOMAIN, &s, b"12345678901"));
    }

    #[test]
    fn same_value_with_different_salts_gives_unlinkable_commitments() {
        let a = Commitment::new(DOMAIN, &salt(1), b"12345678900");
        let b = Commitment::new(DOMAIN, &salt(2), b"12345678900");
        assert_ne!(a, b);
    }

    #[test]
    fn domain_separation() {
        let s = salt(3);
        let a = Commitment::new("aprumo/test/A.x", &s, b"v");
        let b = Commitment::new("aprumo/test/B.x", &s, b"v");
        assert_ne!(a, b);
    }

    #[test]
    fn length_prefix_prevents_boundary_shifting() {
        let s = salt(4);
        let a = Commitment::new("ab", &s, b"c");
        let b = Commitment::new("a", &s, b"bc");
        assert_ne!(a, b);
    }

    #[test]
    fn generated_salts_differ() {
        let (Ok(a), Ok(b)) = (Salt::generate(), Salt::generate()) else {
            return;
        };
        assert_ne!(a.as_bytes(), b.as_bytes());
    }

    #[test]
    fn salt_debug_does_not_leak() {
        assert_eq!(format!("{:?}", salt(9)), "Salt(<redacted>)");
    }
}
