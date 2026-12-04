//! Request signing for the `/typist/v1` connector API.
//!
//! Every signed request carries three headers:
//!
//! - `x-typist-device: <deviceId>`
//! - `x-typist-timestamp: <unix ms>`
//! - `x-typist-signature: hex(HMAC_SHA256(deviceSecret, canonical))`
//!
//! where `canonical` is
//!
//! ```text
//! ts + "\n" + METHOD + "\n" + pathWithQuery + "\n" + hex(SHA256(rawBody))
//! ```
//!
//! `pathWithQuery` always starts at `/typist/v1/...`, even when the server
//! is mounted under a prefix such as `/api`. An empty body hashes the empty
//! string. The device secret is used as its UTF-8 bytes, which is what
//! Node's `createHmac("sha256", secret)` does with a string key.
//!
//! Everything here is pure so it can be checked against fixed vectors.

use sha2::{Digest, Sha256};

pub const HEADER_DEVICE: &str = "x-typist-device";
pub const HEADER_TIMESTAMP: &str = "x-typist-timestamp";
pub const HEADER_SIGNATURE: &str = "x-typist-signature";

/// SHA-256 block size in bytes (the HMAC key is padded to this length).
const BLOCK_SIZE: usize = 64;

/// Lower-case hex encoding.
pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

/// Lower-case hex SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    to_hex(&Sha256::digest(data))
}

/// HMAC-SHA256 (RFC 2104) of `message` under `key`.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        block[..digest.len()].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner_pad: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    let outer_pad: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();

    let mut inner = Sha256::new();
    inner.update(&inner_pad);
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(&outer_pad);
    outer.update(inner_hash);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// The string that is signed for one request.
pub fn canonical_string(
    timestamp_ms: i64,
    method: &str,
    path_with_query: &str,
    body: &[u8],
) -> String {
    format!(
        "{}\n{}\n{}\n{}",
        timestamp_ms,
        method.to_ascii_uppercase(),
        path_with_query,
        sha256_hex(body)
    )
}

/// Hex signature for one request.
pub fn sign(
    device_secret: &str,
    timestamp_ms: i64,
    method: &str,
    path_with_query: &str,
    body: &[u8],
) -> String {
    let canonical = canonical_string(timestamp_ms, method, path_with_query, body);
    to_hex(&hmac_sha256(device_secret.as_bytes(), canonical.as_bytes()))
}

/// Header values for a signed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    pub device: String,
    pub timestamp: String,
    pub signature: String,
}

pub fn signed_headers(
    device_id: &str,
    device_secret: &str,
    timestamp_ms: i64,
    method: &str,
    path_with_query: &str,
    body: &[u8],
) -> SignedHeaders {
    SignedHeaders {
        device: device_id.to_string(),
        timestamp: timestamp_ms.to_string(),
        signature: sign(device_secret, timestamp_ms, method, path_with_query, body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_encoding() {
        assert_eq!(to_hex(&[]), "");
        assert_eq!(to_hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
    }

    #[test]
    fn empty_body_hashes_the_empty_string() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 1
        assert_eq!(
            to_hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        // Test case 2
        assert_eq!(
            to_hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block size is hashed first.
        let long_key = [0xaa; 131];
        let message = b"Test Using Larger Than Block-Size Key - Hash Key First";
        assert_eq!(
            to_hex(&hmac_sha256(&long_key, message)),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn hmac_with_a_long_string_key_matches_node() {
        // crypto.createHmac("sha256", "a".repeat(100)).update("msg")
        let key = "a".repeat(100);
        assert_eq!(
            to_hex(&hmac_sha256(key.as_bytes(), b"msg")),
            "1b110355f805afa1c9cbb6cf7065062139d2fb7b9eb28c7ae7581ea99cff6b8e"
        );
    }

    #[test]
    fn canonical_string_layout() {
        let body = br#"{"projectId":"p1"}"#;
        let canonical = canonical_string(1764201600000, "post", "/typist/v1/transcripts", body);
        let expected = concat!(
            "1764201600000\nPOST\n/typist/v1/transcripts\n",
            "a4b5b524bbdb82b9431320a3a37c61f82e34f12a15cc7ecdae7e018cf1c9e348"
        );
        assert_eq!(canonical, expected);
    }

    // Expected values were produced independently with Node's crypto module:
    // createHmac("sha256", secret).update(canonical).digest("hex").
    #[test]
    fn signature_matches_reference_vectors() {
        let secret = "s3cr3t-device-secret";
        let body = br#"{"projectId":"p1"}"#;
        let post = sign(
            secret,
            1764201600000,
            "POST",
            "/typist/v1/transcripts",
            body,
        );
        assert_eq!(
            post,
            "ae516ea8d61285a4c4fbce105f9867ce196a83196d6549d8f9df1d02cd790778"
        );

        let calendar = "/typist/v1/calendar/upcoming?hours=12";
        let get = sign(secret, 1764201600000, "GET", calendar, b"");
        assert_eq!(
            get,
            "67261fe7221966b55aadc7a7f8c88f4f1ed0dc4797864f93bfcaa29a2f424430"
        );
    }

    #[test]
    fn signature_changes_with_every_input() {
        let base = sign("k", 1, "GET", "/typist/v1/me", b"");
        assert_ne!(base, sign("k2", 1, "GET", "/typist/v1/me", b""));
        assert_ne!(base, sign("k", 2, "GET", "/typist/v1/me", b""));
        assert_ne!(base, sign("k", 1, "DELETE", "/typist/v1/me", b""));
        assert_ne!(base, sign("k", 1, "GET", "/typist/v1/projects", b""));
        assert_ne!(base, sign("k", 1, "GET", "/typist/v1/me", b"x"));
    }

    #[test]
    fn signed_headers_carry_device_and_timestamp() {
        let h = signed_headers("dev-1", "k", 42, "GET", "/typist/v1/me", b"");
        assert_eq!(h.device, "dev-1");
        assert_eq!(h.timestamp, "42");
        assert_eq!(h.signature, sign("k", 42, "GET", "/typist/v1/me", b""));
        assert_eq!(h.signature.len(), 64);
    }
}
