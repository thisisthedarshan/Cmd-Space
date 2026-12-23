//! Starting at login.

use std::{env, fs, io, io::Write, path::Path};

use crate::config;

pub fn set(on: bool) -> io::Result<()> {
    let config = config::config_dir();
    let base = config.parent().ok_or(io::ErrorKind::NotFound)?;
    let program = env::current_exe()?;
    // Linux adds this to the name once an upgrade has replaced the running program.
    let program = program.to_str().ok_or(io::ErrorKind::InvalidData)?;
    let program = program.strip_suffix(" (deleted)").unwrap_or(program);
    set_at(&base.join("autostart/cmdspace.desktop"), Path::new(program), on)
}

fn set_at(entry: &Path, program: &Path, on: bool) -> io::Result<()> {
    if !on {
        return match fs::remove_file(entry) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let program = program.to_str().filter(|p| !p.contains('\n')).ok_or(io::ErrorKind::InvalidData)?;
    let text = format!("[Desktop Entry]\nType=Application\nName=Cmd+Space\nExec={}\n", exec_value(program));
    fs::create_dir_all(entry.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    // Written beside it and swapped in, so a full disk never leaves a cut-off entry.
    let temporary = entry.with_extension("new");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, entry)
}

/// One argument of an `Exec` line, escaped as the Desktop Entry Specification asks: first for
/// the quotes, then every backslash again because the whole value is a string.
/// shortcut: GLib will not start a program whose path has `%`, nor systemd one with `%` or `\`,
/// however it is written; only a different install path fixes that.
fn exec_value(program: &str) -> String {
    let mut quoted = String::from('"');
    for c in program.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.push('\\'),
            '%' => quoted.push('%'),
            _ => {}
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted.replace('\\', r"\\")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, process::Command, thread, time::Duration};

    #[test]
    fn autostart_on_writes_entry_off_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("autostart/cmdspace.desktop");
        set_at(&entry, Path::new("/usr/bin/cmdspace"), false).unwrap();
        set_at(&entry, Path::new("/usr/bin/cmdspace"), true).unwrap();
        assert_eq!(
            fs::read_to_string(&entry).unwrap(),
            "[Desktop Entry]\nType=Application\nName=Cmd+Space\nExec=\"/usr/bin/cmdspace\"\n"
        );
        set_at(&entry, Path::new("/usr/bin/cmdspace"), false).unwrap();
        assert!(!entry.exists());
        set_at(&entry, Path::new("/usr/bin/cmdspace"), false).unwrap();
    }

    #[test]
    fn failed_write_keeps_the_old_entry() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("cmdspace.desktop");
        fs::write(&entry, "old").unwrap();
        // A folder in the way of the temporary file makes the write fail.
        fs::create_dir(dir.path().join("cmdspace.new")).unwrap();
        assert!(set_at(&entry, Path::new("/usr/bin/cmdspace"), true).is_err());
        assert_eq!(fs::read_to_string(&entry).unwrap(), "old");
    }

    #[test]
    fn exec_path_is_quoted_and_escaped() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("cmdspace.desktop");
        set_at(&entry, Path::new(r#"/my apps/a"$`\%"#), true).unwrap();
        let text = fs::read_to_string(&entry).unwrap();
        assert!(text.contains(r#"Exec="/my apps/a\\"\\$\\`\\\\%%""#), "{text}");
    }

    /// GLib is what GNOME reads the entry with, so let it run one for an awkward path.
    #[test]
    fn glib_runs_the_quoted_path() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(r#"my apps $HOME "q" `x` \"#);
        let marker = dir.path().join("ran");
        fs::write(&program, "#!/bin/sh\necho \"$#\" > \"$(dirname \"$0\")/ran\"\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let entry = dir.path().join("cmdspace.desktop");
        set_at(&entry, &program, true).unwrap();
        let status = Command::new("gio").arg("launch").arg(&entry).status().unwrap();
        assert!(status.success());
        for _ in 0..100 {
            if fs::read_to_string(&marker).is_ok_and(|text| !text.is_empty()) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(fs::read_to_string(&marker).unwrap(), "0\n");
    }
}
