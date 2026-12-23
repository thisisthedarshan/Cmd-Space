//! How `cmdspace toggle` reaches the copy that is already running.

use std::{
    env,
    fs::{self, File, Permissions},
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

const COMMANDS: [&str; 3] = ["show", "toggle", "settings"];
const MAX_LEN: usize = 16;
const TAKEN: &[u8] = b"ok";
/// How long `send` waits for the whole exchange.
const SEND_LIMIT: Duration = Duration::from_secs(1);
/// How long a client may stay silent before the next one is served.
const READ_LIMIT: Duration = Duration::from_millis(200);

/// True if a running copy took the command.
pub fn send(command: &str) -> bool {
    socket_path().is_ok_and(|path| send_to(&path, command))
}

/// Calls `on` for each command, from a background thread.
/// Fails with `AddrInUse` while another copy is listening.
pub fn listen(on: impl Fn(String) + Send + 'static) -> io::Result<()> {
    listen_at(&socket_path()?, on)
}

/// No fallback to `/tmp`: only the runtime directory is private to the user.
fn socket_path() -> io::Result<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("cmdspace.sock"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))
}

/// The exchange runs on its own thread because connecting to a Unix socket has no timeout:
/// a stuck copy with a full queue would hang us. False can also mean no answer within
/// `SEND_LIMIT`, in which case the command may still run later.
fn send_to(path: &Path, command: &str) -> bool {
    let (path, command) = (path.to_owned(), command.to_owned());
    let (done, taken) = mpsc::channel();
    thread::spawn(move || done.send(exchange(&path, &command).unwrap_or(false)));
    taken.recv_timeout(SEND_LIMIT).unwrap_or(false)
}

fn exchange(path: &Path, command: &str) -> io::Result<bool> {
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(command.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply)?;
    Ok(reply == TAKEN)
}

fn listen_at(path: &Path, on: impl Fn(String) + Send + 'static) -> io::Result<()> {
    // Whoever holds the lock owns the socket, so a live copy's socket is never removed.
    // The kernel drops the lock when its owner dies, however it dies.
    let lock = File::options().write(true).create(true).truncate(false).open(path.with_extension("lock"))?;
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => io::ErrorKind::AddrInUse.into(),
        fs::TryLockError::Error(error) => error,
    })?;
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    thread::spawn(move || {
        let _held = lock;
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    // A client that gave up or sent nonsense is not our problem.
                    let _ = serve(stream, &on);
                }
                // Out of file handles, say: wait instead of spinning.
                Err(_) => thread::sleep(READ_LIMIT),
            }
        }
    });
    Ok(())
}

fn serve(mut stream: UnixStream, on: &impl Fn(String)) -> io::Result<()> {
    // shortcut: the limit is per read, so a trickling client can hold us for up to 17 of them;
    // only the user's own programs can reach the socket, bound the whole message if that changes.
    stream.set_read_timeout(Some(READ_LIMIT))?;
    let mut message = String::new();
    (&stream).take(MAX_LEN as u64 + 1).read_to_string(&mut message)?;
    if message.len() <= MAX_LEN && COMMANDS.contains(&message.as_str()) {
        on(message);
        stream.write_all(TAKEN)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::Receiver, time::Instant};

    fn socket() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cmdspace.sock");
        (dir, path)
    }

    fn start(path: &Path) -> io::Result<Receiver<String>> {
        let (sender, receiver) = mpsc::channel();
        listen_at(path, move |command| sender.send(command).unwrap())?;
        Ok(receiver)
    }

    fn next(received: &Receiver<String>) -> String {
        received.recv_timeout(Duration::from_secs(1)).unwrap()
    }

    #[test]
    fn command_arrives() {
        let (_dir, path) = socket();
        let received = start(&path).unwrap();
        for command in COMMANDS {
            assert!(send_to(&path, command));
            assert_eq!(next(&received), command);
        }
    }

    #[test]
    fn send_without_listener_is_false() {
        let (_dir, path) = socket();
        assert!(!send_to(&path, "toggle"));
    }

    #[test]
    fn hung_listener_does_not_hang_send() {
        let (_dir, path) = socket();
        let _never_accepts = UnixListener::bind(&path).unwrap();
        let started = Instant::now();
        assert!(!send_to(&path, "toggle"));
        assert!(started.elapsed() < SEND_LIMIT * 2);
    }

    #[test]
    fn leftover_socket_is_replaced() {
        let (_dir, path) = socket();
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let received = start(&path).unwrap();
        assert!(send_to(&path, "show"));
        assert_eq!(next(&received), "show");
    }

    #[test]
    fn second_listener_is_refused_while_first_lives() {
        let (_dir, path) = socket();
        let received = start(&path).unwrap();
        assert_eq!(start(&path).unwrap_err().kind(), io::ErrorKind::AddrInUse);
        assert!(send_to(&path, "toggle"));
        assert_eq!(next(&received), "toggle");
    }

    #[test]
    fn simultaneous_starts_give_one_listener() {
        let (_dir, path) = socket();
        let started: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                thread::spawn(move || start(&path).ok())
            })
            .collect();
        let winners: Vec<_> = started.into_iter().filter_map(|t| t.join().unwrap()).collect();
        assert_eq!(winners.len(), 1);
        assert!(send_to(&path, "toggle"));
        assert_eq!(next(&winners[0]), "toggle");
    }

    #[test]
    fn socket_is_private() {
        let (_dir, path) = socket();
        start(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn unknown_and_long_messages_are_ignored() {
        let (_dir, path) = socket();
        let received = start(&path).unwrap();
        let long = "toggle".repeat(1000);
        for command in ["", "quit", "toggle\n", "settingssettings1", &long] {
            assert!(!send_to(&path, command), "{command:?}");
        }
        assert!(send_to(&path, "show"));
        assert_eq!(next(&received), "show");
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn silent_client_does_not_block_others() {
        let (_dir, path) = socket();
        let received = start(&path).unwrap();
        let _silent = UnixStream::connect(&path).unwrap();
        let started = Instant::now();
        assert!(send_to(&path, "toggle"));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(next(&received), "toggle");
    }
}
