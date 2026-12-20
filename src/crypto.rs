//! Shared-key chat encryption for `/encrypt` and `/decrypt`.
//!
//! Messages are encrypted with ChaCha20-Poly1305 under a 32-byte key derived as
//! `SHA-256("tf2-chat-translator/enc/v1\0" || shared_key)` (the domain string keeps the app's old
//! name so tokens stay decryptable after the rename to TF2 Chat Companion). The wire format is pure ASCII so
//! it survives TF2 chat unmodified:
//!
//!   `ENC1.<base64url-nopad( nonce[12] || ciphertext || tag[16] )>`
//!
//! Two people who set the same shared key in the app can read each other's messages. The
//! plaintext never leaves the app; only the `ENC1.` token is posted to TF2.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use sha2::{Digest, Sha256};

pub const PREFIX: &str = "ENC1.";
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
/// Fixed overhead of an encrypted token in characters: prefix + base64url(nonce + tag).
pub const TOKEN_OVERHEAD_CHARS: usize = 5 + 38;

fn derive_key(shared_key: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"tf2-chat-translator/enc/v1\0");
    h.update(shared_key.trim().as_bytes());
    h.finalize().into()
}

/// Encrypts `plaintext` into an `ENC1.<base64url>` token.
pub fn encrypt(shared_key: &str, plaintext: &str) -> Result<String, String> {
    if shared_key.trim().is_empty() {
        return Err("No encryption key set".into());
    }
    if plaintext.is_empty() {
        return Err("Nothing to encrypt".into());
    }
    let key = derive_key(shared_key);
    let cipher = ChaCha20Poly1305::new((&key).into());
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut nonce_bytes).map_err(|e| format!("random generator failed: {e}"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|_| "encryption failed".to_string())?;
    let mut buf = Vec::with_capacity(NONCE_LEN + ct.len());
    buf.extend_from_slice(&nonce_bytes);
    buf.extend_from_slice(&ct);
    Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(buf)))
}

/// Exact character length of the token `encrypt` produces for a plaintext of `plain_len`
/// bytes: `ENC1.` + unpadded base64url(nonce 12 || ciphertext || tag 16).
pub fn token_len_for(plain_len: usize) -> usize {
    let raw = NONCE_LEN + plain_len + TAG_LEN;
    let groups = raw.div_ceil(3);
    let pad = (3 - raw % 3) % 3;
    PREFIX.len() + groups * 4 - pad
}

