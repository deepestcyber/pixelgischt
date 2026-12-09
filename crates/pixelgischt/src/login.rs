//! The captain's login to harbour (ADR 31): what the captain signs with its
//! Ed25519 key, and how its public key is written. The captain signs, harbour
//! checks; both build the message here, so they cannot drift apart.

/// The length of an Ed25519 public key, in bytes.
pub const PUBLIC_KEY: usize = 32;

/// How a public key is written: this prefix, then its bytes in hex.
pub const KEY_PREFIX: &str = "ed25519:";

/// Signed in front of everything else, so that a signature for a login can
/// be nothing else.
pub const CONTEXT: &[u8] = b"pixelgischt captain login 1\0";

/// What the captain signs to log in to the harbour at `host` with
/// `challenge`: [`CONTEXT`], the host's length (two bytes, big-endian) and
/// the host, then the challenge. `host` is as [`host_of`] gives it.
pub fn message(host: &str, challenge: &[u8]) -> Vec<u8> {
    let length = u16::try_from(host.len()).unwrap_or(u16::MAX);
    let mut message = Vec::with_capacity(CONTEXT.len() + 2 + host.len() + challenge.len());
    message.extend_from_slice(CONTEXT);
    message.extend_from_slice(&length.to_be_bytes());
    message.extend_from_slice(&host.as_bytes()[..usize::from(length)]);
    message.extend_from_slice(challenge);
    message
}

/// The host of a URL such as `https://harbour.example.org/`, as harbour sees
/// it in the `Host` header: lower case, the port only when it is not the
/// scheme's own. `None` for what is not an HTTP or HTTPS URL.
pub fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let default = match scheme.to_ascii_lowercase().as_str() {
        "http" => "80",
        "https" => "443",
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(normal_host(authority, default))
}

/// A `Host` header as harbour got it, made comparable with [`host_of`]:
/// lower case, without the port of HTTP or HTTPS. Behind a reverse proxy
/// the scheme is not known, so both default ports are left out.
pub fn host_header(header: &str) -> String {
    let host = normal_host(header.trim(), "80");
    normal_host(&host, "443")
}

fn normal_host(authority: &str, default: &str) -> String {
    let lower = authority.to_ascii_lowercase();
    match lower.rsplit_once(':') {
        // `[::1]:80` has its port after the bracket; `::1` alone has none.
        Some((host, port)) if port == default && (host.ends_with(']') || !host.contains(':')) => {
            host.to_string()
        }
        _ => lower,
    }
}

/// A public key as written: [`KEY_PREFIX`] and hex.
pub fn write_key(key: &[u8; PUBLIC_KEY]) -> String {
    format!("{KEY_PREFIX}{}", hex(key))
}

/// Reads a public key as [`write_key`] writes it; spaces around it are
/// fine.
pub fn read_key(text: &str) -> Result<[u8; PUBLIC_KEY], String> {
    let hex_digits = text
        .trim()
        .strip_prefix(KEY_PREFIX)
        .ok_or_else(|| format!("a key starts with {KEY_PREFIX}"))?;
    let bytes = unhex(hex_digits).ok_or("a key is hex digits after its prefix")?;
    bytes
        .try_into()
        .map_err(|_| format!("a key has {} hex digits", PUBLIC_KEY * 2))
}

/// `bytes` in lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of `text` in hex, either case; `None` for anything else.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            let digits = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(digits, 16).ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_holds_context_host_and_challenge() {
        let message = message("h.example", &[1, 2, 3]);
        assert!(message.starts_with(CONTEXT));
        let rest = &message[CONTEXT.len()..];
        assert_eq!(&rest[..2], &[0, 9]);
        assert_eq!(&rest[2..11], b"h.example");
        assert_eq!(&rest[11..], &[1, 2, 3]);
        // The host's length keeps host and challenge apart.
        assert_ne!(super::message("ab", b"c"), super::message("a", b"bc"));
    }

    #[test]
    fn the_host_of_a_url_matches_the_host_header() {
        let cases = [
            ("https://Harbour.Example.org", "harbour.example.org"),
            ("https://harbour.example.org/", "harbour.example.org"),
            ("https://harbour.example.org:443/x", "harbour.example.org"),
            (
                "https://harbour.example.org:8443",
                "harbour.example.org:8443",
            ),
            ("http://127.0.0.1:8787", "127.0.0.1:8787"),
            ("http://127.0.0.1:80", "127.0.0.1"),
            ("http://[::1]:8787", "[::1]:8787"),
            ("http://[::1]:80", "[::1]"),
        ];
        for (url, host) in cases {
            assert_eq!(host_of(url).as_deref(), Some(host), "{url}");
        }
        assert_eq!(host_header("harbour.example.org"), "harbour.example.org");
        assert_eq!(
            host_header("Harbour.example.org:443"),
            "harbour.example.org"
        );
        assert_eq!(host_header("127.0.0.1:8787"), "127.0.0.1:8787");
        assert_eq!(host_header("[::1]:80"), "[::1]");
        for url in ["ftp://h", "h.example", "https://", "https://user@h"] {
            assert_eq!(host_of(url), None, "{url}");
        }
    }

    #[test]
    fn keys_are_written_with_their_prefix_in_hex() {
        let key = [0xab; PUBLIC_KEY];
        let text = write_key(&key);
        assert_eq!(text, format!("ed25519:{}", "ab".repeat(32)));
        assert_eq!(
            read_key(&format!("  {}\n", text.to_uppercase().replace("ED", "ed"))),
            Ok(key)
        );
        assert!(read_key(&"ab".repeat(32)).is_err());
        assert!(read_key("ed25519:abc").is_err());
        assert!(read_key(&format!("ed25519:{}", "ab".repeat(31))).is_err());
        assert!(read_key(&format!("ed25519:{}", "zz".repeat(32))).is_err());
    }

    #[test]
    fn hex_goes_both_ways() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
        assert_eq!(unhex("000fFF"), Some(vec![0, 15, 255]));
        assert_eq!(unhex("0"), None);
        assert_eq!(unhex("+1"), None);
    }
}
