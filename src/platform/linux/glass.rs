//! Whether something blurs the background behind our window.

use std::{collections::HashMap, path::Path, sync::mpsc, thread, time::Duration};

use zbus::{blocking::connection::Builder, zvariant::OwnedValue};

use super::{gsettings, strings};
use crate::platform::Glass;

const EXTENSION: &str = "blur-my-shell@aunetx";
const SCHEMA: &str = "org.gnome.shell.extensions.blur-my-shell.applications";
/// Our window class in lower case and our title, which the extension's lists are matched against.
const CLASS: &str = "cmdspace";
const TITLE: &str = "Cmd+Space";
/// How long a question to the desktop may take.
const LIMIT: Duration = Duration::from_secs(1);

pub fn current() -> Glass {
    within_limit(blur_my_shell).flatten().unwrap_or(Glass::Solid)
}

pub fn high_contrast() -> bool {
    within_limit(|| {
        gsettings(&["get", "org.gnome.desktop.a11y.interface", "high-contrast"], &[])
            .is_ok_and(|value| value == "true")
    })
    .unwrap_or(false)
}

/// Gives up on a stuck desktop: neither `gsettings` nor connecting to D-Bus has a time limit.
fn within_limit<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, result) = mpsc::channel();
    thread::spawn(move || done.send(job()));
    result.recv_timeout(LIMIT).ok()
}

fn blur_my_shell() -> Option<Glass> {
    let bus = Builder::session().ok()?.method_timeout(LIMIT).build().ok()?;
    let reply = bus
        .call_method(
            Some("org.gnome.Shell"),
            "/org/gnome/Shell",
            Some("org.gnome.Shell.Extensions"),
            "GetExtensionInfo",
            &EXTENSION,
        )
        .ok()?;
    // An extension that is not installed gives an empty map.
    let mut info: HashMap<String, OwnedValue> = reply.body().deserialize().ok()?;
    let active = f64::try_from(info.remove("state")?).ok()? == 1.0;
    if !active {
        return None;
    }
    let schemas = Path::new(&String::try_from(info.remove("path")?).ok()?).join("schemas");
    // A system package may install the schema with the system's own instead.
    let mut base = Vec::new();
    if schemas.is_dir() {
        base = vec!["--schemadir".into(), schemas.into_os_string()];
    }
    let get = |key: &str| {
        let mut args = base.clone();
        args.extend(["get", SCHEMA, key].map(Into::into));
        gsettings(&args, &[]).ok()
    };
    let settings = Settings {
        active,
        blur: get("blur")? == "true",
        enable_all: get("enable-all")? == "true",
        whitelist: strings(&get("whitelist")?),
        blacklist: strings(&get("blacklist")?),
        dynamic_opacity: get("dynamic-opacity")? == "true",
        opacity: get("opacity")?.parse().ok()?,
        radius: get("corner-radius")?.parse().ok()?,
    };
    Some(settings.glass())
}

/// What the extension is set to do with application windows.
struct Settings {
    active: bool,
    blur: bool,
    enable_all: bool,
    whitelist: Vec<String>,
    blacklist: Vec<String>,
    dynamic_opacity: bool,
    opacity: i32,
    radius: f32,
}

impl Settings {
    /// Live only if our window is blurred by the extension's own rules and stays that way
    /// while focused (`dynamic-opacity` removes the blur then), with our colours not faded
    /// (`opacity` below 255 thins the tint and text below readable contrast).
    fn glass(&self) -> Glass {
        let ours = |entry: &String| match entry.strip_prefix("title:") {
            Some(pattern) => matches(pattern, TITLE),
            None => matches(entry, CLASS),
        };
        let listed =
            if self.enable_all { !self.blacklist.iter().any(ours) } else { self.whitelist.iter().any(ours) };
        if self.active && self.blur && listed && !self.dynamic_opacity && self.opacity == 255 {
            Glass::Live { radius: self.radius }
        } else {
            Glass::Solid
        }
    }
}

/// Wildcard match without case: `*` is any run of characters, `?` is any one.
fn matches(pattern: &str, text: &str) -> bool {
    let text: Vec<char> = text.to_lowercase().chars().collect();
    // reach[n]: the pattern so far can cover the first n characters.
    let mut reach = vec![false; text.len() + 1];
    reach[0] = true;
    for p in pattern.to_lowercase().chars() {
        if p == '*' {
            for n in 1..reach.len() {
                reach[n] |= reach[n - 1];
            }
        } else {
            for n in (1..reach.len()).rev() {
                reach[n] = reach[n - 1] && (p == '?' || p == text[n - 1]);
            }
            reach[0] = false;
        }
    }
    reach[text.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const LIVE: Glass = Glass::Live { radius: 15.0 };

    fn list(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|&e| e.to_owned()).collect()
    }

    /// Settings under which our window is blurred.
    fn blurred() -> Settings {
        Settings {
            active: true,
            blur: true,
            enable_all: false,
            whitelist: list(&["cmdspace"]),
            blacklist: Vec::new(),
            dynamic_opacity: false,
            opacity: 255,
            radius: 15.0,
        }
    }

    #[test]
    fn every_combination() {
        for bits in 0..128 {
            let [active, blur, enable_all, white, black, dynamic_opacity, opaque] =
                [1, 2, 4, 8, 16, 32, 64].map(|bit| bits & bit != 0);
            let entry = |on: bool| list(if on { &["cmdspace"] } else { &["Plank"] });
            let settings = Settings {
                active,
                blur,
                enable_all,
                whitelist: entry(white),
                blacklist: entry(black),
                dynamic_opacity,
                opacity: if opaque { 255 } else { 254 },
                radius: 15.0,
            };
            let listed = if enable_all { !black } else { white };
            let live = active && blur && listed && !dynamic_opacity && opaque;
            assert_eq!(settings.glass(), if live { LIVE } else { Glass::Solid }, "{bits:07b}");
        }
    }

    #[test]
    fn slow_check_is_abandoned() {
        let started = Instant::now();
        assert_eq!(within_limit(|| thread::sleep(LIMIT * 3)), None);
        assert!(started.elapsed() < LIMIT * 2);
        assert_eq!(within_limit(|| 7), Some(7));
    }

    #[test]
    fn patterns_match_class_or_title_without_case() {
        let listed = |entry: &str| Settings { whitelist: list(&[entry]), ..blurred() }.glass() == LIVE;
        for entry in [
            "cmdspace",
            "CmdSpace",
            "cmd*",
            "*SPACE",
            "c?dspace",
            "*",
            "*d*a*",
            "cmdspace*",
            "title:Cmd+Space",
            "title:cmd+space",
            "title:Cmd*",
            "title:???+Space",
        ] {
            assert!(listed(entry), "{entry}");
        }
        for entry in [
            "",
            "cmd",
            "space",
            "cmdspace?",
            "c?space",
            "cmd.pace",
            "Cmd+Space",
            "title:cmdspace",
            "title:",
            "Title:Cmd+Space",
        ] {
            assert!(!listed(entry), "{entry}");
        }
        let blocked = list(&["Plank", "title:*space"]);
        let settings = Settings { enable_all: true, blacklist: blocked, ..blurred() };
        assert_eq!(settings.glass(), Glass::Solid);
    }
}
