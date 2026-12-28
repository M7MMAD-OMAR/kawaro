//! S-152: the IPC request limits, driven through the real accept loop
//! ([`super::serve`]) on a temporary endpoint, the way the S-120 test
//! drives `handle`. The client side is `kawaro_core::transport::Stream`,
//! the only socket access daemon sources may use (S-040a AC5), so a
//! client cannot half-close its end: inputs without a newline are
//! covered by the over-cap arm of the property, which the daemon answers
//! without waiting for a line end.

use super::{Shared, serve};
use crate::state::State;
use kawaro_core::config::Config;
use kawaro_core::ipc::Response;
use kawaro_core::queue::Queue;
use kawaro_core::transport::{Bound, Endpoint, Listener, Stream};
use proptest::prelude::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The handler cap, [`super::MAX_HANDLERS`]. Hardcoded so these tests
/// compile and run red on the unfixed code; the busy assertions below
/// fail the moment the constant and this number drift apart.
const HANDLERS: usize = 16;

/// How many probe connections the cap test opens beyond the held slots,
/// for 200 simultaneous connections in all.
const PROBES: usize = 200 - HANDLERS;

/// The one daemon under test: the real accept loop on a temporary
/// endpoint.
struct Daemon {
    endpoint: Endpoint,
    serve: std::thread::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

fn spawn_daemon() -> Daemon {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("kawaro.sock");
    let endpoint = Endpoint::from_path(socket);
    let Bound::Listening(listener) = Listener::bind(&endpoint).unwrap() else {
        panic!("nothing else listens in the temporary directory");
    };
    let state: Shared = Arc::new(std::sync::Mutex::new(State::new(Config::default(), &[])));
    let (tx, _rx) = mpsc::channel();
    let queue = Arc::new(Queue::new(kawaro_engines::all(), 1, tx));
    let serve = std::thread::spawn(move || serve(listener, state, queue));
    Daemon {
        endpoint,
        serve,
        _dir: dir,
    }
}

/// A client on the daemon socket, with a read deadline so a daemon that
/// never answers fails the test instead of hanging it.
fn connect(endpoint: &Endpoint) -> Stream {
    let client = Stream::connect(endpoint).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client
}

/// Writes one request line. A refusal may close the socket before the
/// write; the reply read decides the case either way.
fn send_line(client: &mut Stream, line: &[u8]) {
    let _ = client.write_all(line);
    let _ = client.write_all(b"\n");
}

/// Reads one reply line and parses it as a `Response`; a hang or a close
/// without a reply fails the test.
fn reply(client: &mut Stream) -> Response {
    let mut line = String::new();
    let read = BufReader::new(client).read_line(&mut line);
    let read = read.unwrap_or_else(|e| panic!("no reply within the deadline: {e}"));
    assert!(read > 0, "the daemon closed the connection without a reply");
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("the reply is no Response: {e}: {line}"))
}

