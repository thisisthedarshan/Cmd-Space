//! Whether something blurs the background behind our window.

use std::{collections::HashMap, path::Path, time::Duration};

use zbus::{blocking::connection::Builder, zvariant::OwnedValue};

use super::{gsettings, strings};
use crate::platform::Glass;

const EXTENSION: &str = "blur-my-shell@aunetx";
const SCHEMA: &str = "org.gnome.shell.extensions.blur-my-shell.applications";
/// Our window class in lower case and our title, which the extension's lists are matched against.
const CLASS: &str = "cmdspace";
const TITLE: &str = "Cmd+Space";

pub fn current() -> Glass {
    blur_my_shell().unwrap_or(Glass::Solid)
}

pub fn high_contrast() -> bool {
    gsettings(&["get", "org.gnome.desktop.a11y.interface", "high-contrast"], &[])
        .is_ok_and(|value| value == "true")
}

fn blur_my_shell() -> Option<Glass> {
    let bus = Builder::session().ok()?.method_timeout(Duration::from_secs(1)).build().ok()?;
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
    Some(decide(
        active,
        get("blur")? == "true",
        get("enable-all")? == "true",
        &strings(&get("whitelist")?),
        &strings(&get("blacklist")?),
        get("corner-radius")?.parse().ok()?,
    ))
}

/// The extension's own rules for which windows it blurs.
fn decide(
    active: bool,
    blur: bool,
    enable_all: bool,
    whitelist: &[String],
    blacklist: &[String],
    radius: f32,
) -> Glass {
    let ours = |entry: &String| match entry.strip_prefix("title:") {
        Some(pattern) => matches(pattern, TITLE),
        None => matches(entry, CLASS),
    };
    let listed = if enable_all { !blacklist.iter().any(ours) } else { whitelist.iter().any(ours) };
    if active && blur && listed {
        Glass::Live { radius }
    } else {
        Glass::Solid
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

    const LIVE: Glass = Glass::Live { radius: 15.0 };

    fn list(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|&e| e.to_owned()).collect()
    }

    #[test]
    fn every_combination() {
        for bits in 0..32 {
            let [active, blur, all, white, black] = [1, 2, 4, 8, 16].map(|bit| bits & bit != 0);
            let entry = |on: bool| list(if on { &["cmdspace"] } else { &["Plank"] });
            let live = active && blur && if all { !black } else { white };
            assert_eq!(
                decide(active, blur, all, &entry(white), &entry(black), 15.0),
                if live { LIVE } else { Glass::Solid },
                "{bits:05b}"
            );
        }
    }

    #[test]
    fn patterns_match_class_or_title_without_case() {
        let listed = |entry: &str| decide(true, true, false, &list(&[entry]), &[], 15.0) == LIVE;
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
        assert_eq!(decide(true, true, true, &[], &blocked, 15.0), Glass::Solid);
    }
}
