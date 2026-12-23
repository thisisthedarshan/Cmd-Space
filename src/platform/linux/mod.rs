pub mod apps;
pub mod autostart;
pub mod channel;
pub mod glass;
pub mod hotkey;
pub mod window;

use rustix::process::{setrlimit, Resource, Rlimit};
use std::{
    env,
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::Command,
};

/// Starts this same version again, even after an upgrade has replaced the file.
pub fn this_program() -> PathBuf {
    "/proc/self/exe".into()
}

/// The path that will still start this program later, for the hotkey and the login entry.
pub fn installed_program() -> io::Result<String> {
    let exe = env::current_exe()?.into_os_string().into_string().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(lasting(&exe, |name| env::var(name).ok()))
}

fn lasting(exe: &str, var: impl Fn(&str) -> Option<String>) -> String {
    // Other programs we were started from can leave these behind, so they must match where we are.
    let inside = |name: &str| var(name).is_some_and(|dir| !dir.is_empty() && Path::new(exe).starts_with(dir));
    if inside("APPDIR") {
        // An AppImage runs from a folder that is new each time.
        if let Some(image) = var("APPIMAGE") {
            return image;
        }
    }
    if inside("SNAP") {
        // The real path has the snap's revision in it.
        return "/snap/bin/cmdspace".into();
    }
    // Linux adds this when an upgrade replaced the program while it runs.
    exe.strip_suffix(" (deleted)").unwrap_or(exe).into()
}

/// Lets the system end this process when it takes too much memory or processor time.
pub fn limit_this_process() -> io::Result<()> {
    let limit = |what, most| setrlimit(what, Rlimit { current: Some(most), maximum: Some(most) });
    // With 1, unlike 0, no crash report is written. Refused where the limit is 0 already, which is fine.
    let _ = limit(Resource::Core, 1);
    // The largest icon we accept needs about 56 MB.
    limit(Resource::As, 256 << 20)?;
    Ok(limit(Resource::Cpu, 1)?)
}

/// Runs the `gsettings` program and returns what it printed, or its error message.
/// `env` lets tests point it at throwaway settings.
fn gsettings<S: AsRef<OsStr>>(args: &[S], env: &[(String, String)]) -> Result<String, String> {
    let output = Command::new("gsettings")
        .args(args)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .output()
        .map_err(|error| format!("could not run gsettings: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// Every quoted string in a value printed by `gsettings`: `['a', "b'c"]` gives `a` and `b'c`.
fn strings(value: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = value.chars();
    while let Some(quote) = chars.by_ref().find(|c| matches!(c, '\'' | '"')) {
        let mut text = String::new();
        while let Some(c) = chars.next().filter(|c| *c != quote) {
            if c != '\\' {
                text.push(c);
                continue;
            }
            let digits = match chars.next() {
                Some('u') => 4,
                Some('U') => 8,
                Some('n') => {
                    text.push('\n');
                    continue;
                }
                Some('t') => {
                    text.push('\t');
                    continue;
                }
                Some(other) => {
                    text.push(other);
                    continue;
                }
                None => break,
            };
            let code: String = chars.by_ref().take(digits).collect();
            text.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
        }
        found.push(text);
    }
    found
}

/// Writes a string the way `gsettings set` reads it.
fn quote(text: &str) -> String {
    let escaped = text.replace('\\', r"\\").replace('\'', r"\'").replace('\n', r"\n");
    format!("'{escaped}'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_path_outlives_updates_and_restarts() {
        let vars = |name: &str| match name {
            "APPDIR" => Some("/tmp/.mount_cmdABC".to_owned()),
            "APPIMAGE" => Some("/home/me/Cmd Space.AppImage".to_owned()),
            "SNAP" => Some("/snap/cmdspace/7".to_owned()),
            _ => None,
        };
        assert_eq!(lasting("/usr/bin/cmdspace", vars), "/usr/bin/cmdspace");
        assert_eq!(lasting("/usr/bin/cmdspace (deleted)", vars), "/usr/bin/cmdspace");
        assert_eq!(lasting("/tmp/.mount_cmdABC/usr/bin/cmdspace", vars), "/home/me/Cmd Space.AppImage");
        assert_eq!(lasting("/snap/cmdspace/7/bin/cmdspace", vars), "/snap/bin/cmdspace");
    }

    #[test]
    fn reads_quoted_strings() {
        assert_eq!(strings("@as []"), [""; 0]);
        assert_eq!(strings("['<Super>space', 'XF86Keyboard']"), ["<Super>space", "XF86Keyboard"]);
        assert_eq!(
            strings(r#"["it's", 'a "b", \\ c', 'd\'e', 'x\ty', '\u00e9']"#),
            ["it's", r#"a "b", \ c"#, "d'e", "x\ty", "é"]
        );
        assert_eq!(strings("'unfinished"), ["unfinished"]);
        assert_eq!(strings(r"'\uzzzz'"), [""]);
    }

    #[test]
    fn real_gsettings_reads_back_what_we_quote() {
        let dir = tempfile::tempdir().unwrap();
        let env = [
            ("XDG_CONFIG_HOME".to_owned(), dir.path().display().to_string()),
            ("GSETTINGS_BACKEND".to_owned(), "keyfile".to_owned()),
        ];
        let awkward = r#"it's "odd", \ and é"#;
        let key = ["org.gnome.desktop.wm.keybindings", "switch-input-source"];
        gsettings(&["set", key[0], key[1], &format!("[{}]", quote(awkward))], &env).unwrap();
        assert_eq!(strings(&gsettings(&["get", key[0], key[1]], &env).unwrap()), [awkward]);
        assert!(gsettings(&["get", "no.such.schema", "key"], &env).is_err());
    }
}
