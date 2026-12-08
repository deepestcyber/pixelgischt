//! A game's manifest, `pixelgischt.toml` at the root of its directory
//! (ADR 14), and reading the files it names.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use pixelgischt::Image;
use pixelgischt::controller::{self, Control, Controller, Layout, Orientation, Picture};
use pixelgischt::load::{self, LoadError};
use serde::{Deserialize, Deserializer};

/// The manifest's file name.
pub const FILE: &str = "pixelgischt.toml";

/// Most bytes a manifest or a script may have.
pub const MAX_TEXT: u64 = 256 * 1024;

/// Most bytes an image file may have.
pub const MAX_IMAGE_FILE: u64 = 4 << 20;

/// Most images a game may name.
pub const MAX_IMAGES: usize = 256;

/// Most players a game may seat.
pub const MAX_PLAYERS: u32 = 64;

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
    /// Reads the manifest in `dir`.
    pub fn read(dir: &Path) -> Result<Manifest, ManifestError> {
        let text = read_text(dir, FILE)?;
        let manifest: Manifest = toml::from_str(&text)?;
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
        manifest
            .controller
            .check()
            .map_err(ManifestError::Controller)?;
        within(dir, &manifest.entry)?;
        for image in manifest.images.values() {
            within(dir, &image.file)?;
        }
        Ok(manifest)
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
pub(crate) mod tests {
    use super::*;
    use pixelgischt::controller::Kind;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh directory for a test game.
    pub(crate) fn game_dir(files: &[(&str, &[u8])]) -> PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "helm-test-{}-{}",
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
