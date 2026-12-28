//! The harbour office (ADR 28): the pages under `/admin` where admins log
//! in and manage installations, their displays (ADR 32) and each other.
//! Plain HTML forms, no script; the pages are askama templates in
//! `templates/office/`. The session token is a cookie, `HttpOnly`, `Secure` and
//! `SameSite=Strict`, so that no other site can post a form with it.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use askama::Template;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::routing::{get, post};
use axum::{Form, Router};
use pixelgischt::join::{self, JoinCodes, MAX_ROTATE, MAX_TEMPLATE};
use serde::Deserialize;

use crate::admins::{self, Admin, AdminError};
use crate::displays::{self, DisplayError, Fields};
use crate::expeditions::{self, ExpeditionError, Kind};
use crate::games::{self, GameError};
use crate::http::{self, Client, Reply, blocking};
use crate::installations::{self, InstallationError};
use crate::telemetry::{self as live, Live};
use crate::{Harbour, MAX_ADDRESSES, unix_now, yeoman};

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

/// The routes under `/admin`. Pages are reached with GET; forms post to
/// the thing they change, and answer with the page to go on with.
pub(crate) fn routes() -> Router<Arc<Harbour>> {
    Router::new()
        .route("/admin", get(home))
        .route("/admin/", get(home))
        .route("/admin/login", post(login))
        .route("/admin/logout", post(logout))
        // For the phones' page: whether an admin is logged in, and an
        // operator ticket for the installation of a display.
        .route("/admin/me", get(me))
        .route("/admin/ticket", post(ticket))
        .route("/admin/installations", post(make_installation))
        .route("/admin/installations/{name}", get(installation))
        .route("/admin/installations/{name}/key", post(register_key))
        .route("/admin/installations/{name}/key/name", post(name_key))
        .route(
            "/admin/installations/{name}/remove",
            post(remove_installation),
        )
        .route("/admin/installations/{name}/telemetry", get(telemetry))
        .route("/admin/installations/{name}/displays", post(add_display))
        .route("/admin/displays/{name}", get(display).post(change_display))
        .route("/admin/displays/{name}/remove", post(remove_display))
        .route("/admin/displays/{name}/hidden", post(hide_display))
        .route(
            "/admin/installations/{name}/figurehead",
            post(set_figurehead),
        )
        .route("/admin/installations/{name}/own", post(set_own))
        .route("/admin/installations/{name}/join", post(set_join_codes))
        .route(
            "/admin/installations/{name}/expeditions",
            post(add_expedition),
        )
        .route(
            "/admin/installations/{name}/expeditions/{id}",
            post(change_expedition),
        )
        .route(
            "/admin/installations/{name}/expeditions/{id}/remove",
            post(remove_expedition),
        )
        .route("/admin/installations/{name}/strikes", post(strike))
        .route(
            "/admin/installations/{name}/strikes/lift",
            post(lift_strike),
        )
        .route("/admin/dev", post(set_dev))
        .route("/admin/default", post(set_default))
        .route("/admin/games", get(games_page).post(add_game))
        .route("/admin/games/{id}", post(change_game))
        .route("/admin/games/{id}/up", post(game_up))
        .route("/admin/games/{id}/down", post(game_down))
        .route("/admin/games/{id}/load", post(load_game))
        .route("/admin/games/{id}/icon", get(game_icon))
        .route("/admin/games/{id}/hidden", post(hide_game))
        .route("/admin/games/{id}/remove", post(remove_game))
        .route("/admin/blocked", post(block_source))
        .route("/admin/blocked/{id}/remove", post(unblock_source))
        .route("/admin/admins", get(admins_page).post(add_admin))
        .route("/admin/admins/{name}/remove", post(remove_admin))
        .route("/admin/password", get(password_page).post(change_password))
}

/// The admin whose session cookie the request carries, if any, and the
/// cookie's token.
pub(crate) struct Session {
    admin: Option<Admin>,
    token: Option<String>,
}

impl FromRequestParts<Arc<Harbour>> for Session {
    type Rejection = Reply;

    async fn from_request_parts(parts: &mut Parts, harbour: &Arc<Harbour>) -> Result<Self, Reply> {
        let token = cookie(&parts.headers);
        let admin = match token.clone() {
            Some(token) => blocking(harbour, move |h| admins::session(&h.db, &token))
                .await
                .map_err(trouble)?,
            None => None,
        };
        Ok(Session { admin, token })
    }
}

/// Runs `f` for the admin of `session`, off the async threads; the login
/// page without one.
async fn as_admin<F>(harbour: &Arc<Harbour>, session: Session, f: F) -> Reply
where
    F: FnOnce(&Harbour, &Admin) -> Reply + Send + 'static,
{
    let Some(admin) = session.admin else {
        return login_page(403, "Log in first.");
    };
    blocking(harbour, move |harbour| f(harbour, &admin)).await
}

/// The office's front page, or the login.
async fn home(State(harbour): State<Arc<Harbour>>, session: Session) -> Reply {
    match session.admin {
        Some(admin) => blocking(&harbour, move |h| home_page(h, &admin, 200, "", "")).await,
        None => login_page(200, ""),
    }
}

