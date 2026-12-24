//! The deaf-microphone check (see `doctor::deaf`).

use audiocore::live_tier::Heard;
use doctor::check::Verdict;
use doctor::deaf::deaf_check;

fn heard(source: &str, delivered_s: f64, speech_s: f64) -> Heard {
    Heard {
        source: source.to_owned(),
        delivered_s,
        speech_s,
    }
}

/// Measured: four mics, the same minutes, one room.
fn measured() -> Vec<Heard> {
    vec![
        heard("usb", 300.0, 54.2 * 5.0),
        heard("iphone11", 300.0, 53.8 * 5.0),
        heard("oneplus6t", 300.0, 43.3 * 5.0),
        heard("pixel5", 300.0, 0.0),
    ]
}

#[test]
fn the_one_mic_hearing_nothing_while_three_hear_a_conversation_is_named() {
    let check = deaf_check(&measured());

    assert_eq!(check.verdict, Verdict::Warn);
    assert!(
        check.observed.contains("pixel5"),
        "the deaf source must be named: {}",
        check.observed
    );
    for peer in ["usb", "iphone11", "oneplus6t"] {
        assert!(
            !check.observed.contains(peer),
            "{peer} heard speech and must not be accused: {}",
            check.observed
        );
    }
}

#[test]
fn a_quiet_house_is_not_a_broken_microphone() {
    let quiet = vec![
        heard("usb", 300.0, 0.0),
        heard("iphone11", 300.0, 0.0),
        heard("oneplus6t", 300.0, 0.0),
        heard("pixel5", 300.0, 0.0),
    ];

    let check = deaf_check(&quiet);

    assert_eq!(
        check.verdict,
        Verdict::Skip,
        "silence everywhere is an absence of evidence, not a fault"
    );
}

/// A switched-off mic is absent from the list.
#[test]
fn a_source_that_delivered_nothing_is_not_accused_of_deafness() {
    let check = deaf_check(&[
        heard("usb", 300.0, 54.2 * 5.0),
        heard("iphone11", 300.0, 53.8 * 5.0),
        heard("oneplus6t", 300.0, 43.3 * 5.0),
    ]);

    assert_eq!(check.verdict, Verdict::Pass);
    assert!(!check.observed.contains("pixel9"));
}

/// With one peer, either could be the odd one out.
#[test]
fn one_peer_hearing_speech_is_not_enough_to_accuse_another() {
    let check = deaf_check(&[heard("usb", 300.0, 54.2 * 5.0), heard("pixel5", 300.0, 0.0)]);

    assert_eq!(check.verdict, Verdict::Skip);
}

/// A door closing, heard by two mics.
#[test]
fn a_trace_of_sound_in_the_peers_is_not_a_conversation() {
    let check = deaf_check(&[
        heard("usb", 300.0, 1.0),
        heard("iphone11", 300.0, 1.5),
        heard("oneplus6t", 300.0, 0.5),
        heard("pixel5", 300.0, 0.0),
    ]);

    assert_eq!(check.verdict, Verdict::Skip);
}

/// As when the Mac loses its microphone permission.
#[test]
fn the_macs_own_mic_going_silent_is_caught_the_same_way() {
    let check = deaf_check(&[
        heard("usb", 360.0, 0.0),
        heard("iphone11", 360.0, 50.0 * 6.0),
        heard("oneplus6t", 360.0, 44.0 * 6.0),
        heard("pixel5", 360.0, 47.0 * 6.0),
    ]);

    assert_eq!(check.verdict, Verdict::Warn);
    assert!(check.observed.contains("usb"), "{}", check.observed);
}

#[test]
fn the_label_is_stable_whichever_mic_is_deaf() {
    let a = deaf_check(&measured());
    let b = deaf_check(&[
        heard("usb", 300.0, 0.0),
        heard("iphone11", 300.0, 53.8 * 5.0),
        heard("oneplus6t", 300.0, 43.3 * 5.0),
        heard("pixel5", 300.0, 47.0 * 5.0),
    ]);

    assert_eq!(a.label, b.label);
    assert_eq!(a.verdict, Verdict::Warn);
    assert_eq!(b.verdict, Verdict::Warn);
}

/// Measured over one segment: one segment is enough to judge.
#[test]
fn the_real_2026_09_10_measurement_names_pixel5() {
    let heard = vec![
        // Phones close segments at 59.993 s; a round 60 here would hide a
        // floor set at exactly 60.
        heard("iphone11", 59.993, 25.3),
        heard("oneplus6t", 59.993, 22.8),
        heard("pixel9", 59.993, 21.8),
        heard("usb", 60.0, 20.9),
        heard("pixel5", 59.993, 0.0),
    ];

    let check = deaf_check(&heard);

    assert_eq!(check.verdict, Verdict::Warn, "{}", check.observed);
    assert!(check.observed.contains("pixel5"), "{}", check.observed);
    for peer in ["usb", "iphone11", "oneplus6t", "pixel9"] {
        assert!(!check.observed.contains(peer), "{}", check.observed);
    }
}

#[test]
fn half_a_segment_is_still_too_little_to_judge() {
    let check = deaf_check(&[
        heard("iphone11", 30.0, 12.0),
        heard("oneplus6t", 30.0, 11.0),
        heard("usb", 30.0, 10.0),
        heard("pixel5", 30.0, 0.0),
    ]);

    assert_eq!(check.verdict, Verdict::Skip, "{}", check.observed);
}

#[test]
fn a_fleet_that_could_not_be_asked_skips_saying_why() {
    let check = doctor::deaf::deaf_check_from(&Err("cannot reach the fleet (timeout)".to_owned()));
    assert_eq!(check.verdict, Verdict::Skip);
    assert!(
        check.observed.contains("cannot reach the fleet"),
        "{}",
        check.observed
    );
    assert_eq!(check.label, deaf_check(&measured()).label);
}
