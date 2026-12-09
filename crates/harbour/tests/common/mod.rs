//! A captain's key and its login, for the tests.

// Test code throughout, but `allow-unwrap-in-tests` only covers `#[test]`
// functions, and not every test file uses every piece.
#![allow(clippy::unwrap_used, dead_code)]

use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use pixelgischt::login::{PUBLIC_KEY, hex, host_of, message, unhex, write_key};
use ureq::Agent;

/// A captain's key, made for a test.
pub struct Captain(Ed25519KeyPair);

impl Captain {
    pub fn new() -> Captain {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Captain(Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap())
    }

    pub fn public(&self) -> [u8; PUBLIC_KEY] {
        self.0.public_key().as_ref().try_into().unwrap()
    }

    /// The public key as an admin registers it.
    pub fn written(&self) -> String {
        write_key(&self.public())
    }

    /// The status and body of a login at the harbour at `base` with a new
    /// challenge, signed for `host`.
    pub fn try_log_in_as(&self, base: &str, host: &str) -> (u16, String) {
        let agent: Agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let challenge: serde_json::Value = serde_json::from_str(
            &agent
                .post(format!("{base}/api/challenge"))
                .send("")
                .unwrap()
                .body_mut()
                .read_to_string()
                .unwrap(),
        )
        .unwrap();
        let challenge = challenge["challenge"].as_str().unwrap().to_string();
        let signature = self.0.sign(&message(host, &unhex(&challenge).unwrap()));
        let body = serde_json::json!({
            "key": self.written(),
            "challenge": challenge,
            "signature": hex(signature.as_ref()),
        });
        let mut response = agent
            .post(format!("{base}/api/login"))
            .send(&body.to_string())
            .unwrap();
        (
            response.status().as_u16(),
            response.body_mut().read_to_string().unwrap(),
        )
    }

    /// Logs in to the harbour at `base`: the session.
    pub fn log_in(&self, base: &str) -> String {
        let (status, body) = self.try_log_in_as(base, &host_of(base).unwrap());
        assert_eq!(status, 200, "{body}");
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        value["session"].as_str().unwrap().to_string()
    }
}