async fn me(session: Session) -> Reply {
    match session.admin {
        Some(admin) => Reply::json(200, &serde_json::json!({ "admin": admin.name })),
        None => Reply::error(403, "not logged in"),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ForDisplay {
    display: String,
}

/// An operator ticket of the admin for the installation of the display
/// named in the query, `display=NAME`.
async fn ticket(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Query(ForDisplay { display }): Query<ForDisplay>,
) -> Reply {
    let Some(admin) = session.admin else {
        return Reply::error(403, "not logged in");
    };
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

async fn logout(State(harbour): State<Arc<Harbour>>, session: Session) -> Reply {
    let (Some(_), Some(token)) = (session.admin, session.token) else {
        return login_page(403, "Log in first.");
    };
    match blocking(&harbour, move |h| admins::logout(&h.db, &token)).await {
        Ok(()) => Reply::see_other("/admin").with_header("Set-Cookie", end_cookie()),
        Err(e) => trouble(e),
    }
}

/// A form with one name.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Named {
    name: String,
}

async fn make_installation(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(Named { name }): Form<Named>,
) -> Reply {
    as_admin(
        &harbour,
        session,
        move |harbour, admin| match installations::add(&harbour.db, &name) {
            Ok(_) => Reply::see_other(&installation_url(&name)),
            Err(InstallationError::Db(e)) => trouble(e),
            Err(e) => home_page(harbour, admin, 400, &e.to_string(), &name),
        },
    )
    .await
}

/// Where installation `name`'s page is.
fn installation_url(name: &str) -> String {
    format!("/admin/installations/{name}")
}

/// Where harbour is, as the request has it: for the sailors' URL.
fn origin(harbour: &Harbour, headers: &HeaderMap) -> String {
    let host = http::header(headers, "Host").unwrap_or("harbour.example.org");
    // Behind the reverse proxy, the world speaks HTTPS to harbour.
    let scheme = if harbour.settings.forwarded {
        "https"
    } else {
        "http"
    };
    format!("{scheme}://{host}")
}

async fn installation(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        installation_page(harbour, admin, &name, &origin, Shown::default())
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KeyForm {
    key: String,
    /// What admins call it, such as `laptop of the hall`; may be empty.
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KeyNameForm {
    name: String,
}

async fn register_key(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<KeyForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        let failed = |message: String| {
            let shown = Shown {
                status: 400,
                message,
                key_failed: true,
                ..Shown::default()
            };
            installation_page(harbour, admin, &name, &origin, shown)
        };
        let key = match pixelgischt::login::read_key(&form.key) {
            Ok(key) => key,
            Err(e) => return failed(format!("The key: {e}.")),
        };
        if form.name.trim().chars().count() > installations::MAX_KEY_NAME
            || form.name.chars().any(char::is_control)
        {
            return failed(format!("{}.", InstallationError::KeyName));
        }
        let registered = installations::register(&harbour.db, &name, &key)
            .and_then(|id| installations::name_key(&harbour.db, &name, &form.name).map(|()| id));
        match registered {
            Ok(id) => {
                // The old key's sessions end now, and the address its
                // captain told with them.
                let mut state = harbour.lock();
                state.login.end(id);
                state.crews.remove(&id);
                Reply::see_other(&installation_url(&name))
            }
            Err(InstallationError::Db(e)) => trouble(e),
            Err(e) => failed(e.to_string()),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RemoveForm {
    /// The installation's name, typed to confirm.
    confirm: String,
}

/// Removes installation `name` with its displays, key and statistics,
/// once its name is typed to confirm; its captain is logged out.
async fn remove_installation(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<RemoveForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        if form.confirm.trim() != name {
            let shown = Shown {
                status: 400,
                message: format!("Type {name} to remove it."),
                remove_failed: true,
                ..Shown::default()
            };
            return installation_page(harbour, admin, &name, &origin, shown);
        }
        match installations::remove(&harbour.db, &name) {
            Ok(id) => match harbour.installation_removed(id) {
                Ok(()) => Reply::see_other("/admin"),
                Err(e) => trouble(e),
            },
            Err(InstallationError::Db(e)) => trouble(e),
            Err(_) => not_here("No such installation."),
        }
    })
    .await
}

/// Names the key of installation `name`'s captain anew, keeping the key.
async fn name_key(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<KeyNameForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(
        &harbour,
        session,
        move |harbour, admin| match installations::name_key(&harbour.db, &name, &form.name) {
            Ok(()) => Reply::see_other(&installation_url(&name)),
            Err(InstallationError::Db(e)) => trouble(e),
            Err(InstallationError::Unknown(_)) => not_here("No such installation."),
            Err(e) => {
                let shown = Shown {
                    status: 400,
                    message: format!("{e}."),
                    key_failed: true,
                    ..Shown::default()
                };
                installation_page(harbour, admin, &name, &origin, shown)
            }
        },
    )
    .await
}

/// A display's fields from a form.
#[derive(Default, Deserialize)]
#[serde(default)]
struct FieldsForm {
    name: String,
    address: String,
    title: String,
    description: String,
}

impl From<FieldsForm> for Fields {
    fn from(form: FieldsForm) -> Fields {
        Fields {
            name: form.name,
            address: form.address,
            title: form.title,
            description: form.description,
        }
    }
}

async fn add_display(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<FieldsForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        let fields = Fields::from(form);
        match displays::add(&harbour.db, &name, &fields) {
            Ok(()) => displays_changed(harbour, &installation_url(&name)),
            Err(DisplayError::Db(e)) => trouble(e),
            Err(e) => {
                let shown = Shown {
                    status: 400,
                    message: e.to_string(),
                    fields,
                    display_failed: true,
                    ..Shown::default()
                };
                installation_page(harbour, admin, &name, &origin, shown)
            }
        }
    })
    .await
}

/// The page to change display `name`.
async fn display(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
) -> Reply {
    as_admin(
        &harbour,
        session,
        move |harbour, admin| match displays::get(&harbour.db, &name) {
            Ok(Some(d)) => {
                let fields = Fields {
                    name: d.name.clone(),
                    address: d.address,
                    title: d.title,
                    description: d.description,
                };
                display_page(harbour, admin, 200, &d.name, fields, "", false)
            }
            Ok(None) => not_here("No such display."),
            Err(e) => trouble(e),
        },
    )
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ChangeForm {
    confirm: String,
    #[serde(flatten)]
    fields: FieldsForm,
}

async fn change_display(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(old): Path<String>,
    Form(form): Form<ChangeForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, admin| {
        let fields = Fields::from(form.fields);
        let renamed = fields.name.trim() != old;
        if renamed && form.confirm != "yes" {
            let warning = format!(
                "Renaming breaks the display's QR code: /d/{old} stops working, and it needs a \
                 new one for /d/{}. Tick the box to rename.",
                fields.name.trim()
            );
            return display_page(harbour, admin, 400, &old, fields, &warning, true);
        }
        let home = match home_of(harbour, &old) {
            Ok(Some(home)) => home,
            Ok(None) => return not_here("No such display."),
            Err(e) => return trouble(e),
        };
        match displays::change(&harbour.db, &old, &fields) {
            Ok(()) => displays_changed(harbour, &installation_url(&home)),
            Err(DisplayError::Db(e)) => trouble(e),
            Err(e) => {
                let message = e.to_string();
                display_page(harbour, admin, 400, &old, fields, &message, renamed)
            }
        }
    })
    .await
}

/// The name of the installation display `name` belongs to, if there is
/// such a display.
fn home_of(harbour: &Harbour, name: &str) -> Result<Option<String>, String> {
    let display = displays::get(&harbour.db, name).map_err(|e| e.to_string())?;
    let all = installations::list(&harbour.db).map_err(|e| e.to_string())?;
    Ok(display.and_then(|d| all.get(&d.installation).cloned()))
}

async fn remove_display(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        let home = match home_of(harbour, &name) {
            Ok(Some(home)) => home,
            Ok(None) => return not_here("No such display."),
            Err(e) => return trouble(e),
        };
        match displays::remove(&harbour.db, &name) {
            Ok(()) => displays_changed(harbour, &installation_url(&home)),
            Err(DisplayError::Db(e)) => trouble(e),
            Err(e) => not_here(&e.to_string()),
        }
    })
    .await
}

