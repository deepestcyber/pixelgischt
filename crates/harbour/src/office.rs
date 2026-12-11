//! The harbour office (ADR 28): the pages under `/admin` where admins log
//! in and manage installations, their displays (ADR 32) and each other.
//! Plain HTML forms, no script. The session token is a cookie, `HttpOnly`, `Secure` and
//! `SameSite=Strict`, so that no other site can post a form with it.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::io::Read;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tiny_http::{Method, Request};

use crate::admins::{self, Admin, AdminError};
use crate::displays::{self, DisplayError, Fields};
use crate::installations::{self, InstallationError};
use crate::{Harbour, MAX_ADDRESSES, MAX_BODY, Reply, client, escape, header_value};

/// The session cookie's name.
pub const COOKIE: &str = "harbour_session";

/// Failed logins counted back this far.
pub const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);

/// Failed logins for one name from one sender in [`LOGIN_WINDOW`] before
/// that sender is refused for that name. Only the sender: someone who
/// knows an admin's name cannot lock the admin out.
pub const FAILED_LOGINS: usize = 5;

/// Failed logins from one sender in [`LOGIN_WINDOW`], whatever the names,
/// before it is refused.
pub const FAILED_LOGINS_FROM: usize = 20;

/// Logins checked at once. Each costs an Argon2 hash, 19 MiB and some
/// milliseconds of a core; more wait for nothing and get 503.
pub const CHECKING: usize = 4;

/// The sender of a request, as far as limits go: an IPv4 address, or the
/// /64 of an IPv6 address, which one host usually has whole.
pub fn sender(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let bits = u128::from(v6) & !((1u128 << 64) - 1);
                IpAddr::V6(bits.into())
            }
        },
    }
}

/// Recent failed logins, by sender.
#[derive(Default)]
pub(crate) struct Failures {
    pairs: HashMap<(String, IpAddr), VecDeque<Instant>>,
    senders: HashMap<IpAddr, VecDeque<Instant>>,
}

/// How many of `key`'s times are recent, dropping the others.
fn recent<K: Hash + Eq>(map: &mut HashMap<K, VecDeque<Instant>>, key: &K, now: Instant) -> usize {
    let Some(times) = map.get_mut(key) else {
        return 0;
    };
    while times
        .front()
        .is_some_and(|t| now.duration_since(*t) >= LOGIN_WINDOW)
    {
        times.pop_front();
    }
    times.len()
}

fn note<K: Hash + Eq>(map: &mut HashMap<K, VecDeque<Instant>>, key: K, now: Instant) {
    if map.len() >= MAX_ADDRESSES {
        map.retain(|_, times| {
            times
                .back()
                .is_some_and(|t| now.duration_since(*t) < LOGIN_WINDOW)
        });
    }
    map.entry(key).or_default().push_back(now);
}

impl Failures {
    /// Whether the sender of `from` failed too often lately, for `name` or
    /// at all.
    pub(crate) fn blocked(&mut self, name: &str, from: IpAddr, now: Instant) -> bool {
        let from = sender(from);
        recent(&mut self.pairs, &(name.to_string(), from), now) >= FAILED_LOGINS
            || recent(&mut self.senders, &from, now) >= FAILED_LOGINS_FROM
    }

    pub(crate) fn fail(&mut self, name: &str, from: IpAddr, now: Instant) {
        let from = sender(from);
        note(&mut self.pairs, (name.to_string(), from), now);
        note(&mut self.senders, from, now);
    }
}

/// A place among the [`CHECKING`] logins checked at once; given back when
/// dropped.
pub(crate) struct Checking<'a>(&'a AtomicUsize);

