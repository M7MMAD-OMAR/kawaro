//! The Unix socket transport.

use super::{Bound, Cleanup};
use crate::ipc::{Request, Response};
use std::fmt;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{Duration, Instant};

/// How long `bind` waits for a running service to answer `ping`.
const PING_TIMEOUT: Duration = Duration::from_millis(500);

/// How long `bind` waits for a claimant to answer `ping` before it
/// concludes `AlreadyRunning` (S-153 AC3): the claimant serves within
/// milliseconds of its bind, so a few ping rounds are generous. Only a
/// claimant that never serves burns the whole wait.
const CLAIM_WAIT: Duration = Duration::from_millis(5000);

/// A claim file older than this belongs to a holder that died before its
/// listen or before its cleanup (S-153 AC3). The claim lives from the
/// ping check to the listen, microseconds in a normal start, so three
/// seconds are a wide margin.
const STALE_CLAIM: Duration = Duration::from_secs(3);

/// The pause between the ping checks while a claim is waited out.
const CLAIM_TICK: Duration = Duration::from_millis(50);

/// Where the service listens: a socket path.
#[derive(Clone, Debug)]
pub struct Endpoint(PathBuf);

impl Endpoint {
    pub fn from_path(path: impl Into<PathBuf>) -> Endpoint {
        Endpoint(path.into())
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.display())
    }
}

/// The endpoint of this user's service.
pub fn endpoint() -> Endpoint {
    Endpoint(crate::ipc::socket_path())
}

/// Checks the directory that holds the socket, before the socket is used.
///
/// The directory must be a real directory (a symlink is never followed),
/// owned by this user, and writable by neither the group nor the others.
/// Another user can then neither take the socket nor read what is written
/// to it (S-151).
fn check_socket_dir(socket: &Path) -> io::Result<()> {
    let dir = socket.parent().ok_or_else(|| {
        io::Error::new(
            ErrorKind::InvalidInput,
            "the socket path has no directory to check",
        )
    })?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} is not a directory", dir.display()),
        ));
    }
    let uid = crate::ipc::current_uid().ok_or_else(|| {
        io::Error::new(
            ErrorKind::PermissionDenied,
            "the user id of this process is unknown, the socket directory cannot be checked",
        )
    })?;
    if meta.uid() != uid {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            format!(
                "{} belongs to user {}, not to user {}",
                dir.display(),
                meta.uid(),
                uid
            ),
        ));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            format!(
                "{} is writable by the group or by the others",
                dir.display()
            ),
        ));
    }
    Ok(())
}

pub struct Listener {
    listener: UnixListener,
    path: PathBuf,
    /// The bind claim, held from the ping check until the cleanup, so no
    /// later starter can pass the check and remove a fresh socket
    /// (S-153 AC3).
    _claim: Claim,
}

impl Listener {
    /// Listens on `e`, unless a service there answers `ping` within 500 ms.
    /// Any other socket file there is stale: it is removed and bound. The
    /// ping check, the removal and the bind run under an exclusive claim
    /// file next to the socket (S-153 AC3), so two daemons starting at
    /// once cannot both pass the check and both bind: one claim wins, the
    /// others wait for the winner's ping.
    pub fn bind(e: &Endpoint) -> io::Result<Bound> {
        check_socket_dir(&e.0)?;
        let lock = lock_path(&e.0);
        let deadline = Instant::now() + CLAIM_WAIT;
        loop {
            if answers_ping(e) {
                return Ok(Bound::AlreadyRunning);
            }
            match Claim::take(lock.clone()) {
                Ok(claim) => {
                    // The claim serialises the check, the removal and the
                    // bind against every other starter.
                    if answers_ping(e) {
                        drop(claim);
                        return Ok(Bound::AlreadyRunning);
                    }
                    let _ = std::fs::remove_file(&e.0);
                    let listener = UnixListener::bind(&e.0)?;
                    // The mode of a fresh socket follows the umask; user
                    // only is set here, so it holds under umask 000 too
                    // (S-153 AC1, SECURITY.md).
                    std::fs::set_permissions(&e.0, std::fs::Permissions::from_mode(0o600))?;
                    return Ok(Bound::Listening(Listener {
                        listener,
                        path: e.0.clone(),
                        _claim: claim,
                    }));
                }
                Err(_) if claim_is_fresh(&lock) => {
                    // Another starter holds the claim and answers the ping
                    // as soon as it serves.
                    if Instant::now() >= deadline {
                        return Ok(Bound::AlreadyRunning);
                    }
                    std::thread::sleep(CLAIM_TICK);
                }
                Err(taken) => {
                    // No live service, and the claim is older than any
                    // start: its holder died. Take it over; the exclusive
                    // create serialises the take-over itself.
                    let _ = std::fs::remove_file(&lock);
                    if Instant::now() >= deadline {
                        return Err(taken);
                    }
                    std::thread::sleep(CLAIM_TICK);
                }
            }
        }
    }