/// Hides a display from harbour's front page, or shows it again.
async fn hide_display(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    Form(form): Form<HiddenForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match displays::hide(&harbour.db, &name, form.hidden == "yes") {
            Ok(()) => Reply::see_other(&format!("/admin/displays/{name}")),
            Err(DisplayError::Db(e)) => trouble(e),
            Err(e) => not_here(&e.to_string()),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FigureheadForm {
    /// An entry's id; empty for none.
    game: String,
}

/// Marks an entry as the installation's figurehead, or none.
async fn set_figurehead(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    Form(form): Form<FigureheadForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        let id = match form.game.trim() {
            "" => None,
            id => match id.parse() {
                Ok(id) => Some(id),
                Err(_) => return not_here("No such game."),
            },
        };
        match games::set_figurehead(&harbour.db, &name, id) {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other(&installation_url(&name))
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(GameError::NoInstallation(_)) => not_here("No such installation."),
            Err(_) => not_here("No such game."),
        }
    })
    .await
}

#[derive(Template)]
#[template(path = "office/games.html")]
struct GamesPage<'a> {
    title: &'a str,
    message: &'a str,
    games: Vec<games::Entry>,
    /// A new entry, as entered.
    reference: &'a str,
    following: bool,
    /// The sources blocked (ADR 40), and a new one as entered.
    blocked: Vec<games::Blocked>,
    source: &'a str,
    /// An entry being changed, as entered, when that failed: its id, its
    /// reference and whether it follows.
    edit: Option<(i64, &'a str, bool)>,
}

impl GamesPage<'_> {
    /// Whether entry `id` failed to change, to show it open.
    fn editing(&self, id: &i64) -> bool {
        self.edit.is_some_and(|(e, ..)| e == *id)
    }

    /// The reference in entry `entry`'s form: as entered, when changing it
    /// failed, else as kept.
    fn edit_reference(&self, entry: &games::Entry) -> String {
        match self.edit {
            Some((id, reference, _)) if id == entry.id => reference.to_string(),
            _ => entry.reference.clone(),
        }
    }

    /// Whether entry `entry`'s form says it follows its branch.
    fn edit_following(&self, entry: &games::Entry) -> bool {
        match self.edit {
            Some((id, _, following)) if id == entry.id => following,
            _ => entry.following,
        }
    }
}

/// The games page, with `message` and a new entry as entered.
fn games_list(
    harbour: &Harbour,
    status: u16,
    message: &str,
    reference: &str,
    following: bool,
) -> Reply {
    games_page_with(harbour, status, message, reference, following, "", None)
}

/// The games page, with a new blocked source as entered too.
fn games_page_with(
    harbour: &Harbour,
    status: u16,
    message: &str,
    reference: &str,
    following: bool,
    source: &str,
    edit: Option<(i64, &str, bool)>,
) -> Reply {
    match (games::all(&harbour.db), games::blocked(&harbour.db)) {
        (Ok(games), Ok(blocked)) => Reply::page(
            status,
            &GamesPage {
                title: "Games",
                message,
                games,
                reference,
                following,
                blocked,
                source,
                edit,
            },
        ),
        (Err(e), _) | (_, Err(e)) => trouble(e),
    }
}

