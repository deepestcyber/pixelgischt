//! One player's phone: what it says on its channels, what it is shown, and
//! how its controls become input for the game (ADRs 19 and 22).
//!
//! The page opens two channels: `ctl`, reliable and ordered, for greeting,
//! the controller, what the game sets and the game's images; `input`,
//! unreliable and unordered, for the state of its controls on every frame.
//! Messages are JSON, the images and the games' icons binary. Once per tick of the game, gangway
//! brings the phone up to date and turns the newest state into input.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pixelgischt::controller::{
    Class, Controller, Layout, MAX_CONTROLS, MAX_NAME, MOTION, Picture, Setting,
};
use pixelgischt::game::Input;
use pixelgischt::quarters::{self, Request, Status};
use pixelgischt::stats::Numbers;
use serde::{Deserialize, Serialize};
use str0m::channel::ChannelId;

use crate::board::{Board, Tickets, View};
use crate::link::{Happening, Link, LinkError};
use crate::meter::Meter;
use crate::{Deck, Hail, Handed};

/// The version of the messages between page and gangway. The page sends its
/// own in `hello`.
pub const VERSION: u32 = 1;

/// Presses of one button turned into input in one tick, at most.
pub const MAX_PRESSES: u32 = 10;

/// The label of the reliable channel.
pub const CONTROL: &str = "ctl";

/// The label of the unreliable channel for the controls' state.
pub const INPUT: &str = "input";

/// The most bytes of an image in one binary message.
pub const CHUNK: usize = 16 * 1024;

/// The most bytes waiting to go to a phone; a phone further behind is let
/// go.
pub const MAX_WAITING: usize = 2 << 20;

/// The most bytes of one message from a phone; a phone that sends a longer
/// one is let go. The longest the page sends, the state of
/// [`MAX_CONTROLS`] controls with names of [`MAX_NAME`] bytes, is about a
/// kibibyte.
pub const MAX_MESSAGE: usize = 8 * 1024;

/// The most messages a phone may send in one second, on both channels; a
/// phone that sends more is let go. The page sends its state once a frame,
/// up to the 240 frames of the fastest screens.
pub const MAX_RATE: u32 = 500;

/// How often a phone may have harbour redeem an operator ticket; then it
/// gets no more tries.
pub const MAX_ENDS: u32 = 5;

/// Whether `ticket` has the form of harbour's operator tickets: 32 bytes in
/// lower-case hex.
fn operator_ticket(ticket: &str) -> bool {
    ticket.len() == 64
        && ticket
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// How long a phone has, from its answer, to open its channels and be
/// welcomed as a player; then gangway lets it go, so that phones that never
/// come aboard do not hold the places of those that would.
pub const BOARDING: Duration = Duration::from_secs(10);

/// From phone to gangway, on `ctl`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FromPhone {
    /// The page's version, the ticket token it keeps, so that it is the same
    /// player when it comes back, whether the phone has a motion sensor
    /// the player allowed, and the name the player gave.
    Hello {
        version: u32,
        ticket: String,
        #[serde(default)]
        motion: bool,
        #[serde(default)]
        name: String,
    },
    /// Whether the phone has a motion sensor now, when that changed.
    Motion(bool),
    /// The player gave another name.
    Name(String),
    /// The player asks to open, join, start or leave a game.
    Request(Request),
    /// An admin ends the lobby or the game, with an operator ticket from
    /// harbour (ADR 28).
    End(String),
    /// What the phone measured over the last seconds (ADR 34).
    Report(Report),
    /// The player asks for the changelog of the game of this id (ADR 35).
    Changelog(String),
}

/// What a phone measured about itself over the time since its last report
/// (ADR 34): what it sent, what held it back. Fields it leaves out are 0,
/// none or false.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// Frames the page drew, per second.
    pub frames: f32,
    /// States sent on `input`, per second.
    pub sent: f32,
    /// The most bytes waiting in the browser to go out on `input`.
    pub buffered: u64,
    /// The connection's round trip, in milliseconds, if the browser tells.
    pub rtt: Option<f32>,
    /// Whether the page was hidden at some time.
    pub hidden: bool,
}

/// From gangway to phone, on `ctl`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToPhone {
    Welcome {
        player: u32,
    },
    Refused {
        reason: String,
    },
    /// The game's controller, after `welcome` and when another game starts;
    /// the images it names follow in binary messages.
    Game {
        controller: Controller,
        pictures: Vec<PictureInfo>,
    },
    /// The layout to show, by name; none when the game has none.
    Layout(Option<String>),
    /// What is set on controls, by name, each in full; a cooldown with the
    /// seconds left of it.
    Set(BTreeMap<String, Setting>),
    /// The state of play: after `welcome` and whenever it changes.
    Status(Status),
    /// What the games say of themselves (ADR 35): after `welcome` and
    /// whenever it changes; the icons follow in binary messages, each named
    /// [`ICON`] and the game's id.
    About(Vec<AboutInfo>),
    /// The crew's numbers (ADR 37): after `welcome` once the captain sent
    /// them, and whenever they change, as often as it sends statistics.
    Crew(Numbers),
    /// The changelog of a game, when the player asked for it.
    Changelog {
        game: String,
        text: String,
    },
}

