//! The join code of a display (ADR 45): the QR code that leads a phone to
//! the display's page, `HARBOUR/d/NAME`, drawn by the figurehead while
//! nothing is played. harbour keeps, per installation, the address of an
//! outside generator as a template, and how long each display shows its
//! code before the next one's turn; the captain gets both with the
//! displays, and fills the template in for each display.

use serde::{Deserialize, Serialize};

/// The longest template, in bytes.
pub const MAX_TEMPLATE: usize = 2048;

/// Seconds a display shows its code before the next one's turn, unless the
/// admin sets another time.
pub const DEFAULT_ROTATE: u32 = 60;

/// The longest turn an admin may set, in seconds.
pub const MAX_ROTATE: u32 = 3600;

/// The placeholders a template may hold, each filled in by [`fill`].
pub const PLACEHOLDERS: [&str; 3] = ["{url}", "{display}", "{width}"];

/// An installation's join codes as harbour gives them to its captain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinCodes {
    /// The generator's address with [`PLACEHOLDERS`]; empty for none.
    pub template: String,
    /// Seconds a display shows its code before the next one's turn while
    /// nothing is played; 0 for no turns.
    pub rotate: u32,
}

impl Default for JoinCodes {
    fn default() -> Self {
        JoinCodes {
            template: String::new(),
            rotate: DEFAULT_ROTATE,
        }
    }
}

/// Checks a template: empty, or an `https` address of at most
/// [`MAX_TEMPLATE`] bytes, without spaces or control characters, whose
/// braces only ever enclose one of the [`PLACEHOLDERS`].
pub fn check_template(template: &str) -> Result<(), String> {
    if template.is_empty() {
        return Ok(());
    }
    if template.len() > MAX_TEMPLATE {
        return Err(format!(
            "the template is longer than {MAX_TEMPLATE} characters"
        ));
    }
    let Some(rest) = template.strip_prefix("https://") else {
        return Err("the template is not an https address".into());
    };
    if rest.is_empty() || rest.starts_with(['/', '{', '?', '#']) {
        return Err("the template's address has no host".into());
    }
    if template
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("the template has spaces or control characters".into());
    }
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        let tail = &rest[at..];
        let Some(placeholder) = PLACEHOLDERS.iter().find(|p| tail.starts_with(**p)) else {
            return Err(format!(
                "the template has braces that are not one of {}",
                PLACEHOLDERS.join(", ")
            ));
        };
        rest = &tail[placeholder.len()..];
    }
    Ok(())
}

/// Fills a template in for one display: `{url}` with its page's address,
/// `{display}` with its name, both percent-encoded, and `{width}` with the
/// width in pixels wanted.
pub fn fill(template: &str, url: &str, display: &str, width: u32) -> String {
    let mut out = String::with_capacity(template.len() + url.len());
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let (value, len) = if tail.starts_with("{url}") {
            (encode(url), "{url}".len())
        } else if tail.starts_with("{display}") {
            (encode(display), "{display}".len())
        } else if tail.starts_with("{width}") {
            (width.to_string(), "{width}".len())
        } else {
            ("{".to_string(), 1)
        };
        out.push_str(&value);
        rest = &tail[len..];
    }
    out.push_str(rest);
    out
}

/// `text` percent-encoded: everything but letters, digits and `-._~`.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const WYLTKM: &str =
        "https://qr.deepcyber.de/render.png?content={url}&text={display}&width={width}";

    #[test]
    fn a_template_fills_in_for_each_display() {
        assert_eq!(
            fill(WYLTKM, "https://harbour.example/d/hall", "hall", 128),
            "https://qr.deepcyber.de/render.png?content=https%3A%2F%2Fharbour.example%2Fd%2Fhall\
             &text=hall&width=128"
        );
        // Each placeholder as often as it comes; text around stays.
        assert_eq!(
            fill(
                "https://g/{display}/{display}.png?w={width}",
                "u",
                "a b&c",
                7
            ),
            "https://g/a%20b%26c/a%20b%26c.png?w=7"
        );
        // Non-ASCII goes byte by byte; without placeholders nothing changes.
        assert_eq!(fill("https://g/{display}", "u", "ü", 1), "https://g/%C3%BC");
        assert_eq!(
            fill("https://g/plain.png", "u", "d", 1),
            "https://g/plain.png"
        );
    }

    #[test]
    fn a_template_is_an_https_address_with_known_placeholders() {
        assert_eq!(check_template(""), Ok(()));
        assert_eq!(check_template(WYLTKM), Ok(()));
        assert_eq!(check_template("https://g/{display}.png"), Ok(()));
        for wrong in [
            "http://qr.example/{url}",
            "qr.example/{url}",
            "https://",
            "https:///path",
            "https://{url}",
            "https://g/{name}",
            "https://g/{url",
            "https://g/url}",
            "https://g/{{url}}",
            "https://g/a b",
            "https://g/a\tb",
        ] {
            assert!(check_template(wrong).is_err(), "{wrong:?} passed");
        }
        let long = format!("https://g/{}", "a".repeat(MAX_TEMPLATE));
        assert!(check_template(&long).unwrap_err().contains("longer"));
        let longest = format!(
            "https://g/{}",
            "a".repeat(MAX_TEMPLATE - "https://g/".len())
        );
        assert_eq!(check_template(&longest), Ok(()));
    }

    #[test]
    fn without_a_word_from_harbour_there_is_no_template_and_the_usual_turn() {
        let codes: JoinCodes = serde_json::from_str(r#"{"template":"","rotate":60}"#).unwrap();
        assert_eq!(codes, JoinCodes::default());
        assert_eq!(codes.rotate, DEFAULT_ROTATE);
    }
}
