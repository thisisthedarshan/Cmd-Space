//! Installed apps, from desktop entries.

use crate::{config, icon, search::App};
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsStr,
    fs, io,
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

/// Largest desktop entry or theme index read. Real ones are far smaller.
const MAX_FILE: u64 = 1 << 20;
/// Every result copies these on each key press.
const MAX_CHARS: usize = 256;
const MAX_KEYWORDS: usize = 32;
const MAX_DEPTH: usize = 8;
/// Folder entries looked at per app folder, so a link to a huge tree cannot stall us.
const MAX_ENTRIES: usize = 10_000;

pub fn list() -> Vec<App> {
    let desktops: Vec<String> = var("XDG_CURRENT_DESKTOP").split(':').map(str::to_owned).collect();
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].map(var).into_iter().find(|value| !value.is_empty());
    list_in(&app_dirs(), &desktops, &locale.unwrap_or_default())
}

/// Changes whenever an app folder changes, so callers know when to call `list` again.
pub fn stamp() -> Vec<Option<SystemTime>> {
    stamp_in(&app_dirs())
}

/// `token` lets the app come to the front if it is already open.
pub fn open(app: &App, token: Option<String>) -> io::Result<()> {
    let start = |program: &str, what: &OsStr| {
        let mut command = Command::new(program);
        command.arg("launch").arg(what);
        for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
            command.env_remove(name).envs(token.as_ref().map(|token| (name, token)));
        }
        command
    };
    let mut ways = vec![start("gio", app.path.as_os_str())];
    if let Some(id) = app.path.file_stem().filter(|_| app.by_message) {
        // `gio` ends as soon as it has sent the message, and the bus then drops it if the app is not
        // running yet. This waits for the answer.
        ways.insert(0, start("gapplication", id));
    }
    launch(ways)
}

pub fn icon(name: &str) -> Option<PathBuf> {
    let setting = super::gsettings(&["get", "org.gnome.desktop.interface", "icon-theme"], &[]);
    let theme = setting.ok().and_then(|value| super::strings(&value).pop()).unwrap_or_default();
    let mut roots: Vec<PathBuf> = home().map(|home| home.join(".icons")).into_iter().collect();
    roots.extend(data_dirs().iter().map(|dir| dir.join("icons")));
    roots.push("/usr/share/pixmaps".into());
    icon_in(name, &theme, &roots)
}

fn var(name: &str) -> String {
    env::var(name).unwrap_or_default()
}

fn home() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from).filter(|path| path.is_absolute())
}

/// The XDG data folders, the user's own first.
fn data_dirs() -> Vec<PathBuf> {
    let user = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    let mut dirs: Vec<PathBuf> =
        user.or_else(|| home().map(|home| home.join(".local/share"))).into_iter().collect();
    let mut system = var("XDG_DATA_DIRS");
    if system.is_empty() {
        system = "/usr/local/share:/usr/share".into();
    }
    dirs.extend(env::split_paths(&system).filter(|path| path.is_absolute()));
    dirs
}

fn app_dirs() -> Vec<PathBuf> {
    data_dirs().iter().map(|dir| dir.join("applications")).collect()
}

/// The times of each folder and its direct subfolders.
// shortcut: a file edited in place, or anything two folders down, does not change a folder's time;
// watch the files (inotify) if that is ever noticed. Installers replace files, which does.
fn stamp_in(dirs: &[PathBuf]) -> Vec<Option<SystemTime>> {
    let time = |path: &Path| fs::metadata(path).and_then(|data| data.modified()).ok();
    let mut times = Vec::new();
    for dir in dirs {
        times.push(time(dir));
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                times.push(time(&entry.path()));
            }
        }
    }
    times
}

/// The text of a regular file no larger than `MAX_FILE`.
fn read(path: &Path) -> Option<String> {
    String::from_utf8(config::read(path, MAX_FILE).ok()?).ok()
}

type Group<'a> = HashMap<&'a str, &'a str>;

/// The `[group]` and `key=value` lines shared by desktop entries and theme indexes.
fn groups(text: &str) -> HashMap<&str, Group<'_>> {
    let mut groups: HashMap<&str, Group> = HashMap::new();
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            current = Some(name);
            groups.entry(name).or_default();
        } else if let (Some(group), Some((key, value))) = (current, line.split_once('=')) {
            if !line.starts_with('#') {
                groups.entry(group).or_default().insert(key.trim_end(), value.trim_start());
            }
        }
    }
    groups
}

