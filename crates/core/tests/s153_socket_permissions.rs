//! S-153: the socket file is mode 0600 after the bind, whatever the
//! umask, and two daemons starting at once cannot both bind: exactly one
//! gets the listener, the rest learn from the ping that a service is
//! already running. The winner serves its first pings inside the test,
//! like the fake service of `single_instance.rs`, so the losers conclude
//! within one ping round.

#![cfg(unix)]

use kawaro_core::ipc::{Request, Response};
use kawaro_core::transport::{Bound, Endpoint, Listener};
use proptest::prelude::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

/// Sets the process umask to 0 and restores the old one on drop, so a
/// panicked test cannot leave a wide umask behind.
struct UmaskGuard(u32);

fn umask_000() -> UmaskGuard {
    UmaskGuard(std::os::unix::fs::umask(0o000))
}

impl Drop for UmaskGuard {
    fn drop(&mut self) {
        std::os::unix::fs::umask(self.0);
    }
}

/// The permission bits of a file.
fn mode(socket: &Path) -> u32 {
    std::fs::metadata(socket).unwrap().permissions().mode() & 0o777
}

#[test]
fn s153_the_socket_file_is_mode_0600_under_umask_000() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("kawaro.sock");
    let endpoint = Endpoint::from_path(socket.clone());
    let _umask = umask_000();
    let Bound::Listening(listener) = Listener::bind(&endpoint).unwrap() else {
        panic!("nothing else listens in the temporary directory");
    };
    assert_eq!(
        mode(&socket),
        0o600,
        "SECURITY.md: the socket is readable by the user alone, whatever the umask"
    );
    let cleanup = listener.cleanup();
    drop(listener);
    drop(cleanup);
    assert!(!socket.exists(), "the cleanup removes the socket file");
}

/// Answers `ping` on `listener` until the test process ends, so binders
/// that lost the race learn `AlreadyRunning` from the ping.
fn serve_pings(listener: Listener) {
    std::thread::spawn(move || {
        while let Ok(mut stream) = listener.accept() {
            let mut line = String::new();
            let Ok(clone) = stream.try_clone() else {
                continue;
            };
            if BufReader::new(clone).read_line(&mut line).is_err() {
                continue;
            }
            if serde_json::from_str::<Request>(&line).ok() == Some(Request::Ping) {
                let ok = serde_json::to_string(&Response::Ok).unwrap();
                let _ = writeln!(stream, "{ok}");
            }
        }
    });
}

#[test]
fn s153_racing_binds_yield_exactly_one_listener() {
    for round in 0..5 {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = Endpoint::from_path(dir.path().join("kawaro.sock"));
        let (tx, rx) = mpsc::channel();
        for _ in 0..8 {
            let endpoint = endpoint.clone();
            let tx = tx.clone();
            std::thread::spawn(move || {
                tx.send(Listener::bind(&endpoint)).unwrap();
            });
        }
        drop(tx);
        let mut listening = 0;
        let mut already_running = 0;
        for _ in 0..8 {
            match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                Bound::Listening(listener) => {
                    listening += 1;
                    serve_pings(listener);
                }
                Bound::AlreadyRunning => already_running += 1,
            }
        }
        assert_eq!(
            listening, 1,
            "round {round}: exactly one starter may win the bind"
        );
        assert_eq!(
            already_running, 7,
            "round {round}: every loser must learn that a service runs"
        );
    }
}

/// Socket names with odd characters: spaces, quotes, dollar signs,
/// Arabic, accented letters. No slash and no dot-only component, so the
/// path stays inside the temporary directory.
fn odd_name() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        proptest::sample::select(vec![
            'a', 'Z', '7', '-', '_', ' ', '"', '\'', '$', '(', ')', '=', ',', '~', 'é', 'ك',
        ]),
        1..24,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn s153_prop_odd_endpoint_paths_bind_with_user_only_mode(name in odd_name()) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join(&name);
        let endpoint = Endpoint::from_path(socket.clone());
        let _umask = umask_000();
        let Bound::Listening(listener) = Listener::bind(&endpoint).unwrap() else {
            panic!("a fresh endpoint must bind: {name:?}");
        };
        assert_eq!(mode(&socket), 0o600, "socket {name:?} must be user only");
        drop(listener);
    }
}
