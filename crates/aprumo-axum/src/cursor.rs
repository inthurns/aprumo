//! The list cursor: where the next page
//! starts, encrypted with XChaCha20-Poly1305 so that the caller learns
//! nothing from it. It may hold the id of a row the caller cannot read
//! (a UUIDv7 tells an id and a time), and it never shows.
//!
//! The associated data (domain `aprumo/cursor/v1`) binds it to the root,
//! the actor (and whom it acts for), the read model, its order and the
//! filters: used in any other context,
//! tampered with or past [`CURSOR_TTL`], it is refused, always the same way.
// Refs: plan-leitura L2; decision 6.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aprumo::id::RootId;
use aprumo::principal::{Actor, Delegator};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};

/// How long a cursor is accepted after its page was served.
pub const CURSOR_TTL: Duration = Duration::from_secs(15 * 60);

/// Bytes of a nonce.
const NONCE_BYTES: usize = 24;

/// Bytes of the plaintext: the position (16) and the expiry (8).
const PLAIN_BYTES: usize = 24;

/// A 32-byte cursor key. Its bytes never show (`Debug` prints none).
#[derive(Clone)]
pub struct CursorKey([u8; 32]);

impl CursorKey {
    /// A key from its bytes (from the app's secret store).
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Whether the key is all zeros (a placeholder, refused at startup).
    pub(crate) fn is_zero(&self) -> bool {
        self.0.iter().all(|b| *b == 0)
    }

    /// Whether two keys are the same (a rotation to the same key).
    /// In constant time: every byte is compared, whatever differs.
    // Refs: R27.
    pub(crate) fn same_as(&self, other: &CursorKey) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
    }
}

impl std::fmt::Debug for CursorKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CursorKey(..)")
    }
}

/// What a cursor is bound to.
pub struct Context<'a> {
    /// The root.
    pub root: RootId,
    /// Who asks (and for whom).
    pub actor: Actor,
    /// The read model.
    pub read_model: &'a str,
    /// Its order (`id_asc`, `id_desc`): a cursor never crosses orders.
    pub order: &'a str,
    /// The filters (the associated data sorts them: their order does not
    /// matter).
    pub filters: &'a [(String, String)],
}

impl Context<'_> {
    /// The associated data: a hash of every field, each length-prefixed.
    fn aad(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        let mut part = |bytes: &[u8]| {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        };
        part(b"aprumo/cursor/v1");
        part(&self.root.raw().to_be_bytes());
        part(self.actor.principal.kind.as_str().as_bytes());
        part(&self.actor.principal.id.to_be_bytes());
        match self.actor.on_behalf_of {
            None => part(b"self"),
            Some(Delegator::Person(id)) => {
                part(b"person");
                part(&id.to_be_bytes());
            }
            Some(Delegator::Role(id)) => {
                part(b"role");
                part(&id.to_be_bytes());
            }
        }
        part(self.read_model.as_bytes());
        part(self.order.as_bytes());
        let mut filters: Vec<&(String, String)> = self.filters.iter().collect();
        filters.sort();
        for (name, value) in filters {
            part(name.as_bytes());
            part(value.as_bytes());
        }
        hash.finalize().into()
    }
}

/// The cursor could not be made (no randomness).
#[derive(Debug, thiserror::Error)]
#[error("could not make a cursor")]
pub struct SealError;

/// A cursor for a page that starts after `after`, valid for [`CURSOR_TTL`]
/// from `now`. Every cursor has the same length.
pub fn seal(
    key: &CursorKey,
    context: &Context<'_>,
    after: u128,
    now: SystemTime,
) -> Result<String, SealError> {
    let expires = now
        .checked_add(CURSOR_TTL)
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .ok_or(SealError)?
        .as_secs();
    let mut plain = [0u8; PLAIN_BYTES];
    plain[..16].copy_from_slice(&after.to_be_bytes());
    plain[16..].copy_from_slice(&expires.to_be_bytes());
    let mut nonce = [0u8; NONCE_BYTES];
    getrandom::fill(&mut nonce).map_err(|_| SealError)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key.0).map_err(|_| SealError)?;
    let aad = context.aad();
    let sealed = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plain,
                aad: &aad,
            },
        )
        .map_err(|_| SealError)?;
    let mut out = nonce.to_vec();
    out.extend(sealed);
    Ok(URL_SAFE_NO_PAD.encode(out))
}

/// Where the page starts, if `text` is a cursor sealed with one of `keys`
/// for this `context` and not past its expiry at `now`. Anything else is
/// `None`, whatever the reason.
pub fn open(
    keys: &[&CursorKey],
    context: &Context<'_>,
    text: &str,
    now: SystemTime,
) -> Option<u128> {
    let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
    if bytes.len() <= NONCE_BYTES {
        return None;
    }
    let (nonce, sealed) = bytes.split_at(NONCE_BYTES);
    let nonce: [u8; NONCE_BYTES] = nonce.try_into().ok()?;
    let aad = context.aad();
    let plain = keys.iter().find_map(|key| {
        let cipher = XChaCha20Poly1305::new_from_slice(&key.0).ok()?;
        cipher
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: sealed,
                    aad: &aad,
                },
            )
            .ok()
    })?;
    let plain: [u8; PLAIN_BYTES] = plain.try_into().ok()?;
    let mut after = [0u8; 16];
    after.copy_from_slice(&plain[..16]);
    let mut expires = [0u8; 8];
    expires.copy_from_slice(&plain[16..]);
    let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs();
    if now >= u64::from_be_bytes(expires) {
        return None;
    }
    Some(u128::from_be_bytes(after))
}