/// Decodes a value and splits it at each unescaped `separator`.
fn decode(value: &str, separator: Option<char>) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut chars = value.chars();
    while let Some(mut c) = chars.next() {
        if Some(c) == separator {
            parts.push(String::new());
            continue;
        }
        if c == '\\' {
            c = match chars.next() {
                Some('s') => ' ',
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => other,
                None => break,
            };
        }
        parts.last_mut().expect("never empty").push(c);
    }
    parts
}

/// The key suffixes to try for a locale such as `de_AT.UTF-8@euro`, best first.
fn locale_keys(locale: &str) -> Vec<String> {
    let (rest, modifier) = locale.split_once('@').unwrap_or((locale, ""));
    let rest = rest.split('.').next().unwrap_or_default();
    let language = rest.split('_').next().unwrap_or_default();
    let mut keys = Vec::new();
    for base in [rest, language] {
        if !modifier.is_empty() {
            keys.push(format!("{base}@{modifier}"));
        }
        keys.push(base.to_owned());
    }
    keys.dedup();
    keys
}

fn runnable(program: &str) -> bool {
    let executable = |path: PathBuf| {
        fs::metadata(path).is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    };
    if program.contains('/') {
        executable(program.into())
    } else {
        env::split_paths(&var("PATH")).any(|dir| executable(dir.join(program)))
    }
}

/// The program an `Exec` line starts, or `None` if it is too unusual to tell.
fn program(exec: &str) -> Option<String> {
    let Some(quoted) = exec.strip_prefix('"') else {
        let word = exec.split_whitespace().next().unwrap_or_default();
        let plain = !word.contains(['"', '\'', '\\', '%']) && (word.starts_with('/') || !word.contains('/'));
        return plain.then(|| word.to_owned());
    };
    let mut program = String::new();
    let mut chars = quoted.chars();
    loop {
        match chars.next()? {
            '"' => break,
            '\\' => program.push(chars.next()?),
            c => program.push(c),
        }
    }
    chars.next().is_none_or(char::is_whitespace).then_some(program)
}

fn cut(text: String) -> String {
    text.chars().take(MAX_CHARS).collect()
}

/// The app a desktop entry describes, unless it says not to show it here.
fn app(entry: &Group, desktops: &[String], locales: &[String]) -> Option<App> {
    let raw = |key: &str| entry.get(key).copied();
    let localized = |key: &str| {
        let found = locales.iter().find_map(|locale| raw(&format!("{key}[{locale}]")));
        found.or_else(|| raw(key)).unwrap_or_default()
    };
    let text = |value: &str| decode(value, None).concat();
    let list = |value: &str| {
        let mut items = decode(value, Some(';'));
        items.retain(|item| !item.is_empty());
        items
    };

    if raw("Type") != Some("Application") || raw("Hidden") == Some("true") || raw("NoDisplay") == Some("true")
    {
        return None;
    }
    let only = raw("OnlyShowIn").map(list);
    let not = raw("NotShowIn").map(list).unwrap_or_default();
    // The first of our desktop names that either list mentions decides.
    let shown = desktops.iter().find_map(|desktop| {
        if only.as_ref().is_some_and(|names| names.contains(desktop)) {
            Some(true)
        } else {
            not.contains(desktop).then_some(false)
        }
    });
    if !shown.unwrap_or(only.is_none()) || raw("TryExec").is_some_and(|program| !runnable(&text(program))) {
        return None;
    }
    // As GLib does: hide what could not start, since choosing it would do nothing visible.
    let exec = text(raw("Exec").unwrap_or_default());
    let starts = if exec.is_empty() {
        raw("DBusActivatable") == Some("true")
    } else {
        program(&exec).is_none_or(|program| runnable(&program))
    };
    if !starts {
        return None;
    }
    let name = cut(text(localized("Name")));
    (!name.is_empty()).then(|| App {
        name,
        generic: cut(text(localized("GenericName"))),
        keywords: list(localized("Keywords")).into_iter().take(MAX_KEYWORDS).map(cut).collect(),
        icon: text(localized("Icon")),
        by_message: raw("DBusActivatable") == Some("true"),
        takes_focus: raw("DBusActivatable") == Some("true") || raw("StartupNotify") == Some("true"),
        ..App::default()
    })
}

