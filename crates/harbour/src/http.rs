//! harbour over HTTP (ADR 33): axum on tokio, the answers, the extractors
//! for the captain's session and the client's address, the bodies, and the
//! middleware every request passes.

use std::collections::HashMap;
use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;

use crate::installations::{self, Id};
use crate::{Harbour, MAX_BODY};

/// Serves harbour on `listener` until it fails: blocks, running tokio on
/// threads of its own. Phones and captains wait in their requests.
pub fn serve(listener: std::net::TcpListener, harbour: &Arc<Harbour>) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("harbour")
        .build()?;
    let app = router(Arc::clone(harbour));
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    })
}

/// Every route of harbour, with the middleware around them.
pub fn router(harbour: Arc<Harbour>) -> Router {
    crate::routes()
        .merge(crate::office::routes())
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            harbour.settings.timing.request,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&harbour),
            count_active,
        ))
        // Nothing harbour says is to be kept: offers, sessions, pages
        // with forms.
        .layer(SetResponseHeaderLayer::if_not_present(
            CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .with_state(harbour)
}

pub(crate) async fn not_found() -> Reply {
    Reply::error(404, "not found")
}

/// Counts a request as served while it lives.
struct Active(Arc<Harbour>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Turns a request away with 503 when harbour serves as many as it takes
/// at once; counts it while it is served, its wait included.
async fn count_active(
    State(harbour): State<Arc<Harbour>>,
    request: Request,
    next: Next,
) -> Response {
    if harbour.active.fetch_add(1, Ordering::Relaxed) >= harbour.settings.limits.requests {
        harbour.active.fetch_sub(1, Ordering::Relaxed);
        return Reply::error(503, "busy").into_response();
    }
    let _active = Active(Arc::clone(&harbour));
    next.run(request).await
}

/// Runs `f`, which may use the database or hash a password, on a thread
/// for blocking work, off the threads that serve the requests.
pub(crate) async fn blocking<T, F>(harbour: &Arc<Harbour>, f: F) -> T
where
    F: FnOnce(&Harbour) -> T + Send + 'static,
    T: Send + 'static,
{
    let harbour = Arc::clone(harbour);
    tokio::task::spawn_blocking(move || f(&harbour))
        .await
        .expect("no request panics")
}

/// What a request gets back.
pub(crate) struct Reply {
    pub(crate) status: u16,
    kind: &'static str,
    body: String,
    headers: Vec<(&'static str, String)>,
}

impl Reply {
    pub(crate) fn json(status: u16, value: &impl Serialize) -> Reply {
        Reply {
            status,
            kind: "application/json",
            body: serde_json::to_string(value).expect("plain structs encode"),
            headers: Vec::new(),
        }
    }

    pub(crate) fn error(status: u16, message: &str) -> Reply {
        Reply::json(status, &serde_json::json!({ "error": message }))
    }

    pub(crate) fn empty(status: u16) -> Reply {
        Reply {
            status,
            kind: "text/plain",
            body: String::new(),
            headers: Vec::new(),
        }
    }

    pub(crate) fn html(body: String) -> Reply {
        Reply {
            status: 200,
            kind: "text/html; charset=utf-8",
            body,
            headers: Vec::new(),
        }
    }

    /// 303 to `location`, after a form.
    pub(crate) fn see_other(location: &str) -> Reply {
        Reply::empty(303).with_header("Location", location.to_string())
    }

    pub(crate) fn with_header(mut self, name: &'static str, value: String) -> Reply {
        self.headers.push((name, value));
        self
    }
}

impl IntoResponse for Reply {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).expect("harbour's statuses are proper");
        let mut response = (status, self.body).into_response();
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(self.kind));
        for (name, value) in self.headers {
            headers.append(
                HeaderName::from_bytes(name.as_bytes()).expect("harbour's header names are proper"),
                HeaderValue::from_str(&value).expect("harbour's header values are plain ASCII"),
            );
        }
        response
    }
}

/// The installation whose captain's session the request carries; 403 for
/// none, or a session whose key is no longer the installation's.
pub(crate) struct Captain(pub(crate) Id);