/// The prefix of an icon's name in the binary messages: no picture's name
/// has a colon.
pub const ICON: &str = "icon:";

/// What a game says of itself, as the phone gets it.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct AboutInfo {
    pub game: String,
    pub description: String,
    pub authors: Vec<String>,
    pub instructions: String,
    /// The icon's size in bytes, if the game has one.
    pub icon: Option<IconInfo>,
    /// Its version, if it says.
    pub version: Option<String>,
    /// Whether it has a changelog, which comes when the player asks.
    pub changelog: bool,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct IconInfo {
    pub size: usize,
}

/// The binary messages that carry the icon of `game`, if its name fits.
fn icon_chunks(game: &str, png: &[u8]) -> Vec<Vec<u8>> {
    let name = format!("{ICON}{game}");
    if name.len() > usize::from(u8::MAX) {
        return Vec::new();
    }
    chunks(&Picture {
        name,
        frames: 1,
        png: png.to_vec(),
    })
}

/// An image the phone gets, in binary messages of up to [`CHUNK`] bytes:
/// the length of the name (one byte), the name, the offset and the whole
/// size (each four bytes, big-endian), then the bytes.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct PictureInfo {
    pub name: String,
    pub frames: u32,
    pub size: usize,
}

/// The binary messages that carry `picture`.
pub fn chunks(picture: &Picture) -> Vec<Vec<u8>> {
    let name = picture.name.as_bytes();
    let total = u32::try_from(picture.png.len()).expect("images are small");
    let len = u8::try_from(name.len()).expect("image names are short");
    picture
        .png
        .chunks(CHUNK)
        .enumerate()
        .map(|(i, bytes)| {
            let offset = u32::try_from(i * CHUNK).expect("images are small");
            let mut message = Vec::with_capacity(9 + name.len() + bytes.len());
            message.push(len);
            message.extend_from_slice(name);
            message.extend_from_slice(&offset.to_be_bytes());
            message.extend_from_slice(&total.to_be_bytes());
            message.extend_from_slice(bytes);
            message
        })
        .collect()
}

/// The state of a phone's controls, on `input`: buttons as counters of
/// presses since the page loaded and whether they are held, axes as their
/// values.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub seq: u64,
    /// The phone's time when it sent the state, in milliseconds of its
    /// own clock (`performance.now()`); none from an older page (ADR 34).
    #[serde(default)]
    pub t: Option<f64>,
    #[serde(default)]
    pub buttons: BTreeMap<String, (u32, bool)>,
    #[serde(default)]
    pub axes: BTreeMap<String, f32>,
}

/// A phone's controls: the newest state, and what was turned into input.
#[derive(Debug)]
pub struct Controls {
    player: u32,
    newest: Option<State>,
    /// Counters and held, as last turned into input.
    buttons: BTreeMap<String, (u32, bool)>,
    /// Axes, as last turned into input.
    axes: BTreeMap<String, f32>,
}

impl Controls {
    pub fn new(player: u32) -> Controls {
        Controls {
            player,
            newest: None,
            buttons: BTreeMap::new(),
            axes: BTreeMap::new(),
        }
    }

    /// Takes a state message, unless it is not newer than the newest taken
    /// or breaks the limits; whether it was taken.
    pub fn receive(&mut self, state: State) -> bool {
        if self.newest.as_ref().is_some_and(|n| state.seq <= n.seq) {
            return false;
        }
        let names = state.buttons.keys().chain(state.axes.keys());
        if state.buttons.len() + state.axes.len() > MAX_CONTROLS
            || names.into_iter().any(|k| k.len() > MAX_NAME)
        {
            return false;
        }
        self.newest = Some(state);
        true
    }

    /// The input since the last tick, for the controls of `layout`: for a
    /// button, value 1 for each step of its counter and 0 when it is let
    /// go; for an axis its value, within its bounds, when it changed.
    /// Controls the layout does not have bring nothing, nor those hidden
    /// or disabled by `settings`; a button held when it left the layout is
    /// let go.
    pub fn tick(
        &mut self,
        layout: Option<&Layout>,
        settings: &BTreeMap<String, Setting>,
    ) -> Vec<Input> {
        let (Some(state), Some(layout)) = (&self.newest, layout) else {
            return Vec::new();
        };
        let mut input = Vec::new();
        let mut event = |control: &str, value: f32| {
            input.push(Input {
                player: self.player,
                control: control.to_string(),
                value,
            });
        };
        for control in &layout.controls {
            let name = control.name.as_str();
            let usable = settings.get(name).is_none_or(Setting::usable);
            match control.kind.class() {
                Class::Button => {
                    let Some(&(count, held)) = state.buttons.get(name) else {
                        continue;
                    };
                    let (before, was_held) = self.buttons.get(name).copied().unwrap_or_default();
                    self.buttons.insert(name.to_string(), (count, held));
                    if !usable {
                        continue;
                    }
                    // A counter going back is a new start, without presses.
                    let presses = count.saturating_sub(before).min(MAX_PRESSES);
                    for _ in 0..presses {
                        event(name, 1.0);
                    }
                    if !held && (was_held || presses > 0) {
                        event(name, 0.0);
                    }
                }
                Class::Axis => {
                    let Some(&value) = state.axes.get(name) else {
                        continue;
                    };
                    if !value.is_finite() || !usable {
                        continue;
                    }
                    let [low, high] = control.bounds();
                    let value = value.clamp(low, high);
                    if self.axes.get(name) != Some(&value) {
                        event(name, value);
                        self.axes.insert(name.to_string(), value);
                    }
                }
                Class::Output(_) => {}
            }
        }
        for (name, (_, held)) in &mut self.buttons {
            if *held && layout.control(name).is_none() {
                *held = false;
                event(name, 0.0);
            }
        }
        input
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error("the phone takes too long to take what it is sent")]
    Behind,
    #[error("the phone sent a message of {0} bytes")]
    TooLong(usize),
    #[error("the phone sends more than {MAX_RATE} messages a second")]
    Flood,
    #[error("the phone did not come aboard within {} s", BOARDING.as_secs())]
    NotAboard,
}

