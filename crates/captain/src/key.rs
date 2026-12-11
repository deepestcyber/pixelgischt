//! The captain's key (ADR 31): an Ed25519 key pair, made at the first start
//! and kept as PKCS#8 in a file only the captain may read. An admin
//! registers its public key with the installation in harbour; the captain
//! logs in by signing harbour's challenge with it. The private key never
//! leaves the file.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use gangway::dock::Signer;
use pixelgischt::link::Captain;
use pixelgischt::login::PUBLIC_KEY;

/// The key file's name in its directory, by default.
const FILE: &str = "captain.key";

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("{0}: {1}")]
    Io(PathBuf, io::Error),
    #[error("{0}: others may read it; make it the captain's alone (chmod 600)")]
    Open(PathBuf),
    #[error("{0}: not a file")]
    NotAFile(PathBuf),
    #[error("{0}: not an Ed25519 key in PKCS#8")]
    Bad(PathBuf),
    #[error("making a key failed")]
    Make,
    #[error("no place for the key: set XDG_STATE_HOME or HOME, or give --key")]
    NoPlace,
    #[error("making the certificate for the sailors: {0}")]
    Certificate(String),
}

/// The captain's key pair.
pub struct Key {
    pair: Ed25519KeyPair,
    pkcs8: Vec<u8>,
}

impl Key {
    /// The captain's side of the sailors' TLS: a certificate made now,
    /// self-signed with the key (ADR 31). Sailors pin the key, so nothing
    /// else in it counts.
    pub fn sailors(&self) -> Result<Captain, KeyError> {
        let pair = rcgen::KeyPair::try_from(self.pkcs8.as_slice())
            .map_err(|e| KeyError::Certificate(e.to_string()))?;
        let mut params = rcgen::CertificateParams::new(vec!["captain".to_string()])
            .map_err(|e| KeyError::Certificate(e.to_string()))?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "pixelgischt captain");
        let certificate = params
            .self_signed(&pair)
            .map_err(|e| KeyError::Certificate(e.to_string()))?;
        Captain::new(certificate.der().to_vec(), self.pkcs8.clone())
            .map_err(|e| KeyError::Certificate(e.to_string()))
    }

    /// The public key, which an admin registers in harbour.
    pub fn public(&self) -> [u8; PUBLIC_KEY] {
        self.pair
            .public_key()
            .as_ref()
            .try_into()
            .expect("an Ed25519 public key has 32 bytes")
    }
}

impl Signer for Key {
    fn public_key(&self) -> [u8; PUBLIC_KEY] {
        self.public()
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.pair.sign(message).as_ref().to_vec()
    }
}

/// Where the key is kept when no `--key` is given:
/// `$XDG_STATE_HOME/pixelgischt/captain.key`, or under
/// `~/.local/state` without that variable. `state` and `home` are those two
/// variables.
pub fn default_path(state: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let base = match (state, home) {
        (Some(state), _) if !state.is_empty() => PathBuf::from(state),
        (_, Some(home)) if !home.is_empty() => Path::new(home).join(".local/state"),
        _ => return None,
    };
    Some(base.join("pixelgischt").join(FILE))
}

/// [`default_path`] from the environment.
pub fn default_path_here() -> Result<PathBuf, KeyError> {
    let state = std::env::var("XDG_STATE_HOME").ok();
    let home = std::env::var("HOME").ok();
    default_path(state.as_deref(), home.as_deref()).ok_or(KeyError::NoPlace)
}

/// The key in the file at `path`, made there first if there is none; and
/// whether it was made now. A file others may read is refused.
pub fn load_or_make(path: &Path) -> Result<(Key, bool), KeyError> {
    let io = |e| KeyError::Io(path.to_path_buf(), e);
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return Err(KeyError::NotAFile(path.into()));
            }
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(KeyError::Open(path.into()));
            }
            let pkcs8 = fs::read(path).map_err(io)?;
            let pair =
                Ed25519KeyPair::from_pkcs8(&pkcs8).map_err(|_| KeyError::Bad(path.into()))?;
            Ok((Key { pair, pkcs8 }, false))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((make(path)?, true)),
        Err(e) => Err(io(e)),
    }
}

/// Makes a key and keeps it at `path`: in directories made with mode 0700,
/// with mode 0600, written under another name first and then renamed, so
/// the file is whole or not there.
fn make(path: &Path) -> Result<Key, KeyError> {
    let io = |e| KeyError::Io(path.to_path_buf(), e);
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|_| KeyError::Make)?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| KeyError::Make)?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io)?;
    }
    let name = path
        .file_name()
        .map_or_else(|| FILE.into(), |n| n.to_string_lossy().into_owned());
    let temporary = path.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(pkcs8.as_ref())?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&temporary);
        return Err(io(e));
    }
    Ok(Key {
        pair,
        pkcs8: pkcs8.as_ref().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("captain-key-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_key_is_made_once_and_kept_for_the_captain_alone() {
        let dir = temp("make");
        let path = dir.join("state/pixelgischt/captain.key");
        let (key, made) = load_or_make(&path).unwrap();
        assert!(made);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        // Nothing left over of the writing.
        let names: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(names.len(), 1);
        // The same key the next time.
        let (again, made) = load_or_make(&path).unwrap();
        assert!(!made);
        assert_eq!(again.public(), key.public());
        // It signs, and the public key checks it.
        let signature = Signer::sign(&again, b"ahoy");
        UnparsedPublicKey::new(&ED25519, key.public())
            .verify(b"ahoy", &signature)
            .unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sailors_take_the_certificate_by_the_keys_pin() {
        use pixelgischt::link::Link;
        use pixelgischt::login::pin;
        use std::net::{TcpListener, TcpStream};

        let dir = temp("certificate");
        let (key, _) = load_or_make(&dir.join("captain.key")).unwrap();
        let captain = key.sailors().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let sailor = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (socket, _) = listener.accept().unwrap();
        let accepted = std::thread::spawn(move || Link::from_sailor(socket, &captain));
        let link = Link::to_captain(sailor, pin(&key.public())).unwrap();
        assert!(link.is_tls());
        assert!(accepted.join().unwrap().unwrap().is_tls());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_others_may_read_or_that_is_none_is_refused() {
        let dir = temp("refuse");
        let path = dir.join("captain.key");
        load_or_make(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(matches!(load_or_make(&path), Err(KeyError::Open(_))));
        fs::write(&path, b"nonsense").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(load_or_make(&path), Err(KeyError::Bad(_))));
        assert!(matches!(load_or_make(&dir), Err(KeyError::NotAFile(_))));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_key_is_kept_in_the_state_directory_by_default() {
        assert_eq!(
            default_path(Some("/var/lib/x"), Some("/home/anna")),
            Some(PathBuf::from("/var/lib/x/pixelgischt/captain.key"))
        );
        assert_eq!(
            default_path(None, Some("/home/anna")),
            Some(PathBuf::from(
                "/home/anna/.local/state/pixelgischt/captain.key"
            ))
        );
        assert_eq!(
            default_path(Some(""), Some("/home/anna")),
            Some(PathBuf::from(
                "/home/anna/.local/state/pixelgischt/captain.key"
            ))
        );
        assert_eq!(default_path(None, None), None);
    }
}