struct Scan<'a> {
    desktops: &'a [String],
    locales: Vec<String>,
    /// Ids already taken by an earlier file, shown or not.
    ids: HashSet<String>,
    /// Folders already entered, so links cannot loop.
    folders: HashSet<(u64, u64)>,
    budget: usize,
    apps: Vec<App>,
}

impl Scan<'_> {
    fn folder(&mut self, dir: &Path, prefix: &str, depth: usize) {
        let Ok(data) = fs::metadata(dir) else { return };
        if depth > MAX_DEPTH || !self.folders.insert((data.dev(), data.ino())) {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> =
            entries.flatten().take(self.budget).map(|entry| entry.path()).collect();
        self.budget -= entries.len();
        entries.sort();
        for path in entries {
            let Some(file) = path.file_name().and_then(|name| name.to_str()) else { continue };
            let id = format!("{prefix}{file}");
            if path.is_dir() {
                self.folder(&path, &format!("{id}-"), depth + 1);
            } else if file.ends_with(".desktop") && !self.ids.contains(&id) {
                let Some(text) = read(&path) else { continue };
                let groups = groups(&text);
                let Some(entry) = groups.get("Desktop Entry") else { continue };
                self.ids.insert(id.clone());
                if let Some(app) = app(entry, self.desktops, &self.locales) {
                    self.apps.push(App { id, path, ..app });
                }
            }
        }
    }
}

fn list_in(dirs: &[PathBuf], desktops: &[String], locale: &str) -> Vec<App> {
    let mut scan = Scan {
        desktops,
        locales: locale_keys(locale),
        ids: HashSet::new(),
        folders: HashSet::new(),
        budget: 0,
        apps: Vec::new(),
    };
    for dir in dirs {
        scan.folders.clear();
        scan.budget = MAX_ENTRIES;
        scan.folder(dir, "", 0);
    }
    scan.apps
}

/// Runs the first command on its own, so the app outlives us, and the next one if it reports a failure.
fn launch(mut ways: Vec<Command>) -> io::Result<()> {
    if ways.is_empty() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let mut first = ways.remove(0);
    first.process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = first.spawn()?;
    std::thread::spawn(move || {
        if !child.wait().is_ok_and(|status| status.success()) && !ways.is_empty() {
            if let Err(error) = launch(ways) {
                eprintln!("cmdspace: could not open the app: {error}");
            }
        }
    });
    Ok(())
}

/// A PNG or SVG of reasonable size.
fn picture(path: &Path) -> bool {
    path.extension().is_some_and(|kind| kind == "png" || kind == "svg")
        && fs::metadata(path).is_ok_and(|data| data.is_file() && data.len() <= icon::MAX_FILE)
}

/// True for a relative path that stays below where it starts.
fn inside(path: &str) -> bool {
    !path.is_empty() && Path::new(path).components().all(|part| matches!(part, Component::Normal(_)))
}

/// Looks in one theme: scalable first, then the smallest size from 64 up, then the largest below.
fn themed(name: &str, theme: &str, roots: &[PathBuf], parents: &mut Vec<String>) -> Option<PathBuf> {
    let homes: Vec<PathBuf> =
        roots.iter().map(|root| root.join(theme)).filter(|path| path.is_dir()).collect();
    let text = homes.iter().find_map(|home| read(&home.join("index.theme")))?;
    let groups = groups(&text);
    let index = groups.get("Icon Theme")?;
    let list = |key: &str| index.get(key).copied().unwrap_or_default().split(',').map(str::trim);
    parents.extend(list("Inherits").filter(|parent| inside(parent)).map(str::to_owned));

    let mut dirs: Vec<(bool, bool, u32, &str)> = list("Directories")
        .chain(list("ScaledDirectories"))
        .filter(|dir| inside(dir))
        .filter_map(|dir| {
            let group = groups.get(dir)?;
            let number = |key: &str| group.get(key).and_then(|value| value.parse::<u32>().ok());
            let size = number("Size")?.saturating_mul(number("Scale").unwrap_or(1));
            let fixed = group.get("Type") != Some(&"Scalable");
            let small = fixed && size < 64;
            let distance = if fixed { size.abs_diff(64) } else { 0 };
            Some((fixed, small, distance, dir))
        })
        .collect();
    dirs.sort_by_key(|&(fixed, small, distance, _)| (fixed, small, distance));

    dirs.iter()
        .flat_map(|dir| homes.iter().map(|home| home.join(dir.3)))
        .flat_map(|dir| ["png", "svg"].map(|kind| dir.join(format!("{name}.{kind}"))))
        .find(|path| picture(path))
}

