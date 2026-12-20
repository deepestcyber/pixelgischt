//! A game's manifest, `pixelgischt.toml` at the root of its directory
//! (ADR 14), and reading the files it names.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::Image;
use crate::controller::{self, Control, Controller, Layout, Orientation, Picture};
use crate::load::{self, LoadError};
use crate::quarters::About;
use crate::settings::{self, Choice, MAX_CHOICES, MAX_SETTINGS, Setting};
use serde::{Deserialize, Deserializer};

/// The manifest's file name.
pub const FILE: &str = "pixelgischt.toml";

/// Most bytes a manifest or a script may have.
pub const MAX_TEXT: u64 = 256 * 1024;

/// Most bytes an image file may have.
pub const MAX_IMAGE_FILE: u64 = 4 << 20;

/// Most images a game may name.
pub const MAX_IMAGES: usize = 256;

/// The image the captain gives the figurehead, its display's join code
/// (ADR 45); no game names one of its own so.
pub const JOIN_IMAGE: &str = "join";

/// Most players a game may seat.
pub const MAX_PLAYERS: u32 = 64;

/// Ticks a second of a game whose manifest does not say.
pub const TICK_RATE: u32 = 30;

/// The most ticks a second a game may ask for; the fewest is 1.
pub const MAX_TICK_RATE: u32 = 60;

/// Most characters of the description (ADR 35).
pub const MAX_DESCRIPTION: usize = 280;

/// Most authors, and most characters of each.
pub const MAX_AUTHORS: usize = 8;
pub const MAX_AUTHOR: usize = 64;

/// Most characters of the instructions.
pub const MAX_INSTRUCTIONS: usize = 2000;

/// Most characters of the version (ADR 35, as amended on 2026-12-18).
pub const MAX_VERSION: usize = 32;

/// Most bytes of the changelog.
pub const MAX_CHANGELOG: u64 = 16 * 1024;

/// The fewest and most pixels a side of the icon, and most bytes of its
/// file.
pub const MIN_ICON: u32 = 8;
pub const MAX_ICON: u32 = 64;
pub const MAX_ICON_FILE: u64 = 16 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} has {size} bytes, more than the {limit} allowed")]
    TooBig {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    #[error("{FILE}: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("{FILE}: the game needs a name")]
    NoName,
    #[error("{FILE}: {0} images, more than the {MAX_IMAGES} allowed")]
    TooManyImages(usize),
    #[error("{FILE}: the image name {JOIN_IMAGE:?} is the captain's, for the join code")]
    JoinImage,
    #[error("{0:?} is not a path within the game: relative, without `..`")]
    Path(String),
    #[error("image {name}: {source}")]
    Load { name: String, source: LoadError },
    #[error("{FILE}: controller: {0}")]
    Controller(String),
    #[error(
        "{FILE}: the images for the phones have {0} bytes, more than the {max} allowed",
        max = controller::MAX_PICTURES
    )]
    Pictures(usize),
    #[error("{FILE}: players {0:?}: from 1 to at most {MAX_PLAYERS}, the fewest first")]
    Players([u32; 2]),
    #[error("{FILE}: tick_rate {0}: from 1 to {MAX_TICK_RATE} ticks a second")]
    TickRate(u32),
    #[error("{FILE}: settings: {0}")]
    Settings(String),
    #[error("{FILE}: {0}")]
    About(String),
    #[error("icon {path}: {problem}")]
    Icon { path: String, problem: String },
    #[error("changelog {path}: {problem}")]
    Changelog { path: String, problem: String },
    #[error("image {name}: {width} pixels wide do not split into {frames} frames")]
    Frames {
        name: String,
        width: u32,
        frames: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Shown to the players.
    pub name: String,
    /// The script to run, relative to the game's directory.
    pub entry: String,
    /// The fewest and the most players it seats.
    #[serde(default = "players")]
    pub players: [u32; 2],
    /// Whether players may join while it runs.
    #[serde(default)]
    pub late: bool,
    /// The images, by the name the script uses.
    #[serde(default)]
    pub images: BTreeMap<String, ImageFile>,
    /// The controls on the players' phones.
    #[serde(default, deserialize_with = "controller")]
    pub controller: Controller,
    /// What the opener of a lobby chooses, in the order of the file
    /// (ADR 27).
    #[serde(default, deserialize_with = "game_settings")]
    pub settings: Vec<GameSetting>,
    /// What the game is, in one paragraph (ADR 35).
    #[serde(default)]
    pub description: String,
    /// Who made it.
    #[serde(default)]
    pub authors: Vec<String>,
    /// How to play it, with line breaks.
    #[serde(default)]
    pub instructions: String,
    /// A square PNG within the game, checked by [`Manifest::icon`].
    #[serde(default)]
    pub icon: Option<String>,
    /// The game's version as its author counts.
    #[serde(default)]
    pub version: Option<String>,
    /// A text file within the game saying what changed, checked by
    /// [`Manifest::changelog`].
    #[serde(default)]
    pub changelog: Option<String>,
    /// Ticks a second, 1 to [`MAX_TICK_RATE`]; [`TICK_RATE`] when unsaid.
    #[serde(default)]
    pub tick_rate: Option<u32>,
}

/// A setting with the values of its choices, which only the game sees.
#[derive(Clone, Debug, PartialEq)]
pub struct GameSetting {
    pub name: String,
    pub label: String,
    /// Each choice's value and label.
    pub choices: Vec<(SettingValue, String)>,
    /// The index of the default choice.
    pub default: usize,
}

/// The value of a choice: an integer or a string, as the manifest writes it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    Integer(i64),
    Text(String),
}