impl<'a> Checking<'a> {
    /// A place, if one is free.
    pub(crate) fn take(count: &'a AtomicUsize) -> Option<Checking<'a>> {
        if count.fetch_add(1, Ordering::AcqRel) >= CHECKING {
            count.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Checking(count))
    }
}

impl Drop for Checking<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Answers a request under `/admin`; `rest` is the path after it.
pub(crate) fn route(harbour: &Harbour, request: &mut Request, rest: &[&str], query: &str) -> Reply {
    let token = cookie(request);
    let admin = match token.as_deref().map(|t| admins::session(&harbour.db, t)) {
        Some(Ok(admin)) => admin,
        Some(Err(e)) => return trouble(e),
        None => None,
    };
    match (request.method(), rest, admin) {
        (Method::Get, [] | [""], None) => login_page(200, ""),
        (Method::Get, [] | [""], Some(admin)) => overview(harbour, &admin, ""),
        (Method::Get, ["display"], Some(admin)) => {
            let name = parse_form(query)
                .and_then(|mut q| q.remove("name"))
                .unwrap_or_default();
            match displays::get(&harbour.db, &name) {
                Ok(Some(d)) => {
                    let fields = Fields {
                        name: d.name.clone(),
                        address: d.address,
                        title: d.title,
                        description: d.description,
                    };
                    display_page(&admin, 200, &d.name, &fields, "", false)
                }
                Ok(None) => Reply::error(404, "no such display"),
                Err(e) => trouble(e),
            }
        }
        (Method::Post, ["login"], _) => login(harbour, request),
        // For the phones' page: whether an admin is logged in, and an
        // operator ticket for the installation of a display.
        (Method::Get, ["me"], Some(admin)) => {
            Reply::json(200, &serde_json::json!({ "admin": admin.name }))
        }
        (Method::Get, ["me"], None) => Reply::error(403, "not logged in"),
        (Method::Post, ["ticket"], None) => Reply::error(403, "not logged in"),
        (Method::Post, ["ticket"], Some(admin)) => ticket(harbour, &admin, query),
        (Method::Post, _, None) => login_page(403, "Log in first."),
        (Method::Post, ["logout"], Some(_)) => {
            if let Some(token) = token
                && let Err(e) = admins::logout(&harbour.db, &token)
            {
                return trouble(e);
            }
            Reply::see_other("/admin").with_header("Set-Cookie", end_cookie())
        }
        (Method::Post, what, Some(admin)) => {
            let form = match form(request) {
                Ok(form) => form,
                Err(reply) => return reply,
            };
            act(harbour, &admin, what, &form)
        }
        _ => Reply::error(404, "not found"),
    }
}

/// An operator ticket of `admin` for the installation of the display named
/// in `query`, `display=NAME`.
fn ticket(harbour: &Harbour, admin: &Admin, query: &str) -> Reply {
    let display = parse_form(query)
        .and_then(|mut q| q.remove("display"))
        .unwrap_or_default();
    let Some(installation) = harbour.home(&display) else {
        return Reply::error(404, "no installation has this display");
    };
    let issued = harbour
        .lock()
        .tickets
        .issue(installation, &admin.name, Instant::now());
    match issued {
        Some(ticket) => Reply::json(200, &serde_json::json!({ "ticket": ticket })),
        None => Reply::error(503, "too many tickets"),
    }
}

/// What an admin does with a form.
fn act(harbour: &Harbour, admin: &Admin, what: &[&str], form: &HashMap<String, String>) -> Reply {
    let field = |name: &str| form.get(name).map_or("", String::as_str);
    let db = &harbour.db;
    match what {
        ["installations"] => match installations::add(db, field("name")) {
            Ok(_) => Reply::see_other("/admin"),
            Err(e) => overview_or(harbour, admin, installation_error(e)),
        },
        ["installations", "key"] => {
            let key = match pixelgischt::login::read_key(field("key")) {
                Ok(key) => key,
                Err(e) => return overview_or(harbour, admin, Ok(format!("The key: {e}."))),
            };
            match installations::register(db, field("name"), &key) {
                Ok(id) => {
                    // The old key's sessions end now, and the address its
                    // captain told with them.
                    let mut state = harbour.lock();
                    state.login.end(id);
                    state.crews.remove(&id);
                    Reply::see_other("/admin")
                }
                Err(e) => overview_or(harbour, admin, installation_error(e)),
            }
        }
        ["displays"] => {
            let fields = display_fields(form);
            match displays::add(db, field("installation"), &fields) {
                Ok(()) => displays_changed(harbour),
                Err(e) => overview_or(harbour, admin, display_error(e)),
            }
        }
        ["displays", "change"] => {
            let (old, fields) = (field("old"), display_fields(form));
            let renamed = fields.name.trim() != old;
            if renamed && field("confirm") != "yes" {
                let warning = format!(
                    "Renaming breaks the display's QR code: /d/{old} stops working, and it \
                     needs a new one for /d/{}. Tick the box to rename.",
                    fields.name.trim()
                );
                return display_page(admin, 400, old, &fields, &warning, true);
            }
            match displays::change(db, old, &fields) {
                Ok(()) => displays_changed(harbour),
                Err(DisplayError::Db(e)) => trouble(e),
                Err(e) => display_page(admin, 400, old, &fields, &e.to_string(), renamed),
            }
        }
        ["displays", "remove"] => match displays::remove(db, field("name")) {
            Ok(()) => displays_changed(harbour),
            Err(e) => overview_or(harbour, admin, display_error(e)),
        },
        ["admins"] => match admins::add(db, field("name"), field("password")) {
            Ok(_) => Reply::see_other("/admin"),
            Err(e) => overview_or(harbour, admin, admin_error(e)),
        },
        ["admins", "remove"] => match admins::remove(db, field("name")) {
            Ok(()) => Reply::see_other("/admin"),
            Err(e) => overview_or(harbour, admin, admin_error(e)),
        },
        ["password"] => {
            match admins::check(db, &admin.name, field("current")) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    return overview_or(
                        harbour,
                        admin,
                        Ok("The current password is wrong.".into()),
                    );
                }
                Err(e) => return trouble(e),
            }
            if let Err(e) = admins::set_password(db, &admin.name, field("new")) {
                return overview_or(harbour, admin, admin_error(e));
            }
            // Every session ended, this one too: a new one.
            match admins::login(db, admin.id) {
                Ok(token) => {
                    Reply::see_other("/admin").with_header("Set-Cookie", session_cookie(&token))
                }
                Err(e) => trouble(e),
            }
        }
        _ => Reply::error(404, "not found"),
    }
}