#[cfg(test)]
mod tests {
    use super::{CURSOR_TTL, Context, CursorKey, open, seal};
    use aprumo::id::RootId;
    use aprumo::principal::{Actor, Delegator, Principal, PrincipalKind};
    use std::time::{Duration, SystemTime};

    type Failure = Box<dyn std::error::Error>;

    const ROW: u128 = 0x0193_0000_0000_7abc_8def_0123_4567_89ab;

    fn person(id: u128) -> Actor {
        Actor {
            principal: Principal {
                kind: PrincipalKind::Person,
                id,
            },
            on_behalf_of: None,
        }
    }

    fn filters(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn a_cursor_opens_only_in_its_own_context() -> Result<(), Failure> {
        let key = CursorKey::new([7; 32]);
        let now = SystemTime::now();
        let none = filters(&[("name", "a")]);
        let here = Context {
            root: RootId::from_raw(1),
            actor: person(10),
            read_model: "folders",
            order: "id_asc",
            filters: &none,
        };
        let cursor = seal(&key, &here, ROW, now)?;
        assert_eq!(open(&[&key], &here, &cursor, now), Some(ROW));
        // Another root, actor, agent, read model or filter: refused.
        let other_filters = filters(&[("name", "b")]);
        let agent = Actor {
            principal: Principal {
                kind: PrincipalKind::Agent,
                id: 10,
            },
            on_behalf_of: Some(Delegator::Person(11)),
        };
        let elsewhere = [
            Context {
                root: RootId::from_raw(2),
                ..here_like(&here)
            },
            Context {
                actor: person(11),
                ..here_like(&here)
            },
            Context {
                actor: agent,
                ..here_like(&here)
            },
            Context {
                read_model: "others",
                ..here_like(&here)
            },
            Context {
                order: "id_desc",
                ..here_like(&here)
            },
            Context {
                filters: &other_filters,
                ..here_like(&here)
            },
        ];
        for context in &elsewhere {
            assert_eq!(open(&[&key], context, &cursor, now), None);
        }
        // Tampered (any byte), expired, or under another key: refused.
        let mut tampered: Vec<char> = cursor.chars().collect();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == 'A' { 'B' } else { 'A' };
        let tampered: String = tampered.into_iter().collect();
        assert_eq!(open(&[&key], &here, &tampered, now), None);
        let later = now + CURSOR_TTL + Duration::from_secs(1);
        assert_eq!(open(&[&key], &here, &cursor, later), None);
        assert_eq!(open(&[&CursorKey::new([8; 32])], &here, &cursor, now), None);
        assert_eq!(open(&[&key], &here, "not a cursor", now), None);
        Ok(())
    }

    fn here_like<'a>(context: &Context<'a>) -> Context<'a> {
        Context {
            root: context.root,
            actor: context.actor,
            read_model: context.read_model,
            order: context.order,
            filters: context.filters,
        }
    }

    #[test]
    fn a_key_rotation_keeps_the_pages_in_flight() -> Result<(), Failure> {
        let old = CursorKey::new([1; 32]);
        let new = CursorKey::new([2; 32]);
        let now = SystemTime::now();
        let context = Context {
            root: RootId::from_raw(1),
            actor: person(10),
            read_model: "folders",
            order: "id_asc",
            filters: &[],
        };
        let before = seal(&old, &context, ROW, now)?;
        // The new key seals; the old one still opens what it sealed.
        assert_eq!(open(&[&new, &old], &context, &before, now), Some(ROW));
        let after = seal(&new, &context, ROW, now)?;
        assert_eq!(open(&[&new, &old], &context, &after, now), Some(ROW));
        // Once the old key is dropped, its cursors are refused.
        assert_eq!(open(&[&new], &context, &before, now), None);
        Ok(())
    }

    #[test]
    fn a_cursor_tells_nothing_of_the_row_it_stopped_at() -> Result<(), Failure> {
        let key = CursorKey::new([7; 32]);
        let now = SystemTime::now();
        let context = Context {
            root: RootId::from_raw(1),
            actor: person(10),
            read_model: "folders",
            order: "id_asc",
            filters: &[],
        };
        let a = seal(&key, &context, ROW, now)?;
        let b = seal(&key, &context, ROW, now)?;
        let other = seal(&key, &context, 1, now)?;
        // The same position twice: two different cursors (random nonce).
        assert_ne!(a, b);
        // Every cursor has the same length, whatever the position.
        assert_eq!(a.len(), other.len());
        // Neither the id nor its time shows, in hex or in base64.
        use base64::Engine;
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&a)?;
        let id = ROW.to_be_bytes();
        assert!(!raw.windows(6).any(|w| id.windows(6).any(|i| i == w)));
        assert!(!a.contains(&format!("{ROW:032x}")[..12]));
        Ok(())
    }
}