    /// Accepts one connection. A peer whose user id is not ours gets no
    /// service: the connection is closed unread with one note on stderr
    /// (S-153 AC2). The socket itself is user only, so this is the second
    /// line of defence, for a socket whose mode was widened after the
    /// bind.
    pub fn accept(&self) -> io::Result<Stream> {
        let (stream, _) = self.listener.accept()?;
        if !same_user(peer_uid(&stream), crate::ipc::current_uid()) {
            drop(stream);
            FOREIGN_PEER.call_once(|| {
                eprintln!("kawaro: refused an IPC connection from another user");
            });
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "the peer runs as another user",
            ));
        }
        Ok(Stream(stream))
    }

    /// Removes the socket file and the bind claim when the returned value
    /// is dropped (S-028b AC7, S-153 AC3).
    pub fn cleanup(&self) -> Cleanup {
        Cleanup(vec![self.path.clone(), lock_path(&self.path)])
    }
}

/// Noted once, however many foreign connections arrive.
static FOREIGN_PEER: Once = Once::new();

/// The claim file of a socket: the socket path with `.lock`, in the same
/// private directory the checks already cover.
fn lock_path(socket: &Path) -> PathBuf {
    let mut path = socket.as_os_str().to_os_string();
    path.push(".lock");
    PathBuf::from(path)
}

/// True while a claim may still be on its way to the listen: its file is
/// younger than [`STALE_CLAIM`].
fn claim_is_fresh(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < STALE_CLAIM)
}

/// The exclusive claim that serialises a bind (S-153 AC3): the file is
/// created with `create_new`, so exactly one starter holds it, and it
/// carries a token, so the drop removes only the claim this process made,
/// never one a take-over already replaced.
struct Claim {
    path: PathBuf,
    token: String,
}

impl Claim {
    fn take(path: PathBuf) -> io::Result<Claim> {
        let token = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or_default()
        );
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(token.as_bytes())?;
        Ok(Claim { path, token })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if std::fs::read_to_string(&self.path).is_ok_and(|read| read == self.token) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// True when a connection may be served: the peer's user id and ours must
/// both be known and equal (S-153 AC2). An unknown id on either side
/// fails closed.
fn same_user(peer: Option<u32>, ours: Option<u32>) -> bool {
    peer.is_some() && peer == ours
}

/// The user id of the process at the other end of a connected socket:
/// the socket handed over by accept was created during the peer's
/// connect, so its owner is the peer. The fd is only looked at through a
/// borrowed `File` view and never closed here; `None` fails closed.
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::unix::io::{AsRawFd, FromRawFd};
    // SAFETY: the fd is owned by `stream`, which outlives this call, and
    // the view is never dropped as a `File`, so it is never closed.
    let view = std::mem::ManuallyDrop::new(unsafe {
        std::fs::File::from_raw_fd(stream.as_raw_fd())
    });
    view.metadata().ok().map(|meta| meta.uid())
}

fn answers_ping(e: &Endpoint) -> bool {
    let Ok(mut s) = UnixStream::connect(&e.0) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(PING_TIMEOUT));
    let line = serde_json::to_string(&Request::Ping).unwrap_or_default();
    if writeln!(s, "{line}").is_err() {
        return false;
    }
    let mut reply = String::new();
    if BufReader::new(s).read_line(&mut reply).is_err() {
        return false;
    }
    serde_json::from_str::<Response>(&reply).ok() == Some(Response::Ok)
}

pub struct Stream(UnixStream);

impl Stream {
    pub fn connect(e: &Endpoint) -> io::Result<Stream> {
        check_socket_dir(&e.0)?;
        UnixStream::connect(&e.0).map(Stream)
    }

    /// A read past `timeout` fails with `ErrorKind::TimedOut`.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }

    pub fn try_clone(&self) -> io::Result<Stream> {
        self.0.try_clone().map(Stream)
    }

    /// The service's process id, checked on Windows only.
    pub fn server_pid(&self) -> Option<u32> {
        None
    }
}

/// A socket read timeout is `WouldBlock` on Linux; callers see `TimedOut`
/// on every platform.
fn timed_out(e: io::Error) -> io::Error {
    if e.kind() == ErrorKind::WouldBlock {
        io::Error::new(ErrorKind::TimedOut, e)
    } else {
        e
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(timed_out)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod s153_uid_tests;