/// What went wrong with a form: a message for the admin, or trouble with
/// the database to log.
type Failure = Result<String, String>;

fn installation_error(e: InstallationError) -> Failure {
    match e {
        InstallationError::Db(e) => Err(e.to_string()),
        e => Ok(e.to_string()),
    }
}

fn display_error(e: DisplayError) -> Failure {
    match e {
        DisplayError::Db(e) => Err(e.to_string()),
        e => Ok(e.to_string()),
    }
}

/// A display's fields from a form.
fn display_fields(form: &HashMap<String, String>) -> Fields {
    let field = |name: &str| form.get(name).cloned().unwrap_or_default();
    Fields {
        name: field("name"),
        address: field("address"),
        title: field("title"),
        description: field("description"),
    }
}

/// The displays changed: harbour and the captains learn of it; back to the
/// overview.
fn displays_changed(harbour: &Harbour) -> Reply {
    match harbour.displays_changed() {
        Ok(()) => Reply::see_other("/admin"),
        Err(e) => trouble(e),
    }
}

fn admin_error(e: AdminError) -> Failure {
    match e {
        AdminError::Db(_) | AdminError::Hash(_) => Err(e.to_string()),
        e => Ok(e.to_string()),
    }
}

/// The overview again with the message, or the trouble.
fn overview_or(harbour: &Harbour, admin: &Admin, failure: Failure) -> Reply {
    match failure {
        Ok(text) => {
            let mut reply = overview(harbour, admin, &text);
            reply.status = 400;
            reply
        }
        Err(e) => trouble(e),
    }
}

fn trouble(e: impl std::fmt::Display) -> Reply {
    eprintln!("harbour: office: {e}");
    page(
        500,
        "Trouble",
        "<p>harbour has trouble with its database.</p>",
    )
}

fn login(harbour: &Harbour, request: &mut Request) -> Reply {
    let Some(from) = client(harbour, request) else {
        return Reply::error(400, "no client address");
    };
    let form = match form(request) {
        Ok(form) => form,
        Err(reply) => return reply,
    };
    let name = form.get("name").map_or("", String::as_str);
    let password = form.get("password").map_or("", String::as_str);
    if harbour.lock().failures.blocked(name, from, Instant::now()) {
        return login_page(429, "Too many failed logins. Try again later.");
    }
    let Some(_place) = Checking::take(&harbour.checking) else {
        return login_page(503, "harbour is busy. Try again in a moment.");
    };
    match admins::check(&harbour.db, name, password) {
        Ok(Some(admin)) => match admins::login(&harbour.db, admin.id) {
            Ok(token) => {
                Reply::see_other("/admin").with_header("Set-Cookie", session_cookie(&token))
            }
            Err(e) => trouble(e),
        },
        Ok(None) => {
            harbour.lock().failures.fail(name, from, Instant::now());
            login_page(403, "Wrong name or password.")
        }
        Err(e) => trouble(e),
    }
}