/// Counts a phone's messages in windows of a second.
#[derive(Debug)]
struct Rate {
    since: Instant,
    count: u32,
}

impl Rate {
    fn new(now: Instant) -> Rate {
        Rate {
            since: now,
            count: 0,
        }
    }

    /// Counts one message at `now`; false when it is one too many.
    fn count(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.since) >= Duration::from_secs(1) {
            self.since = now;
            self.count = 0;
        }
        self.count += 1;
        self.count <= MAX_RATE
    }
}

/// What a message to the phone is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    /// Part of a picture of the game's controller.
    Picture,
    /// Part of a game's icon.
    Icon,
}

/// What waits to go to the phone on `ctl`, in order: text and binary
/// messages. The channel takes only so much at a time.
#[derive(Debug, Default)]
struct Outbox {
    messages: VecDeque<(Kind, Vec<u8>)>,
    bytes: usize,
}

impl Outbox {
    fn text(&mut self, message: &ToPhone) {
        let text = serde_json::to_vec(message).expect("plain messages encode");
        self.push(Kind::Text, text);
    }

    fn push(&mut self, kind: Kind, data: Vec<u8>) {
        self.bytes += data.len();
        self.messages.push_back((kind, data));
    }

    /// Forgets the binary messages of `kind` waiting: their news is old.
    fn drop(&mut self, kind: Kind) {
        self.messages.retain(|(k, _)| *k != kind);
        self.bytes = self.messages.iter().map(|(_, d)| d.len()).sum();
    }

    /// Hands the channel what it takes.
    fn flush(&mut self, link: &mut Link, id: ChannelId) -> Result<(), PhoneError> {
        while let Some((kind, data)) = self.messages.front() {
            let taken = if *kind == Kind::Text {
                link.send(id, data)?
            } else {
                link.send_binary(id, data)?
            };
            if !taken {
                break;
            }
            self.bytes -= data.len();
            self.messages.pop_front();
        }
        if self.bytes > MAX_WAITING {
            return Err(PhoneError::Behind);
        }
        Ok(())
    }
}

/// What the phone was shown.
#[derive(Debug, Default)]
struct Shown {
    /// The state of play.
    status: Option<std::sync::Arc<Status>>,
    /// What the games say of themselves; it outlasts games.
    about: Option<std::sync::Arc<Vec<(String, quarters::About)>>>,
    /// The crew's numbers; they outlast games too.
    numbers: Option<Numbers>,
    /// The game and the board's version.
    seen: Option<(u64, u64)>,
    layout: Option<String>,
    /// Each cooldown with its whole seconds, to tell news.
    settings: BTreeMap<String, Setting>,
    view: View,
}