async fn games_page(State(harbour): State<Arc<Harbour>>, session: Session) -> Reply {
    as_admin(&harbour, session, |harbour, _| {
        games_list(harbour, 200, "", "", false)
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GameForm {
    reference: String,
    /// `follow` for an entry that follows its branch; else it is pinned.
    mode: String,
}

/// Enters a game: loads it from GitHub and reads its manifest first.
async fn add_game(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(form): Form<GameForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        let following = form.mode == "follow";
        let added = games::check(&harbour.settings.github, &form.reference, following)
            .and_then(|checked| games::add(&harbour.db, &checked, following));
        match added {
            Ok(_) => {
                harbour.games_changed();
                Reply::see_other("/admin/games")
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(e) => games_list(harbour, 400, &e.to_string(), &form.reference, following),
        }
    })
    .await
}

/// Changes entry `id` to the reference and mode entered: loads it from
/// GitHub first, and keeps it as it was when that fails.
async fn change_game(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<GameForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::get(&harbour.db, id) {
            Ok(Some(_)) => {}
            Ok(None) => return not_here("No such game."),
            Err(e) => return trouble(e),
        }
        let following = form.mode == "follow";
        let changed = games::check(&harbour.settings.github, &form.reference, following)
            .and_then(|checked| games::change(&harbour.db, id, &checked, following));
        match changed {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other("/admin/games")
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(GameError::Unknown) => not_here("No such game."),
            Err(e) => games_page_with(
                harbour,
                400,
                &e.to_string(),
                "",
                false,
                "",
                Some((id, &form.reference, following)),
            ),
        }
    })
    .await
}

/// Moves entry `id` one place towards the first.
async fn game_up(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
) -> Reply {
    shift_game(harbour, session, id, true).await
}

/// Moves entry `id` one place towards the last.
async fn game_down(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
) -> Reply {
    shift_game(harbour, session, id, false).await
}

async fn shift_game(harbour: Arc<Harbour>, session: Session, id: i64, up: bool) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::shift(&harbour.db, id, up) {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other(&format!("/admin/games#game-{id}"))
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(_) => not_here("No such game."),
        }
    })
    .await
}

/// Loads entry `id` anew: a pinned one moves on to the newest commit of
/// its branch or tag, one that follows is checked again.
async fn load_game(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        let entry = match games::get(&harbour.db, id) {
            Ok(Some(entry)) => entry,
            Ok(None) => return not_here("No such game."),
            Err(e) => return trouble(e),
        };
        let loaded = games::check(&harbour.settings.github, &entry.reference, false)
            .and_then(|checked| games::update(&harbour.db, id, &checked));
        match loaded {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other("/admin/games")
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(e) => games_list(
                harbour,
                400,
                &format!("{}: {e}", entry.reference),
                "",
                false,
            ),
        }
    })
    .await
}

/// Entry `id`'s icon, as its game had it when loaded last.
async fn game_icon(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::icon(&harbour.db, id) {
            Ok(Some(png)) => Reply::png(png),
            Ok(None) => not_here("No such icon."),
            Err(e) => trouble(e),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HiddenForm {
    /// `yes` to hide, else shown.
    hidden: String,
}

async fn hide_game(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
    Form(form): Form<HiddenForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::hide(&harbour.db, id, form.hidden == "yes") {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other("/admin/games")
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(_) => not_here("No such game."),
        }
    })
    .await
}

