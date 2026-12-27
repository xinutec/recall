//! The record's own faults: a failed request, a minute shown twice, speech with
//! no transcript, a model that stopped.

use audiocore::job::Kind;
use audiocore::record_health::{
    Doubled, DoubledMinute, Fault, Faults, RecordHealth, Untranscribed, Waiting,
};
use chrono::{DateTime, Utc};
use doctor::check::Verdict;
use doctor::record::record_checks;

fn at(raw: &str) -> DateTime<Utc> {
    raw.parse().expect("an instant")
}

const NOW: &str = "2026-12-10T21:00:00Z";

fn verdicts(health: &Result<RecordHealth, String>) -> Vec<(String, Verdict, String)> {
    record_checks(health, at(NOW))
        .into_iter()
        .map(|c| (c.label, c.verdict, c.observed))
        .collect()
}

#[test]
fn a_clean_record_passes_all() {
    let got = verdicts(&Ok(RecordHealth::default()));

    assert!(got.iter().all(|(_, v, _)| *v == Verdict::Pass), "{got:?}");
    assert_eq!(got.len(), 4);
}

#[test]
fn one_failed_save_fails_and_names_the_route_the_error_and_the_time() {
    let health = RecordHealth {
        faults: Faults {
            count: 1,
            last: Some(Fault {
                utc: "2026-09-28T15:25:53Z".to_owned(),
                what: "correct".to_owned(),
                error: "database is locked".to_owned(),
            }),
        },
        ..RecordHealth::default()
    };

    let got = verdicts(&Ok(health));

    let (_, verdict, observed) = &got[0];
    assert_eq!(*verdict, Verdict::Fail);
    for part in ["correct", "database is locked", "2026-09-28T15:25:53Z"] {
        assert!(observed.contains(part), "{observed}");
    }
    assert_eq!(got[1].1, Verdict::Pass);
}

#[test]
fn a_minute_shown_twice_fails_and_names_the_mic() {
    let health = RecordHealth {
        doubled: Doubled {
            count: 3,
            last: Some(DoubledMinute {
                source: "pixel5".to_owned(),
                start_utc: "2026-09-28T13:16:15+00:00".to_owned(),
            }),
        },
        ..RecordHealth::default()
    };

    let got = verdicts(&Ok(health));

    let (_, verdict, observed) = &got[1];
    assert_eq!(*verdict, Verdict::Fail);
    assert!(
        observed.contains("3 minute") && observed.contains("pixel5"),
        "{observed}"
    );
}

fn speech(source: &str, start: &str, received: &str) -> Untranscribed {
    Untranscribed {
        source: transcript::SourceId::parse(source).expect("a source"),
        start_utc: at(start),
        received_utc: at(received),
    }
}

/// A call no microphone's transcript covers, five hours on: the queue gave its
/// clips up in an outage, and nothing said so.
#[test]
fn speech_without_a_transcript_for_hours_fails_and_names_the_oldest() {
    let health = RecordHealth {
        untranscribed: vec![
            speech("usb", "2026-12-10T16:23:54Z", "2026-12-10T16:25:00Z"),
            speech("geb", "2026-12-10T17:00:00Z", "2026-12-10T17:01:00Z"),
        ],
        ..RecordHealth::default()
    };

    let (_, verdict, observed) = &verdicts(&Ok(health))[2];

    assert_eq!(*verdict, Verdict::Fail);
    assert!(
        observed.contains("2 clip") && observed.contains("usb at 2026-12-10T16:23:54"),
        "{observed}"
    );
}

/// Recorded this morning, delivered a minute ago: a phone back in reach.
#[test]
fn speech_that_only_just_arrived_is_given_its_time() {
    let health = RecordHealth {
        untranscribed: vec![speech(
            "phone",
            "2026-12-10T08:00:00Z",
            "2026-12-10T20:59:00Z",
        )],
        ..RecordHealth::default()
    };

    assert_eq!(verdicts(&Ok(health))[2].1, Verdict::Pass);
}

#[test]
fn a_models_work_waiting_a_day_fails_and_names_the_model() {
    let waiting = |kind, oldest: &str| Waiting {
        kind,
        count: 7,
        oldest_utc: at(oldest),
    };
    let stuck = RecordHealth {
        waiting: vec![
            waiting(Kind::TranscribeSegment, "2026-12-10T20:00:00Z"),
            waiting(Kind::DiarizeSegment, "2026-12-09T09:00:00Z"),
        ],
        ..RecordHealth::default()
    };
    let busy = RecordHealth {
        waiting: vec![waiting(Kind::TranscribeSegment, "2026-12-10T14:00:00Z")],
        ..RecordHealth::default()
    };

    let (_, verdict, observed) = &verdicts(&Ok(stuck))[3];
    assert_eq!(*verdict, Verdict::Fail);
    assert!(
        observed.contains("diarize-segment") && observed.contains("36 h"),
        "{observed}"
    );
    assert_eq!(verdicts(&Ok(busy))[3].1, Verdict::Pass);
}

#[test]
fn an_unreachable_fleet_skips_all_saying_why() {
    let got = verdicts(&Err("cannot reach the fleet (timeout)".to_owned()));

    assert!(
        got.iter()
            .all(|(_, v, o)| *v == Verdict::Skip && o.contains("timeout")),
        "{got:?}"
    );
}

#[test]
fn the_labels_stay_the_same_whatever_the_counts() {
    let clean = record_checks(&Ok(RecordHealth::default()), at(NOW));
    let broken = record_checks(&Err("x".to_owned()), at(NOW));

    let labels = |c: &[doctor::check::Check]| c.iter().map(|c| c.label.clone()).collect::<Vec<_>>();
    assert_eq!(labels(&clean), labels(&broken));
}
