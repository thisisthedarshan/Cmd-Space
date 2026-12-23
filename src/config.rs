//! Settings and usage history, stored as JSON files.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub autostart: bool,
    pub theme: Theme,
    /// Always draw the solid panel, even when live glass is available.
    pub solid: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { hotkey: "<Super>space".into(), autostart: true, theme: Theme::System, solid: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// How often and how recently each app was opened, by app id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage(pub HashMap<String, Use>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Use {
    pub count: u32,
    /// Unix seconds.
    pub last: u64,
}

pub fn config_dir() -> PathBuf {
    base_dir("XDG_CONFIG_HOME", ".config", "APPDATA")
}

pub fn state_dir() -> PathBuf {
    base_dir("XDG_STATE_HOME", ".local/state", "LOCALAPPDATA")
}

fn base_dir(xdg: &str, under_home: &str, windows: &str) -> PathBuf {
    let absolute = |name: &str| env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) {
        absolute(windows)
    } else {
        absolute(xdg).or_else(|| Some(absolute("HOME")?.join(under_home)))
    };
    // Not a shared temporary folder, where other users could plant settings.
    let base = base.unwrap_or_else(|| {
        eprintln!("cmdspace: your home folder is not known, because HOME is not set");
        process::exit(1);
    });
    base.join("cmdspace")
}

/// Largest settings or history file read. Real ones are far smaller.
const MAX_FILE: u64 = 1 << 20;

/// Reads a regular file of at most `limit` bytes. Reading a pipe could wait forever, and a device never end.
pub fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // O_NONBLOCK: opening a pipe does not wait either.
    #[cfg(target_os = "linux")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, 0o4000);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(data)
}

/// Reads a file, or gives the default. A damaged file is copied to `<name>.bad` before it is replaced.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = read(path, MAX_FILE) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        eprintln!("cmdspace: {} is damaged ({error}), using defaults", path.display());
        let _ = create(&path.with_extension("bad")).and_then(|mut file| file.write_all(&bytes));
        T::default()
    })
}

/// Makes a new private file. One that is there already is removed, not opened: it could be a link to another
/// file, or a pipe that never answers.
pub fn create(path: &Path) -> io::Result<fs::File> {
    // If this fails for another reason, the next step does too.
    let _ = fs::remove_file(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Writes a whole new file and swaps it in, so a crash never leaves half a file.
/// shortcut: does not wait for the disk, because a busy hard disk would freeze the window for seconds. A
/// power cut within seconds of a save can leave an empty file, which gives the defaults. Sync if users report it.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let temporary = path.with_extension("new");
    create(&temporary)?.write_all(&serde_json::to_vec_pretty(value)?)?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deeper/config.json");
        let config =
            Config { hotkey: "<Control>space".into(), autostart: false, theme: Theme::Dark, solid: true };
        save(&path, &config).unwrap();
        assert_eq!(load::<Config>(&path), config);
    }

    #[test]
    fn missing_file_gives_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load::<Config>(&dir.path().join("none.json")), Config::default());
    }

    #[test]
    fn missing_fields_get_their_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, r#"{"theme":"Light"}"#).unwrap();
        assert_eq!(load::<Config>(&path), Config { theme: Theme::Light, ..Config::default() });
    }

    #[test]
    fn damaged_file_is_kept_as_bad_and_default_returned() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.json");
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load::<Usage>(&path), Usage::default());
        assert_eq!(fs::read_to_string(dir.path().join("usage.bad")).unwrap(), "{ not json");
        assert!(path.exists(), "a missing settings file would bring the first-run screen back");
    }

    #[test]
    #[cfg(unix)]
    fn pipes_devices_and_huge_files_are_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        assert!(process::Command::new("mkfifo").arg(&path).status().unwrap().success());
        assert_eq!(load::<Config>(&path), Config::default());
        assert!(read(Path::new("/dev/zero"), 10).is_err());
        fs::write(dir.path().join("ten"), "0123456789").unwrap();
        assert_eq!(read(&dir.path().join("ten"), 10).unwrap(), b"0123456789");
        assert!(read(&dir.path().join("ten"), 9).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn writing_never_goes_through_a_link_or_a_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("precious"), "keep me").unwrap();
        fs::write(at("config.json"), "{ not json").unwrap();
        std::os::unix::fs::symlink(at("precious"), at("config.bad")).unwrap();
        assert!(process::Command::new("mkfifo").arg(at("config.new")).status().unwrap().success());
        assert_eq!(load::<Config>(&at("config.json")), Config::default());
        save(&at("config.json"), &Config::default()).unwrap();
        assert_eq!(fs::read_to_string(at("precious")).unwrap(), "keep me");
        assert_eq!(fs::read_to_string(at("config.bad")).unwrap(), "{ not json");
        assert!(serde_json::from_slice::<Config>(&fs::read(at("config.json")).unwrap()).is_ok());
    }

    #[test]
    fn save_replaces_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "x".repeat(10_000)).unwrap();
        save(&path, &Config::default()).unwrap();
        assert_eq!(load::<Config>(&path), Config::default());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