async fn remove_game(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::remove(&harbour.db, id) {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other("/admin/games")
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(_) => not_here("No such game."),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct BlockForm {
    source: String,
}

/// Blocks a source: no game may be brought from it (ADR 40).
async fn block_source(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(form): Form<BlockForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, admin| match games::block(
        &harbour.db,
        &form.source,
        &admin.name,
    ) {
        Ok(_) => {
            harbour.games_changed();
            Reply::see_other("/admin/games#blocked")
        }
        Err(GameError::Db(e)) => trouble(e),
        Err(e) => games_page_with(harbour, 400, &e.to_string(), "", false, &form.source, None),
    })
    .await
}

/// Blocks source `id` no more.
async fn unblock_source(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(id): Path<i64>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::unblock(&harbour.db, id) {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other("/admin/games#blocked")
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(_) => not_here("No such blocked source."),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OwnForm {
    /// `yes` to allow players' own games; anything else forbids them.
    own: String,
}

/// Lets the installation's players bring their own games, or not.
async fn set_own(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    Form(form): Form<OwnForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match games::set_own(&harbour.db, &name, form.own == "yes") {
            Ok(()) => {
                harbour.games_changed();
                Reply::see_other(&installation_url(&name))
            }
            Err(GameError::Db(e)) => trouble(e),
            Err(_) => not_here("No such installation."),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct JoinForm {
    /// The generator's template; empty for none.
    template: String,
    /// Seconds of a turn, as entered.
    rotate: String,
}

/// Sets the installation's join codes (ADR 45): the generator's template
/// and the seconds of a turn. The captain gets them with the displays.
async fn set_join_codes(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<JoinForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        let template = form.template.trim().to_string();
        let done = match form.rotate.trim().parse::<u32>() {
            Ok(rotate) => {
                installations::set_join_codes(&harbour.db, &name, &JoinCodes { template, rotate })
            }
            Err(_) => Err(InstallationError::Join(
                "a turn is a whole number of seconds".into(),
            )),
        };
        match done.and_then(|()| {
            harbour
                .displays_changed()
                .map_err(|e| InstallationError::Join(e.to_string()))
        }) {
            Ok(()) => Reply::see_other(&installation_url(&name)),
            Err(InstallationError::Db(e)) => trouble(e),
            Err(InstallationError::Unknown(_)) => not_here("No such installation."),
            Err(e) => {
                let shown = Shown {
                    status: 400,
                    message: e.to_string(),
                    join: Some((form.template, form.rotate)),
                    ..Shown::default()
                };
                installation_page(harbour, admin, &name, &origin, shown)
            }
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ExpeditionForm {
    name: String,
    /// As entered, `YYYY-MM-DD HH:MM`, in UTC.
    start: String,
    end: String,
}

impl ExpeditionForm {
    /// The start and end, if both are times.
    fn stretch(&self) -> Result<(u64, u64), ExpeditionError> {
        match (
            expeditions::from_field(&self.start),
            expeditions::from_field(&self.end),
        ) {
            (Some(start), Some(end)) => Ok((start, end)),
            _ => Err(ExpeditionError::Checked(
                "an expedition's start and end are times, YYYY-MM-DD HH:MM".into(),
            )),
        }
    }
}

/// The id of installation `name`; a reply for none.
fn installation_id(harbour: &Harbour, name: &str) -> Result<installations::Id, Reply> {
    match installations::by_name(&harbour.db, name) {
        Ok(Some((id, _))) => Ok(id),
        Ok(None) => Err(not_here("No such installation.")),
        Err(e) => Err(trouble(e)),
    }
}

/// What an expedition's form came to: back to the installation, or its
/// page again with what was wrong.
fn expedition_done(
    harbour: &Harbour,
    admin: &Admin,
    name: &str,
    origin: &str,
    form: ExpeditionForm,
    done: Result<(), ExpeditionError>,
) -> Reply {
    match done {
        Ok(()) => Reply::see_other(&installation_url(name)),
        Err(ExpeditionError::Db(e)) => trouble(e),
        Err(ExpeditionError::Unknown) => not_here("No such expedition."),
        Err(e) => {
            let shown = Shown {
                status: 400,
                message: e.to_string(),
                expedition: (form.name, form.start, form.end),
                expedition_failed: true,
                ..Shown::default()
            };
            installation_page(harbour, admin, name, origin, shown)
        }
    }
}

/// Adds an expedition to installation `name`.
async fn add_expedition(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<ExpeditionForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        let id = match installation_id(harbour, &name) {
            Ok(id) => id,
            Err(reply) => return reply,
        };
        let done = form
            .stretch()
            .and_then(|(start, end)| expeditions::add(&harbour.db, id, &form.name, start, end))
            .map(|_| ());
        expedition_done(harbour, admin, &name, &origin, form, done)
    })
    .await
}

/// Changes expedition `id` of installation `name`.
async fn change_expedition(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path((name, expedition)): Path<(String, i64)>,
    headers: HeaderMap,
    Form(form): Form<ExpeditionForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        let id = match installation_id(harbour, &name) {
            Ok(id) => id,
            Err(reply) => return reply,
        };
        let done = form.stretch().and_then(|(start, end)| {
            expeditions::change(&harbour.db, id, expedition, &form.name, start, end)
        });
        expedition_done(harbour, admin, &name, &origin, form, done)
    })
    .await
}

/// Removes expedition `id` of installation `name`.
async fn remove_expedition(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path((name, expedition)): Path<(String, i64)>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        let id = match installation_id(harbour, &name) {
            Ok(id) => id,
            Err(reply) => return reply,
        };
        match expeditions::remove(&harbour.db, id, expedition) {
            Ok(()) => Reply::see_other(&installation_url(&name)),
            Err(ExpeditionError::Db(e)) => trouble(e),
            Err(_) => not_here("No such expedition."),
        }
    })
    .await
}

#[derive(Deserialize)]
struct StrikeForm {
    kind: Kind,
    #[serde(default)]
    name: String,
}

/// Strikes a sailor name or a gang from installation `name`'s highscore.
async fn strike(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    headers: HeaderMap,
    Form(form): Form<StrikeForm>,
) -> Reply {
    let origin = origin(&harbour, &headers);
    as_admin(&harbour, session, move |harbour, admin| {
        let id = match installation_id(harbour, &name) {
            Ok(id) => id,
            Err(reply) => return reply,
        };
        match expeditions::strike(&harbour.db, id, form.kind, &form.name) {
            Ok(()) => Reply::see_other(&installation_url(&name)),
            Err(ExpeditionError::Db(e)) => trouble(e),
            Err(e) => {
                let shown = Shown {
                    status: 400,
                    message: e.to_string(),
                    ..Shown::default()
                };
                installation_page(harbour, admin, &name, &origin, shown)
            }
        }
    })
    .await
}

/// Lifts a strike of installation `name`.
async fn lift_strike(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
    Form(form): Form<StrikeForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        let id = match installation_id(harbour, &name) {
            Ok(id) => id,
            Err(reply) => return reply,
        };
        match expeditions::lift(&harbour.db, id, form.kind, &form.name) {
            Ok(()) => Reply::see_other(&installation_url(&name)),
            Err(e) => trouble(e),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DefaultForm {
    /// The installation's name; empty for none.
    installation: String,
}

/// Makes an installation the one sailors follow when they name none
/// (ADR 46), or none.
async fn set_default(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(form): Form<DefaultForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, admin| {
        let name = Some(form.installation.as_str()).filter(|n| !n.is_empty());
        match installations::set_default(&harbour.db, name) {
            Ok(()) => Reply::see_other("/admin"),
            Err(InstallationError::Db(e)) => trouble(e),
            Err(e) => home_page(harbour, admin, 400, &format!("{e}."), ""),
        }
    })
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DevForm {
    /// `yes` to allow dev routes; anything else forbids them.
    dev: String,
}

/// Allows dev routes on this harbour (ADR 42), or forbids them and closes
/// those open.
async fn set_dev(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(form): Form<DevForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _| {
        match harbour.allow_dev_routes(form.dev == "yes") {
            Ok(()) => Reply::see_other("/admin"),
            Err(e) => trouble(e),
        }
    })
    .await
}

async fn admins_page(State(harbour): State<Arc<Harbour>>, session: Session) -> Reply {
    as_admin(&harbour, session, |harbour, admin| {
        admins_list(harbour, admin, 200, "", "")
    })
    .await
}

/// A name with a password: an admin made, or one logging in.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Credentials {
    name: String,
    password: String,
}

async fn add_admin(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(form): Form<Credentials>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, admin| {
        match admins::add(&harbour.db, &form.name, &form.password) {
            Ok(_) => Reply::see_other("/admin/admins"),
            Err(e @ (AdminError::Db(_) | AdminError::Hash(_))) => trouble(e),
            Err(e) => admins_list(harbour, admin, 400, &e.to_string(), &form.name),
        }
    })
    .await
}