fn session_cookie(token: &str) -> String {
    format!(
        "{COOKIE}={token}; Path=/admin; Max-Age={}; HttpOnly; Secure; SameSite=Strict",
        admins::SESSION
    )
}

fn end_cookie() -> String {
    format!("{COOKIE}=; Path=/admin; Max-Age=0; HttpOnly; Secure; SameSite=Strict")
}

/// The session token from the request's cookies.
fn cookie(request: &Request) -> Option<String> {
    let cookies = header_value(request, "Cookie")?;
    cookies.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == COOKIE && !value.is_empty()).then(|| value.to_string())
    })
}

/// Reads a form, `application/x-www-form-urlencoded`, of at most
/// [`MAX_BODY`] bytes.
fn form(request: &mut Request) -> Result<HashMap<String, String>, Reply> {
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Reply::error(400, "body"))?;
    if bytes.len() > MAX_BODY {
        return Err(Reply::error(413, "too large"));
    }
    let text = String::from_utf8(bytes).map_err(|_| Reply::error(400, "not UTF-8"))?;
    parse_form(&text).ok_or_else(|| Reply::error(400, "not a form"))
}

/// The fields of an url-encoded form; none for a bad encoding.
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

const STYLE: &str = "body{font-family:sans-serif;margin:1em;background:#111;color:#eee;\
    max-width:50em}table{border-collapse:collapse;margin-bottom:1em}\
    th,td{padding:.2em .8em;text-align:left}th{border-bottom:1px solid #666}\
    form{display:inline}fieldset{border:1px solid #444;margin:1em 0}\
    input,button,select,textarea{font-size:1em;margin:.2em}code{font-size:1.2em;word-break:break-all;\
    background:#222;padding:.3em}.message{color:#f84}";

fn page(status: u16, title: &str, body: &str) -> Reply {
    let mut reply = Reply::html(format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>harbour: {title}</title><style>{STYLE}</style></head><body>\
         <h1>{title}</h1>{body}</body></html>"
    ));
    reply.status = status;
    reply
}

fn message(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("<p class=\"message\">{}</p>", escape(text))
    }
}

fn login_page(status: u16, text: &str) -> Reply {
    page(
        status,
        "Log in",
        &format!(
            "{}<form method=\"post\" action=\"/admin/login\">\
             <p><label>Name <input name=\"name\" autocomplete=\"username\" required></label></p>\
             <p><label>Password <input name=\"password\" type=\"password\" \
             autocomplete=\"current-password\" required></label></p>\
             <p><button>Log in</button></p></form>",
            message(text)
        ),
    )
}