/// Splits `plaintext` into the fewest UTF-8-safe chunks whose ENC1 tokens each fit within
/// `budget` characters. More than one chunk means the message is sent as several separate
/// ENC1 token chat messages (each independently decryptable).
pub fn split_for_tokens(plaintext: &str, budget: usize) -> Vec<&str> {
    // Largest plaintext byte count whose token still fits the budget.
    let max_plain = (0..=plaintext.len())
        .take_while(|n| token_len_for(*n) <= budget)
        .last()
        .unwrap_or(0);
    let mut out = Vec::new();
    let mut rest = plaintext;
    while !rest.is_empty() {
        let mut end = 0usize;
        for (idx, ch) in rest.char_indices() {
            let next = idx + ch.len_utf8();
            if next > max_plain {
                break;
            }
            end = next;
        }
        if end == 0 {
            // One character is bigger than the budget allows: make progress anyway.
            end = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(rest.len());
        }
        // Prefer splitting after a whitespace char so words are not cut across two tokens
        // (the whitespace stays in the left chunk so the chunks still concatenate to the input).
        if end < rest.len() {
            if let Some(ws) = rest[..end].rfind(char::is_whitespace) {
                if ws > 0 {
                    let wlen = rest[ws..].chars().next().map(|c| c.len_utf8()).unwrap_or(0);
                    let cut = ws + wlen;
                    if cut <= end {
                        out.push(&rest[..cut]);
                        rest = &rest[cut..];
                        continue;
                    }
                }
            }
        }
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

/// Decrypts an `ENC1.<base64url>` token (or a chat line containing one).
pub fn decrypt(shared_key: &str, payload: &str) -> Result<String, String> {
    if shared_key.trim().is_empty() {
        return Err("no encryption key set".into());
    }
    let token = extract_token(payload).ok_or_else(|| "not an encrypted message".to_string())?;
    let b64 = &token[PREFIX.len()..];
    let raw = URL_SAFE_NO_PAD
        .decode(b64.as_bytes())
        .map_err(|_| "invalid ciphertext encoding".to_string())?;
    if raw.len() < NONCE_LEN + TAG_LEN {
        return Err("ciphertext too short".into());
    }
    let key = derive_key(shared_key);
    let cipher = ChaCha20Poly1305::new((&key).into());
    let nonce = Nonce::from_slice(&raw[..NONCE_LEN]);
    let pt = cipher
        .decrypt(nonce, &raw[NONCE_LEN..])
        .map_err(|_| "wrong key or corrupted message".to_string())?;
    String::from_utf8(pt).map_err(|_| "decrypted text is not valid UTF-8".to_string())
}

/// Finds the first `ENC1.<base64url>` token in a chat line (trailing punctuation ignored).
pub fn extract_token(text: &str) -> Option<&str> {
    let start = text.find(PREFIX)?;
    let rest = &text[start + PREFIX.len()..];
    let mut end = 0usize;
    for (i, c) in rest.char_indices() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if end < 16 {
        return None;
    }
    Some(&text[start..start + PREFIX.len() + end])
}

pub fn is_encrypted(text: &str) -> bool {
    extract_token(text).is_some()
}

/// Short stable fingerprint of a shared key ("AB12-CD34") so two people can check they typed
/// the same key without reading it out.
pub fn key_fingerprint(shared_key: &str) -> String {
    let f = derive_key(shared_key);
    let hex: String = f.iter().take(4).map(|b| format!("{b:02X}")).collect();
    format!("{}-{}", &hex[..4], &hex[4..8])
}

/// Generates a new random shared key: 24 symbols from an unambiguous alphabet in 4-char
/// groups (e.g. `K7QM-3XPD-…`).
pub fn generate_key() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut raw = [0u8; 24];
    if getrandom::getrandom(&mut raw).is_err() {
        return String::new();
    }
    let s: String = raw.iter().map(|b| ALPHABET[(*b & 31) as usize] as char).collect();
    s.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_with_same_key() {
        let key = "K7QM-3XPD-9TRW-2FHN";
        let token = encrypt(key, "Meet at the tower at 8").unwrap();
        assert!(token.starts_with(PREFIX));
        assert!(!token.contains(' '));
        assert_eq!(decrypt(key, &token).unwrap(), "Meet at the tower at 8");
    }

    #[test]
    fn unicode_roundtrip_and_embedded_token() {
        let key = "shared key with spaces";
        let token = encrypt(key, "Привет, как дела? 😀").unwrap();
        assert_eq!(decrypt(key, &format!("look {token} !!")).unwrap(), "Привет, как дела? 😀");
    }

    #[test]
    fn wrong_key_fails_and_tampering_fails() {
        let token = encrypt("key-one", "secret").unwrap();
        assert!(decrypt("key-two", &token).is_err());
        let mut t = token.clone();
        let last = t.pop().unwrap();
        t.push(if last == 'A' { 'B' } else { 'A' });
        assert!(decrypt("key-one", &t).is_err());
    }

    #[test]
    fn token_detection_and_fingerprint() {
        let token = encrypt("k", "hello world").unwrap();
        assert!(is_encrypted(&format!("prefix {token}.")));
        assert!(is_encrypted("just ENC1.abcdefghijklmnopqrstuv"));
        assert!(!is_encrypted("ENC1.short"));
        assert!(!is_encrypted("hello world"));
        assert_ne!(key_fingerprint("key-a"), key_fingerprint("key-b"));
        let f = key_fingerprint("key-a");
        assert_eq!(f.len(), 9);
        assert_eq!(f, key_fingerprint("key-a"));
    }

    #[test]
    fn generated_keys_are_well_formed() {
        let k = generate_key();
        assert_eq!(k.len(), 29); // 24 symbols + 5 dashes
        assert_eq!(k.split('-').count(), 6);
        assert_ne!(k, generate_key());
    }

    #[test]
    fn token_len_matches_encrypt() {
        for n in 1..=80usize {
            let s = "a".repeat(n);
            let t = encrypt("k", &s).unwrap();
            assert_eq!(t.chars().count(), token_len_for(n), "n={n}");
        }
        let emoji = "😀😀😀😀😀"; // 20 UTF-8 bytes
        let t = encrypt("k", emoji).unwrap();
        assert_eq!(t.chars().count(), token_len_for(emoji.len()));
    }

    #[test]
    fn split_for_tokens_makes_fitting_chunks() {
        let budget = 120;
        let long: String = (0..15).map(|i| format!("word{i:02} ")).collect();
        let chunks = split_for_tokens(&long, budget);
        assert!(chunks.len() > 1, "{chunks:?}");
        assert_eq!(chunks.concat(), long);
        for c in &chunks {
            assert!(token_len_for(c.len()) <= budget, "chunk too big: {c:?}");
            let t = encrypt("k", c).unwrap();
            assert!(t.chars().count() <= budget);
        }
        assert_eq!(split_for_tokens("meet at spawn", budget), vec!["meet at spawn"]);
        // unicode: char boundaries respected, chunks decrypt back to the original
        let uni = "Привет мир! ".repeat(12);
        let chunks = split_for_tokens(&uni, budget);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), uni);
        let joined: String = chunks
            .iter()
            .map(|c| decrypt("k", &encrypt("k", c).unwrap()).unwrap())
            .collect();
        assert_eq!(joined, uni);
    }
    #[test]
    fn long_encrypt_split_prefers_word_boundaries() {
        let text = "vous pouvez également ajouter le facteur de langue à chiffrer";
        let budget = 60;
        let chunks = split_for_tokens(text, budget);
        assert!(chunks.len() > 1, "{chunks:?}");
        assert_eq!(chunks.concat(), text, "chunks must reconstruct the plaintext");
        for c in &chunks {
            assert!(token_len_for(c.len()) <= budget, "{c:?}");
            assert!(!c.trim().is_empty(), "whitespace-only chunk: {c:?}");
        }
        // every word lands whole in one chunk (never cut across tokens)
        for w in text.split_whitespace() {
            assert!(
                chunks.iter().any(|c| c.split_whitespace().any(|x| x == w)),
                "word {w:?} broken across chunks: {chunks:?}"
            );
        }
    }

}
