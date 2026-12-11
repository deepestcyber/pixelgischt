//! Where the captain is, as harbour tells it (ADR 29): asked at harbour's
//! URL for the installation, `/api/crew/INSTALLATION`, before each login.

use std::time::Duration;

use pixelgischt::login::{PIN, read_pin};
use serde::Deserialize;
use ureq::Agent;

/// How long harbour may take to answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Where the captain takes sailors, and the pin of its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bearing {
    pub address: String,
    pub pin: [u8; PIN],
}

/// Asks harbour where the captain is.
#[derive(Clone, Debug)]
pub struct Harbour {
    agent: Agent,
    url: String,
}

impl Harbour {
    /// `url` is harbour's for the installation, such as
    /// `https://harbour.example.org/api/crew/hall`.
    pub fn new(url: &str) -> Harbour {
        Harbour {
            agent: Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(TIMEOUT))
                .build()
                .into(),
            url: url.to_string(),
        }
    }

    /// The URL asked.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Where the captain is; an error says why harbour does not tell.
    pub fn ask(&self) -> Result<Bearing, String> {
        #[derive(Deserialize)]
        struct Told {
            address: Option<String>,
            pin: String,
        }
        let mut response = self
            .agent
            .get(&self.url)
            .call()
            .map_err(|e| format!("asking harbour: {e}"))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("reading harbour's answer: {e}"))?;
        if status != 200 {
            return Err(format!("harbour answers {status}: {}", body.trim()));
        }
        let told: Told =
            serde_json::from_str(&body).map_err(|e| format!("harbour's answer: {e}"))?;
        let pin = read_pin(&told.pin).map_err(|e| format!("harbour's answer: {e}"))?;
        let address = told
            .address
            .ok_or("the captain has not told harbour where it is yet")?;
        Ok(Bearing { address, pin })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use tiny_http::{Response, Server};

    /// A harbour that answers each request with the next of `answers`.
    fn harbour(answers: Vec<(u16, String)>) -> Harbour {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/api/crew/hall",
            server.server_addr().to_ip().unwrap()
        );
        thread::spawn(move || {
            for (status, body) in answers {
                let request = server.recv().unwrap();
                assert_eq!(request.url(), "/api/crew/hall");
                let response = Response::from_string(body).with_status_code(status);
                request.respond(response).unwrap();
            }
        });
        Harbour::new(&url)
    }

    #[test]
    fn harbour_tells_address_and_pin_or_why_not() {
        let pin = "sha256:".to_string() + &"ab".repeat(32);
        let told = format!(r#"{{"address":"[fd00::5]:1339","pin":"{pin}"}}"#);
        let unknown = format!(r#"{{"address":null,"pin":"{pin}"}}"#);
        let harbour = harbour(vec![
            (200, told),
            (200, unknown),
            (404, r#"{"error":"no such installation"}"#.into()),
            (200, r#"{"address":"x:1","pin":"sha256:ab"}"#.into()),
            (200, "nonsense".into()),
        ]);
        assert_eq!(
            harbour.ask(),
            Ok(Bearing {
                address: "[fd00::5]:1339".into(),
                pin: [0xab; 32],
            })
        );
        assert!(harbour.ask().unwrap_err().contains("not told"));
        assert!(harbour.ask().unwrap_err().contains("404"));
        assert!(harbour.ask().unwrap_err().contains("pin"));
        assert!(harbour.ask().is_err());
    }
}