fn overview(harbour: &Harbour, admin: &Admin, text: &str) -> Reply {
    let all = match installations::list(&harbour.db) {
        Ok(all) => all,
        Err(e) => return trouble(e),
    };
    let names = match admins::list(&harbour.db) {
        Ok(names) => names,
        Err(e) => return trouble(e),
    };
    let keys = match installations::keys(&harbour.db) {
        Ok(keys) => keys,
        Err(e) => return trouble(e),
    };
    let shown = match displays::all(&harbour.db) {
        Ok(shown) => shown,
        Err(e) => return trouble(e),
    };
    let mut body = format!(
        "<p>Logged in as <b>{}</b>. <form method=\"post\" action=\"/admin/logout\">\
         <button>Log out</button></form></p>{}<h2>Installations</h2>",
        escape(&admin.name),
        message(text)
    );
    if all.is_empty() {
        body.push_str("<p>None yet.</p>");
    } else {
        body.push_str("<table><tr><th>Name</th><th>Displays</th><th>Captain's key</th></tr>");
        for (id, name) in &all {
            let links: Vec<String> = shown
                .iter()
                .filter(|d| d.installation == *id)
                .map(|d| format!("<a href=\"/d/{0}\">{0}</a>", escape(&d.name)))
                .collect();
            let key = keys.get(id).map_or_else(
                || "none yet".to_string(),
                |k| format!("<code>{}</code>", pixelgischt::login::write_key(k)),
            );
            body.push_str(&format!(
                "<tr><td>{0}</td><td>{1}</td><td>{2}<form method=\"post\" \
                 action=\"/admin/installations/key\"><input type=\"hidden\" name=\"name\" \
                 value=\"{0}\"><input name=\"key\" placeholder=\"ed25519:…, from captain key\" \
                 size=\"40\" required><button>Register</button></form></td></tr>",
                escape(name),
                links.join(" "),
                key
            ));
        }
        body.push_str("</table>");
    }
    body.push_str(
        "<fieldset><legend>New installation</legend><form method=\"post\" \
         action=\"/admin/installations\"><input name=\"name\" placeholder=\"name\" required>\
         <button>Make</button></form></fieldset><h2>Displays</h2>",
    );
    body.push_str(&displays_section(&all, &shown));
    body.push_str("<h2>Admins</h2><table>");
    for name in names.values() {
        body.push_str(&format!(
            "<tr><td>{0}</td><td><form method=\"post\" action=\"/admin/admins/remove\">\
             <input type=\"hidden\" name=\"name\" value=\"{0}\"><button>Remove</button>\
             </form></td></tr>",
            escape(name)
        ));
    }
    body.push_str(&format!(
        "</table><fieldset><legend>New admin</legend><form method=\"post\" \
         action=\"/admin/admins\"><input name=\"name\" placeholder=\"name\" required>\
         <input name=\"password\" type=\"password\" placeholder=\"password\" \
         autocomplete=\"new-password\" minlength=\"{min}\" required><button>Make</button>\
         </form></fieldset><fieldset><legend>Your password</legend><form method=\"post\" \
         action=\"/admin/password\"><input name=\"current\" type=\"password\" \
         placeholder=\"current\" autocomplete=\"current-password\" required>\
         <input name=\"new\" type=\"password\" placeholder=\"new\" autocomplete=\"new-password\" \
         minlength=\"{min}\" required><button>Change</button></form></fieldset>",
        min = admins::MIN_PASSWORD
    ));
    page(200, "harbour office", &body)
}

/// The displays, each with a link to change it, and the form for a new
/// one, for an installation of `all`.
fn displays_section(
    all: &std::collections::BTreeMap<installations::Id, String>,
    shown: &[displays::Display],
) -> String {
    let mut out = String::new();
    if shown.is_empty() {
        out.push_str("<p>None yet. The first of an installation is where its crew starts.</p>");
    } else {
        out.push_str(
            "<table><tr><th>Name</th><th>Title</th><th>Address</th><th>Installation</th>\
             <th></th></tr>",
        );
        for d in shown {
            let installation = all.get(&d.installation).map_or("?", String::as_str);
            out.push_str(&format!(
                "<tr><td><a href=\"/d/{0}\">{0}</a></td><td>{1}</td><td><code>{2}</code></td>\
                 <td>{3}</td><td><a href=\"/admin/display?name={0}\">Change</a></td></tr>",
                escape(&d.name),
                escape(&d.title),
                escape(&d.address),
                escape(installation)
            ));
        }
        out.push_str(
            "</table><p>The first display of each installation is where its crew \
             starts.</p>",
        );
    }
    if all.is_empty() {
        return out;
    }
    let options: String = all
        .values()
        .map(|name| format!("<option>{}</option>", escape(name)))
        .collect();
    out.push_str(&format!(
        "<fieldset><legend>New display</legend><form method=\"post\" \
         action=\"/admin/displays\"><p><label>Installation <select name=\"installation\">\
         {options}</select></label></p>{}<p><button>Add</button></p></form></fieldset>",
        display_inputs(&Fields::default())
    ));
    out
}