/// Brings the phone of `player` up to date with `board`: the controller of
/// a new game with its images, the layout, what changed on the controls.
/// `again` forces a new look, after the phone's motion sensor changed.
fn update(
    board: &Board,
    player: u32,
    motion: bool,
    again: bool,
    shown: &mut Shown,
    outbox: &mut Outbox,
    deck: &Deck,
) -> bool {
    let version = board.version();
    if !again && shown.seen.is_some_and(|(_, v)| v == version) {
        return true;
    }
    let game = board.game();
    if shown.about.as_ref() != Some(&game.about) {
        outbox.drop(Kind::Icon);
        outbox.text(&ToPhone::About(
            game.about
                .iter()
                .map(|(id, about)| AboutInfo {
                    game: id.clone(),
                    description: about.description.clone(),
                    authors: about.authors.clone(),
                    instructions: about.instructions.clone(),
                    icon: about.icon.as_ref().map(|png| IconInfo { size: png.len() }),
                    version: about.version.clone(),
                    changelog: about.changelog.is_some(),
                })
                .collect(),
        ));
        for (id, about) in game.about.iter() {
            for chunk in about.icon.iter().flat_map(|png| icon_chunks(id, png)) {
                outbox.push(Kind::Icon, chunk);
            }
        }
        shown.about = Some(std::sync::Arc::clone(&game.about));
    }
    if shown.seen.is_none_or(|(n, _)| n != game.n) {
        outbox.drop(Kind::Picture);
        outbox.text(&ToPhone::Game {
            controller: (*game.controller).clone(),
            pictures: game
                .pictures
                .iter()
                .map(|p| PictureInfo {
                    name: p.name.clone(),
                    frames: p.frames,
                    size: p.png.len(),
                })
                .collect(),
        });
        for picture in game.pictures.iter() {
            for chunk in chunks(picture) {
                outbox.push(Kind::Picture, chunk);
            }
        }
        // What the games say of themselves and the numbers stay shown.
        *shown = Shown {
            about: shown.about.take(),
            numbers: shown.numbers,
            ..Shown::default()
        };
        // A new game learns of the phone's sensor.
        if !tell_motion(deck, player, motion) {
            return false;
        }
    }
    if let Some(numbers) = game.numbers
        && shown.numbers != Some(numbers)
    {
        outbox.text(&ToPhone::Crew(numbers));
        shown.numbers = Some(numbers);
    }
    if shown.status.as_ref() != Some(&game.status) {
        outbox.text(&ToPhone::Status((*game.status).clone()));
        shown.status = Some(game.status);
    }
    let view = board.view(player, motion);
    let layout = view.layout.as_ref().map(|l| l.name.clone());
    if layout != shown.layout || shown.seen.is_none() {
        outbox.text(&ToPhone::Layout(layout.clone()));
        shown.layout = layout;
    }
    let whole = whole(&view.settings);
    let mut changed = BTreeMap::new();
    for name in whole.keys().chain(shown.settings.keys()) {
        let now = whole.get(name).cloned().unwrap_or_default();
        if shown.settings.get(name).cloned().unwrap_or_default() != now {
            changed.insert(
                name.clone(),
                view.settings.get(name).cloned().unwrap_or_default(),
            );
        }
    }
    if !changed.is_empty() {
        outbox.text(&ToPhone::Set(changed));
    }
    shown.settings = whole;
    shown.view = view;
    shown.seen = Some((game.n, game.version));
    true
}

/// `settings` with the seconds of each cooldown left out: what is left of
/// it changes all the time, and only a new one is news.
fn whole(settings: &BTreeMap<String, Setting>) -> BTreeMap<String, Setting> {
    settings
        .iter()
        .map(|(name, setting)| {
            let mut setting = setting.clone();
            if let Some(c) = setting.cooldown.as_mut() {
                c.seconds = 0.0;
            }
            (name.clone(), setting)
        })
        .collect()
}

/// Tells the captain that `player` is aboard at `display`, called `name`;
/// false when the captain is gone.
fn aboard(deck: &Deck, player: u32, display: &str, name: String) -> bool {
    let display = display.to_string();
    deck(Hail::Aboard {
        player,
        display,
        name,
    })
    .aboard()
}

/// Tells the game whether `player`'s phone has a motion sensor; false when
/// the captain is gone.
fn tell_motion(deck: &Deck, player: u32, motion: bool) -> bool {
    let input = Input {
        player,
        control: MOTION.into(),
        value: if motion { 1.0 } else { 0.0 },
    };
    deck(Hail::Input(input)).aboard()
}

