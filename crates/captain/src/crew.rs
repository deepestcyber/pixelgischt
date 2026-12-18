//! The crew as the captain sees it, and how the sprites are spread over it
//! (ADR 11, ADR 17).
//!
//! Every sailor gets every image. A sprite is drawn by a share of the crew,
//! its weight: by `ceil(weight * sailors)` of them, at least one. A new
//! sprite goes to the sailors with the least load, the opaque pixels of the
//! sprites they draw. When a sailor logs in or goes, sprites drawn by fewer
//! sailors than their weight asks for are handed to more; nothing else
//! moves. A sailor gets a batch only when there is something for it.
//! Every sailor holds the world: the map, the dark sprites, whatever their
//! weight, and the lanterns (ADR 26).
//!
//! The crew also keeps what the sailors say they sent (ADR 21): per sailor
//! for this stay, and per name over all stays.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Instant, SystemTime};

use pixelgischt::protocol::{Order, Watch};
use pixelgischt::stats::{MAX_REFUSED, Refused, Too, Total};
use pixelgischt::telemetry;

use crate::chart::Chart;

/// A batch for a sailor, ended by its `Tick`.
pub type Batch = Arc<Vec<Order>>;

/// A sailor, as long as it is logged in.
pub type SailorId = u64;

/// The weight of a sprite the game gave none: drawn by every sailor.
pub const FULL: f32 = 1.0;

/// The display the crew draws on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Station {
    /// Its name, as on its QR code.
    pub name: String,
    /// Where it is, as HOST:PORT.
    pub display: String,
    pub size: (u32, u32),
}

#[derive(Debug)]
pub struct Crew {
    /// The captain's clock starts here.
    clock: Instant,
    inner: Mutex<Inner>,
}

/// What a sailor says of itself in its `Hello` besides its name and seed:
/// the protocol version it speaks and its software version (ADR 39).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Papers {
    pub protocol: u32,
    pub software: String,
    /// Its gang, empty for none (ADR 43).
    pub gang: String,
}

impl Papers {
    /// A sailor of this release.
    pub fn ours() -> Papers {
        Papers {
            protocol: pixelgischt::protocol::PROTOCOL,
            software: pixelgischt::protocol::SOFTWARE.into(),
            gang: String::new(),
        }
    }

    /// A sailor of this release in gang `gang`.
    pub fn in_gang(gang: &str) -> Papers {
        Papers {
            gang: gang.into(),
            ..Papers::ours()
        }
    }
}

/// A sailor that has joined.
#[derive(Debug)]
pub struct Joined {
    pub id: SailorId,
    /// The display to draw on.
    pub station: Station,
    /// The batches from now on.
    pub batches: Receiver<Batch>,
    /// The batch that brings it to the state so far.
    pub state: Batch,
    /// Another sailor has the same seed: the two send their pixels in the
    /// same order (ADR 11).
    pub twin: bool,
}

/// A sailor logged in, as [`Crew::roster`] shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aboard {
    pub id: SailorId,
    pub name: String,
    pub papers: Papers,
    /// When it logged in, in seconds since the Unix epoch.
    pub since: u64,
    /// `PX` lines and bytes it sent in this stay, as it says.
    pub pixels: u64,
    pub bytes: u64,
    /// The sprites it draws.
    pub sprites: u32,
}

#[derive(Debug)]
struct Member {
    send: Sender<Batch>,
    seed: u64,
    name: String,
    papers: Papers,
    since: u64,
    pixels: u64,
    bytes: u64,
    /// Opaque pixels of the sprites it draws.
    load: u64,
    sprites: BTreeSet<u32>,
    /// What it measured last (ADR 34).
    watch: Option<Watch>,
}

#[derive(Debug, Default)]
struct Inner {
    station: Station,
    chart: Chart,
    /// The last tick sent.
    n: u64,
    next: SailorId,
    sailors: BTreeMap<SailorId, Member>,
    /// Who draws each sprite.
    holders: HashMap<u32, Vec<SailorId>>,
    /// Weights other than [`FULL`].
    weights: HashMap<u32, f32>,
    /// Opaque pixels in a frame of each image, on average.
    pixels: HashMap<u32, u64>,
    /// What the sailors of each name and gang sent on each display since
    /// the captain started, by display, name and gang (ADR 43).
    totals: BTreeMap<(String, String, String), Total>,
    /// Counts the changes to `totals`.
    tallied: u64,
    /// Sailors refused for their protocol version, by name.
    refused: BTreeMap<String, Refused>,
    /// How often a sailor joined or left.
    changes: u64,
    /// When last, on the crew's clock.
    changed: u64,
}

/// How long a sailor refused for its version is remembered (ADR 39).
pub const REMEMBER_REFUSED: u64 = 10 * 60;

impl Crew {
    /// A crew without sailors yet, to draw on `station`.
    pub fn new(clock: Instant, station: Station) -> Crew {
        Crew {
            clock,
            inner: Mutex::new(Inner {
                station,
                ..Inner::default()
            }),
        }
    }

    /// The display the crew draws on.
    pub fn station(&self) -> Station {
        self.lock().station.clone()
    }

