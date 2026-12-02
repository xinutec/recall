//! A recalld that accepts and then says nothing must not hold the runner: one
//! unanswered lease stops every transcription behind it.

use runner::client::Client;
use std::time::{Duration, Instant};

#[test]
fn a_lease_from_a_server_that_never_answers_fails_rather_than_waits() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    // Accepted, read from by nobody, answered never.
    let held = std::thread::spawn(move || listener.accept().map(|(socket, _)| socket));
    let client = Client::with_read_timeout(&base, "any", Duration::from_secs(1));

    let started = Instant::now();
    let leased = client.lease(&[audiocore::job::Kind::TranscribeSegment]);

    assert!(leased.is_err(), "a silent server is an error: {leased:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    drop(held.join());
}