async fn remove_admin(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
) -> Reply {
    as_admin(
        &harbour,
        session,
        move |harbour, admin| match admins::remove(&harbour.db, &name) {
            Ok(()) => Reply::see_other("/admin/admins"),
            Err(e @ (AdminError::Db(_) | AdminError::Hash(_))) => trouble(e),
            Err(e) => admins_list(harbour, admin, 400, &e.to_string(), ""),
        },
    )
    .await
}

async fn password_page(session: Session) -> Reply {
    match session.admin {
        Some(admin) => password_form(&admin, 200, ""),
        None => login_page(403, "Log in first."),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PasswordForm {
    current: String,
    new: String,
}

async fn change_password(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Form(form): Form<PasswordForm>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, admin| {
        let db = &harbour.db;
        match admins::check(db, &admin.name, &form.current) {
            Ok(Some(_)) => {}
            Ok(None) => return password_form(admin, 400, "The current password is wrong."),
            Err(e) => return trouble(e),
        }
        match admins::set_password(db, &admin.name, &form.new) {
            Ok(()) => {}
            Err(e @ (AdminError::Db(_) | AdminError::Hash(_))) => return trouble(e),
            Err(e) => return password_form(admin, 400, &e.to_string()),
        }
        // Every session ended, this one too: a new one.
        match admins::login(db, admin.id) {
            Ok(token) => {
                Reply::see_other("/admin").with_header("Set-Cookie", session_cookie(&token))
            }
            Err(e) => trouble(e),
        }
    })
    .await
}

/// The displays changed: harbour and the captains learn of it; on to
/// `next`.
fn displays_changed(harbour: &Harbour, next: &str) -> Reply {
    match harbour.displays_changed() {
        Ok(()) => Reply::see_other(next),
        Err(e) => trouble(e),
    }
}

/// A page with a short text.
#[derive(Template)]
#[template(path = "office/note.html")]
struct NotePage<'a> {
    title: &'a str,
    message: &'a str,
    text: &'a str,
}

fn trouble(e: impl std::fmt::Display) -> Reply {
    eprintln!("harbour: office: {e}");
    let page = NotePage {
        title: "Trouble",
        message: "",
        text: "harbour has trouble with its database.",
    };
    Reply::page(500, &page)
}

fn not_here(text: &str) -> Reply {
    let page = NotePage {
        title: "Not here",
        message: "",
        text,
    };
    Reply::page(404, &page)
}

/// An admin logs in with name and password: a session cookie.
async fn login(
    State(harbour): State<Arc<Harbour>>,
    Client(from): Client,
    Form(form): Form<Credentials>,
) -> Reply {
    let Some(from) = from else {
        return Reply::error(400, "no client address");
    };
    blocking(&harbour, move |harbour| check_login(harbour, from, &form)).await
}

fn check_login(harbour: &Harbour, from: IpAddr, form: &Credentials) -> Reply {
    let (name, password) = (form.name.as_str(), form.password.as_str());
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
fn cookie(headers: &HeaderMap) -> Option<String> {
    let cookies = http::header(headers, "Cookie")?;
    cookies.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == COOKIE && !value.is_empty()).then(|| value.to_string())
    })
}

#[derive(Template)]
#[template(path = "office/login.html")]
struct LoginPage<'a> {
    title: &'a str,
    message: &'a str,
}

fn login_page(status: u16, message: &str) -> Reply {
    Reply::page(
        status,
        &LoginPage {
            title: "Log in",
            message,
        },
    )
}

/// An installation as the front page lists it.
struct InstallationCard {
    name: String,
    keyed: bool,
    /// The name of its captain's key, empty for none.
    key_name: String,
    /// Whether sailors that name no installation follow this one.
    default: bool,
    displays: usize,
}

#[derive(Template)]
#[template(path = "office/home.html")]
struct HomePage<'a> {
    title: &'a str,
    message: &'a str,
    admin: &'a str,
    installations: Vec<InstallationCard>,
    /// The name of a new installation, as entered.
    name: &'a str,
    /// Whether dev routes are allowed, and how many are open (ADR 42).
    dev: bool,
    dev_open: usize,
}

