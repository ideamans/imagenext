//! `gen admin-token`: a new token for the PHP package's `?setup` and
//! `?status` pages, and the line for `config.php` holding its SHA-256.

use sha2::{Digest, Sha256};

/// A random token (32 bytes, URL-safe base64 without padding: 43
/// characters) and its SHA-256 in lower-case hex.
pub fn new_token() -> Result<(String, String), String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| format!("no random numbers from the system: {e}"))?;
    let token = base64url(&b);
    Ok((token.clone(), sha256_hex(&token)))
}

pub fn sha256_hex(s: &str) -> String {
    let d = Sha256::digest(s.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// The line for `imagenext/config.php`.
pub fn config_php_line(hash: &str) -> String {
    format!("'admin_token_sha256' => '{hash}',")
}

fn base64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in b.chunks(3) {
        let n = chunk.len();
        let v =
            (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..=n {
            out.push(A[((v >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_hash() {
        let (t, h) = new_token().unwrap();
        assert_eq!(t.len(), 43);
        assert_eq!(h.len(), 64);
        assert_eq!(sha256_hex(&t), h);
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(base64url(b"\xff\xfe\xfd\xfc"), "__79_A");
    }
}