    /// Whether sprite `sprite` is on the display, as the crew holds it.
    pub fn holds(&self, sprite: u32) -> bool {
        self.lock().chart.image_of(sprite).is_some()
    }

    /// The number of the last orders, for more to go out with it.
    pub fn last(&self) -> u64 {
        self.lock().n
    }

    /// The crew moves to `station`, between games: every sailor is told and
    /// let go, as it logs in again; sailors that join from now on draw
    /// there.
    pub fn moved(&self, station: Station) {
        let mut inner = self.lock();
        let moved = Arc::new(vec![Order::Moved {
            display: station.display.clone(),
            width: station.size.0,
            height: station.size.1,
        }]);
        inner.station = station;
        // Their batches end with this one, which ends their service.
        for (_, member) in std::mem::take(&mut inner.sailors) {
            let _ = member.send.send(Arc::clone(&moved));
        }
        inner.holders.clear();
    }

    /// The pixels a round of the scene sends now (ADR 37), as the chart
    /// counts them on the crew's display.
    pub fn scene(&self) -> u64 {
        let now = self.now();
        let inner = self.lock();
        inner.chart.scene(now, inner.station.size)
    }

    /// Microseconds on the captain's clock.
    pub fn now(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    pub fn clock(&self) -> Instant {
        self.clock
    }

    /// A sailor with `seed` joins under `name`. Sprites that want more
    /// sailors than they have are handed to it, or to others with less load.
    pub fn join(&self, seed: u64, name: &str, papers: Papers) -> Joined {
        let now = self.now();
        let since = unix_now();
        let mut inner = self.lock();
        let twin = inner.sailors.values().any(|m| m.seed == seed);
        let id = inner.next;
        inner.next += 1;
        let (send, batches) = mpsc::channel();
        inner.sailors.insert(
            id,
            Member {
                send,
                seed,
                name: name.to_string(),
                papers,
                since,
                pixels: 0,
                bytes: 0,
                load: 0,
                sprites: BTreeSet::new(),
                watch: None,
            },
        );
        let gang = inner.sailors[&id].papers.gang.clone();
        inner.count(name, &gang, 0, 0, since);
        inner.changes += 1;
        inner.changed = now;
        inner.prune(now);
        let mut out = inner.rebalance();
        let mut state = inner.chart.shared();
        state.extend(out.remove(&id).unwrap_or_default());
        state.extend(inner.chart.lanterns());
        state.push(Order::Tick { n: inner.n, t: now });
        inner.send(out, now);
        Joined {
            id,
            station: inner.station.clone(),
            batches,
            state: Arc::new(state),
            twin,
        }
    }

    /// Sailor `id` is gone; its sprites go to others where too few are left
    /// drawing them.
    pub fn leave(&self, id: SailorId) {
        let now = self.now();
        let mut inner = self.lock();
        if inner.sailors.contains_key(&id) {
            inner.changes += 1;
            inner.changed = now;
        }
        inner.leave(id, now);
    }

    /// How often a sailor joined or left, and when last, on the crew's
    /// clock: soundings follow the changes (ADR 36).
    pub fn changes(&self) -> (u64, u64) {
        let inner = self.lock();
        (inner.changes, inner.changed)
    }

    /// Sends `orders` as tick `n` to the sailors they concern. `weights`
    /// gives sprites placed in them a weight other than [`FULL`].
    pub fn order(&self, n: u64, orders: Vec<Order>, weights: &[(u32, f32)]) {
        let now = self.now();
        let mut inner = self.lock();
        inner.n = n;
        for &(sprite, weight) in weights {
            inner.weights.insert(sprite, weight);
        }
        let mut out: BTreeMap<SailorId, Vec<Order>> = BTreeMap::new();
        for order in orders {
            inner.chart.apply(&order);
            let to: Vec<SailorId> = match &order {
                Order::Image { id, .. } | Order::Fill { id, .. } => {
                    inner.pixels.insert(*id, opaque(&order));
                    inner.sailors.keys().copied().collect()
                }
                Order::Forget { id } => {
                    inner.pixels.remove(id);
                    inner.sailors.keys().copied().collect()
                }
                // Every sailor holds the map and sees by every lantern.
                Order::Map { .. }
                | Order::Tile { .. }
                | Order::Lantern { .. }
                | Order::Douse { .. } => inner.sailors.keys().copied().collect(),
                Order::Clear => {
                    inner.holders.clear();
                    inner.weights.clear();
                    for member in inner.sailors.values_mut() {
                        member.load = 0;
                        member.sprites.clear();
                    }
                    inner.sailors.keys().copied().collect()
                }
                &Order::Place { sprite, .. } => {
                    // A sprite placed anew as dark wants every sailor.
                    if !inner.holders.contains_key(&sprite) || inner.chart.is_dark(sprite) {
                        inner.assign(sprite);
                    }
                    inner.holders.get(&sprite).cloned().unwrap_or_default()
                }
                &Order::Move { sprite, .. }
                | &Order::Frame { sprite, .. }
                | &Order::Animate { sprite, .. }
                | &Order::Expire { sprite, .. }
                | &Order::Drop { sprite, .. } => {
                    inner.holders.get(&sprite).cloned().unwrap_or_default()
                }
                &Order::Remove { sprite } => inner.release(sprite),
                // Not the game's to give.
                Order::Welcome { .. }
                | Order::Refused { .. }
                | Order::Pong { .. }
                | Order::Tick { .. }
                | Order::Moved { .. } => Vec::new(),
            };
            for sailor in to {
                out.entry(sailor).or_default().push(order.clone());
            }
        }
        inner.prune(now);
        inner.send(out, now);
    }

    /// Sailor `id` says it sent `pixels` and `bytes` since it logged in;
    /// what is new goes to the totals of its name and gang on the display
    /// drawn on. Less than before, as from a sailor that lost count, starts
    /// counting anew from there.
    pub fn tally(&self, id: SailorId, pixels: u64, bytes: u64) {
        let now = unix_now();
        let mut inner = self.lock();
        let Some(member) = inner.sailors.get_mut(&id) else {
            return;
        };
        let new = (
            pixels.saturating_sub(member.pixels),
            bytes.saturating_sub(member.bytes),
        );
        member.pixels = pixels;
        member.bytes = bytes;
        let (name, gang) = (member.name.clone(), member.papers.gang.clone());
        inner.count(&name, &gang, new.0, new.1, now);
    }

    /// Sailor `id` says how it keeps up (ADR 34).
    pub fn watch(&self, id: SailorId, watch: Watch) {
        if let Some(member) = self.lock().sailors.get_mut(&id) {
            member.watch = Some(watch);
        }
    }

    /// What the sailors logged in measured last, with their names and
    /// versions, the first to log in first; those that said nothing yet
    /// are left out.
    pub fn watches(&self) -> Vec<telemetry::Sailor> {
        self.lock()
            .sailors
            .values()
            .filter_map(|m| {
                m.watch.map(|watch| telemetry::Sailor {
                    name: m.name.clone(),
                    protocol: m.papers.protocol,
                    software: m.papers.software.clone(),
                    watch,
                })
            })
            .collect()
    }

    /// The captain refused a sailor under `name` with `papers` for its
    /// protocol version, `too` old or new; it is remembered for
    /// [`REMEMBER_REFUSED`].
    pub fn refuse(&self, name: &str, papers: Papers, too: Too) {
        self.refuse_at(name, papers, too, unix_now());
    }

    fn refuse_at(&self, name: &str, papers: Papers, too: Too, now: u64) {
        let mut inner = self.lock();
        inner.refused.insert(
            name.to_string(),
            Refused {
                name: name.to_string(),
                protocol: papers.protocol,
                software: papers.software,
                too,
                at: now,
            },
        );
        inner.forget_refused(now);
    }

    /// The sailors refused for their version in the last
    /// [`REMEMBER_REFUSED`], the latest first, at most [`MAX_REFUSED`].
    pub fn refused(&self) -> Vec<Refused> {
        self.refused_at(unix_now())
    }

    fn refused_at(&self, now: u64) -> Vec<Refused> {
        let mut inner = self.lock();
        inner.forget_refused(now);
        let mut refused: Vec<Refused> = inner.refused.values().cloned().collect();
        refused.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.name.cmp(&b.name)));
        refused
    }

    /// The sailors logged in, the first to log in first.
    pub fn roster(&self) -> Vec<Aboard> {
        self.lock()
            .sailors
            .iter()
            .map(|(&id, m)| Aboard {
                id,
                name: m.name.clone(),
                papers: m.papers.clone(),
                since: m.since,
                pixels: m.pixels,
                bytes: m.bytes,
                sprites: u32::try_from(m.sprites.len()).unwrap_or(u32::MAX),
            })
            .collect()
    }

    /// The totals per display, name and gang since the captain started,
    /// each with its sailors logged in now, and a number that changes
    /// whenever the totals do.
    pub fn totals(&self) -> (u64, Vec<Total>) {
        let inner = self.lock();
        let mut sessions: BTreeMap<(&str, &str), u32> = BTreeMap::new();
        for member in inner.sailors.values() {
            *sessions
                .entry((&member.name, &member.papers.gang))
                .or_default() += 1;
        }
        let totals = inner
            .totals
            .values()
            .map(|total| Total {
                sessions: if total.display == inner.station.name {
                    sessions
                        .get(&(total.name.as_str(), total.gang.as_str()))
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                },
                ..total.clone()
            })
            .collect();
        (inner.tallied, totals)
    }

    /// Sailors logged in.
    pub fn sailors(&self) -> usize {
        self.lock().sailors.len()
    }

    /// Sprites the game has now.
    pub fn sprites(&self) -> usize {
        self.lock().chart.len()
    }

    /// The opaque pixels of the sprites sailor `id` draws: what it sends in
    /// a round.
    pub fn load(&self, id: SailorId) -> u64 {
        self.lock().sailors.get(&id).map_or(0, |m| m.load)
    }

    /// The sprites sailor `id` draws.
    pub fn drawn_by(&self, id: SailorId) -> Vec<u32> {
        self.lock()
            .sailors
            .get(&id)
            .map(|m| m.sprites.iter().copied().collect())
            .unwrap_or_default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic elsewhere leaves the state as it was: still usable.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Inner {
    /// Forgets sailors refused longer ago than [`REMEMBER_REFUSED`], and
    /// the oldest beyond [`MAX_REFUSED`].
    fn forget_refused(&mut self, now: u64) {
        self.refused
            .retain(|_, r| now.saturating_sub(r.at) < REMEMBER_REFUSED);
        while self.refused.len() > MAX_REFUSED {
            let oldest = self
                .refused
                .values()
                .min_by_key(|r| r.at)
                .map(|r| r.name.clone())
                .expect("more than none");
            self.refused.remove(&oldest);
        }
    }

    /// Adds `pixels` and `bytes` to the totals of `name` and `gang` on the
    /// display drawn on, seen at `now`.
    fn count(&mut self, name: &str, gang: &str, pixels: u64, bytes: u64, now: u64) {
        let display = self.station.name.clone();
        let key = (display.clone(), name.to_string(), gang.to_string());
        let total = self.totals.entry(key).or_insert_with(|| Total {
            display,
            name: name.to_string(),
            gang: gang.to_string(),
            pixels: 0,
            bytes: 0,
            sessions: 0,
            first: now,
            last: now,
        });
        total.pixels = total.pixels.saturating_add(pixels);
        total.bytes = total.bytes.saturating_add(bytes);
        total.last = total.last.max(now);
        self.tallied += 1;
    }

    /// How many sailors sprite `sprite` wants.
    fn wanted(&self, sprite: u32) -> usize {
        let n = self.sailors.len();
        // Dark sprites are part of the world every sailor holds (ADR 26).
        if self.chart.is_dark(sprite) {
            return n;
        }
        let weight = self.weights.get(&sprite).copied().unwrap_or(FULL);
        let share = (f64::from(weight) * n as f64).ceil() as usize;
        share.clamp(1, n.max(1)).min(n)
    }

    fn cost(&self, sprite: u32) -> u64 {
        // A dark sprite is sent with the light, not whole.
        if self.chart.is_dark(sprite) {
            return 0;
        }
        self.chart
            .image_of(sprite)
            .and_then(|image| self.pixels.get(&image))
            .copied()
            .unwrap_or(0)
    }

    /// Hands `sprite` to the sailors with the least load until it has as
    /// many as it wants; returns those it was handed to.
    fn assign(&mut self, sprite: u32) -> Vec<SailorId> {
        let wanted = self.wanted(sprite);
        let cost = self.cost(sprite);
        let mut added = Vec::new();
        let holders = self.holders.entry(sprite).or_default();
        while holders.len() < wanted {
            let Some((&id, member)) = self
                .sailors
                .iter_mut()
                .filter(|(id, _)| !holders.contains(id))
                .min_by_key(|(id, m)| (m.load, **id))
            else {
                break;
            };
            member.load += cost;
            member.sprites.insert(sprite);
            holders.push(id);
            added.push(id);
        }
        added
    }

    /// Forgets who draws `sprite`; returns who did.
    fn release(&mut self, sprite: u32) -> Vec<SailorId> {
        let cost = self.cost(sprite);
        self.weights.remove(&sprite);
        let holders = self.holders.remove(&sprite).unwrap_or_default();
        for id in &holders {
            if let Some(member) = self.sailors.get_mut(id) {
                member.load = member.load.saturating_sub(cost);
                member.sprites.remove(&sprite);
            }
        }
        holders
    }

    /// Forgets sprites gone by themselves; the sailors drop them alone.
    fn prune(&mut self, now: u64) {
        for sprite in self.chart.prune(now) {
            self.release(sprite);
        }
    }

    /// Hands sprites with too few sailors to more; returns the orders that
    /// bring each sailor to the sprites it was handed.
    fn rebalance(&mut self) -> BTreeMap<SailorId, Vec<Order>> {
        let mut out: BTreeMap<SailorId, Vec<Order>> = BTreeMap::new();
        let sprites: Vec<u32> = self.chart.sprites().collect();
        for sprite in sprites {
            for id in self.assign(sprite) {
                out.entry(id)
                    .or_default()
                    .extend(self.chart.replay_sprite(sprite));
            }
        }
        out
    }

    fn leave(&mut self, id: SailorId, now: u64) {
        let Some(member) = self.sailors.remove(&id) else {
            return;
        };
        for sprite in member.sprites {
            if let Some(holders) = self.holders.get_mut(&sprite) {
                holders.retain(|&h| h != id);
            }
        }
        self.prune(now);
        let out = self.rebalance();
        self.send(out, now);
    }

    /// Sends each sailor its orders, ended by a `Tick`. A sailor that is
    /// gone has dropped its end, and leaves.
    fn send(&mut self, out: BTreeMap<SailorId, Vec<Order>>, now: u64) {
        let mut gone = Vec::new();
        for (id, mut orders) in out {
            if orders.is_empty() {
                continue;
            }
            let Some(member) = self.sailors.get(&id) else {
                continue;
            };
            orders.push(Order::Tick { n: self.n, t: now });
            if member.send.send(Arc::new(orders)).is_err() {
                gone.push(id);
            }
        }
        for id in gone {
            self.leave(id, now);
        }
    }
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Opaque pixels in a frame of an `Image` or `Fill` order, on average.
fn opaque(image: &Order) -> u64 {
    match image {
        Order::Fill { width, height, .. } => u64::from(*width) * u64::from(*height),
        Order::Image { frames, pixels, .. } => {
            let (rgba, _) = pixels.as_chunks::<4>();
            let count = rgba.iter().filter(|p| p[3] != 0).count() as u64;
            count / u64::from((*frames).max(1))
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::Image;
    use pixelgischt::color::Color;
    use std::thread;
    use std::time::Duration;

    /// An image of `opaque` opaque pixels in a row.
    fn image(id: u32, opaque: u32) -> Order {
        let pixels = vec![Some(Color::from_rgb(1, 2, 3)); opaque as usize];
        Order::image(id, &[Image::new(opaque, 1, pixels).unwrap()]).unwrap()
    }

    fn place(sprite: u32, image: u32) -> Order {
        Order::Place {
            sprite,
            image,
            frame: 0,
            layer: 0,
            x: 0,
            y: 0,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            dark: false,
        }
    }

    #[test]
    fn joining_and_leaving_are_counted_as_changes() {
        let crew = Crew::new(Instant::now(), Station::default());
        assert_eq!(crew.changes(), (0, 0));
        let joined = crew.join(1, "deck", Papers::ours());
        let (changes, first) = crew.changes();
        assert_eq!(changes, 1);
        thread::sleep(Duration::from_millis(2));
        crew.leave(joined.id);
        let (changes, last) = crew.changes();
        assert_eq!(changes, 2);
        assert!(last > first);
        // One that is gone already changes nothing.
        crew.leave(joined.id);
        assert_eq!(crew.changes(), (2, last));
    }

    #[test]
    fn the_scene_is_counted_on_the_crews_display() {
        let station = Station {
            name: "hall".into(),
            display: "hall:1337".into(),
            size: (5, 5),
        };
        let crew = Crew::new(Instant::now(), station.clone());
        assert_eq!(crew.scene(), 0);
        crew.order(1, vec![image(1, 8), place(1, 1)], &[]);
        // Of 8 pixels in a row, 5 lie on the display.
        assert_eq!(crew.scene(), 5);
        crew.moved(Station {
            size: (10, 10),
            ..station
        });
        assert_eq!(crew.scene(), 8);
        crew.order(2, vec![Order::Clear], &[]);
        assert_eq!(crew.scene(), 0);
        // A fill counts its every pixel.
        let fill = Order::Fill {
            id: 2,
            width: 3,
            height: 2,
            colour: 0,
        };
        crew.order(3, vec![fill, place(2, 2)], &[]);
        assert_eq!(crew.scene(), 6);
    }

    /// The orders other than `Tick` in every batch waiting.
    fn take(batches: &Receiver<Batch>) -> Vec<Order> {
        batches
            .try_iter()
            .flat_map(|b| b.to_vec())
            .filter(|o| !matches!(o, Order::Tick { .. }))
            .collect()
    }

    #[test]
    fn every_sailor_holds_the_map_and_late_ones_get_it() {
        let crew = Crew::new(Instant::now(), Station::default());
        let early: Vec<Joined> = (0..3)
            .map(|seed| crew.join(seed, "deck", Papers::ours()))
            .collect();
        let map = Order::Map {
            image: 1,
            columns: 2,
            rows: 1,
            cells: vec![0, 0],
        };
        let tile = Order::Tile {
            column: 1,
            row: 0,
            tile: 1,
        };
        crew.order(1, vec![image(1, 2), map, tile.clone()], &[]);
        for sailor in &early {
            assert_eq!(
                take(&sailor.batches)[1..],
                [
                    Order::Map {
                        image: 1,
                        columns: 2,
                        rows: 1,
                        cells: vec![0, 0],
                    },
                    tile.clone()
                ]
            );
        }
        let late = crew.join(9, "deck", Papers::ours());
        assert_eq!(
            late.state[1],
            Order::Map {
                image: 1,
                columns: 2,
                rows: 1,
                cells: vec![0, 1],
            }
        );
    }

    #[test]
    fn dark_sprites_and_lanterns_go_to_every_sailor() {
        let crew = Crew::new(Instant::now(), Station::default());
        let early: Vec<Joined> = (0..4)
            .map(|seed| crew.join(seed, "deck", Papers::ours()))
            .collect();
        let mut dark = place(7, 1);
        if let Order::Place { dark, .. } = &mut dark {
            *dark = true;
        }
        let lantern = Order::Lantern {
            lantern: 1,
            x: 0,
            y: 0,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            spread: 5.0,
            strength: 2.0,
            follow: Some(7),
        };
        // A weight of a quarter does not spread a dark sprite.
        crew.order(
            1,
            vec![image(1, 9), dark.clone(), lantern.clone()],
            &[(7, 0.25)],
        );
        for sailor in &early {
            assert_eq!(take(&sailor.batches)[1..], [dark.clone(), lantern.clone()]);
            // Sent with the light, it is no load of its own.
            assert_eq!(crew.load(sailor.id), 0);
        }
        // A whole sprite placed again as dark goes to every sailor.
        crew.order(2, vec![place(8, 1)], &[(8, 0.25)]);
        let holders = early
            .iter()
            .filter(|s| !take(&s.batches).is_empty())
            .count();
        assert_eq!(holders, 1);
        let mut again = place(8, 1);
        if let Order::Place { dark, .. } = &mut again {
            *dark = true;
        }
        crew.order(3, vec![again], &[]);
        for sailor in &early {
            assert!(crew.drawn_by(sailor.id).contains(&8));
        }
        // A late sailor gets them all.
        let late = crew.join(9, "deck", Papers::ours());
        let state: Vec<&Order> = late.state.iter().collect();
        assert!(state.contains(&&dark));
        assert!(state.contains(&&lantern));
        assert!(matches!(state.last(), Some(Order::Tick { .. })));
        crew.order(4, vec![Order::Douse { lantern: 1 }], &[]);
        for sailor in &early {
            assert!(take(&sailor.batches).contains(&Order::Douse { lantern: 1 }));
        }
    }

    #[test]
    fn a_full_weight_sprite_goes_to_every_sailor_and_late_ones_get_the_state() {
        let crew = Crew::new(Instant::now(), Station::default());
        let early = crew.join(1, "deck", Papers::ours());
        assert!(matches!(early.state[..], [Order::Tick { n: 0, .. }]));
        crew.order(4, vec![image(1, 5), place(7, 1)], &[]);
        let batch = early.batches.recv().unwrap();
        assert_eq!(batch[..2], [image(1, 5), place(7, 1)]);
        assert!(matches!(batch[2], Order::Tick { n: 4, .. }));
        let late = crew.join(2, "deck", Papers::ours());
        assert_eq!(late.state[..2], [image(1, 5), place(7, 1)]);
        assert!(matches!(late.state[2], Order::Tick { n: 4, .. }));
        assert!(!late.twin);
        crew.order(5, vec![Order::Remove { sprite: 7 }], &[]);
        assert_eq!(take(&early.batches), [Order::Remove { sprite: 7 }]);
        assert_eq!(take(&late.batches), [Order::Remove { sprite: 7 }]);
        assert_eq!(crew.sprites(), 0);
        // A sailor gone is noticed with the next batch for it.
        drop(early.batches);
        crew.order(6, vec![image(2, 1)], &[]);
        assert_eq!(crew.sailors(), 1);
    }

    #[test]
    fn light_sprites_go_to_a_share_with_the_least_load() {
        let crew = Crew::new(Instant::now(), Station::default());
        let sailors: Vec<Joined> = (0..4)
            .map(|seed| crew.join(seed, "deck", Papers::ours()))
            .collect();
        crew.order(1, vec![image(1, 10), image(2, 1)], &[]);
        // A quarter of four: one sailor each, the least loaded first.
        crew.order(
            2,
            vec![place(1, 1), place(2, 1), place(3, 2), place(4, 2)],
            &[(1, 0.25), (2, 0.25), (3, 0.25), (4, 0.25)],
        );
        assert_eq!(crew.load(sailors[0].id), 10);
        assert_eq!(crew.load(sailors[3].id), 1);
        assert_eq!(crew.load(99), 0);
        let drawn: Vec<Vec<u32>> = sailors.iter().map(|s| crew.drawn_by(s.id)).collect();
        assert_eq!(drawn, [vec![1], vec![2], vec![3], vec![4]]);
        // Half: two sailors, those with the small sprites.
        crew.order(3, vec![place(5, 2)], &[(5, 0.5)]);
        assert_eq!(crew.drawn_by(sailors[2].id), [3, 5]);
        assert_eq!(crew.drawn_by(sailors[3].id), [4, 5]);
        // Orders for a sprite go to its sailors only; images to all.
        for s in &sailors {
            take(&s.batches);
        }
        crew.order(
            4,
            vec![Order::Frame {
                sprite: 1,
                frame: 0,
            }],
            &[],
        );
        assert_eq!(take(&sailors[0].batches).len(), 1);
        assert!(sailors[1].batches.try_recv().is_err(), "no batch at all");
        // Sprites gone by expiry leave the load.
        crew.order(5, vec![Order::Expire { sprite: 1, t: 0 }], &[]);
        assert_eq!(crew.drawn_by(sailors[0].id), Vec::<u32>::new());
        // A drop goes to the sprite's sailors only, and the sprite leaves
        // their load once dropped (ADR 41).
        for s in &sailors {
            take(&s.batches);
        }
        crew.order(6, vec![Order::Drop { sprite: 2, t: 0 }], &[]);
        assert_eq!(
            take(&sailors[1].batches)[0],
            Order::Drop { sprite: 2, t: 0 }
        );
        assert!(sailors[0].batches.try_recv().is_err(), "no batch at all");
        assert_eq!(crew.drawn_by(sailors[1].id), Vec::<u32>::new());
    }

    #[test]
    fn a_lost_sailors_sprites_go_to_others() {
        let crew = Crew::new(Instant::now(), Station::default());
        let a = crew.join(1, "deck", Papers::ours());
        let b = crew.join(2, "deck", Papers::ours());
        crew.order(
            1,
            vec![image(1, 3), place(1, 1), place(2, 1)],
            &[(1, 0.1), (2, 0.1)],
        );
        assert_eq!(crew.drawn_by(a.id), [1]);
        assert_eq!(crew.drawn_by(b.id), [2]);
        take(&a.batches);
        crew.leave(b.id);
        assert_eq!(crew.drawn_by(a.id), [1, 2]);
        assert_eq!(take(&a.batches), [place(2, 1)]);
        // Leaving twice, or a sailor never there, changes nothing.
        crew.leave(b.id);
        crew.leave(99);
        assert_eq!(crew.sailors(), 1);
    }

    #[test]
    fn a_new_sailor_takes_what_wants_more_sailors() {
        let crew = Crew::new(Instant::now(), Station::default());
        let a = crew.join(1, "deck", Papers::ours());
        crew.order(1, vec![image(1, 3), place(1, 1), place(2, 1)], &[(2, 0.5)]);
        let b = crew.join(2, "deck", Papers::ours());
        // Full weight: both. Half of two: one, already drawn by a.
        assert_eq!(crew.drawn_by(b.id), [1]);
        assert_eq!(b.state[..2], [image(1, 3), place(1, 1)]);
        let c = crew.join(3, "deck", Papers::ours());
        // Full weight: c as well. Half of three: two, a and the one of b
        // and c with the lower id, both drawing sprite 1.
        assert_eq!(crew.drawn_by(c.id), [1]);
        assert_eq!(crew.drawn_by(b.id), [1, 2]);
        assert_eq!(crew.drawn_by(a.id), [1, 2]);
    }

    #[test]
    fn sprites_wait_for_a_sailor() {
        let crew = Crew::new(Instant::now(), Station::default());
        crew.order(1, vec![image(1, 3), place(1, 1)], &[]);
        let a = crew.join(1, "deck", Papers::ours());
        assert_eq!(a.state[..2], [image(1, 3), place(1, 1)]);
        assert_eq!(crew.drawn_by(a.id), [1]);
    }

    #[test]
    fn a_move_reaches_everyone_and_later_sailors_join_there() {
        let hall = Station {
            name: "hall".into(),
            display: "hall:1337".into(),
            size: (64, 32),
        };
        let crew = Crew::new(Instant::now(), hall.clone());
        let a = crew.join(1, "deck", Papers::ours());
        assert_eq!(a.station, hall);
        let gone = crew.join(2, "deck", Papers::ours());
        drop(gone.batches);
        let foyer = Station {
            name: "foyer".into(),
            display: "foyer:1234".into(),
            size: (32, 16),
        };
        crew.moved(foyer.clone());
        let moved = a.batches.try_recv().unwrap();
        assert_eq!(
            moved[..],
            [Order::Moved {
                display: "foyer:1234".into(),
                width: 32,
                height: 16
            }]
        );
        assert_eq!(crew.station(), foyer);
        // Let go: no more batches; they join again, there.
        assert_eq!(crew.sailors(), 0);
        assert!(matches!(
            a.batches.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        let again = crew.join(1, "deck", Papers::ours());
        assert_eq!(again.station, foyer);
        assert!(!again.twin);
    }

    #[test]
    fn clear_reaches_everyone_and_frees_the_load() {
        let crew = Crew::new(Instant::now(), Station::default());
        let a = crew.join(1, "deck", Papers::ours());
        let b = crew.join(1, "deck", Papers::ours());
        assert!(b.twin);
        crew.order(1, vec![image(1, 3), place(1, 1)], &[]);
        take(&a.batches);
        take(&b.batches);
        crew.order(2, vec![Order::Clear], &[]);
        assert_eq!(take(&a.batches), [Order::Clear]);
        assert_eq!(take(&b.batches), [Order::Clear]);
        assert_eq!(crew.drawn_by(a.id), Vec::<u32>::new());
    }

    #[test]
    fn tallies_add_up_per_display_name_and_gang() {
        let hall = Station {
            name: "hall".into(),
            ..Station::default()
        };
        let crew = Crew::new(Instant::now(), hall);
        let before = unix_now();
        let anna = crew.join(1, "anna", Papers::in_gang("galley"));
        let bo = crew.join(2, "bo", Papers::in_gang("galley"));
        let cy = crew.join(3, "cy", Papers::ours());
        crew.order(1, vec![image(1, 3), place(1, 1)], &[]);
        crew.tally(anna.id, 10, 200);
        crew.tally(anna.id, 25, 500);
        crew.tally(bo.id, 7, 70);
        crew.tally(cy.id, 3, 30);
        let roster = crew.roster();
        assert_eq!(
            roster
                .iter()
                .map(|a| (a.name.as_str(), a.papers.gang.as_str(), a.pixels, a.bytes))
                .collect::<Vec<_>>(),
            [
                ("anna", "galley", 25, 500),
                ("bo", "galley", 7, 70),
                ("cy", "", 3, 30)
            ]
        );
        assert!(roster.iter().all(|a| a.since >= before));
        let row = |t: &Total| {
            (
                t.display.clone(),
                t.name.clone(),
                t.gang.clone(),
                t.pixels,
                t.bytes,
                t.sessions,
            )
        };
        let (seen, totals) = crew.totals();
        assert_eq!(
            totals.iter().map(row).collect::<Vec<_>>(),
            [
                ("hall".into(), "anna".into(), "galley".into(), 25, 500, 1),
                ("hall".into(), "bo".into(), "galley".into(), 7, 70, 1),
                ("hall".into(), "cy".into(), String::new(), 3, 30, 1),
            ]
        );
        assert!(
            totals
                .iter()
                .all(|t| t.first >= before && t.last >= t.first)
        );
        // Two sailors of one name and gang count together, as two sessions;
        // a count that went back starts anew from there.
        let again = crew.join(4, "anna", Papers::in_gang("galley"));
        crew.tally(again.id, 4, 40);
        crew.tally(again.id, 1, 10);
        crew.tally(again.id, 3, 30);
        let (changed, totals) = crew.totals();
        assert!(changed > seen);
        assert_eq!(
            (totals[0].pixels, totals[0].bytes, totals[0].sessions),
            (31, 560, 2)
        );
        // The same name in another gang is counted apart.
        let alone = crew.join(5, "anna", Papers::ours());
        crew.tally(alone.id, 9, 90);
        let totals = crew.totals().1;
        assert_eq!(totals.len(), 4);
        assert_eq!((totals[0].gang.as_str(), totals[0].pixels), ("", 9));
        assert_eq!((totals[1].gang.as_str(), totals[1].pixels), ("galley", 31));
        // A sailor gone tallies nothing and is no session.
        crew.leave(anna.id);
        crew.tally(anna.id, 1000, 1000);
        assert_eq!(
            (crew.totals().1[1].pixels, crew.totals().1[1].sessions),
            (31, 1)
        );
    }

    #[test]
    fn on_another_display_the_tallies_count_apart() {
        let station = |name: &str| Station {
            name: name.into(),
            ..Station::default()
        };
        let crew = Crew::new(Instant::now(), station("hall"));
        let anna = crew.join(1, "anna", Papers::in_gang("galley"));
        crew.tally(anna.id, 10, 100);
        crew.moved(station("foyer"));
        // Let go by the move, it logs in again.
        let anna = crew.join(2, "anna", Papers::in_gang("galley"));
        crew.tally(anna.id, 4, 40);
        let totals = crew.totals().1;
        let rows: Vec<_> = totals
            .iter()
            .map(|t| (t.display.as_str(), t.pixels, t.sessions))
            .collect();
        // Sessions count on the display drawn on now.
        assert_eq!(rows, [("foyer", 4, 1), ("hall", 10, 0)]);
    }

    #[test]
    fn sailors_refused_for_their_version_are_remembered_for_a_while() {
        let crew = Crew::new(Instant::now(), Station::default());
        let papers = |protocol| Papers {
            protocol,
            software: format!("0.{protocol}.0"),
            gang: String::new(),
        };
        crew.refuse_at("cy", papers(2), Too::New, 1000);
        crew.refuse_at("dee", papers(0), Too::Old, 1100);
        // The latest first.
        let names = |refused: Vec<Refused>| -> Vec<String> {
            refused.into_iter().map(|r| r.name).collect()
        };
        assert_eq!(names(crew.refused_at(1200)), ["dee", "cy"]);
        // Refused again: once, with its latest papers and time.
        crew.refuse_at("cy", papers(3), Too::New, 1300);
        let refused = crew.refused_at(1300);
        assert_eq!(names(refused.clone()), ["cy", "dee"]);
        assert_eq!((refused[0].protocol, refused[0].at), (3, 1300));
        assert_eq!(refused[0].software, "0.3.0");
        // Forgotten after ten minutes.
        assert_eq!(
            names(crew.refused_at(1100 + REMEMBER_REFUSED - 1)),
            ["cy", "dee"]
        );
        assert_eq!(names(crew.refused_at(1100 + REMEMBER_REFUSED)), ["cy"]);
        assert_eq!(crew.refused_at(1300 + REMEMBER_REFUSED), []);
    }

    #[test]
    fn of_many_refused_sailors_the_latest_are_kept() {
        let crew = Crew::new(Instant::now(), Station::default());
        for i in 0..MAX_REFUSED as u64 + 5 {
            let papers = Papers {
                protocol: 9,
                software: "9.0.0".into(),
                gang: String::new(),
            };
            crew.refuse_at(&format!("s{i}"), papers, Too::New, 1000 + i);
        }
        let refused = crew.refused_at(1100);
        assert_eq!(refused.len(), MAX_REFUSED);
        assert_eq!(refused[0].name, format!("s{}", MAX_REFUSED + 4));
        assert!(refused.iter().all(|r| r.at >= 1005));
    }
}
