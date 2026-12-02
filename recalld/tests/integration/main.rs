//! Every recalld integration test as one binary, so recalld links once. A new
//! test file needs its `mod` here.
//!
//! `include_str!` is relative to the source file (`../fixtures/...`);
//! `Path::new` resolves against the working directory.
#![expect(
    clippy::disallowed_methods,
    reason = "tests seed and read rows with SQL of their own; the ban is for the daemon"
)]

mod audio;
mod capture;
mod clips;
mod conversations;
mod devices;
mod edit_log;
mod enrol;
mod fixture;
mod forget;
mod http;
mod identify_parity;
mod ingest;
mod labels;
mod labels_write;
mod live_tier;
mod meaning_schema;
mod owners;
mod passes;
mod queue;
mod reads;
mod record_health;
mod registrar;
mod reports;
mod results;
mod retranscribe;
mod script;
mod separation;
mod sessions;
mod sources;
mod spa;
mod speaking_rate;
mod speech;
mod sql;
mod sync;
mod sync_reads;
mod tags;
mod tokens;
mod upload;
mod verify;
mod view;
mod webauth;
mod work;

/// A test's instant as the typed stamp the writers take.
pub fn stamp(raw: &str) -> audiocore::instant::Stamp {
    audiocore::instant::Stamp::parse(raw).expect("an instant")
}