/// Has harbour redeem an operator ticket: the admin whose it is, if it
/// counts.
pub type Operator<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Serves a phone opened at `display` until it goes, the captain is gone
/// (`deck` says so) or `stop` is set. Its hello names its ticket, which
/// makes it a player and brings it aboard; then, once per tick of the game
/// on `board`, it is brought up to date and its controls become input. An
/// end comes to the captain only once `operator` redeemed its ticket. A
/// phone not welcomed as a player within [`BOARDING`] is let go.
pub fn serve(
    mut link: Link,
    display: &str,
    board: &Board,
    tickets: &Tickets,
    deck: &Deck,
    operator: Operator,
    stop: &AtomicBool,
) -> Result<(), PhoneError> {
    let mut ctl: Option<ChannelId> = None;
    let mut state: Option<ChannelId> = None;
    let mut controls: Option<Controls> = None;
    // What is measured about the phone, once it is a player (ADR 34).
    let mut meter: Option<Meter> = None;
    let mut outbox = Outbox::default();
    let mut shown = Shown::default();
    let mut motion = false;
    let mut again = false;
    let mut next = Instant::now();
    let mut rate = Rate::new(next);
    let boarding = next + BOARDING;
    // The operator tickets taken to harbour.
    let mut ends = 0;
    // The ticket this connection took, and its player.
    let mut held: Option<(String, u32)> = None;
    while !stop.load(Ordering::Relaxed) {
        if controls.is_none() && Instant::now() >= boarding {
            return Err(PhoneError::NotAboard);
        }
        let wait = next
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        for happening in link.poll(wait)? {
            if let Happening::Data { data, .. } = &happening {
                if data.len() > MAX_MESSAGE {
                    return Err(PhoneError::TooLong(data.len()));
                }
                if !rate.count(Instant::now()) {
                    return Err(PhoneError::Flood);
                }
            }
            match happening {
                Happening::Open { id, label } if label == CONTROL => ctl = Some(id),
                Happening::Open { id, label } if label == INPUT => state = Some(id),
                Happening::Open { .. } => {}
                Happening::Data {
                    id,
                    binary: false,
                    data,
                } if Some(id) == ctl => match serde_json::from_slice(&data) {
                    Ok(FromPhone::Hello {
                        version,
                        ticket,
                        motion: sensor,
                        name: given,
                    }) => {
                        // A connection takes one ticket: the first that
                        // counts, so that one phone cannot push the others'
                        // out by taking new ones.
                        let player = match &held {
                            _ if version != VERSION => Err("this page is out of date: reload it"),
                            Some((own, player)) if *own == ticket => Ok(*player),
                            Some(_) => Err("this connection has a ticket already"),
                            None => tickets.take(&ticket).ok_or("the page's ticket is not one"),
                        };
                        let player = match player {
                            Ok(player) => player,
                            Err(reason) => {
                                outbox.text(&ToPhone::Refused {
                                    reason: reason.into(),
                                });
                                continue;
                            }
                        };
                        held = Some((ticket, player));
                        outbox.text(&ToPhone::Welcome { player });
                        motion = sensor;
                        // Aboard once; a second hello changes nothing.
                        if controls.is_none() {
                            let name = quarters::name(&given, player);
                            println!(
                                "gangway: player {player} ({name}) is aboard at display {display}"
                            );
                            controls = Some(Controls::new(player));
                            meter = Some(Meter::new(player, Instant::now()));
                            if !aboard(deck, player, display, name) {
                                return Ok(());
                            }
                        }
                        // Everything anew after the welcome.
                        shown = Shown::default();
                    }
                    Ok(FromPhone::Name(given)) if controls.is_some() => {
                        let player = controls.as_ref().expect("checked").player;
                        let name = quarters::name(&given, player);
                        if !aboard(deck, player, display, name) {
                            return Ok(());
                        }
                    }
                    // Only an operator ends, below.
                    Ok(FromPhone::Request(Request::End)) => {}
                    Ok(FromPhone::Request(request)) if controls.is_some() => {
                        let player = controls.as_ref().expect("checked").player;
                        if !deck(Hail::Request { player, request }).aboard() {
                            return Ok(());
                        }
                    }
                    Ok(FromPhone::End(ticket)) if controls.is_some() => {
                        let player = controls.as_ref().expect("checked").player;
                        // Only what could be one of harbour's tickets goes
                        // there, and only a few times.
                        if !operator_ticket(&ticket) || ends >= MAX_ENDS {
                            println!("gangway: player {player} tried to end, without a ticket");
                            continue;
                        }
                        ends += 1;
                        let Some(admin) = operator(&ticket) else {
                            println!("gangway: player {player} tried to end, without a ticket");
                            continue;
                        };
                        println!("gangway: admin {admin} ends, on player {player}'s phone");
                        let request = Request::End;
                        if !deck(Hail::Request { player, request }).aboard() {
                            return Ok(());
                        }
                    }
                    Ok(FromPhone::Changelog(game)) if controls.is_some() => {
                        let about = board.game().about;
                        let text = about
                            .iter()
                            .find(|(id, _)| *id == game)
                            .and_then(|(_, about)| about.changelog.clone());
                        if let Some(text) = text {
                            outbox.text(&ToPhone::Changelog { game, text });
                        }
                    }
                    Ok(FromPhone::Report(report)) => {
                        if let Some(meter) = meter.as_mut() {
                            meter.report(report);
                        }
                    }
                    Ok(FromPhone::Motion(sensor)) if controls.is_some() && sensor != motion => {
                        motion = sensor;
                        again = true;
                        let player = controls.as_ref().expect("checked").player;
                        if !tell_motion(deck, player, motion) {
                            return Ok(());
                        }
                    }
                    _ => {}
                },
                Happening::Data { id, data, .. } if Some(id) == state => {
                    if let (Some(controls), Ok(message)) =
                        (controls.as_mut(), serde_json::from_slice::<State>(&data))
                    {
                        if let Some(meter) = meter.as_mut() {
                            meter.state(message.seq, message.t, Instant::now());
                        }
                        controls.receive(message);
                    }
                }
                Happening::Data { .. } => {}
                Happening::Closed(id) if Some(id) == ctl => return Ok(()),
                Happening::Closed(_) => {}
                Happening::Gone => return Ok(()),
            }
        }
        if let Some(id) = ctl {
            outbox.flush(&mut link, id)?;
        }
        if Instant::now() < next {
            continue;
        }
        next = Instant::now() + Duration::from_secs(1) / board.rate();
        let Some(controls) = controls.as_mut() else {
            continue;
        };
        if !update(
            board,
            controls.player,
            motion,
            again,
            &mut shown,
            &mut outbox,
            deck,
        ) {
            return Ok(());
        }
        again = false;
        for event in controls.tick(shown.view.layout.as_ref(), &shown.view.settings) {
            match deck(Hail::Input(event)) {
                Handed::Taken => {}
                Handed::Dropped => {
                    if let Some(meter) = meter.as_mut() {
                        meter.dropped();
                    }
                }
                Handed::Gone => return Ok(()),
            }
        }
        if let Some(sample) = meter.as_mut().and_then(|m| m.sample(Instant::now()))
            && !deck(Hail::Telemetry(sample)).aboard()
        {
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::controller::{Control, Kind};

    #[test]
    fn a_phone_reports_what_it_measured() {
        let report = serde_json::from_str::<FromPhone>(
            r#"{"report":{"frames":59.5,"sent":58,"buffered":1200,"rtt":23.4,"hidden":true}}"#,
        )
        .unwrap();
        assert_eq!(
            report,
            FromPhone::Report(Report {
                frames: 59.5,
                sent: 58.0,
                buffered: 1200,
                rtt: Some(23.4),
                hidden: true,
            })
        );
        // What the browser does not tell is left out.
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"report":{"frames":30,"sent":0}}"#).unwrap(),
            FromPhone::Report(Report {
                frames: 30.0,
                ..Report::default()
            })
        );
        assert!(serde_json::from_str::<FromPhone>(r#"{"report":{"buffered":-1}}"#).is_err());
        assert!(serde_json::from_str::<FromPhone>(r#"{"report":{"rtt":"fast"}}"#).is_err());
    }

    #[test]
    fn a_rate_counts_within_a_second() {
        let start = Instant::now();
        let mut rate = Rate::new(start);
        for _ in 0..MAX_RATE {
            assert!(rate.count(start));
        }
        assert!(!rate.count(start + Duration::from_millis(999)));
        // A new second, a new count.
        assert!(rate.count(start + Duration::from_secs(1)));
    }

    fn control(name: &str, kind: Kind, range: [f32; 2]) -> Control {
        Control {
            name: name.into(),
            kind,
            label: String::new(),
            colour: String::new(),
            area: [0.0, 0.0, 10.0, 10.0],
            range,
            spring: false,
        }
    }

    /// Buttons `turn` and `go`, slider `sail` from 0 to 1, wheel `rudder`,
    /// rocker `trim`, bar `hull`.
    fn layout() -> Layout {
        Layout {
            name: "main".into(),
            controls: vec![
                control("turn", Kind::Button, [-1.0, 1.0]),
                control("go", Kind::Button, [-1.0, 1.0]),
                control("sail", Kind::Slider, [0.0, 1.0]),
                control("rudder", Kind::Wheel, [0.0, 1.0]),
                control("trim", Kind::Rocker, [0.0, 1.0]),
                control("hull", Kind::Bar, [-1.0, 1.0]),
            ],
            ..Layout::default()
        }
    }

    fn none() -> BTreeMap<String, Setting> {
        BTreeMap::new()
    }

    fn state(seq: u64, buttons: &[(&str, u32, bool)], axes: &[(&str, f32)]) -> State {
        State {
            seq,
            t: None,
            buttons: buttons
                .iter()
                .map(|(k, n, h)| (k.to_string(), (*n, *h)))
                .collect(),
            axes: axes.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    fn events(input: &[Input]) -> Vec<(&str, f32)> {
        input
            .iter()
            .map(|i| (i.control.as_str(), i.value))
            .collect()
    }

    /// Takes `state` and ticks.
    fn tick(controls: &mut Controls, state: State) -> Vec<Input> {
        controls.receive(state);
        controls.tick(Some(&layout()), &none())
    }

    #[test]
    fn a_press_for_each_step_and_a_release() {
        let mut controls = Controls::new(3);
        assert!(tick(&mut controls, state(0, &[("turn", 0, false)], &[])).is_empty());
        let input = tick(
            &mut controls,
            state(1, &[("turn", 2, true), ("go", 1, false)], &[]),
        );
        // Controls in the controller's order; go was pressed and let go
        // within the tick.
        assert_eq!(
            events(&input),
            [("turn", 1.0), ("turn", 1.0), ("go", 1.0), ("go", 0.0)]
        );
        assert!(input.iter().all(|i| i.player == 3));
        // Still held: nothing new. Then let go.
        assert!(tick(&mut controls, state(2, &[("turn", 2, true)], &[])).is_empty());
        let input = tick(&mut controls, state(3, &[("turn", 2, false)], &[]));
        assert_eq!(events(&input), [("turn", 0.0)]);
        assert!(tick(&mut controls, state(4, &[("turn", 2, false)], &[])).is_empty());
    }

    #[test]
    fn presses_before_the_first_message_count() {
        let mut controls = Controls::new(1);
        let input = tick(&mut controls, state(5, &[("turn", 1, true)], &[]));
        assert_eq!(events(&input), [("turn", 1.0)]);
    }

    #[test]
    fn once_per_tick_from_the_newest_state() {
        let mut controls = Controls::new(1);
        // Three messages within a tick: the newest counts, no press lost.
        assert!(controls.receive(state(0, &[("turn", 1, true)], &[("sail", 0.2)])));
        assert!(controls.receive(state(1, &[("turn", 2, true)], &[("sail", 0.3)])));
        // 2 was lost; 3 carries all.
        assert!(controls.receive(state(3, &[("turn", 3, false)], &[("sail", 0.4)])));
        assert_eq!(
            events(&controls.tick(Some(&layout()), &none())),
            [
                ("turn", 1.0),
                ("turn", 1.0),
                ("turn", 1.0),
                ("turn", 0.0),
                ("sail", 0.4)
            ]
        );
        // No new message: the last state holds, and brings nothing new.
        assert!(controls.tick(Some(&layout()), &none()).is_empty());
    }

    #[test]
    fn axes_when_they_change_within_their_range() {
        let mut controls = Controls::new(1);
        let input = tick(
            &mut controls,
            state(0, &[], &[("sail", 2.0), ("rudder", -0.5)]),
        );
        assert_eq!(events(&input), [("sail", 1.0), ("rudder", -0.5)]);
        let input = tick(
            &mut controls,
            state(1, &[], &[("sail", 1.0), ("rudder", -3.0)]),
        );
        assert_eq!(events(&input), [("rudder", -1.0)]);
        // A wheel and a rocker go from -1 to 1, whatever their range says.
        let input = tick(
            &mut controls,
            state(3, &[], &[("rudder", 2.0), ("trim", -1.0), ("hull", 1.0)]),
        );
        assert_eq!(events(&input), [("rudder", 1.0), ("trim", -1.0)]);
        let input = tick(
            &mut controls,
            state(4, &[], &[("sail", f32::NAN), ("rudder", 1.0)]),
        );
        assert!(input.is_empty());
    }

    #[test]
    fn controls_not_in_the_controller_bring_nothing() {
        let mut controls = Controls::new(1);
        let input = tick(
            &mut controls,
            state(
                0,
                &[("fire", 1, false), ("sail", 1, false)],
                &[("turn", 1.0)],
            ),
        );
        assert!(input.is_empty(), "{input:?}");
    }

    #[test]
    fn stale_messages_are_not_taken() {
        let mut controls = Controls::new(1);
        assert!(controls.receive(state(5, &[("turn", 1, false)], &[])));
        assert!(!controls.receive(state(4, &[("turn", 3, false)], &[])));
        assert!(!controls.receive(state(5, &[("turn", 3, false)], &[])));
        assert_eq!(controls.tick(Some(&layout()), &none()).len(), 2);
    }

    #[test]
    fn a_counter_going_back_is_a_new_start() {
        let mut controls = Controls::new(1);
        tick(&mut controls, state(0, &[("turn", 5, false)], &[]));
        assert!(tick(&mut controls, state(1, &[("turn", 0, false)], &[])).is_empty());
        assert_eq!(
            events(&tick(&mut controls, state(2, &[("turn", 1, false)], &[]))),
            [("turn", 1.0), ("turn", 0.0)]
        );
    }

    #[test]
    fn limits() {
        let mut controls = Controls::new(1);
        let input = tick(&mut controls, state(0, &[("turn", 1000, true)], &[]));
        assert_eq!(input.len(), MAX_PRESSES as usize);
        let long = "x".repeat(MAX_NAME + 1);
        assert!(!controls.receive(state(1, &[(&long, 1, false)], &[])));
        assert!(!controls.receive(state(1, &[], &[(&long, 1.0)])));
        let names: Vec<String> = (0..=MAX_CONTROLS).map(|i| format!("b{i}")).collect();
        let many: Vec<(&str, u32, bool)> = names.iter().map(|k| (k.as_str(), 1, false)).collect();
        assert!(!controls.receive(state(2, &many, &[])));
    }

    #[test]
    fn messages_as_the_page_writes_them() {
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"hello":{"version":1,"ticket":"abc"}}"#).unwrap(),
            FromPhone::Hello {
                version: 1,
                ticket: "abc".into(),
                motion: false,
                name: String::new(),
            }
        );
        assert_eq!(
            serde_json::from_str::<FromPhone>(
                r#"{"hello":{"version":1,"ticket":"abc","motion":true,"name":"Anna"}}"#
            )
            .unwrap(),
            FromPhone::Hello {
                version: 1,
                ticket: "abc".into(),
                motion: true,
                name: "Anna".into(),
            }
        );
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"name":"Bo"}"#).unwrap(),
            FromPhone::Name("Bo".into())
        );
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"request":{"open":"tracer"}}"#).unwrap(),
            FromPhone::Request(Request::Open("tracer".into()))
        );
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"request":"leave"}"#).unwrap(),
            FromPhone::Request(Request::Leave)
        );
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"request":{"bring":"anna/games/race@main"}}"#)
                .unwrap(),
            FromPhone::Request(Request::Bring("anna/games/race@main".into()))
        );
        assert_eq!(
            serde_json::to_string(&ToPhone::Status(Status::default())).unwrap(),
            r#"{"status":{"display":"","games":[],"phase":"free","queue":[],"others":[],"bringing":[],"own":false}}"#
        );
        assert_eq!(
            serde_json::to_string(&ToPhone::Crew(Numbers {
                scene: 1,
                rate: 2,
                reach: Some(pixelgischt::telemetry::Reach::Less(3)),
                sounded: None,
                sailors: 7,
                pixels: 300,
            }))
            .unwrap(),
            r#"{"crew":{"scene":1,"rate":2,"reach":{"less":3},"sounded":null,"sailors":7,"pixels":300}}"#
        );
        assert_eq!(
            serde_json::to_string(&ToPhone::Crew(Numbers {
                reach: Some(pixelgischt::telemetry::Reach::Empty),
                ..Numbers::default()
            }))
            .unwrap(),
            r#"{"crew":{"scene":0,"rate":0,"reach":"empty","sounded":null,"sailors":0,"pixels":0}}"#
        );
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"motion":true}"#).unwrap(),
            FromPhone::Motion(true)
        );
        assert_eq!(
            serde_json::to_string(&ToPhone::Layout(Some("battle".into()))).unwrap(),
            r#"{"layout":"battle"}"#
        );
        assert_eq!(
            serde_json::to_string(&ToPhone::Layout(None)).unwrap(),
            r#"{"layout":null}"#
        );
        let set = ToPhone::Set(BTreeMap::from([(
            "hull".to_string(),
            Setting {
                value: Some(pixelgischt::controller::Value::Number(0.5)),
                ..Setting::default()
            },
        )]));
        assert_eq!(
            serde_json::to_string(&set).unwrap(),
            r#"{"set":{"hull":{"value":{"number":0.5},"shown":null,"enabled":null,"cooldown":null}}}"#
        );
        assert!(serde_json::from_str::<FromPhone>(r#"{"hello":{"version":1}}"#).is_err());
        assert_eq!(
            serde_json::to_string(&ToPhone::Welcome { player: 2 }).unwrap(),
            r#"{"welcome":{"player":2}}"#
        );
        let game = ToPhone::Game {
            controller: Controller::default(),
            pictures: vec![PictureInfo {
                name: "ship".into(),
                frames: 4,
                size: 100,
            }],
        };
        assert_eq!(
            serde_json::to_string(&game).unwrap(),
            r#"{"game":{"controller":{"layouts":[]},"pictures":[{"name":"ship","frames":4,"size":100}]}}"#
        );
        assert_eq!(
            serde_json::from_str::<State>(
                r#"{"seq":4,"buttons":{"turn":[1,true]},"axes":{"sail":0.5}}"#
            )
            .unwrap(),
            state(4, &[("turn", 1, true)], &[("sail", 0.5)])
        );
        assert_eq!(
            serde_json::from_str::<State>(r#"{"seq":4}"#).unwrap(),
            state(4, &[], &[])
        );
        // The phone's time comes along, from a newer page.
        assert_eq!(
            serde_json::from_str::<State>(r#"{"seq":4,"t":1234.5}"#).unwrap(),
            State {
                t: Some(1234.5),
                ..state(4, &[], &[])
            }
        );
        assert!(serde_json::from_str::<State>(r#"{"buttons":{}}"#).is_err());
        assert!(serde_json::from_str::<State>(r#"{"seq":1,"buttons":{"turn":1}}"#).is_err());
        assert!(
            serde_json::from_str::<State>(r#"{"seq":1,"buttons":{"turn":[-1,false]}}"#).is_err()
        );
    }

    #[test]
    fn hidden_and_disabled_controls_bring_nothing() {
        let mut controls = Controls::new(1);
        let off = |shown, enabled| Setting {
            shown,
            enabled,
            ..Setting::default()
        };
        let settings = BTreeMap::from([
            ("turn".to_string(), off(Some(false), None)),
            ("sail".to_string(), off(None, Some(false))),
        ]);
        controls.receive(state(0, &[("turn", 2, false)], &[("sail", 0.5)]));
        assert!(controls.tick(Some(&layout()), &settings).is_empty());
        // Presses while it was off do not come later.
        controls.receive(state(1, &[("turn", 3, false)], &[("sail", 0.5)]));
        assert_eq!(
            events(&controls.tick(Some(&layout()), &none())),
            [("turn", 1.0), ("turn", 0.0), ("sail", 0.5)]
        );
        // No layout, no input.
        controls.receive(state(2, &[("turn", 4, false)], &[]));
        assert!(controls.tick(None, &none()).is_empty());
    }

    #[test]
    fn pictures_go_in_chunks() {
        let png: Vec<u8> = (0..CHUNK + 10).map(|i| i as u8).collect();
        let picture = Picture {
            name: "ship".into(),
            frames: 2,
            png: png.clone(),
        };
        let chunks = chunks(&picture);
        assert_eq!(chunks.len(), 2);
        let header = |chunk: &[u8]| {
            let len = chunk[0] as usize;
            let name = std::str::from_utf8(&chunk[1..1 + len]).unwrap().to_string();
            let at = 1 + len;
            let offset = u32::from_be_bytes(chunk[at..at + 4].try_into().unwrap());
            let total = u32::from_be_bytes(chunk[at + 4..at + 8].try_into().unwrap());
            (name, offset, total, chunk[at + 8..].to_vec())
        };
        let (name, offset, total, first) = header(&chunks[0]);
        assert_eq!(
            (name.as_str(), offset, total as usize),
            ("ship", 0, png.len())
        );
        let (_, offset, _, second) = header(&chunks[1]);
        assert_eq!(offset as usize, CHUNK);
        assert_eq!([first, second].concat(), png);
    }

    #[test]
    fn a_button_held_when_the_layout_changes_is_let_go() {
        let mut controls = Controls::new(1);
        controls.receive(state(0, &[("turn", 1, true)], &[]));
        assert_eq!(
            events(&controls.tick(Some(&layout()), &none())),
            [("turn", 1.0)]
        );
        let other = Layout {
            name: "other".into(),
            ..Layout::default()
        };
        assert_eq!(
            events(&controls.tick(Some(&other), &none())),
            [("turn", 0.0)]
        );
        assert!(controls.tick(Some(&other), &none()).is_empty());
    }
}
