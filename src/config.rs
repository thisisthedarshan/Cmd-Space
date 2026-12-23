//! Settings and usage history, stored as JSON files.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashMap,
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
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
    base.unwrap_or_else(env::temp_dir).join("cmdspace")
}

/// Reads a file, or gives the default. A damaged file is copied to `<name>.bad` before it is replaced.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        eprintln!("cmdspace: {} is damaged ({error}), using defaults", path.display());
        let _ = fs::copy(path, path.with_extension("bad"));
        T::default()
    })
}

/// Writes a whole new file and swaps it in, so a crash never leaves half a file.
/// shortcut: does not wait for the disk, because a busy hard disk would freeze the window for seconds. On
/// file systems other than ext4 and btrfs a power cut can lose the file, so sync it there if users report that.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let temporary = path.with_extension("new");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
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
    fn save_replaces_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "x".repeat(10_000)).unwrap();
        save(&path, &Config::default()).unwrap();
        assert_eq!(load::<Config>(&path), Config::default());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