/// One fresh ping; the reply decides.
fn ping(endpoint: &Endpoint) -> Response {
    let mut client = connect(endpoint);
    send_line(&mut client, br#"{"cmd":"ping"}"#);
    reply(&mut client)
}

#[test]
fn s152_a_two_mebibyte_line_is_refused_and_the_next_request_is_served() {
    let daemon = spawn_daemon();
    let mut client = connect(&daemon.endpoint);
    client.write_all(&vec![b'x'; 2 * 1024 * 1024]).unwrap();
    client.write_all(b"\n").unwrap();
    match reply(&mut client) {
        Response::Error { message } => {
            assert!(
                message.contains("1 MiB"),
                "the refusal must name the cap: {message}"
            );
        }
        other => panic!("a 2 MiB line must be refused, got {other:?}"),
    }
    // The daemon keeps serving the next request.
    assert_eq!(ping(&daemon.endpoint), Response::Ok);
}

#[test]
fn s152_an_oversized_line_without_a_newline_is_refused_at_once() {
    let daemon = spawn_daemon();
    let mut client = connect(&daemon.endpoint);
    client.write_all(&vec![b'x'; 1024 * 1024 + 1]).unwrap();
    // No newline and no close: the cap alone must end the read at once,
    // not wait for a line end that never comes.
    match reply(&mut client) {
        Response::Error { message } => {
            assert!(
                message.contains("1 MiB"),
                "the refusal must name the cap: {message}"
            );
        }
        other => panic!("an over-cap line must be refused, got {other:?}"),
    }
}

#[test]
fn s152_a_line_of_exactly_one_mebibyte_is_not_refused_as_over_the_cap() {
    let daemon = spawn_daemon();
    let mut client = connect(&daemon.endpoint);
    client.write_all(&vec![b'x'; 1024 * 1024]).unwrap();
    client.write_all(b"\n").unwrap();
    match reply(&mut client) {
        Response::Error { message } => {
            assert!(
                !message.contains("MiB"),
                "a line of exactly the cap is not over it: {message}"
            );
        }
        other => panic!("1 MiB of junk parses no request, got {other:?}"),
    }
}

#[test]
fn s152_two_hundred_connections_resolve_within_the_handler_cap() {
    let daemon = spawn_daemon();
    // HANDLERS silent connections hold every handler slot.
    let mut held = Vec::new();
    for _ in 0..HANDLERS {
        held.push(connect(&daemon.endpoint));
    }
    // A probe must be refused busy at once, without waiting for a slot.
    let started = Instant::now();
    match ping(&daemon.endpoint) {
        Response::Error { message } => {
            assert!(
                message.contains("busy"),
                "the refusal must say busy: {message}"
            );
        }
        Response::Ok => panic!("a connection beyond the handler cap must get the busy reply"),
        other => panic!("unexpected reply: {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the busy reply took {:?}, it must come at once",
        started.elapsed()
    );
    // PROBES further connections open while the slots are held, for 200
    // simultaneous connections in all. Every one of them resolves at once
    // with the busy reply: none hangs, none gets a handler.
    let mut probes = Vec::new();
    for _ in 0..PROBES {
        probes.push(connect(&daemon.endpoint));
    }
    for (i, probe) in probes.iter_mut().enumerate() {
        send_line(probe, br#"{"cmd":"ping"}"#);
        match reply(probe) {
            Response::Error { message } => {
                assert!(
                    message.contains("busy"),
                    "probe {i} must say busy: {message}"
                );
            }
            other => panic!("probe {i} beyond the cap must be busy, got {other:?}"),
        }
    }
    // Closing the silent clients frees their slots for the next request.
    drop(held);
    let started = Instant::now();
    loop {
        if ping(&daemon.endpoint) == Response::Ok {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the handler slots never came free"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn s152_a_silent_connection_is_dropped_after_the_timeout_and_its_slot_freed() {
    let daemon = spawn_daemon();
    // HANDLERS silent connections hold every handler slot.
    let mut silent = Vec::new();
    for _ in 0..HANDLERS {
        silent.push(connect(&daemon.endpoint));
    }
    // Wait until the slots are really held: a probe says busy.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let mut probe = connect(&daemon.endpoint);
        send_line(&mut probe, br#"{"cmd":"ping"}"#);
        match reply(&mut probe) {
            Response::Error { message } => {
                assert!(
                    message.contains("busy"),
                    "a held slot must refuse with busy: {message}"
                );
                break;
            }
            Response::Ok => {
                assert!(
                    Instant::now() < deadline,
                    "the silent clients never took the handler slots"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            other => panic!("unexpected reply: {other:?}"),
        }
    }
    // The daemon drops a silent client after the read timeout: no reply,
    // just the close.
    let mut buf = [0u8; 8];
    match silent[0].read(&mut buf) {
        Ok(0) => {}
        Ok(n) => panic!("the daemon sent {n} bytes to a silent client"),
        Err(e) => panic!("the silent client was never dropped: {e}"),
    }
    // Its slot is free afterwards: the next ping is served.
    let started = Instant::now();
    loop {
        if ping(&daemon.endpoint) == Response::Ok {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the slot of the dropped client never came free"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The byte sequences of the property: junk with a newline (broken UTF-8
/// and NUL bytes included), one real request, and one line over the cap
/// without a newline, which the daemon answers without any line end.
fn arb_request() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
    let junk = proptest::collection::vec(any::<u8>(), 0..64);
    prop_oneof![
        junk.prop_map(|mut bytes| {
            bytes.push(b'\n');
            bytes
        }),
        Just({
            let mut bytes = vec![0u8; 32];
            bytes.push(b'\n');
            bytes
        }),
        Just(vec![0xff, 0xfe, 0x80, b'\n']),
        Just(vec![b'x'; 1024 * 1024 + 2]),
        // The one real request ends its line, as every client does; a line
        // without its end is waited for until the read timeout. Not a raw
        // string: there `\n` would be two characters.
        Just(b"{\"cmd\":\"ping\"}\n".to_vec()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]
    #[test]
    fn s152_prop_random_request_bytes_get_one_reply_and_never_panic(bytes in arb_request()) {
        static DAEMON: OnceLock<Daemon> = OnceLock::new();
        let daemon = DAEMON.get_or_init(spawn_daemon);
        let mut client = connect(&daemon.endpoint);
        let _ = client.write_all(&bytes);
        let mut line = String::new();
        let read = BufReader::new(client).read_line(&mut line);
        match read {
            Ok(n) if n > 0 => {}
            other => panic!("no reply line for {} bytes: {other:?}", bytes.len()),
        }
        serde_json::from_str::<Response>(&line)
            .unwrap_or_else(|e| panic!("the reply is no typed response: {e}: {line}"));
        assert!(
            !daemon.serve.is_finished(),
            "the daemon loop died on {:?}",
            String::from_utf8_lossy(&bytes)
        );
    }
}
