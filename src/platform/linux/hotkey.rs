//! The global hotkey, as a GNOME custom shortcut that runs `cmdspace toggle`.

use super::{gsettings, quote, strings};
use crate::{
    accel::{label, parts},
    config::{load, save, state_dir},
};
use std::{env, fs, io, path::PathBuf, thread, time::Duration};

/// The list of the user's custom shortcuts, as schema and key.
const CUSTOM: [&str; 2] = ["org.gnome.settings-daemon.plugins.media-keys", "custom-keybindings"];
/// GNOME's keyboard layout switch, the only system shortcut we ever change.
const LAYOUT: [&str; 2] = ["org.gnome.desktop.wm.keybindings", "switch-input-source"];
/// The only combination we ever take from it.
const SUPER_SPACE: &str = "<Super>space";
const OURS: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/cmdspace/";
const SYSTEM: [&str; 5] = [
    LAYOUT[0],
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.shell.keybindings",
    CUSTOM[0],
];

/// GNOME releases our shortcut about 50 ms after we change it. Giving it `Super+Space` back before that
/// could leave the combination dead until it next loads its shortcuts.
// shortcut: a fixed wait, watch for GNOME's release instead if a slow machine still loses the combination.
const RELEASE: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 500 });

/// Whether we can set the hotkey here. Otherwise the user binds `cmdspace toggle` by hand.
pub fn supported() -> bool {
    Shortcuts::real().supported(&env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

/// Number of keyboard layouts the user switches between.
pub fn layouts() -> usize {
    Shortcuts::real().layouts().unwrap_or(1)
}

/// Makes this combination open Cmd+Space. Refuses one that something else uses, and names what.
/// GNOME's layout switch on `Super+Space` does not count: we take that over.
/// Can take half a second, see `RELEASE`.
pub fn set(accel: &str) -> Result<(), String> {
    Shortcuts::real().set(accel)
}

/// Removes our shortcut and gives back any system shortcut we replaced.
/// Can take half a second, see `RELEASE`.
pub fn reset() -> Result<(), String> {
    Shortcuts::real().reset()
}

/// GNOME's shortcut settings, and the file that remembers what we took from them.
struct Shortcuts {
    /// Lets tests point `gsettings` at throwaway settings.
    env: Vec<(String, String)>,
    /// Holds the combinations taken from the layout switch and their places in it.
    /// Exists only while there is something to give back.
    record: PathBuf,
}

impl Shortcuts {
    fn real() -> Self {
        Self { env: Vec::new(), record: state_dir().join("shortcuts.json") }
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        gsettings(args, &self.env)
    }

    /// Reads a list that may be written back later, so anything we might misread is an error.
    fn list(&self, [schema, key]: [&str; 2]) -> Result<Vec<String>, String> {
        let value = self.run(&["get", schema, key])?;
        let found = strings(&value);
        if value.contains('\\') || (found.is_empty() && value != "@as []") {
            return Err(format!("{key} has a value we cannot safely change: {value}"));
        }
        Ok(found)
    }

    fn write(&self, [schema, key]: [&str; 2], value: &str) -> Result<(), String> {
        self.run(&["set", schema, key, value])?;
        if strings(&self.run(&["get", schema, key])?) != strings(value) {
            return Err(format!("GNOME did not keep the new value of {key}"));
        }
        Ok(())
    }

    fn write_list(&self, setting: [&str; 2], items: &[String]) -> Result<(), String> {
        let items: Vec<String> = items.iter().map(|item| quote(item)).collect();
        self.write(setting, &format!("[{}]", items.join(", ")))
    }

    fn supported(&self, desktop: &str) -> bool {
        desktop.contains("GNOME")
            && self.run(&["list-schemas"]).is_ok_and(|all| all.lines().any(|schema| schema == CUSTOM[0]))
    }

    fn layouts(&self) -> Result<usize, String> {
        // Each layout is a pair such as ('xkb', 'us').
        let sources = self.run(&["get", "org.gnome.desktop.input-sources", "sources"])?;
        Ok((strings(&sources).len() / 2).max(1))
    }

    /// What uses this combination, other than us and the layout switch on Super+Space.
    fn owner(&self, accel: &str) -> Result<Option<String>, String> {
        let installed = self.run(&["list-schemas"])?;
        for schema in SYSTEM.into_iter().filter(|schema| installed.lines().any(|line| line == *schema)) {
            for line in self.run(&["list-recursively", schema])?.lines() {
                let mut fields = line.splitn(3, ' ').skip(1);
                let (Some(key), Some(value)) = (fields.next(), fields.next()) else { continue };
                let ours_to_take = [schema, key] == LAYOUT && same(accel, SUPER_SPACE);
                if !ours_to_take && strings(value).iter().any(|used| same(used, accel)) {
                    return Ok(Some(format!("GNOME: {}", key.replace('-', " "))));
                }
            }
        }
        // `gsettings` cannot open a malformed path, so nothing can be bound there.
        let usable = |path: &&String| path.starts_with('/') && path.ends_with('/') && !path.contains("//");
        for path in self.list(CUSTOM)?.iter().filter(usable).filter(|path| *path != OURS) {
            let entry = entry(path);
            if strings(&self.run(&["get", &entry, "binding"])?).iter().any(|used| same(used, accel)) {
                let name = strings(&self.run(&["get", &entry, "name"])?).concat();
                return Ok(Some(if name.is_empty() { "another custom shortcut".to_owned() } else { name }));
            }
        }
        Ok(None)
    }

    fn set(&self, accel: &str) -> Result<(), String> {
        let (modifiers, key) = parts(accel);
        let known = modifiers.iter().all(|modifier| ["Super", "Ctrl", "Alt", "Shift"].contains(modifier));
        if key.is_empty() || !known || modifiers.iter().all(|modifier| *modifier == "Shift") {
            return Err(format!("\"{accel}\" is not a usable shortcut"));
        }
        // Every read comes before the first change, so a failed one changes nothing.
        if let Some(owner) = self.owner(accel)? {
            return Err(format!("{} is already used by {owner}", label(accel)));
        }
        let layout = self.list(LAYOUT)?;
        let wanted = same(accel, SUPER_SPACE);

        // GNOME refuses a combination that is still in use, so free it before asking for it.
        let taken = if wanted && has_super_space(&layout) { self.take(layout) } else { Ok(()) };
        let done = taken.and_then(|()| self.bind(accel));
        if wanted && done.is_ok() {
            return done;
        }
        match (done, self.give_back()) {
            (Ok(()), Err(back)) => {
                // The hotkey did change, and the record is kept, so the next change tries again.
                eprintln!("cmdspace: could not give Super+Space back to GNOME yet: {back}");
                Ok(())
            }
            (Err(error), Err(back)) => {
                Err(format!("{error}. Super+Space could not be given back to GNOME yet either: {back}"))
            }
            (done, Ok(())) => done,
        }
    }

    fn take(&self, layout: Vec<String>) -> Result<(), String> {
        let (taken, kept): (Vec<_>, Vec<_>) =
            layout.into_iter().enumerate().partition(|(_, used)| same(used, SUPER_SPACE));
        save(&self.record, &taken)
            // On the disk for certain before GNOME's shortcut goes.
            .and_then(|()| fs::File::open(&self.record)?.sync_all())
            .map_err(|error| format!("could not save GNOME's shortcut: {error}"))?;
        self.write_list(LAYOUT, &kept.into_iter().map(|(_, used)| used).collect::<Vec<_>>())
    }

    /// Fills in our entry, then lists it, so GNOME never sees a half-written one.
    fn bind(&self, accel: &str) -> Result<(), String> {
        let exe = env::current_exe().map_err(|error| error.to_string())?;
        let command = command(exe.to_str().ok_or("the program's path is not valid text")?);
        let entry = entry(OURS);
        for (key, value) in [("name", "Cmd+Space"), ("command", &command), ("binding", accel)] {
            self.write([&entry, key], &quote(value))?;
        }
        let mut custom = self.list(CUSTOM)?;
        if !custom.iter().any(|path| path == OURS) {
            custom.push(OURS.to_owned());
            self.write_list(CUSTOM, &custom)?;
        }
        Ok(())
    }

    /// Puts back what `take` removed and keeps any edits made since.
    /// Leaves the record for a later try if our own or another shortcut is on Super+Space.
    fn give_back(&self) -> Result<(), String> {
        if !self.record.exists() || self.holding()? {
            return Ok(());
        }
        let mut layout = Vec::new();
        for wait in [Duration::ZERO, RELEASE] {
            thread::sleep(wait);
            layout = self.list(LAYOUT)?;
            if has_super_space(&layout) {
                return self.forget();
            }
            if self.owner(SUPER_SPACE)?.is_some() {
                return Ok(());
            }
        }
        let mut taken: Vec<(usize, String)> = load(&self.record);
        if taken.is_empty() {
            // Damaged. That it existed means we took Super+Space, so say so again
            // in case the write below fails. If this fails too, giving back now is still the best chance.
            taken.push((0, SUPER_SPACE.to_owned()));
            let _ = save(&self.record, &taken);
        }
        for (place, used) in taken {
            layout.insert(place.min(layout.len()), used);
        }
        self.write_list(LAYOUT, &layout)?;
        self.forget()
    }

    /// Whether our own shortcut is on Super+Space now.
    fn holding(&self) -> Result<bool, String> {
        Ok(self.list(CUSTOM)?.iter().any(|path| path == OURS)
            && has_super_space(&strings(&self.run(&["get", &entry(OURS), "binding"])?)))
    }

    fn forget(&self) -> Result<(), String> {
        match fs::remove_file(&self.record) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    fn reset(&self) -> Result<(), String> {
        // Every read comes before the first change, so a failed one changes nothing.
        self.list(LAYOUT)?;
        self.owner(SUPER_SPACE)?;
        let mut custom = self.list(CUSTOM)?;
        if custom.iter().any(|path| path == OURS) {
            custom.retain(|path| path != OURS);
            self.write_list(CUSTOM, &custom)?;
        }
        self.give_back()?;
        self.run(&["reset-recursively", &entry(OURS)]).map(drop)
    }
}

/// The schema of one custom shortcut, as `gsettings` takes it.
fn entry(path: &str) -> String {
    format!("{}.custom-keybinding:{path}", CUSTOM[0])
}

fn has_super_space(used: &[String]) -> bool {
    used.iter().any(|used| same(used, SUPER_SPACE))
}

/// What GNOME runs, quoted the way GLib splits a command line.
pub fn command(exe: &str) -> String {
    // Linux adds this when an upgrade replaced the program while it runs.
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(exe);
    format!("'{}' toggle", exe.replace('\'', r"'\''"))
}

/// Whether two combinations are the same keys, however they are written.
fn same(one: &str, other: &str) -> bool {
    let normal = |accel| {
        let (mut modifiers, key) = parts(accel);
        modifiers.sort_unstable();
        modifiers.dedup();
        // shortcut: assumes grave is above Tab and tells <Shift>1 from <Shift>exclam, compare key codes if
        // users report missed conflicts.
        let key = if key == "Above_Tab" { "grave" } else { key };
        (modifiers.join("+").to_lowercase(), key.to_lowercase())
    };
    normal(one) == normal(other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, process::Command};
    use tempfile::TempDir;

    const PATHS: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings";

    /// Throwaway settings, starting from GNOME's defaults.
    struct Desk {
        dir: TempDir,
        shortcuts: Shortcuts,
    }

    impl Desk {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let env = vec![
                ("XDG_CONFIG_HOME".into(), dir.path().display().to_string()),
                ("GSETTINGS_BACKEND".into(), "keyfile".into()),
            ];
            let record = dir.path().join("state/shortcuts.json");
            Self { shortcuts: Shortcuts { env, record }, dir }
        }

        /// Two shortcuts of the user's own, as on the owner's machine.
        fn with_two_shortcuts() -> Self {
            let desk = Self::new();
            desk.add("custom0", "Diodon", "<Shift><Super>v");
            desk.add("custom1", "Flameshot", "<Control>Print");
            desk
        }

        /// We died after removing Super+Space, before our shortcut was added.
        fn after_a_crash() -> Self {
            let desk = Self::with_two_shortcuts();
            let paths = desk.read(CUSTOM);
            desk.shortcuts.set("<Super>space").unwrap();
            desk.write(CUSTOM, &format!("[{}, {}]", quote(&paths[0]), quote(&paths[1])));
            assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
            desk
        }

        fn write(&self, [schema, key]: [&str; 2], value: &str) {
            gsettings(&["set", schema, key, value], &self.shortcuts.env).unwrap();
        }

        fn read(&self, [schema, key]: [&str; 2]) -> Vec<String> {
            strings(&gsettings(&["get", schema, key], &self.shortcuts.env).unwrap())
        }

        fn entry(id: &str) -> String {
            entry(&format!("{PATHS}/{id}/"))
        }

        fn add(&self, id: &str, name: &str, binding: &str) {
            let entry = Self::entry(id);
            self.write([&entry, "name"], &quote(name));
            self.write([&entry, "command"], "'true'");
            self.write([&entry, "binding"], &quote(binding));
            let mut paths = self.read(CUSTOM);
            paths.push(format!("{PATHS}/{id}/"));
            let paths: Vec<String> = paths.iter().map(|path| quote(path)).collect();
            self.write(CUSTOM, &format!("[{}]", paths.join(",")));
        }

        /// The last part of every listed custom shortcut's path.
        fn listed(&self) -> Vec<String> {
            let id = |path: &String| path.trim_end_matches('/').rsplit('/').next().unwrap().to_owned();
            self.read(CUSTOM).iter().map(id).collect()
        }

        fn binding(&self, id: &str) -> String {
            self.read([&Self::entry(id), "binding"]).remove(0)
        }

        /// Everything stored: all changed settings and our own record.
        fn everything(&self) -> (Option<String>, Option<String>) {
            let settings = fs::read_to_string(self.dir.path().join("glib-2.0/settings/keyfile"));
            (settings.ok(), fs::read_to_string(&self.shortcuts.record).ok())
        }

        /// Goes back to what `everything` gave.
        fn restore(&self, (settings, record): &(Option<String>, Option<String>)) {
            fs::write(self.dir.path().join("glib-2.0/settings/keyfile"), settings.as_ref().unwrap()).unwrap();
            match record {
                Some(record) => fs::write(&self.shortcuts.record, record).unwrap(),
                None => drop(fs::remove_file(&self.shortcuts.record)),
            }
        }

        /// Makes every `gsettings` call whose arguments contain `text` fail.
        fn break_calls_with(&mut self, text: &str) {
            self.intercept(&format!("case \"$*\" in *'{text}'*) echo broken >&2; exit 1;; esac"));
        }

        /// Makes only one `gsettings` call fail, counting from 1. `calls` tells how many were made.
        fn break_call(&mut self, number: usize) {
            let log = self.dir.path().join("calls");
            let _ = fs::remove_file(&log);
            let count = format!("echo >> '{0}'; [ $(wc -l < '{0}') = {number} ]", log.display());
            self.intercept(&format!("{count} && {{ echo broken >&2; exit 1; }}"));
        }

        fn calls(&self) -> usize {
            fs::read_to_string(self.dir.path().join("calls")).unwrap().lines().count()
        }

        /// Runs a bit of shell before every `gsettings` call.
        fn intercept(&mut self, script: &str) {
            let bin = self.dir.path().join("bin");
            fs::create_dir_all(&bin).unwrap();
            let source = bin.join("source");
            fs::write(&source, format!("#!/bin/sh\n{script}\nPATH=${{PATH#*:}} exec gsettings \"$@\"\n"))
                .unwrap();
            // Copied by a child process: a file this process wrote may still be open in another test's child.
            let install =
                |target: &Path| Command::new("install").arg("-m755").arg(&source).arg(target).status();
            assert!(install(&bin.join("gsettings")).unwrap().success());
            self.mend();
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
            self.shortcuts.env.push(("PATH".into(), path));
        }

        fn mend(&mut self) {
            self.shortcuts.env.retain(|(name, _)| name != "PATH");
        }
    }

    #[test]
    fn set_keeps_other_custom_shortcuts() {
        let desk = Desk::with_two_shortcuts();
        desk.shortcuts.set("<Super>space").unwrap();
        desk.shortcuts.set("<Super>space").unwrap();
        assert_eq!(desk.listed(), ["custom0", "custom1", "cmdspace"]);
        assert_eq!(desk.binding("custom0"), "<Shift><Super>v");
        assert_eq!(desk.binding("custom1"), "<Control>Print");
        assert_eq!(desk.binding("cmdspace"), "<Super>space");
        assert_eq!(desk.read([&Desk::entry("cmdspace"), "name"]), ["Cmd+Space"]);
        let exe = std::env::current_exe().unwrap();
        assert_eq!(desk.read([&Desk::entry("cmdspace"), "command"]), [format!("'{}' toggle", exe.display())]);
    }

    #[test]
    fn taking_super_space_removes_only_that() {
        let desk = Desk::new();
        desk.shortcuts.set("<Super>space").unwrap();
        assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
        assert_eq!(desk.listed(), ["cmdspace"]);
    }

    #[test]
    fn switching_to_ctrl_space_gives_super_space_back() {
        let desk = Desk::with_two_shortcuts();
        for _ in 0..2 {
            desk.shortcuts.set("<Super>space").unwrap();
            assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
            desk.shortcuts.set("<Control>space").unwrap();
            assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
            assert_eq!(desk.binding("cmdspace"), "<Control>space");
        }
        desk.shortcuts.set("<Control><Alt>k").unwrap();
        assert_eq!(desk.binding("cmdspace"), "<Control><Alt>k");
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
        assert_eq!(desk.listed(), ["custom0", "custom1", "cmdspace"]);
    }

    #[test]
    fn reset_restores_and_removes_ours_only() {
        let desk = Desk::with_two_shortcuts();
        desk.write(LAYOUT, "['<Alt>k', '<Mod4>Space', 'XF86Keyboard', '<Super>space']");
        desk.shortcuts.set("<Super>space").unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Alt>k", "XF86Keyboard"]);
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Alt>k", "<Mod4>Space", "XF86Keyboard", "<Super>space"]);
        assert_eq!(desk.listed(), ["custom0", "custom1"]);
        assert_eq!(desk.binding("cmdspace"), "");
        assert!(!desk.shortcuts.record.exists());

        let before = desk.everything();
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.everything(), before);
    }

    #[test]
    fn reset_without_set_changes_nothing() {
        let desk = Desk::with_two_shortcuts();
        desk.write(LAYOUT, "['XF86Keyboard']");
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
        assert_eq!(desk.listed(), ["custom0", "custom1"]);
    }

    #[test]
    fn reset_keeps_later_user_edits() {
        let desk = Desk::new();
        desk.shortcuts.set("<Super>space").unwrap();
        desk.write(LAYOUT, "['<Alt>k']");
        desk.add("custom5", "Added later", "<Super>j");
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "<Alt>k"]);
        assert_eq!(desk.listed(), ["custom5"]);
    }

    #[test]
    fn reset_adds_nothing_the_user_already_put_back() {
        let desk = Desk::new();
        desk.shortcuts.set("<Super>space").unwrap();
        desk.write(LAYOUT, "['<Alt>k', '<Super>space']");
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Alt>k", "<Super>space"]);
    }

    #[test]
    fn reset_does_not_steal() {
        let desk = Desk::new();
        desk.shortcuts.set("<Super>space").unwrap();
        desk.add("custom0", "Other launcher", "<Super>space");
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
        assert_eq!(desk.listed(), ["custom0"]);

        // Once it is free again, the original can still come back.
        desk.write(CUSTOM, "[]");
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
    }

    #[test]
    fn conflict_names_the_owner() {
        let desk = Desk::with_two_shortcuts();
        let owner = |accel: &str| desk.shortcuts.owner(accel).unwrap();
        assert_eq!(owner("<super><SHIFT>V").as_deref(), Some("Diodon"));
        for ctrl in ["<Primary>", "<Control>", "<Ctrl>"] {
            assert_eq!(owner(&format!("{ctrl}print")).as_deref(), Some("Flameshot"));
            assert_eq!(owner(&format!("<Alt>{ctrl}t")).as_deref(), Some("GNOME: terminal"));
        }
        assert_eq!(owner("<Super>Tab").as_deref(), Some("GNOME: switch applications"));
        assert_eq!(owner("<Super>grave").as_deref(), Some("GNOME: switch group"));
        assert_eq!(owner("<Super><Shift>space").as_deref(), Some("GNOME: switch input source backward"));
        assert_eq!(owner("<Super>space"), None);
        assert_eq!(owner("<Control>space"), None);
        desk.write(LAYOUT, "['<Control>space']");
        assert_eq!(owner("<Control>space").as_deref(), Some("GNOME: switch input source"));

        desk.shortcuts.set("<Control><Alt>k").unwrap();
        assert_eq!(owner("<Control><Alt>k"), None, "our own shortcut is not a conflict");
        desk.add("custom2", "", "<Super>j");
        assert_eq!(owner("<Super>j").as_deref(), Some("another custom shortcut"));
    }

    #[test]
    fn set_refuses_a_used_or_senseless_combination() {
        let desk = Desk::with_two_shortcuts();
        let before = desk.everything();
        assert_eq!(
            desk.shortcuts.set("<Super><Shift>v").unwrap_err(),
            "Super+Shift+V is already used by Diodon"
        );
        for accel in ["", "k", "<Shift>k", "<Super>", "<Super", "<Foo>k", "<Super><Foo>k"] {
            assert!(desk.shortcuts.set(accel).is_err(), "{accel}");
        }
        assert_eq!(desk.everything(), before);
    }

    #[test]
    fn awkward_names_survive() {
        let desk = Desk::new();
        assert_eq!(desk.shortcuts.owner("<Super>j").unwrap(), None);
        let name = r#"it's "odd", \ here"#;
        desk.add("custom0", name, "<Super>j");
        assert_eq!(desk.shortcuts.owner("<Super>j").unwrap().as_deref(), Some(name));
        desk.shortcuts.set("<Super>space").unwrap();
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read([&Desk::entry("custom0"), "name"]), [name]);
        assert_eq!(desk.listed(), ["custom0"]);
    }

    #[test]
    fn a_failed_read_changes_nothing() {
        for broken in [
            "list-schemas",
            "list-recursively org.gnome.shell.keybindings",
            "get org.gnome.settings-daemon.plugins.media-keys custom-keybindings",
            "get org.gnome.desktop.wm.keybindings switch-input-source",
            "custom1/ binding",
        ] {
            let mut desk = Desk::with_two_shortcuts();
            let before = desk.everything();
            desk.break_calls_with(broken);
            for accel in ["<Super>space", "<Control>space"] {
                assert!(desk.shortcuts.set(accel).is_err(), "{broken}");
            }
            assert_eq!(desk.everything(), before, "{broken}");

            desk.mend();
            desk.shortcuts.set("<Super>space").unwrap();
            let before = desk.everything();
            desk.break_calls_with(broken);
            assert!(desk.shortcuts.set("<Control>space").is_err(), "{broken}");
            assert!(desk.shortcuts.reset().is_err(), "{broken}");
            assert_eq!(desk.everything(), before, "{broken}");
        }
    }

    #[test]
    fn a_list_we_cannot_fully_read_is_not_written_back() {
        let desk = Desk::new();
        desk.write(CUSTOM, r#"['/a\rb/']"#);
        let before = desk.everything();
        assert!(desk.shortcuts.set("<Super>space").is_err());
        assert_eq!(desk.everything(), before);
    }

    #[test]
    fn a_failed_set_gives_super_space_back() {
        for broken in
            ["cmdspace/ binding", "set org.gnome.settings-daemon.plugins.media-keys custom-keybindings"]
        {
            let mut desk = Desk::with_two_shortcuts();
            desk.break_calls_with(broken);
            assert!(desk.shortcuts.set("<Super>space").is_err());
            assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"], "{broken}");
            assert_eq!(desk.listed(), ["custom0", "custom1"]);

            // Still holding Super+Space: a failed change to Ctrl+Space must not hand it out twice.
            desk.mend();
            desk.shortcuts.set("<Super>space").unwrap();
            desk.break_calls_with("cmdspace/ binding");
            assert!(desk.shortcuts.set("<Control>space").is_err());
            assert!(desk.shortcuts.set("<Super>space").is_err());
            desk.mend();
            assert_eq!(desk.binding("cmdspace"), "<Super>space");
            assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
        }
    }

    #[test]
    fn settings_that_do_not_stick_are_an_error() {
        let mut desk = Desk::new();
        desk.intercept("[ \"$1\" = set ] && exit 0");
        for accel in ["<Super>space", "<Control>space"] {
            assert!(desk.shortcuts.set(accel).unwrap_err().contains("did not keep"));
        }
        assert!(!desk.shortcuts.record.exists());
    }

    #[test]
    fn nothing_is_taken_unless_it_can_be_remembered() {
        let mut desk = Desk::with_two_shortcuts();
        fs::write(desk.dir.path().join("file"), "").unwrap();
        desk.shortcuts.record = desk.dir.path().join("file/shortcuts.json");
        let before = desk.everything();
        assert!(desk.shortcuts.set("<Super>space").is_err());
        assert_eq!(desk.everything(), before);
    }

    #[test]
    fn dying_halfway_can_be_undone() {
        for next in ["reset", "<Control>space", "<Super>space"] {
            let desk = Desk::after_a_crash();
            if next != "reset" {
                desk.shortcuts.set(next).unwrap();
            }
            desk.shortcuts.reset().unwrap();
            assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"], "{next}");
            assert_eq!(desk.listed(), ["custom0", "custom1"]);
        }
    }

    /// Fails each `gsettings` call in turn while going from one hotkey to the next, or to a reset.
    fn one_failure_at_a_time(from: &str, to: &str) {
        let mut desk = Desk::new();
        desk.shortcuts.set(from).unwrap();
        let start = desk.everything();
        // The first 8 calls only read, see `a_failed_read_changes_nothing`.
        for number in 9.. {
            desk.restore(&start);
            desk.break_call(number);
            let done = if to == "reset" { desk.shortcuts.reset() } else { desk.shortcuts.set(to) };
            let calls = desk.calls();
            desk.mend();

            let at = format!("{from} to {to}, call {number}: {done:?}");
            let gnome_has_it = desk.read(LAYOUT).contains(&SUPER_SPACE.to_owned());
            let we_have_it = !desk.listed().is_empty() && desk.binding("cmdspace") == SUPER_SPACE;
            assert!(!(gnome_has_it && we_have_it), "both have Super+Space after {at}");
            assert!(gnome_has_it || desk.shortcuts.record.exists(), "Super+Space is lost after {at}");
            desk.shortcuts.reset().unwrap();
            assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"], "after {at}");
            assert_eq!(desk.listed(), [""; 0]);
            if calls < number {
                return done.unwrap();
            }
        }
    }

    #[test]
    fn no_single_failure_while_taking_super_space_loses_or_doubles_it() {
        one_failure_at_a_time("<Control>space", "<Super>space");
    }

    #[test]
    fn no_single_failure_while_leaving_super_space_loses_or_doubles_it() {
        one_failure_at_a_time("<Super>space", "<Control>space");
    }

    #[test]
    fn no_single_failure_while_resetting_loses_or_doubles_super_space() {
        one_failure_at_a_time("<Super>space", "reset");
    }

    #[test]
    fn malformed_entries_of_the_user_are_ignored_and_kept() {
        let desk = Desk::with_two_shortcuts();
        let mut paths = desk.read(CUSTOM);
        paths.extend(["/no/slash", "/two//slashes/", "", "relative/"].map(String::from));
        desk.shortcuts.write_list(CUSTOM, &paths).unwrap();
        assert_eq!(desk.shortcuts.owner("<Super><Shift>v").unwrap().as_deref(), Some("Diodon"));
        desk.shortcuts.set("<Super>space").unwrap();
        desk.shortcuts.set("<Control>space").unwrap();
        assert_eq!(desk.read(CUSTOM), [&paths[..], &[OURS.to_owned()]].concat());
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(CUSTOM), paths);
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
    }

    #[test]
    fn a_failed_set_after_a_crash_gives_super_space_back() {
        let mut desk = Desk::after_a_crash();
        desk.break_calls_with("cmdspace/ binding");
        assert!(desk.shortcuts.set("<Super>space").is_err());
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
    }

    #[test]
    fn set_tells_a_changed_hotkey_from_a_failed_one() {
        let mut desk = Desk::after_a_crash();
        desk.break_calls_with("set org.");
        let error = desk.shortcuts.set("<Super>space").unwrap_err();
        assert_eq!(error.matches("broken").count(), 2, "{error}");

        desk.mend();
        desk.shortcuts.set("<Super>space").unwrap();
        desk.break_calls_with("set org.gnome.desktop.wm.keybindings");
        desk.shortcuts.set("<Control>space").unwrap();
        assert_eq!(desk.binding("cmdspace"), "<Control>space");
        assert_eq!(desk.read(LAYOUT), ["XF86Keyboard"]);
        desk.mend();
        desk.shortcuts.set("<Control><Alt>k").unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
    }

    #[test]
    fn a_damaged_record_survives_a_failed_reset() {
        let mut desk = Desk::new();
        desk.shortcuts.set("<Super>space").unwrap();
        fs::write(&desk.shortcuts.record, "{ not json").unwrap();
        desk.break_calls_with("set org.gnome.desktop.wm.keybindings");
        assert!(desk.shortcuts.reset().is_err());
        desk.mend();
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
    }

    #[test]
    fn a_damaged_record_still_gives_super_space_back() {
        let desk = Desk::new();
        desk.shortcuts.set("<Super>space").unwrap();
        fs::write(&desk.shortcuts.record, "{ not json").unwrap();
        desk.shortcuts.reset().unwrap();
        assert_eq!(desk.read(LAYOUT), ["<Super>space", "XF86Keyboard"]);
    }

    #[test]
    fn command_is_quoted_for_glib() {
        assert_eq!(command("/usr/bin/cmdspace"), "'/usr/bin/cmdspace' toggle");
        assert_eq!(command("/home/a b/it's/cmdspace"), r"'/home/a b/it'\''s/cmdspace' toggle");
        assert_eq!(command("/usr/bin/cmdspace (deleted)"), "'/usr/bin/cmdspace' toggle");
    }

    #[test]
    fn counts_layouts_and_checks_support() {
        let mut desk = Desk::new();
        let sources = ["org.gnome.desktop.input-sources", "sources"];
        for (value, count) in [
            ("[]", 1),
            ("[('xkb', 'us')]", 1),
            ("[('xkb', 'us'), ('xkb', 'de+neo'), ('ibus', 'libpinyin')]", 3),
        ] {
            desk.write(sources, value);
            assert_eq!(desk.shortcuts.layouts().unwrap(), count);
        }
        assert!(desk.shortcuts.supported("ubuntu:GNOME"));
        assert!(!desk.shortcuts.supported("KDE"));
        assert!(!desk.shortcuts.supported(""));
        desk.shortcuts.env.push(("XDG_DATA_DIRS".into(), desk.dir.path().display().to_string()));
        assert!(!desk.shortcuts.supported("ubuntu:GNOME"), "no GNOME schemas installed");
    }
}