impl FromRequestParts<Arc<Harbour>> for Captain {
    type Rejection = Reply;

    async fn from_request_parts(parts: &mut Parts, harbour: &Arc<Harbour>) -> Result<Self, Reply> {
        let refused = || Reply::error(403, "session");
        let given = header(&parts.headers, AUTHORIZATION.as_str()).unwrap_or("");
        let Some(token) = given.strip_prefix("Bearer ") else {
            return Err(refused());
        };
        let Some(session) = harbour.lock().login.session(token, Instant::now()) else {
            return Err(refused());
        };
        let installation = session.installation;
        let key = blocking(harbour, move |h| installations::key_of(&h.db, installation)).await;
        match key {
            Ok(Some(key)) if key == session.key => Ok(Captain(installation)),
            Ok(_) => Err(refused()),
            Err(e) => {
                eprintln!("harbour: looking up a key: {e}");
                Err(Reply::error(500, "database"))
            }
        }
    }
}

/// The client's address: the connection's, or behind a reverse proxy the
/// last entry of `X-Forwarded-For`, which the proxy appended.
pub(crate) struct Client(pub(crate) Option<IpAddr>);

impl FromRequestParts<Arc<Harbour>> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        harbour: &Arc<Harbour>,
    ) -> Result<Self, Infallible> {
        if harbour.settings.forwarded {
            let last = header(&parts.headers, "X-Forwarded-For")
                .and_then(|list| list.rsplit(',').next())
                .and_then(|last| last.trim().parse().ok());
            return Ok(Client(last));
        }
        let connection = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.ip());
        Ok(Client(connection))
    }
}

/// The first value of header `name`, if it is text.
pub(crate) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// A body of at most [`MAX_BODY`] bytes.
async fn read_body(body: Body) -> Result<axum::body::Bytes, Reply> {
    axum::body::to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| Reply::error(413, "too large"))
}

/// A JSON body of at most [`MAX_BODY`] bytes, whatever its content type.
pub(crate) async fn read_json<T: DeserializeOwned>(body: Body) -> Result<T, Reply> {
    let bytes = read_body(body).await?;
    serde_json::from_slice(&bytes).map_err(|e| Reply::error(400, &e.to_string()))
}

/// A form, `application/x-www-form-urlencoded`, of at most [`MAX_BODY`]
/// bytes.
pub(crate) async fn read_form(body: Body) -> Result<HashMap<String, String>, Reply> {
    let bytes = read_body(body).await?;
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| Reply::error(400, "not UTF-8"))?;
    parse_form(&text).ok_or_else(|| Reply::error(400, "not a form"))
}

/// The fields of an url-encoded form or query; none for a bad encoding.
pub(crate) fn parse_form(text: &str) -> Option<HashMap<String, String>> {
    let mut fields = HashMap::new();
    for pair in text.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        fields.insert(decode(name)?, decode(value)?);
    }
    Some(fields)
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(b) = rest.next() {
        match b {
            b'+' => bytes.push(b' '),
            b'%' => {
                let high = (rest.next()? as char).to_digit(16)?;
                let low = (rest.next()? as char).to_digit(16)?;
                bytes.push((high * 16 + low) as u8);
            }
            b => bytes.push(b),
        }
    }
    String::from_utf8(bytes).ok()
}

/// Field `name` of the query in `uri`, if any.
pub(crate) fn query_field(uri: &axum::http::Uri, name: &str) -> Option<String> {
    parse_form(uri.query().unwrap_or("")).and_then(|mut q| q.remove(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_url_encoded_forms() {
        let form = parse_form("name=anna&password=a+b%20c%26d%3D&empty=&bare").unwrap();
        assert_eq!(form["name"], "anna");
        assert_eq!(form["password"], "a b c&d=");
        assert_eq!(form["empty"], "");
        assert_eq!(form["bare"], "");
        assert_eq!(parse_form("").unwrap().len(), 0);
        assert_eq!(parse_form("x=%C3%A4").unwrap()["x"], "ä");
        assert!(parse_form("x=%zz").is_none());
        assert!(parse_form("x=%4").is_none());
        assert!(parse_form("x=%ff").is_none());
    }
}