impl std::fmt::Display for SettingValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SettingValue::Integer(n) => write!(f, "{n}"),
            SettingValue::Text(t) => f.write_str(t),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenSetting {
    label: String,
    choices: Vec<WrittenChoice>,
    #[serde(default)]
    default: Option<SettingValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenChoice {
    value: SettingValue,
    label: String,
}

fn game_settings<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<GameSetting>, D::Error> {
    use serde::de::Error;
    let written = BTreeMap::<String, toml::Spanned<WrittenSetting>>::deserialize(deserializer)?;
    // In the order of the file: toml hands tables out by name.
    let mut written: Vec<_> = written.into_iter().collect();
    written.sort_by_key(|(_, s)| s.span().start);
    written
        .into_iter()
        .map(|(name, s)| {
            let s = s.into_inner();
            let choices: Vec<(SettingValue, String)> =
                s.choices.into_iter().map(|c| (c.value, c.label)).collect();
            let default = match &s.default {
                None => 0,
                Some(value) => choices
                    .iter()
                    .position(|(v, _)| v == value)
                    .ok_or_else(|| {
                        D::Error::custom(format!(
                            "setting {name:?}: the default {value} is none of its choices"
                        ))
                    })?,
            };
            Ok(GameSetting {
                name,
                label: s.label,
                choices,
                default,
            })
        })
        .collect()
}

impl GameSetting {
    /// The setting as the players see it.
    pub fn offered(&self) -> Setting {
        Setting {
            name: self.name.clone(),
            label: self.label.clone(),
            choices: self
                .choices
                .iter()
                .map(|(value, label)| Choice {
                    value: value.to_string(),
                    label: label.clone(),
                })
                .collect(),
            default: self.default as u32,
        }
    }

    fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if !controller::plain(name) {
            return Err(format!(
                "name {name:?}: letters, digits, _ and -, 1 to {} of them",
                controller::MAX_NAME
            ));
        }
        let label =
            |text: &str| !text.trim().is_empty() && text.chars().count() <= controller::MAX_LABEL;
        if !label(&self.label) {
            return Err(format!(
                "setting {name:?}: a label of 1 to {} characters",
                controller::MAX_LABEL
            ));
        }
        if self.choices.is_empty() || self.choices.len() > MAX_CHOICES {
            return Err(format!("setting {name:?}: 1 to {MAX_CHOICES} choices"));
        }
        for (i, (value, text)) in self.choices.iter().enumerate() {
            if let SettingValue::Text(t) = value
                && !controller::plain(t)
            {
                return Err(format!(
                    "setting {name:?}: value {t:?}: letters, digits, _ and -, 1 to {} of them",
                    controller::MAX_NAME
                ));
            }
            if !label(text) {
                return Err(format!(
                    "setting {name:?}: choice {value}: a label of 1 to {} characters",
                    controller::MAX_LABEL
                ));
            }
            if self.choices[..i].iter().any(|(v, _)| v == value) {
                return Err(format!("setting {name:?}: value {value} twice"));
            }
        }
        Ok(())
    }
}

/// `[controller]` as written: named layouts in `layouts`, in the order of
/// the file, or the controls of one layout, `main`, right in it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    #[serde(default)]
    orientation: Option<Orientation>,
    #[serde(default)]
    controls: Option<Vec<Control>>,
    #[serde(default)]
    layouts: Option<Layouts>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenLayout {
    #[serde(default)]
    orientation: Orientation,
    #[serde(default)]
    fallback: Option<String>,
    #[serde(default)]
    controls: Vec<Control>,
}

/// The layouts by name, each with where it stands in the file.
type Layouts = BTreeMap<String, toml::Spanned<WrittenLayout>>;

fn controller<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Controller, D::Error> {
    use serde::de::Error;
    let written = Written::deserialize(deserializer)?;
    let layouts = match (written.layouts, written.controls) {
        (Some(_), Some(_)) => {
            return Err(D::Error::custom(
                "controls go either in layouts or right in [controller], not both",
            ));
        }
        (Some(_), None) if written.orientation.is_some() => {
            return Err(D::Error::custom(
                "with layouts, each layout has its own orientation",
            ));
        }
        (Some(layouts), None) => {
            // In the order of the file: toml hands tables out by name.
            let mut layouts: Vec<_> = layouts.into_iter().collect();
            layouts.sort_by_key(|(_, l)| l.span().start);
            layouts
                .into_iter()
                .map(|(name, l)| {
                    let l = l.into_inner();
                    Layout {
                        name,
                        orientation: l.orientation,
                        fallback: l.fallback,
                        controls: l.controls,
                    }
                })
                .collect()
        }
        (None, controls) => vec![Layout {
            name: "main".into(),
            orientation: written.orientation.unwrap_or_default(),
            fallback: None,
            controls: controls.unwrap_or_default(),
        }],
    };
    Ok(Controller { layouts })
}

/// An image: a PNG file, its frames side by side, each as wide as the file
/// divided by their number.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageFile {
    pub file: String,
    #[serde(default = "one")]
    pub frames: u32,
    /// Whether the phones may show it.
    #[serde(default)]
    pub phone: bool,
}

fn one() -> u32 {
    1
}

fn players() -> [u32; 2] {
    [1, 8]
}

impl Manifest {
    /// Ticks a second the game is played at.
    pub fn tick_rate(&self) -> u32 {
        self.tick_rate.unwrap_or(TICK_RATE)
    }

    /// Reads the manifest in `dir`.
    pub fn read(dir: &Path) -> Result<Manifest, ManifestError> {
        let text = read_text(dir, FILE)?;
        let mut manifest: Manifest = toml::from_str(&text)?;
        manifest.check_about().map_err(ManifestError::About)?;
        if manifest.name.trim().is_empty() {
            return Err(ManifestError::NoName);
        }
        let [fewest, most] = manifest.players;
        if fewest == 0 || fewest > most || most > MAX_PLAYERS {
            return Err(ManifestError::Players(manifest.players));
        }
        if manifest.images.len() > MAX_IMAGES {
            return Err(ManifestError::TooManyImages(manifest.images.len()));
        }
        if manifest.images.contains_key(JOIN_IMAGE) {
            return Err(ManifestError::JoinImage);
        }
        if let Some(rate) = manifest.tick_rate
            && !(1..=MAX_TICK_RATE).contains(&rate)
        {
            return Err(ManifestError::TickRate(rate));
        }
        manifest
            .controller
            .check()
            .map_err(ManifestError::Controller)?;
        if manifest.settings.len() > MAX_SETTINGS {
            return Err(ManifestError::Settings(format!(
                "{} settings, more than the {MAX_SETTINGS} allowed",
                manifest.settings.len()
            )));
        }
        for setting in &manifest.settings {
            setting.check().map_err(ManifestError::Settings)?;
        }
        within(dir, &manifest.entry)?;
        for image in manifest.images.values() {
            within(dir, &image.file)?;
        }
        if let Some(icon) = &manifest.icon {
            within(dir, icon)?;
        }
        if let Some(changelog) = &manifest.changelog {
            within(dir, changelog)?;
        }
        Ok(manifest)
    }