/// The front page: the installations, the way to the admins and to the
/// own password.
fn home_page(harbour: &Harbour, admin: &Admin, status: u16, message: &str, name: &str) -> Reply {
    let db = &harbour.db;
    let (all, keys, shown) = match (
        installations::list(db),
        installations::keys(db),
        displays::all(db),
    ) {
        (Ok(all), Ok(keys), Ok(shown)) => (all, keys, shown),
        (Err(e), ..) | (_, Err(e), _) => return trouble(e),
        (.., Err(e)) => return trouble(e),
    };
    let mut key_names = match installations::key_names(db) {
        Ok(names) => names,
        Err(e) => return trouble(e),
    };
    let default = match installations::default(db) {
        Ok(default) => default,
        Err(e) => return trouble(e),
    };
    let installations = all
        .iter()
        .map(|(id, name)| InstallationCard {
            name: name.clone(),
            keyed: keys.contains_key(id),
            key_name: key_names.remove(id).unwrap_or_default(),
            default: default == Some(*id),
            displays: shown.iter().filter(|d| d.installation == *id).count(),
        })
        .collect();
    let (dev, dev_open) = harbour.dev_routes();
    Reply::page(
        status,
        &HomePage {
            title: "Office",
            message,
            admin: &admin.name,
            installations,
            name,
            dev,
            dev_open,
        },
    )
}

/// What an installation's page shows beyond the installation: what went
/// wrong with a form, and what was entered.
#[derive(Default)]
struct Shown {
    status: u16,
    message: String,
    /// The fields of a new display, as entered.
    fields: Fields,
    key_failed: bool,
    display_failed: bool,
    remove_failed: bool,
    /// A new expedition's name, start and end, as entered.
    expedition: (String, String, String),
    expedition_failed: bool,
    /// The join codes' template and turn, as entered, when they failed.
    join: Option<(String, String)>,
}

/// A display's join code as the generator draws it, for the office to
/// show: the display's title and the image's address.
struct JoinShown {
    title: String,
    image: String,
}

/// The width the office asks the generator for, as harbour does not know
/// the displays' sizes; the captain asks for each display's own.
const JOIN_PREVIEW_WIDTH: u32 = 128;

/// An expedition, ready to show and change: its times as the fields
/// take them.
struct ExpeditionShown {
    id: i64,
    name: String,
    /// From when to when, to read.
    stretch: String,
    start: String,
    end: String,
}

#[derive(Template)]
#[template(path = "office/installation.html")]
struct InstallationPage<'a> {
    title: String,
    message: &'a str,
    name: &'a str,
    key: Option<String>,
    /// The name of the captain's key, empty for none, and its longest.
    key_name: String,
    max_key_name: usize,
    /// The URL sailors follow the captain with.
    sailors: String,
    /// For the default installation, what sailors follow it with in
    /// short: harbour's address, empty on the default harbour, where a
    /// sailor needs none (ADR 46); none for another installation.
    short: Option<String>,
    /// Where the captain said it takes sailors.
    address: Option<String>,
    displays: Vec<displays::Display>,
    fields: Fields,
    key_failed: bool,
    remove_failed: bool,
    display_failed: bool,
    /// What the captain measured, in short.
    live: Option<Live>,
    /// Every game entered, and the figurehead's id.
    games: Vec<games::Entry>,
    figurehead: Option<i64>,
    /// Whether its players bring their own games (ADR 40).
    own: bool,
    /// Its captain's last sailings, the latest first (ADR 43).
    sailings: Vec<SailingShown>,
    /// Its expeditions, the latest first, and the names struck from its
    /// highscore (ADR 43).
    expeditions: Vec<ExpeditionShown>,
    strikes: Vec<expeditions::Strike>,
    expedition: (String, String, String),
    expedition_failed: bool,
    /// The join codes' template and turn, as entered or kept, whether they
    /// failed, and each display's code from the template kept.
    join: (String, String),
    join_failed: bool,
    join_shown: Vec<JoinShown>,
    max_template: usize,
    max_rotate: u32,
    preview_width: u32,
}

/// A captain's sailing, ready to show.
struct SailingShown {
    id: String,
    version: String,
    /// How long ago it started and last reported.
    started: String,
    last: String,
}

/// The sailings shown on an installation's page, at most.
const SAILINGS_SHOWN: u32 = 10;