/// The inputs for a display's fields, filled with `fields`.
fn display_inputs(fields: &Fields) -> String {
    format!(
        "<p><label>Name <input name=\"name\" value=\"{}\" placeholder=\"foyer\" \
         pattern=\"[a-z0-9\\-]{{1,32}}\" required></label> lower-case letters, digits and -, \
         as in its QR code</p>\
         <p><label>Address <input name=\"address\" value=\"{}\" \
         placeholder=\"10.0.0.5:1337 or [fd00::5]:1337\" required></label> where it takes \
         Pixelflut, in the captain's network</p>\
         <p><label>Title <input name=\"title\" value=\"{}\" placeholder=\"Foyer im 1. OG\" \
         maxlength=\"{}\" size=\"40\" required></label></p>\
         <p><label>Description<br><textarea name=\"description\" rows=\"4\" cols=\"50\" \
         maxlength=\"{}\">{}</textarea></label><br>plain text, shown to the players</p>",
        escape(&fields.name),
        escape(&fields.address),
        escape(&fields.title),
        displays::MAX_TITLE,
        displays::MAX_DESCRIPTION,
        escape(&fields.description),
    )
}

/// The page to change display `old`, filled with `fields`; `confirm` asks
/// to tick a box before it is renamed.
fn display_page(
    admin: &Admin,
    status: u16,
    old: &str,
    fields: &Fields,
    text: &str,
    confirm: bool,
) -> Reply {
    let tick = if confirm {
        "<p><label><input type=\"checkbox\" name=\"confirm\" value=\"yes\" required> \
         Rename; the old QR code stops working</label></p>"
    } else {
        ""
    };
    let body = format!(
        "<p>Logged in as <b>{admin}</b>. <a href=\"/admin\">Back</a></p>{message}\
         <form method=\"post\" action=\"/admin/displays/change\">\
         <input type=\"hidden\" name=\"old\" value=\"{old}\">{inputs}{tick}\
         <p><button>Save</button></p></form>\
         <fieldset><legend>Remove</legend><form method=\"post\" \
         action=\"/admin/displays/remove\"><input type=\"hidden\" name=\"name\" \
         value=\"{old}\"><label><input type=\"checkbox\" required> Remove display {old}; \
         its QR code stops working</label> <button>Remove</button></form></fieldset>",
        admin = escape(&admin.name),
        message = message(text),
        old = escape(old),
        inputs = display_inputs(fields),
    );
    page(status, &format!("Display {}", escape(old)), &body)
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

    #[test]
    fn counts_failed_logins_per_name_and_address() {
        let mut failures = Failures::default();
        let now = Instant::now();
        let home: IpAddr = "10.0.0.1".parse().unwrap();
        let away: IpAddr = "10.0.0.2".parse().unwrap();
        for _ in 0..FAILED_LOGINS {
            assert!(!failures.blocked("anna", home, now));
            failures.fail("anna", home, now);
        }
        assert!(failures.blocked("anna", home, now));
        // Only for this sender: from elsewhere anna gets in, and this
        // sender may still try other names.
        assert!(!failures.blocked("anna", away, now));
        assert!(!failures.blocked("bert", home, now));
        // After the window, again.
        assert!(!failures.blocked("anna", home, now + LOGIN_WINDOW));
        // An address trying many names.
        let mut failures = Failures::default();
        for i in 0..FAILED_LOGINS_FROM {
            failures.fail(&format!("n{i}"), home, now);
        }
        assert!(failures.blocked("fresh", home, now));
        assert!(!failures.blocked("fresh", away, now));
    }

    #[test]
    fn senders_are_ipv4_addresses_or_ipv6_64s() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(sender(ip("203.0.113.9")), ip("203.0.113.9"));
        assert_eq!(sender(ip("2001:db8:1:2:aa:bb:cc:dd")), ip("2001:db8:1:2::"));
        assert_eq!(
            sender(ip("2001:db8:1:2::1")),
            sender(ip("2001:db8:1:2::ffff"))
        );
        assert_ne!(sender(ip("2001:db8:1:2::1")), sender(ip("2001:db8:1:3::1")));
        assert_eq!(sender(ip("::ffff:203.0.113.9")), ip("203.0.113.9"));
    }

    #[test]
    fn only_so_many_logins_are_checked_at_once() {
        let count = AtomicUsize::new(0);
        let places: Vec<_> = (0..CHECKING)
            .map(|_| Checking::take(&count).expect("a free place"))
            .collect();
        assert!(Checking::take(&count).is_none());
        assert_eq!(count.load(Ordering::Relaxed), CHECKING);
        drop(places);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert!(Checking::take(&count).is_some());
    }
}