    /// Trims and checks description, authors and instructions; line breaks
    /// in the instructions become `\n`.
    fn check_about(&mut self) -> Result<(), String> {
        // No control characters but, where allowed, line breaks.
        let plain = |text: &str, breaks: bool| {
            text.chars()
                .all(|c| !c.is_control() || (breaks && c == '\n'))
        };
        self.description = self.description.trim().to_string();
        if !plain(&self.description, false) {
            return Err(
                "description: one paragraph, without line breaks or control characters".into(),
            );
        }
        let n = self.description.chars().count();
        if n > MAX_DESCRIPTION {
            return Err(format!(
                "description: {n} characters, more than the {MAX_DESCRIPTION} allowed"
            ));
        }
        if self.authors.len() > MAX_AUTHORS {
            return Err(format!(
                "{} authors, more than the {MAX_AUTHORS} allowed",
                self.authors.len()
            ));
        }
        for author in &mut self.authors {
            *author = author.trim().to_string();
            let n = author.chars().count();
            if n == 0 || n > MAX_AUTHOR || !plain(author, false) {
                return Err(format!(
                    "author {author:?}: 1 to {MAX_AUTHOR} characters, without control characters"
                ));
            }
        }
        self.instructions = self.instructions.replace("\r\n", "\n").trim().to_string();
        if !plain(&self.instructions, true) {
            return Err("instructions: no control characters but line breaks".into());
        }
        let n = self.instructions.chars().count();
        if n > MAX_INSTRUCTIONS {
            return Err(format!(
                "instructions: {n} characters, more than the {MAX_INSTRUCTIONS} allowed"
            ));
        }
        if let Some(version) = &mut self.version {
            *version = version.trim().to_string();
            let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
            let n = version.chars().count();
            if n == 0 || n > MAX_VERSION || !version.chars().all(fits) {
                return Err(format!(
                    "version {version:?}: 1 to {MAX_VERSION} letters, digits, '.', '-' and '+'"
                ));
            }
        }
        Ok(())
    }

    /// What the game says of itself, its icon read and checked.
    pub fn about(&self, dir: &Path) -> Result<About, ManifestError> {
        Ok(About {
            description: self.description.clone(),
            authors: self.authors.clone(),
            instructions: self.instructions.clone(),
            icon: self.icon(dir)?.map(std::sync::Arc::new),
            version: self.version.clone(),
            changelog: self.changelog(dir)?,
        })
    }

    /// The changelog, if the game has one: UTF-8 text of at most
    /// [`MAX_CHANGELOG`] bytes, without control characters but line breaks
    /// and tabs; `\r\n` become `\n`, blank ends are trimmed.
    pub fn changelog(&self, dir: &Path) -> Result<Option<String>, ManifestError> {
        let Some(changelog) = &self.changelog else {
            return Ok(None);
        };
        let path = within(dir, changelog)?;
        let problem = |problem: String| ManifestError::Changelog {
            path: changelog.clone(),
            problem,
        };
        let bytes = fs::read(&path).map_err(|source| ManifestError::Read {
            path: path.clone(),
            source,
        })?;
        if bytes.len() as u64 > MAX_CHANGELOG {
            return Err(problem(format!(
                "{} bytes, more than the {MAX_CHANGELOG} allowed",
                bytes.len()
            )));
        }
        let text = String::from_utf8(bytes).map_err(|_| problem("not UTF-8".into()))?;
        let text = text.replace("\r\n", "\n");
        if text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err(problem(
                "no control characters but line breaks and tabs".into(),
            ));
        }
        Ok(Some(text.trim().to_string()))
    }

    /// The icon's PNG file, if the game has one: square, from [`MIN_ICON`]
    /// to [`MAX_ICON`] pixels a side, at most [`MAX_ICON_FILE`] bytes.
    pub fn icon(&self, dir: &Path) -> Result<Option<Vec<u8>>, ManifestError> {
        let Some(icon) = &self.icon else {
            return Ok(None);
        };
        let path = within(dir, icon)?;
        let problem = |problem: String| ManifestError::Icon {
            path: icon.clone(),
            problem,
        };
        let png = fs::read(&path).map_err(|source| ManifestError::Read {
            path: path.clone(),
            source,
        })?;
        if png.len() as u64 > MAX_ICON_FILE {
            return Err(problem(format!(
                "{} bytes, more than the {MAX_ICON_FILE} allowed",
                png.len()
            )));
        }
        let image = load::read_png(std::io::Cursor::new(&png))
            .map_err(|e| problem(format!("not a PNG we read: {e}")))?;
        let (width, height) = (image.width(), image.height());
        if width != height || !(MIN_ICON..=MAX_ICON).contains(&width) {
            return Err(problem(format!(
                "{width}x{height} pixels; square, {MIN_ICON} to {MAX_ICON} a side"
            )));
        }
        Ok(Some(png))
    }

    /// The settings as the players see them.
    pub fn offered_settings(&self) -> Vec<Setting> {
        self.settings.iter().map(GameSetting::offered).collect()
    }

    /// The value of every setting by its name, as `chosen` chose or at its
    /// default. Fails on a setting the game does not have or a choice out
    /// of range.
    pub fn values(
        &self,
        chosen: &settings::Chosen,
    ) -> Result<Vec<(String, SettingValue)>, ManifestError> {
        let whole = settings::complete(&self.offered_settings(), chosen)
            .map_err(ManifestError::Settings)?;
        Ok(self
            .settings
            .iter()
            .map(|s| (s.name.clone(), s.choices[whole[&s.name] as usize].0.clone()))
            .collect())
    }

    /// The images the phones may show, as their files are; together at
    /// most [`controller::MAX_PICTURES`] bytes.
    pub fn pictures(&self, dir: &Path) -> Result<Vec<Picture>, ManifestError> {
        let mut pictures = Vec::new();
        let mut total = 0;
        for (name, image) in self.images.iter().filter(|(_, i)| i.phone) {
            let path = within(dir, &image.file)?;
            limit(&path, MAX_IMAGE_FILE)?;
            let png = fs::read(&path).map_err(|source| ManifestError::Read { path, source })?;
            total += png.len();
            if total > controller::MAX_PICTURES {
                return Err(ManifestError::Pictures(total));
            }
            pictures.push(Picture {
                name: name.clone(),
                frames: image.frames,
                png,
            });
        }
        Ok(pictures)
    }

    /// Loads the image `name` names: its frames.
    pub fn load_image(&self, dir: &Path, name: &str) -> Result<Vec<Image>, ManifestError> {
        let entry = &self.images[name];
        let path = within(dir, &entry.file)?;
        limit(&path, MAX_IMAGE_FILE)?;
        let load = |source| ManifestError::Load {
            name: name.to_string(),
            source,
        };
        let strip = load::load_png(&path).map_err(load)?;
        let frames = entry.frames;
        if frames == 0 || strip.width() % frames != 0 {
            return Err(ManifestError::Frames {
                name: name.to_string(),
                width: strip.width(),
                frames,
            });
        }
        let width = strip.width() / frames;
        (0..frames)
            .map(|f| {
                let pixels = (0..strip.height())
                    .flat_map(|y| (0..width).map(move |x| (f * width + x, y)))
                    .map(|(x, y)| strip.get(x, y))
                    .collect();
                Image::new(width, strip.height(), pixels).map_err(|e| load(LoadError::Image(e)))
            })
            .collect()
    }
}