/// Installation `name`'s page: its captain's key, where sailors find the
/// captain, its displays. `origin` is harbour's, as the browser reached it.
fn installation_page(
    harbour: &Harbour,
    _admin: &Admin,
    name: &str,
    origin: &str,
    shown: Shown,
) -> Reply {
    let db = &harbour.db;
    let (id, key) = match installations::by_name(db, name) {
        Ok(Some(found)) => found,
        Ok(None) => return not_here("No such installation."),
        Err(e) => return trouble(e),
    };
    let key_name = match installations::key_names(db) {
        Ok(mut names) => names.remove(&id).unwrap_or_default(),
        Err(e) => return trouble(e),
    };
    let displays: Vec<displays::Display> = match displays::all(db) {
        Ok(all) => all.into_iter().filter(|d| d.installation == id).collect(),
        Err(e) => return trouble(e),
    };
    let codes = match installations::join_codes(db, id) {
        Ok(codes) => codes,
        Err(e) => return trouble(e),
    };
    let join_shown = if codes.template.is_empty() {
        Vec::new()
    } else {
        displays
            .iter()
            .map(|d| JoinShown {
                title: d.title.clone(),
                image: join::fill(
                    &codes.template,
                    &format!("{origin}/d/{}", d.name),
                    &d.name,
                    JOIN_PREVIEW_WIDTH,
                ),
            })
            .collect()
    };
    let join_failed = shown.join.is_some();
    let join = shown
        .join
        .unwrap_or_else(|| (codes.template.clone(), codes.rotate.to_string()));
    let address = harbour.lock().crews.get(&id).cloned();
    let live = crate::telemetry_of(harbour, id).map(|(t, age)| live::live(&t, age));
    let (games, figurehead, own) = match (
        games::all(db),
        games::figurehead(db, id),
        games::own(db, id),
    ) {
        (Ok(games), Ok(figurehead), Ok(own)) => (games, figurehead.map(|f| f.id), own),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return trouble(e),
    };
    let now = unix_now();
    let sailings = match yeoman::sailings(db, id, SAILINGS_SHOWN) {
        Ok(sailings) => sailings
            .into_iter()
            .map(|s| SailingShown {
                id: s.id,
                version: s.version,
                started: crate::pages::span(now.saturating_sub(s.started)),
                last: crate::pages::span(now.saturating_sub(s.last)),
            })
            .collect(),
        Err(e) => return trouble(e),
    };
    let (expeditions, strikes) = match (
        expeditions::expeditions(db, id),
        expeditions::strikes(db, id),
    ) {
        (Ok(expeditions), Ok(strikes)) => (
            expeditions
                .into_iter()
                .map(|e| ExpeditionShown {
                    id: e.id,
                    name: e.name,
                    stretch: format!(
                        "{} to {}",
                        expeditions::to_field(e.start),
                        expeditions::to_field(e.end)
                    ),
                    start: expeditions::to_field(e.start),
                    end: expeditions::to_field(e.end),
                })
                .collect(),
            strikes,
        ),
        (Err(e), _) | (_, Err(e)) => return trouble(e),
    };
    let page = InstallationPage {
        title: format!("Installation {name}"),
        message: &shown.message,
        name,
        key: key.as_ref().map(pixelgischt::login::write_key),
        key_name,
        max_key_name: installations::MAX_KEY_NAME,
        sailors: format!("{origin}/api/crew/{name}"),
        short: match installations::default(db) {
            Ok(Some(default)) if default == id => {
                Some(if origin == pixelgischt::login::DEFAULT_HARBOUR {
                    String::new()
                } else {
                    format!(" --harbour {origin}")
                })
            }
            Ok(_) => None,
            Err(e) => return trouble(e),
        },
        address,
        displays,
        fields: shown.fields,
        key_failed: shown.key_failed,
        remove_failed: shown.remove_failed,
        display_failed: shown.display_failed,
        live,
        games,
        figurehead,
        own,
        sailings,
        expeditions,
        strikes,
        expedition: shown.expedition,
        expedition_failed: shown.expedition_failed,
        join,
        join_failed,
        join_shown,
        max_template: MAX_TEMPLATE,
        max_rotate: MAX_ROTATE,
        preview_width: JOIN_PREVIEW_WIDTH,
    };
    let status = if shown.status == 0 { 200 } else { shown.status };
    Reply::page(status, &page)
}

#[derive(Template)]
#[template(path = "office/telemetry.html")]
struct TelemetryPage<'a> {
    title: String,
    message: &'a str,
    name: &'a str,
    live: Option<Live>,
}

/// What installation `name`'s captain measured last; the page renews
/// itself.
async fn telemetry(
    State(harbour): State<Arc<Harbour>>,
    session: Session,
    Path(name): Path<String>,
) -> Reply {
    as_admin(&harbour, session, move |harbour, _admin| {
        let id = match installations::by_name(&harbour.db, &name) {
            Ok(Some((id, _))) => id,
            Ok(None) => return not_here("No such installation."),
            Err(e) => return trouble(e),
        };
        let live = crate::telemetry_of(harbour, id).map(|(t, age)| live::live(&t, age));
        let page = TelemetryPage {
            title: format!("Telemetry of {name}"),
            message: "",
            name: &name,
            live,
        };
        Reply::page(200, &page)
    })
    .await
}

#[derive(Template)]
#[template(path = "office/display.html")]
struct DisplayPage<'a> {
    title: String,
    message: &'a str,
    old: &'a str,
    /// The name of the installation the display belongs to.
    installation: String,
    fields: Fields,
    /// Whether to tick a box before it is renamed.
    confirm: bool,
    /// Whether it is hidden from harbour's front page.
    hidden: bool,
}

/// The page to change display `old`, filled with `fields`; `confirm` asks
/// to tick a box before it is renamed.
fn display_page(
    harbour: &Harbour,
    _admin: &Admin,
    status: u16,
    old: &str,
    fields: Fields,
    message: &str,
    confirm: bool,
) -> Reply {
    let installation = match home_of(harbour, old) {
        Ok(Some(home)) => home,
        Ok(None) => return not_here("No such display."),
        Err(e) => return trouble(e),
    };
    let hidden = match displays::get(&harbour.db, old) {
        Ok(display) => display.is_some_and(|d| d.hidden),
        Err(e) => return trouble(e),
    };
    Reply::page(
        status,
        &DisplayPage {
            title: format!("Display {old}"),
            message,
            old,
            installation,
            fields,
            confirm,
            hidden,
        },
    )
}

#[derive(Template)]
#[template(path = "office/admins.html")]
struct AdminsPage<'a> {
    title: &'a str,
    message: &'a str,
    admin: &'a str,
    admins: Vec<String>,
    /// The name of a new admin, as entered.
    name: &'a str,
}

fn admins_list(harbour: &Harbour, admin: &Admin, status: u16, message: &str, name: &str) -> Reply {
    match admins::list(&harbour.db) {
        Ok(names) => Reply::page(
            status,
            &AdminsPage {
                title: "Admins",
                message,
                admin: &admin.name,
                admins: names.into_values().collect(),
                name,
            },
        ),
        Err(e) => trouble(e),
    }
}

#[derive(Template)]
#[template(path = "office/password.html")]
struct PasswordPage<'a> {
    title: &'a str,
    message: &'a str,
}

fn password_form(_admin: &Admin, status: u16, message: &str) -> Reply {
    Reply::page(
        status,
        &PasswordPage {
            title: "Your password",
            message,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