fn icon_in(name: &str, theme: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        return picture(Path::new(name)).then(|| name.into());
    }
    let name = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")).unwrap_or(name);
    if name.contains('/') || !inside(name) {
        return None;
    }
    let mut seen = HashSet::new();
    // A stack, so a theme's parents are searched before its siblings. hicolor always comes last.
    let mut themes = vec![theme.to_owned()];
    while let Some(theme) = themes.pop() {
        if theme == "hicolor" || !inside(&theme) || !seen.insert(theme.clone()) {
            continue;
        }
        let mut parents = Vec::new();
        if let Some(found) = themed(name, &theme, roots, &mut parents) {
            return Some(found);
        }
        themes.extend(parents.into_iter().rev());
    }
    themed(name, "hicolor", roots, &mut Vec::new()).or_else(|| {
        roots
            .iter()
            .flat_map(|root| ["png", "svg"].map(|kind| root.join(format!("{name}.{kind}"))))
            .find(|path| picture(path))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::symlink, time::Duration};
    use tempfile::{tempdir, TempDir};

    /// A temporary folder holding these files.
    fn tree(files: &[(&str, &str)]) -> TempDir {
        let dir = tempdir().unwrap();
        for (name, content) in files {
            put(&dir.path().join(name), content.as_bytes());
        }
        dir
    }

    fn put(path: &Path, content: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn entry(extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=App\nExec=sh\n{extra}\n")
    }

    fn names(dirs: &[&TempDir], desktops: &[&str], locale: &str) -> Vec<String> {
        apps(dirs, desktops, locale).into_iter().map(|app| app.id).collect()
    }

    fn apps(dirs: &[&TempDir], desktops: &[&str], locale: &str) -> Vec<App> {
        let dirs: Vec<PathBuf> = dirs.iter().map(|dir| dir.path().to_owned()).collect();
        let desktops: Vec<String> = desktops.iter().map(|&name| name.to_owned()).collect();
        list_in(&dirs, &desktops, locale)
    }

    #[test]
    fn first_folder_wins_for_same_id() {
        let first = tree(&[
            ("a.desktop", "[Desktop Entry]\nType=Application\nName=Mine\nExec=sh\nIcon=me\n"),
            ("b.desktop", "[Desktop Entry]\nHidden=true\n"),
            ("c.desktop", &entry("NoDisplay=true")),
        ]);
        let second = tree(&[
            ("a.desktop", &entry("")),
            ("b.desktop", &entry("")),
            ("c.desktop", &entry("")),
            ("notes.txt", &entry("")),
        ]);
        let found = apps(&[&first, &second], &[], "C");
        assert_eq!(
            found,
            [App {
                id: "a.desktop".into(),
                name: "Mine".into(),
                icon: "me".into(),
                path: first.path().join("a.desktop"),
                ..App::default()
            }]
        );
    }

    #[test]
    fn only_show_in_and_not_show_in_are_respected() {
        let dir = tree(&[
            ("only-gnome.desktop", &entry("OnlyShowIn=GNOME;Unity;")),
            ("only-kde.desktop", &entry("OnlyShowIn=KDE;")),
            ("not-gnome.desktop", &entry("NotShowIn=GNOME;")),
            ("not-kde.desktop", &entry("NotShowIn=KDE;")),
            ("link.desktop", "[Desktop Entry]\nType=Link\nName=Web\n"),
        ]);
        assert_eq!(names(&[&dir], &["ubuntu", "GNOME"], "C"), ["not-kde.desktop", "only-gnome.desktop"]);
    }

    #[test]
    fn try_exec_missing_is_skipped() {
        let dir = tree(&[
            ("gone.desktop", &entry("TryExec=/no/such/program")),
            ("unknown.desktop", &entry("TryExec=no-such-program-cmdspace")),
            ("on-path.desktop", &entry("TryExec=sh")),
            ("absolute.desktop", &entry("TryExec=/bin/sh")),
            ("plain-file.desktop", &entry("TryExec=/etc/hostname")),
        ]);
        assert_eq!(names(&[&dir], &[], "C"), ["absolute.desktop", "on-path.desktop"]);
    }

    #[test]
    fn long_values_are_cut() {
        let long = "é".repeat(300);
        let dir = tree(&[(
            "a.desktop",
            &entry(&format!("Name={long}\nGenericName={long}\nKeywords={}", format!("{long};").repeat(40))),
        )]);
        let app = apps(&[&dir], &[], "C").remove(0);
        let cut = "é".repeat(256);
        assert_eq!((&app.name, &app.generic), (&cut, &cut));
        assert_eq!(app.keywords, vec![cut; 32]);
    }

    #[test]
    fn entries_that_cannot_start_are_skipped() {
        let bare = |extra: &str| format!("[Desktop Entry]\nType=Application\nName=App\n{extra}\n");
        let dir = tree(&[
            ("none.desktop", &bare("")),
            ("empty.desktop", &bare("Exec=")),
            ("dbus.desktop", &bare("DBusActivatable=true")),
            ("gone.desktop", &entry("Exec=no-such-program-cmdspace %U")),
            ("gone-path.desktop", &entry("Exec=/no/such/program --flag")),
            ("gone-quoted.desktop", &entry("Exec=\"/no/such dir/program\" %f")),
            ("gone-dbus.desktop", &entry("Exec=/no/such/program\nDBusActivatable=true")),
            ("arguments.desktop", &entry("Exec=sh -c \"no-such-program\"")),
            ("quoted.desktop", &entry("Exec=\"/bin/sh\" %f")),
            // Too unusual to judge, so kept.
            ("unsure-open.desktop", &entry("Exec=\"/no/such")),
            ("unsure-joined.desktop", &entry("Exec=\"/no\"/such")),
            ("unsure-single.desktop", &entry("Exec='/no/such'")),
            ("unsure-relative.desktop", &entry("Exec=bin/no-such")),
        ]);
        let program = dir.path().join("my \"tools\"/run");
        put(&program, b"");
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        // Quotes are escaped once for Exec, and that backslash once more for the file.
        let exec = program.display().to_string().replace('"', r#"\\""#);
        put(&dir.path().join("spaced.desktop"), entry(&format!("Exec=\"{exec}\"")).as_bytes());
        assert_eq!(
            names(&[&dir], &[], "C"),
            [
                "arguments.desktop",
                "dbus.desktop",
                "quoted.desktop",
                "spaced.desktop",
                "unsure-joined.desktop",
                "unsure-open.desktop",
                "unsure-relative.desktop",
                "unsure-single.desktop",
            ]
        );
    }

    #[test]
    fn localized_name() {
        let dir = tree(&[(
            "a.desktop",
            &entry("Name[de]=Deutsch\nName[de_AT]=Wien\nGenericName=Generic\nGenericName[de]=Art\nKeywords=one;\nKeywords[de]=eins;zwei;"),
        )]);
        let name = |locale| apps(&[&dir], &[], locale)[0].name.clone();
        assert_eq!(name("de_AT.UTF-8"), "Wien");
        assert_eq!(name("de_DE.UTF-8"), "Deutsch");
        assert_eq!(name("de_AT@euro"), "Wien");
        assert_eq!(name("fr_FR.UTF-8"), "App");
        assert_eq!(name(""), "App");
        let app = apps(&[&dir], &[], "de_AT.UTF-8").remove(0);
        assert_eq!(app.generic, "Art");
        assert_eq!(app.keywords, ["eins", "zwei"]);
    }

    #[test]
    fn escapes_are_decoded() {
        let dir = tree(&[(
            "a.desktop",
            "# comment\n[Desktop Entry]\nType = Application\nExec=sh\nName = a\\sb\\nc\\td\\re\\\\sf\nKeywords=x\\;y;z\\\\;w\n",
        )]);
        let app = apps(&[&dir], &[], "C").remove(0);
        assert_eq!(app.name, "a b\nc\td\re\\sf");
        assert_eq!(app.keywords, ["x;y", "z\\", "w"]);
    }

    #[test]
    fn only_the_desktop_entry_group_is_read() {
        let dir =
            tree(&[("a.desktop", &entry("[Desktop Action new]\nName=Other\nNoDisplay=true\nIcon=other"))]);
        let app = apps(&[&dir], &[], "C").remove(0);
        assert_eq!((app.name.as_str(), app.icon.as_str()), ("App", ""));
    }

    #[test]
    fn subfolder_id() {
        let dir = tree(&[("kde/foo.desktop", &entry(""))]);
        assert_eq!(names(&[&dir], &[], "C"), ["kde-foo.desktop"]);
    }

    #[test]
    fn broken_entries_are_skipped() {
        let dir = tree(&[
            ("good.desktop", &entry("")),
            ("nameless.desktop", "[Desktop Entry]\nType=Application\n"),
            ("huge.desktop", &entry(&"#".repeat(5 << 20))),
            ("junk.desktop", "not a desktop file"),
        ]);
        put(&dir.path().join("binary.desktop"), b"[Desktop Entry]\nType=Application\nName=\xff\n");
        fs::create_dir(dir.path().join("folder.desktop")).unwrap();
        symlink("loop.desktop", dir.path().join("loop.desktop")).unwrap();
        symlink(".", dir.path().join("again")).unwrap();
        symlink("..", dir.path().join("folder.desktop/up")).unwrap();
        assert_eq!(names(&[&dir], &[], "C"), ["good.desktop"]);
    }

    #[test]
    fn a_broken_file_does_not_hide_a_good_one() {
        let first = tree(&[("a.desktop", "garbage")]);
        let second = tree(&[("a.desktop", &entry(""))]);
        assert_eq!(names(&[&first, &second], &[], "C"), ["a.desktop"]);
    }

    #[test]
    fn stamp_follows_app_folders() {
        let dir = tree(&[("kde/a.desktop", "")]);
        let dirs = [dir.path().to_owned(), dir.path().join("missing")];
        let before = stamp_in(&dirs);
        assert_eq!(before.len(), 3);
        assert_eq!(before[2], None);
        std::thread::sleep(Duration::from_millis(50));
        put(&dir.path().join("kde/b.desktop"), b"");
        assert_ne!(stamp_in(&dirs), before);
    }

    #[test]
    fn open_runs_the_launcher_detached_and_reaps_it() {
        let dir = tempdir().unwrap();
        let program = dir.path().join("fake-gio");
        let out = dir.path().join("out");
        let script = format!(
            "#!/bin/sh\nread -r _ _ _ _ group _ < /proc/$$/stat\n\
             echo \"$1|$2|$$|$group|$(readlink /proc/$$/fd/0)\" > '{0}.tmp'\nmv '{0}.tmp' '{0}'\n",
            out.display()
        );
        put(&program, script.as_bytes());
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let target = Path::new("/tmp/a b; $(false).desktop");
        // Another test forking while the script was still open for writing makes it "busy".
        let start = || {
            let mut command = Command::new(&program);
            command.arg("launch").arg(target);
            command
        };
        while let Err(error) = launch(vec![start()]) {
            assert_eq!(error.kind(), io::ErrorKind::ExecutableFileBusy, "{error}");
        }
        let wait_for = |done: &dyn Fn() -> bool| {
            for _ in 0..500 {
                if done() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("timed out");
        };
        wait_for(&|| out.exists());
        let report = fs::read_to_string(&out).unwrap();
        let fields: Vec<&str> = report.trim().split('|').collect();
        assert_eq!(fields[..2], ["launch", target.to_str().unwrap()]);
        assert_eq!(fields[2], fields[3], "leads its own process group");
        assert_eq!(fields[4], "/dev/null");
        // A zombie keeps its /proc entry until it is waited for.
        wait_for(&|| !Path::new("/proc").join(fields[2]).exists());
        fs::remove_file(&out).unwrap();
        launch(vec![Command::new("true"), start()]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!out.exists(), "the first way worked");
        launch(vec![Command::new("false"), start()]).unwrap();
        wait_for(&|| out.exists());
    }

    fn theme(inherits: &str, dirs: &[(&str, u32, &str)]) -> String {
        let list: Vec<&str> = dirs.iter().map(|dir| dir.0).collect();
        let mut text = format!("[Icon Theme]\nInherits={inherits}\nDirectories={}\n", list.join(","));
        for (dir, size, kind) in dirs {
            text += &format!("[{dir}]\nSize={size}\nType={kind}\n");
        }
        text
    }

    fn icon_at(root: &TempDir, name: &str, theme: &str) -> Option<String> {
        let found = icon_in(name, theme, &[root.path().to_owned()])?;
        Some(found.strip_prefix(root.path()).unwrap().display().to_string())
    }

    #[test]
    fn icon_absolute_path() {
        let dir = tree(&[("a.png", ""), ("a.svg", ""), ("a.xpm", "")]);
        let icon = |file: &str| icon_in(dir.path().join(file).to_str().unwrap(), "t", &[]);
        assert_eq!(icon("a.png"), Some(dir.path().join("a.png")));
        assert_eq!(icon("a.svg"), Some(dir.path().join("a.svg")));
        assert_eq!(icon("a.xpm"), None);
        assert_eq!(icon("missing.png"), None);
    }

    #[test]
    fn icon_theme_then_parents_then_hicolor_then_pixmaps() {
        let one = [("apps", 64, "Fixed")];
        let root = tree(&[
            ("mine/index.theme", &theme("parent", &one)),
            ("parent/index.theme", &theme("mine", &one)),
            ("hicolor/index.theme", &theme("", &one)),
            ("mine/apps/a.png", ""),
            ("parent/apps/a.png", ""),
            ("parent/apps/b.png", ""),
            ("hicolor/apps/b.png", ""),
            ("hicolor/apps/c.png", ""),
            ("c.png", ""),
            ("d.svg", ""),
            ("e.xpm", ""),
        ]);
        let icon = |name| icon_at(&root, name, "mine");
        assert_eq!(icon("a").unwrap(), "mine/apps/a.png");
        assert_eq!(icon("b").unwrap(), "parent/apps/b.png");
        assert_eq!(icon("c").unwrap(), "hicolor/apps/c.png");
        assert_eq!(icon("d").unwrap(), "d.svg");
        assert_eq!(icon("d.svg").unwrap(), "d.svg");
        assert_eq!(icon("e"), None);
        assert_eq!(icon(""), None);
    }

    #[test]
    fn icon_prefers_scalable_or_nearest_64_from_above() {
        let dirs = [
            ("s32", 32, "Fixed"),
            ("s48", 48, "Threshold"),
            ("s256", 256, "Fixed"),
            ("s96", 96, "Fixed"),
            ("any", 16, "Scalable"),
        ];
        let root = tree(&[
            ("t/index.theme", &theme("", &dirs)),
            ("t/s32/a.png", ""),
            ("t/s96/a.png", ""),
            ("t/any/a.svg", ""),
            ("t/s32/b.png", ""),
            ("t/s256/b.png", ""),
            ("t/s96/b.png", ""),
            ("t/s32/c.png", ""),
            ("t/s48/c.png", ""),
        ]);
        let icon = |name| icon_at(&root, name, "t").unwrap();
        assert_eq!(icon("a"), "t/any/a.svg");
        assert_eq!(icon("b"), "t/s96/b.png");
        assert_eq!(icon("c"), "t/s48/c.png");
    }

    #[test]
    fn icon_names_cannot_leave_the_theme() {
        let outer = tree(&[("secret.png", ""), ("out/index.theme", &theme("", &[("..", 64, "Fixed")]))]);
        put(
            &outer.path().join("icons/t/index.theme"),
            theme("../../out", &[("../..", 64, "Fixed")]).as_bytes(),
        );
        let roots = [outer.path().join("icons")];
        assert_eq!(icon_in("../../etc/passwd", "t", &roots), None);
        assert_eq!(icon_in("../secret", "t", &roots), None);
        assert_eq!(icon_in("secret", "t", &roots), None);
        assert_eq!(icon_in("secret", "../out", &roots), None);
    }
}