/// Reads the text file `relative` within `dir`, up to [`MAX_TEXT`] bytes.
pub fn read_text(dir: &Path, relative: &str) -> Result<String, ManifestError> {
    let path = within(dir, relative)?;
    limit(&path, MAX_TEXT)?;
    fs::read_to_string(&path).map_err(|source| ManifestError::Read { path, source })
}

/// `relative` within `dir`, if it is a plain relative path: no root, no
/// `..`, no prefix.
pub fn within(dir: &Path, relative: &str) -> Result<PathBuf, ManifestError> {
    let path = Path::new(relative);
    let plain = !relative.is_empty()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if plain {
        Ok(dir.join(path))
    } else {
        Err(ManifestError::Path(relative.to_string()))
    }
}

/// Fails if the file at `path` is missing or larger than `max` bytes.
fn limit(path: &Path, max: u64) -> Result<(), ManifestError> {
    let size = fs::metadata(path)
        .map_err(|source| ManifestError::Read {
            path: path.to_path_buf(),
            source,
        })?
        .len();
    if size > max {
        return Err(ManifestError::TooBig {
            path: path.to_path_buf(),
            size,
            limit: max,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Kind;
    use crate::settings::Chosen;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh directory for a test game.
    pub(crate) fn game_dir(files: &[(&str, &[u8])]) -> PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "manifest-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (name, content) in files {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        dir
    }

    /// A PNG of `width` × `height`, each pixel's red its column.
    pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png_encoder(&mut out, width, height);
        let data: Vec<u8> = (0..height)
            .flat_map(|_| (0..width).flat_map(|x| [x as u8, 0, 0, 255]))
            .collect();
        encoder.write_image_data(&data).unwrap();
        drop(encoder);
        out
    }

    fn png_encoder(out: &mut Vec<u8>, width: u32, height: u32) -> png::Writer<&mut Vec<u8>> {
        let mut encoder = png::Encoder::new(out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap()
    }

    #[test]
    fn reads_a_manifest() {
        let dir = game_dir(&[(
            FILE,
            b"name = \"Pirates\"\nentry = \"main.luau\"\n\
              [images.ship]\nfile = \"img/ship.png\"\nframes = 4\n\
              [images.ball]\nfile = \"ball.png\"\n",
        )]);
        let manifest = Manifest::read(&dir).unwrap();
        assert_eq!(manifest.name, "Pirates");
        assert_eq!(manifest.entry, "main.luau");
        assert_eq!(manifest.images["ship"].frames, 4);
        assert_eq!(manifest.images["ball"].frames, 1);
        // Unsaid: one to eight players, none joining late.
        assert_eq!(manifest.players, [1, 8]);
        assert!(!manifest.late);
        let dir = game_dir(&[(
            FILE,
            b"name = \"Duel\"\nentry = \"m\"\nplayers = [2, 2]\nlate = true\n",
        )]);
        let manifest = Manifest::read(&dir).unwrap();
        assert_eq!(manifest.players, [2, 2]);
        assert!(manifest.late);
    }

    #[test]
    fn an_image_named_join_is_the_captains() {
        let read = |name: &str| {
            Manifest::read(&game_dir(&[(
                FILE,
                format!("name = \"x\"\nentry = \"m\"\n[images.{name}]\nfile = \"a.png\"\n")
                    .as_bytes(),
            )]))
        };
        assert!(matches!(read(JOIN_IMAGE), Err(ManifestError::JoinImage)));
        assert_eq!(JOIN_IMAGE, "join");
        // Only that name.
        assert!(read("joined").is_ok());
        assert!(read("join_us").is_ok());
    }

    #[test]
    fn reads_the_tick_rate() {
        let read = |extra: &str| {
            Manifest::read(&game_dir(&[(
                FILE,
                format!("name = \"x\"\nentry = \"m\"\n{extra}").as_bytes(),
            )]))
        };
        assert_eq!(read("").unwrap().tick_rate(), TICK_RATE);
        assert_eq!(TICK_RATE, 30);
        assert_eq!(read("tick_rate = 10").unwrap().tick_rate(), 10);
        assert_eq!(read("tick_rate = 1").unwrap().tick_rate(), 1);
        assert_eq!(
            read(&format!("tick_rate = {MAX_TICK_RATE}"))
                .unwrap()
                .tick_rate(),
            MAX_TICK_RATE
        );
        for bad in ["0", "61", "1000"] {
            assert!(
                matches!(
                    read(&format!("tick_rate = {bad}")),
                    Err(ManifestError::TickRate(_))
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            read("tick_rate = -1"),
            Err(ManifestError::Parse(_))
        ));
    }

    #[test]
    fn reads_a_controller() {
        let dir = game_dir(&[(
            FILE,
            b"name = \"Pirates\"\nentry = \"main.luau\"\n\
              [controller]\norientation = \"portrait\"\n\
              [[controller.controls]]\nname = \"port\"\nkind = \"button\"\n\
              label = \"Port\"\ncolour = \"#c33\"\narea = [0, 50, 30, 50]\n\
              [[controller.controls]]\nname = \"sail\"\nkind = \"slider\"\n\
              area = [30, 0, 70, 100]\nrange = [0, 1]\n",
        )]);
        let controller = Manifest::read(&dir).unwrap().controller;
        // One layout, `main`.
        assert_eq!(controller.layouts.len(), 1);
        let main = &controller.layouts[0];
        assert_eq!(main.name, "main");
        assert_eq!(main.orientation, Orientation::Portrait);
        assert_eq!(main.controls.len(), 2);
        let port = controller.control("port").unwrap();
        assert_eq!(port.kind, Kind::Button);
        assert_eq!(port.area, [0.0, 50.0, 30.0, 50.0]);
        assert_eq!(port.range, [-1.0, 1.0]);
        assert_eq!(controller.control("sail").unwrap().range, [0.0, 1.0]);
        // None described: none there.
        let plain = game_dir(&[(FILE, b"name = \"x\"\nentry = \"m\"")]);
        assert_eq!(
            Manifest::read(&plain).unwrap().controller,
            Controller::default()
        );
    }

    #[test]
    fn reads_layouts_in_their_order() {
        let dir = game_dir(&[(
            FILE,
            b"name = \"Pirates\"\nentry = \"main.luau\"\n\
              [controller.layouts.wheel]\nfallback = \"touch\"\n\
              [[controller.layouts.wheel.controls]]\nname = \"rudder\"\nkind = \"wheel\"\n\
              area = [0, 0, 100, 100]\n\
              [controller.layouts.touch]\norientation = \"portrait\"\n\
              [[controller.layouts.touch.controls]]\nname = \"rudder\"\nkind = \"rocker\"\n\
              area = [0, 0, 100, 100]\n\
              [controller.layouts.after]\n",
        )]);
        let controller = Manifest::read(&dir).unwrap().controller;
        let names: Vec<&str> = controller.layouts.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["wheel", "touch", "after"]);
        assert_eq!(controller.layouts[0].fallback.as_deref(), Some("touch"));
        assert_eq!(controller.layouts[1].orientation, Orientation::Portrait);
        assert_eq!(controller.layouts[1].controls[0].kind, Kind::Rocker);
        assert!(controller.layouts[2].controls.is_empty());
    }

    #[test]
    fn reads_the_pictures_for_the_phones() {
        let dir = game_dir(&[
            (
                FILE,
                b"name = \"x\"\nentry = \"m\"\n[images.ship]\nfile = \"s.png\"\nframes = 2\n\
                  phone = true\n[images.ball]\nfile = \"s.png\"\n",
            ),
            ("s.png", &png(4, 2)),
        ]);
        let manifest = Manifest::read(&dir).unwrap();
        let pictures = manifest.pictures(&dir).unwrap();
        assert_eq!(pictures.len(), 1);
        assert_eq!(pictures[0].name, "ship");
        assert_eq!(pictures[0].frames, 2);
        assert_eq!(pictures[0].png, png(4, 2));
        // Too many bytes together.
        let big = vec![0; controller::MAX_PICTURES / 2 + 1];
        let dir = game_dir(&[
            (
                FILE,
                b"name = \"x\"\nentry = \"m\"\n[images.a]\nfile = \"a.png\"\nphone = true\n\
                  [images.b]\nfile = \"a.png\"\nphone = true\n",
            ),
            ("a.png", &big),
        ]);
        let manifest = Manifest::read(&dir).unwrap();
        assert!(matches!(
            manifest.pictures(&dir),
            Err(ManifestError::Pictures(_))
        ));
    }

    #[test]
    fn reads_settings_in_their_order_with_their_defaults() {
        let dir = game_dir(&[(
            FILE,
            b"name = \"x\"\nentry = \"m\"\n\
              [settings.scale]\nlabel = \"Size\"\n\
              choices = [{ value = 1, label = \"Small\" }, { value = 2, label = \"Large\" }]\n\
              default = 2\n\
              [settings.mode]\nlabel = \"Mode\"\n\
              choices = [{ value = \"calm\", label = \"Calm\" }, { value = \"storm\", label = \"Storm\" }]\n",
        )]);
        let manifest = Manifest::read(&dir).unwrap();
        let offered = manifest.offered_settings();
        let names: Vec<&str> = offered.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["scale", "mode"]);
        assert_eq!(offered[0].label, "Size");
        assert_eq!(offered[0].default, 1);
        assert_eq!(offered[0].choices[1].value, "2");
        assert_eq!(offered[0].choices[1].label, "Large");
        // Without a default, the first choice.
        assert_eq!(offered[1].default, 0);
        assert_eq!(offered[1].choices[1].value, "storm");
        // The values behind the choices: chosen, or at the defaults.
        assert_eq!(
            manifest
                .values(&Chosen::from([("mode".into(), 1)]))
                .unwrap(),
            [
                ("scale".to_string(), SettingValue::Integer(2)),
                ("mode".to_string(), SettingValue::Text("storm".into())),
            ]
        );
        assert!(matches!(
            manifest.values(&Chosen::from([("speed".into(), 0)])),
            Err(ManifestError::Settings(_))
        ));
        assert!(matches!(
            manifest.values(&Chosen::from([("scale".into(), 2)])),
            Err(ManifestError::Settings(_))
        ));
        // A game without settings.
        let plain = game_dir(&[(FILE, b"name = \"x\"\nentry = \"m\"\n")]);
        assert!(Manifest::read(&plain).unwrap().settings.is_empty());
    }

    #[test]
    fn refuses_bad_settings() {
        let read = |setting: &str| {
            let text = format!("name = \"x\"\nentry = \"m\"\n{setting}");
            Manifest::read(&game_dir(&[(FILE, text.as_bytes())]))
        };
        let two = "choices = [{ value = 1, label = \"One\" }, { value = 2, label = \"Two\" }]";
        assert!(read(&format!("[settings.scale]\nlabel = \"Size\"\n{two}")).is_ok());
        let settings = |setting: &str| matches!(read(setting), Err(ManifestError::Settings(_)));
        let parse = |setting: &str| matches!(read(setting), Err(ManifestError::Parse(_)));
        // Names, labels and values as for controls.
        assert!(settings(&format!(
            "[settings.\"a b\"]\nlabel = \"Size\"\n{two}"
        )));
        assert!(settings(&format!("[settings.scale]\nlabel = \" \"\n{two}")));
        assert!(settings(&format!(
            "[settings.scale]\nlabel = \"{}\"\n{two}",
            "x".repeat(controller::MAX_LABEL + 1)
        )));
        assert!(settings(
            "[settings.scale]\nlabel = \"Size\"\nchoices = [{ value = \"a b\", label = \"A\" }]"
        ));
        assert!(settings(
            "[settings.scale]\nlabel = \"Size\"\nchoices = [{ value = 1, label = \"\" }]"
        ));
        // Choices: 1 to 8, each value once.
        assert!(settings("[settings.scale]\nlabel = \"Size\"\nchoices = []"));
        let nine: Vec<String> = (0..=MAX_CHOICES)
            .map(|n| format!("{{ value = {n}, label = \"N\" }}"))
            .collect();
        assert!(settings(&format!(
            "[settings.scale]\nlabel = \"Size\"\nchoices = [{}]",
            nine.join(", ")
        )));
        assert!(settings(
            "[settings.scale]\nlabel = \"Size\"\n\
             choices = [{ value = 1, label = \"A\" }, { value = 1, label = \"B\" }]"
        ));
        // At most 8 settings.
        let many: String = (0..=MAX_SETTINGS)
            .map(|n| format!("[settings.s{n}]\nlabel = \"S\"\n{two}\n"))
            .collect();
        assert!(settings(&many));
        // A default that is no choice, values neither integers nor
        // strings, fields unknown or missing.
        assert!(parse(&format!(
            "[settings.scale]\nlabel = \"Size\"\n{two}\ndefault = 3"
        )));
        assert!(parse(
            "[settings.scale]\nlabel = \"Size\"\nchoices = [{ value = 1.5, label = \"A\" }]"
        ));
        assert!(parse(&format!(
            "[settings.scale]\nlabel = \"Size\"\n{two}\nhint = \"x\""
        )));
        assert!(parse(&format!("[settings.scale]\n{two}")));
    }

    #[test]
    fn refuses_bad_controllers() {
        let read = |control: &str| {
            let text = format!("name = \"x\"\nentry = \"m\"\n[[controller.controls]]\n{control}");
            Manifest::read(&game_dir(&[(FILE, text.as_bytes())]))
        };
        assert!(matches!(
            read("name = \"a b\"\nkind = \"button\"\narea = [0, 0, 10, 10]"),
            Err(ManifestError::Controller(_))
        ));
        assert!(matches!(
            read("name = \"a\"\nkind = \"joystick\"\narea = [0, 0, 10, 10]"),
            Err(ManifestError::Parse(_))
        ));
        assert!(matches!(
            read("name = \"a\"\nkind = \"button\""),
            Err(ManifestError::Parse(_))
        ));
        assert!(matches!(
            read("name = \"a\"\nkind = \"button\"\narea = [0, 0, 10, 10]\nsize = 3"),
            Err(ManifestError::Parse(_))
        ));
        let whole = |text: &str| {
            let text = format!("name = \"x\"\nentry = \"m\"\n{text}");
            Manifest::read(&game_dir(&[(FILE, text.as_bytes())]))
        };
        let both = "[[controller.controls]]\nname = \"a\"\nkind = \"button\"\n\
                    area = [0, 0, 10, 10]\n[controller.layouts.x]\n";
        assert!(matches!(whole(both), Err(ManifestError::Parse(_))));
        let turned = "[controller]\norientation = \"portrait\"\n[controller.layouts.x]\n";
        assert!(matches!(whole(turned), Err(ManifestError::Parse(_))));
        let lost = "[controller.layouts.x]\nfallback = \"y\"\n";
        assert!(matches!(whole(lost), Err(ManifestError::Controller(_))));
        let odd = "[controller.layouts.x]\nspeed = 1\n";
        assert!(matches!(whole(odd), Err(ManifestError::Parse(_))));
    }

    #[test]
    fn refuses_bad_manifests() {
        let read = |text: &str| Manifest::read(&game_dir(&[(FILE, text.as_bytes())]));
        assert!(matches!(
            Manifest::read(&game_dir(&[])),
            Err(ManifestError::Read { .. })
        ));
        assert!(matches!(read("name = 1"), Err(ManifestError::Parse(_))));
        assert!(matches!(
            read("name = \"x\"\nentry = \"m\"\nauthor = \"me\""),
            Err(ManifestError::Parse(_))
        ));
        assert!(matches!(
            read("name = \" \"\nentry = \"m\""),
            Err(ManifestError::NoName)
        ));
        for path in ["../m.luau", "/etc/passwd", "a/../../b", ""] {
            assert!(
                matches!(
                    read(&format!("name = \"x\"\nentry = \"{path}\"")),
                    Err(ManifestError::Path(_))
                ),
                "{path}"
            );
        }
        assert!(matches!(
            read("name = \"x\"\nentry = \"m\"\n[images.a]\nfile = \"../a.png\""),
            Err(ManifestError::Path(_))
        ));
        for players in ["[0, 2]", "[3, 2]", "[1, 65]"] {
            assert!(
                matches!(
                    read(&format!("name = \"x\"\nentry = \"m\"\nplayers = {players}")),
                    Err(ManifestError::Players(_))
                ),
                "{players}"
            );
        }
        assert!(matches!(
            read("name = \"x\"\nentry = \"m\"\nplayers = [1]"),
            Err(ManifestError::Parse(_))
        ));
        let big = format!(
            "name = \"x\"\nentry = \"m\"\n#{}",
            "x".repeat(MAX_TEXT as usize)
        );
        assert!(matches!(read(&big), Err(ManifestError::TooBig { .. })));
    }

    /// The manifest in a game of its own, read.
    fn about(text: &str) -> Result<Manifest, ManifestError> {
        let text = format!("name = \"x\"\nentry = \"m\"\n{text}");
        Manifest::read(&game_dir(&[(FILE, text.as_bytes())]))
    }

    fn refused(text: &str) -> bool {
        matches!(about(text), Err(ManifestError::About(_)))
    }

    #[test]
    fn reads_what_a_game_says_of_itself() {
        // None of it is needed.
        let bare = about("").unwrap();
        assert_eq!(
            (bare.description.as_str(), bare.instructions.as_str()),
            ("", "")
        );
        assert!(bare.authors.is_empty());
        assert_eq!(bare.icon, None);
        assert_eq!(bare.icon(Path::new("/nowhere")).unwrap(), None);
        let manifest = about(
            "description = \"  Race your ship round the buoys.  \"\n\
             authors = [\" Anna \", \"Bo Ström\"]\n\
             instructions = \"\"\"\r\nTilt to steer.\r\n\r\nPress to fire.\n\"\"\"\n\
             icon = \"img/icon.png\"\n",
        )
        .unwrap();
        assert_eq!(manifest.description, "Race your ship round the buoys.");
        assert_eq!(manifest.authors, ["Anna", "Bo Ström"]);
        assert_eq!(manifest.instructions, "Tilt to steer.\n\nPress to fire.");
        assert_eq!(manifest.icon.as_deref(), Some("img/icon.png"));
        // All of it together, the icon read.
        let dir = game_dir(&[
            (
                FILE,
                b"name = \"x\"\nentry = \"m\"\ndescription = \"d\"\n\
                  authors = [\"a\"]\ninstructions = \"i\"\nicon = \"i.png\"\n",
            ),
            ("i.png", &png(8, 8)),
        ]);
        assert_eq!(
            Manifest::read(&dir).unwrap().about(&dir).unwrap(),
            About {
                description: "d".into(),
                authors: vec!["a".into()],
                instructions: "i".into(),
                icon: Some(std::sync::Arc::new(png(8, 8))),
                version: None,
                changelog: None,
            }
        );
        assert_eq!(bare.about(Path::new("/nowhere")).unwrap(), About::default());
        // At their bounds, counted in characters.
        let at = |field: &str, n: usize| format!("{field} = \"{}\"", "ö".repeat(n));
        assert!(about(&at("description", MAX_DESCRIPTION)).is_ok());
        assert!(refused(&at("description", MAX_DESCRIPTION + 1)));
        assert!(about(&at("instructions", MAX_INSTRUCTIONS)).is_ok());
        assert!(refused(&at("instructions", MAX_INSTRUCTIONS + 1)));
        let authors = |n: usize, each: usize| {
            let one = format!("\"{}\"", "a".repeat(each));
            format!("authors = [{}]", vec![one; n].join(", "))
        };
        assert!(about(&authors(MAX_AUTHORS, MAX_AUTHOR)).is_ok());
        assert!(refused(&authors(MAX_AUTHORS + 1, 1)));
        assert!(refused(&authors(1, MAX_AUTHOR + 1)));
        assert!(refused("authors = [\" \"]"));
        // Line breaks only in the instructions; no other control
        // characters anywhere.
        assert!(refused("description = \"one\\ntwo\""));
        assert!(refused("authors = [\"a\\nb\"]"));
        assert!(refused("instructions = \"tab\\there\""));
        assert!(refused("description = \"bell\\u0007\""));
        assert!(matches!(
            about("icon = \"../icon.png\""),
            Err(ManifestError::Path(_))
        ));
        assert!(matches!(
            about("authors = \"Anna\""),
            Err(ManifestError::Parse(_))
        ));
    }

    #[test]
    fn a_version_is_short_and_plain() {
        assert_eq!(about("").unwrap().version, None);
        let read = |v: &str| about(&format!("version = \"{v}\"")).map(|m| m.version);
        assert_eq!(read(" 1.2.0 ").unwrap().as_deref(), Some("1.2.0"));
        for fine in [
            "1",
            "0.3.0-beta+7",
            "2026-12-18",
            "v2",
            &"9".repeat(MAX_VERSION),
        ] {
            assert_eq!(read(fine).unwrap().as_deref(), Some(fine), "{fine}");
        }
        for bad in [
            "",
            " ",
            "1.0 beta",
            "1/2",
            "ä",
            "1\\n2",
            &"9".repeat(MAX_VERSION + 1),
        ] {
            assert!(refused(&format!("version = \"{bad}\"")), "{bad:?}");
        }
        assert!(matches!(about("version = 1"), Err(ManifestError::Parse(_))));
    }

    #[test]
    fn a_changelog_is_plain_text_within_the_game() {
        let changelog = |file: Option<&[u8]>| {
            let mut files: Vec<(&str, &[u8])> = vec![(
                FILE,
                b"name = \"x\"\nentry = \"m\"\nchangelog = \"docs/CHANGELOG.md\"\n",
            )];
            if let Some(file) = file {
                files.push(("docs/CHANGELOG.md", file));
            }
            let dir = game_dir(&files);
            Manifest::read(&dir).unwrap().changelog(&dir)
        };
        assert_eq!(
            about("").unwrap().changelog(Path::new("/nowhere")).unwrap(),
            None
        );
        assert_eq!(
            changelog(Some(b"\n# 1.1\r\n\n- Faster ships.\n\t- And balls.\n\n"))
                .unwrap()
                .as_deref(),
            Some("# 1.1\n\n- Faster ships.\n\t- And balls.")
        );
        let full = vec![b'a'; MAX_CHANGELOG as usize];
        assert_eq!(
            changelog(Some(&full)).unwrap().map(|t| t.len()),
            Some(full.len())
        );
        let over = vec![b'a'; MAX_CHANGELOG as usize + 1];
        for bad in [&over[..], b"\xff\xfe", b"bell\x07", b"esc\x1b[31m"] {
            assert!(
                matches!(changelog(Some(bad)), Err(ManifestError::Changelog { .. })),
                "{:?}",
                String::from_utf8_lossy(&bad[..bad.len().min(16)])
            );
        }
        // Named but missing.
        assert!(matches!(changelog(None), Err(ManifestError::Read { .. })));
        // Outside the game.
        assert!(matches!(
            about("changelog = \"../CHANGELOG.md\""),
            Err(ManifestError::Path(_))
        ));
        // In what the game says of itself, with the version.
        let dir = game_dir(&[
            (
                FILE,
                b"name = \"x\"\nentry = \"m\"\nversion = \"1.1\"\nchangelog = \"C.md\"\n",
            ),
            ("C.md", b"# 1.1\n"),
        ]);
        let told = Manifest::read(&dir).unwrap().about(&dir).unwrap();
        assert_eq!(told.version.as_deref(), Some("1.1"));
        assert_eq!(told.changelog.as_deref(), Some("# 1.1"));
    }

    #[test]
    fn the_shipped_games_say_what_they_are() {
        let games = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games");
        for game in ["tracer", "pirates", "irrpixel"] {
            let dir = games.join(game);
            let about = Manifest::read(&dir).unwrap().about(&dir).unwrap();
            assert!(!about.description.is_empty(), "{game}");
            assert_eq!(about.authors, ["kratenko"], "{game}");
            assert!(!about.instructions.is_empty(), "{game}");
            assert!(!about.instructions.starts_with('\n'), "{game}");
            assert!(about.icon.is_some(), "{game}");
            // Each says its version and what changed in it.
            let version = about.version.expect("a version");
            let changelog = about.changelog.expect("a changelog");
            assert!(changelog.contains(&format!("## {version}")), "{game}");
        }
    }

    #[test]
    fn an_icon_is_square_small_and_a_png() {
        let icon = |file: &[u8]| {
            let dir = game_dir(&[
                (FILE, b"name = \"x\"\nentry = \"m\"\nicon = \"icon.png\"\n"),
                ("icon.png", file),
            ]);
            Manifest::read(&dir).unwrap().icon(&dir)
        };
        for side in [MIN_ICON, 16, 32, MAX_ICON] {
            let file = png(side, side);
            assert_eq!(icon(&file).unwrap(), Some(file), "{side}");
        }
        for (width, height) in [
            (16, 8),
            (MIN_ICON - 1, MIN_ICON - 1),
            (MAX_ICON + 1, MAX_ICON + 1),
        ] {
            assert!(
                matches!(icon(&png(width, height)), Err(ManifestError::Icon { .. })),
                "{width}x{height}"
            );
        }
        assert!(matches!(
            icon(b"not a png"),
            Err(ManifestError::Icon { .. })
        ));
        // Noise does not compress: a 64x64 icon past the bytes allowed.
        let mut big = Vec::new();
        {
            let mut encoder = png_encoder(&mut big, 64, 64);
            let mut state = 1u32;
            let data: Vec<u8> = (0..64 * 64 * 4)
                .map(|_| {
                    state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    (state >> 16) as u8
                })
                .collect();
            encoder.write_image_data(&data).unwrap();
        }
        assert!(big.len() as u64 > MAX_ICON_FILE);
        assert!(matches!(icon(&big), Err(ManifestError::Icon { .. })));
        // Named but missing.
        let dir = game_dir(&[(FILE, b"name = \"x\"\nentry = \"m\"\nicon = \"icon.png\"\n")]);
        assert!(matches!(
            Manifest::read(&dir).unwrap().icon(&dir),
            Err(ManifestError::Read { .. })
        ));
    }

    #[test]
    fn images_split_into_frames() {
        let dir = game_dir(&[
            (
                FILE,
                b"name = \"x\"\nentry = \"m\"\n[images.strip]\nfile = \"s.png\"\nframes = 3\n\
                  [images.odd]\nfile = \"s.png\"\nframes = 4\n\
                  [images.none]\nfile = \"s.png\"\nframes = 0\n\
                  [images.gone]\nfile = \"t.png\"\n",
            ),
            ("s.png", &png(6, 2)),
        ]);
        let manifest = Manifest::read(&dir).unwrap();
        let frames = manifest.load_image(&dir, "strip").unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!((frames[2].width(), frames[2].height()), (2, 2));
        // The third frame starts at column 4.
        assert_eq!(frames[2].get(0, 1).unwrap().to_rgb(), (4, 0, 0));
        for name in ["odd", "none"] {
            assert!(matches!(
                manifest.load_image(&dir, name),
                Err(ManifestError::Frames { .. })
            ));
        }
        assert!(matches!(
            manifest.load_image(&dir, "gone"),
            Err(ManifestError::Read { .. })
        ));
    }
}
