//! Conversation and moment folding.

use audiocore::instant::Stamp;
use chrono::{DateTime, Utc};
use recalld::conversations::{
    DEFAULT_GAP_SECONDS, Turn, cluster_moments, fold, segment_conversations, shown_speaker,
};
use recalld::line::{AudioSegmentId, LineId};
use recalld::reads::Attribution;
use transcript::{Instant, Name, SourceId, Span};

fn at(seconds: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_780_000_000 + seconds, 0).expect("in range")
}

/// From `start` to `end`, in milliseconds after `at(0)`.
fn millis(start: i64, end: i64) -> Span {
    let base = at(0).timestamp_micros();
    let instant = |ms: i64| Instant::from_micros(base + ms * 1_000).expect("in range");
    Span::new(instant(start), instant(end)).expect("in order")
}

/// A turn with everything the folds ignore left empty.
fn turn(id: i64, start: i64, end: i64, source: &str) -> Turn {
    Turn {
        id: LineId::from_stored(id),
        span: millis(start * 1_000, end * 1_000),
        speaker: None,
        source_id: Some(SourceId::parse(source).expect("source id")),
        asr_confidence: None,
        audio_segment_id: None,
        words: Vec::new(),
    }
}

/// The same turn, from a named clip of its mic.
fn from_clip(mut t: Turn, clip: i64) -> Turn {
    t.audio_segment_id = Some(AudioSegmentId::from_stored(clip));
    t
}

/// Every moment's shown lines, in order.
fn shown(moments: &[recalld::conversations::Moment]) -> Vec<usize> {
    moments.iter().map(|m| m.primary).collect()
}

/// Every moment's other versions, sorted.
fn versions(moments: &[recalld::conversations::Moment]) -> Vec<usize> {
    let mut all: Vec<usize> = moments
        .iter()
        .flat_map(|m| m.alternates.iter().copied())
        .collect();
    all.sort_unstable();
    all
}

fn scored(mut t: Turn, confidence: f64) -> Turn {
    t.asr_confidence = Some(confidence);
    t
}

fn guess(name: &str, score: f64) -> Attribution {
    Attribution::Guessed {
        name: Name::new(name).expect("a name"),
        score,
    }
}

fn guessed(mut t: Turn, name: &str, score: f64) -> Turn {
    t.speaker = Some(guess(name, score));
    t
}

#[test]
fn a_silence_longer_than_the_gap_starts_a_new_conversation() {
    let turns = vec![
        turn(1, 0, 10, "usb"),
        turn(2, 20, 30, "usb"),
        // 400s of silence: past the 300s default.
        turn(3, 430, 440, "usb"),
    ];

    let groups = segment_conversations(&turns, DEFAULT_GAP_SECONDS);

    assert_eq!(groups, vec![vec![0, 1], vec![2]]);
}

#[test]
fn the_silence_is_measured_from_the_furthest_end_not_the_previous_turn() {
    // A long turn covers a short one from another mic; measuring from the short
    // one's end would invent a silence.
    let turns = vec![
        turn(1, 0, 500, "usb"),   // runs long
        turn(2, 10, 20, "pixel"), // ends early, inside the first
        turn(3, 600, 610, "usb"), // 100s after the real end: no break
    ];

    let groups = segment_conversations(&turns, DEFAULT_GAP_SECONDS);

    assert_eq!(groups, vec![vec![0, 1, 2]], "one conversation, not two");
}

#[test]
fn a_gap_exactly_on_the_threshold_does_not_break() {
    // Strictly greater than.
    let turns = vec![turn(1, 0, 10, "usb"), turn(2, 310, 320, "usb")];

    assert_eq!(segment_conversations(&turns, 300.0), vec![vec![0, 1]]);
    assert_eq!(
        segment_conversations(&turns, 299.9),
        vec![vec![0], vec![1]],
        "just under the gap, it breaks"
    );
}

#[test]
fn one_utterance_heard_by_three_mics_folds_into_one_moment() {
    let turns = vec![
        scored(turn(1, 0, 10, "usb"), 0.9),
        scored(turn(2, 1, 11, "pixel"), 0.4),
        scored(turn(3, 2, 9, "oneplus"), 0.3),
        // A separate utterance, no overlap.
        scored(turn(4, 60, 70, "usb"), 0.8),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(moments.len(), 2, "two utterances, not four turns");
    assert_eq!(moments[0].primary, 0, "the clearest mic is the spine");
    assert_eq!(moments[0].alternates, vec![1, 2]);
    assert_eq!(moments[1].primary, 3);
}

#[test]
fn each_shown_sentence_is_a_moment_with_the_other_mics_versions_of_it() {
    // A call is one stretch of overlapping speech; its sentences are still
    // compared one by one, not against the whole call.
    let turns = vec![
        scored(turn(1, 0, 5, "usb"), 0.9),
        scored(turn(2, 1, 6, "pixel"), 0.4),
        scored(turn(3, 5, 10, "usb"), 0.9),
        scored(turn(4, 6, 11, "pixel"), 0.4),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(moments.len(), 2);
    assert_eq!(
        (moments[0].primary, moments[0].alternates.clone()),
        (0, vec![1])
    );
    assert_eq!(
        (moments[1].primary, moments[1].alternates.clone()),
        (2, vec![3])
    );
}

#[test]
fn a_version_goes_with_the_sentence_it_overlaps_most() {
    // Phone clocks lag a few seconds, so another mic's line straddles two of
    // the shown ones; it is shown with one of them, never twice.
    let turns = vec![
        scored(turn(1, 0, 5, "usb"), 0.9),
        scored(turn(2, 3, 9, "pixel"), 0.4),
        scored(turn(3, 5, 10, "usb"), 0.9),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(moments[0].alternates, Vec::<usize>::new());
    assert_eq!(
        moments[1].alternates,
        vec![1],
        "4 s with the second, 2 with the first"
    );
}

#[test]
fn speech_the_shown_mic_missed_is_still_shown_once() {
    // pixel links the stretch; geb alone heard 12-16, after usb's lines end.
    let turns = vec![
        scored(turn(1, 0, 8, "usb"), 0.9),
        scored(turn(2, 6, 13, "pixel"), 0.3),
        scored(turn(3, 12, 16, "geb"), 0.8),
        scored(turn(4, 12, 16, "pixel"), 0.3),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(
        shown(&moments),
        vec![0, 2],
        "usb's line, then geb's, the clearer of the two"
    );
    assert_eq!(moments[1].alternates, vec![3]);
}

#[test]
fn the_spine_is_the_mic_that_heard_best_not_the_one_that_said_most() {
    // Two middling lines do not outweigh one better one, or a mic that splits
    // more would win on volume.
    let turns = vec![
        scored(turn(1, 0, 10, "usb"), 0.55),
        scored(turn(2, 0, 4, "pixel"), 0.3),
        scored(turn(3, 4, 10, "pixel"), 0.3),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(moments[0].primary, 0, "0.55 beats 0.3");
    assert_eq!(moments[0].alternates, vec![1, 2]);
}

#[test]
fn on_equal_quality_the_finer_speaker_split_wins() {
    let turns = vec![
        scored(turn(1, 0, 10, "usb"), 0.5),
        scored(turn(2, 0, 4, "pixel"), 0.5),
        scored(turn(3, 4, 10, "pixel"), 0.5),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(shown(&moments), vec![1, 2]);
}

#[test]
fn a_mic_that_heard_only_part_of_the_moment_is_not_the_spine() {
    // geb is clearer but caught five seconds of thirty; showing it would drop
    // the rest of what was said.
    let turns = vec![
        scored(turn(1, 0, 30, "usb"), 0.6),
        scored(turn(2, 0, 5, "geb"), 0.9),
    ];
    let group = vec![0, 1];

    let moments = cluster_moments(&turns, &group);

    assert_eq!(moments[0].primary, 0);
}

#[test]
fn a_mics_second_copy_of_the_same_minute_is_set_aside() {
    // A phone's minute arrives twice, both transcribed: one copy is shown, the
    // other is an alternate.
    let turns = vec![
        from_clip(scored(turn(1, 0, 10, "usb"), 0.5), 20),
        from_clip(scored(turn(2, 0, 5, "pixel"), 0.8), 10),
        from_clip(scored(turn(3, 1, 5, "pixel"), 0.9), 11),
        from_clip(scored(turn(4, 5, 10, "pixel"), 0.8), 10),
        from_clip(scored(turn(5, 5, 10, "pixel"), 0.9), 11),
    ];
    let group: Vec<usize> = (0..turns.len()).collect();

    let moments = cluster_moments(&turns, &group);

    assert_eq!(shown(&moments), vec![2, 4], "the better copy");
    assert_eq!(versions(&moments), vec![0, 1, 3]);
}

#[test]
fn a_mics_next_minute_is_not_mistaken_for_a_copy() {
    let turns = vec![
        from_clip(scored(turn(1, 0, 60, "usb"), 0.8), 10),
        from_clip(scored(turn(2, 59, 120, "usb"), 0.7), 11),
    ];
    let group = vec![0, 1];

    let moments = cluster_moments(&turns, &group);

    assert_eq!(shown(&moments), vec![0, 1]);
}

#[test]
fn a_tied_spine_goes_to_the_first_source_seen_not_the_last() {
    // On a full tie the first microphone is shown (`max_by_key` would keep the
    // last).
    let turns = vec![
        scored(turn(1, 0, 10, "usb"), 0.5),
        scored(turn(2, 1, 11, "pixel"), 0.5),
    ];
    let group = vec![0, 1];

    let moments = cluster_moments(&turns, &group);

    assert_eq!(
        moments[0].primary, 0,
        "usb appeared first, so usb is the spine"
    );
}

#[test]
fn a_missing_guess_is_filled_from_the_most_confident_overlapping_mic() {
    let turns = vec![
        turn(1, 0, 10, "usb"),                           // spine, no guess of its own
        guessed(turn(2, 1, 9, "pixel"), "Alex", 0.3),    // overlaps
        guessed(turn(3, 2, 8, "oneplus"), "Sam", 0.7),   // overlaps, stronger
        guessed(turn(4, 50, 60, "pixel"), "Robin", 0.9), // no overlap: ignored
    ];

    let chosen = shown_speaker(&turns, 0, &[1, 2, 3]);

    assert_eq!(
        chosen,
        Some(guess("Sam", 0.7)),
        "the strongest co-located guess, and not the non-overlapping one"
    );
}

#[test]
fn an_existing_guess_is_strengthened_by_agreement_but_never_flipped() {
    // Phone clocks lag a few seconds, so overlap is weak evidence of the same
    // speaker: an agreeing mic may raise the score, a disagreeing one does not
    // rename the person.
    let turns = vec![
        guessed(turn(1, 0, 10, "usb"), "Alex", 0.4),
        guessed(turn(2, 1, 9, "pixel"), "Alex", 0.8), // agrees, stronger
        guessed(turn(3, 2, 8, "oneplus"), "Sam", 0.95), // disagrees, strongest
    ];

    let chosen = shown_speaker(&turns, 0, &[1, 2]);

    assert_eq!(
        chosen,
        Some(guess("Alex", 0.8)),
        "Alex at the corroborated strength — never Sam, however confident"
    );
}

#[test]
fn a_weaker_agreeing_mic_does_not_lower_the_confidence() {
    let turns = vec![
        guessed(turn(1, 0, 10, "usb"), "Alex", 0.8),
        guessed(turn(2, 1, 9, "pixel"), "Alex", 0.2),
    ];

    let chosen = shown_speaker(&turns, 0, &[1]);

    assert_eq!(chosen, Some(guess("Alex", 0.8)));
}

#[test]
fn turns_that_only_touch_are_not_overlapping() {
    // Touching is not overlapping: two moments.
    let turns = vec![turn(1, 0, 10, "usb"), turn(2, 10, 20, "pixel")];
    let group = vec![0, 1];

    let moments = cluster_moments(&turns, &group);

    assert_eq!(moments.len(), 2);
}

#[test]
fn an_empty_stream_folds_to_nothing_rather_than_panicking() {
    let turns: Vec<Turn> = Vec::new();

    assert!(segment_conversations(&turns, DEFAULT_GAP_SECONDS).is_empty());
    assert!(cluster_moments(&turns, &[]).is_empty());
}

#[test]
fn a_turn_with_no_source_still_folds() {
    // A correction without an audio segment has no source; it still shows.
    let mut orphan = turn(1, 0, 10, "usb");
    orphan.source_id = None;
    let turns = vec![orphan, turn(2, 1, 9, "usb")];

    let moments = cluster_moments(&turns, &[0, 1]);

    assert_eq!(moments.len(), 1);
    assert_eq!(1 + moments[0].alternates.len(), 2);
}

#[test]
fn a_long_conversation_keeps_its_turns_in_order() {
    let turns: Vec<Turn> = (0..50)
        .map(|i| turn(i, i * 20, i * 20 + 10, "usb"))
        .collect();

    let groups = segment_conversations(&turns, DEFAULT_GAP_SECONDS);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0], (0..50).map(|i| i as usize).collect::<Vec<_>>());
}

#[test]
fn a_gap_measured_in_fractions_of_a_second_is_respected() {
    // The gap is compared as a float, not whole seconds.
    let turns = vec![
        Turn {
            span: millis(0, 500),
            ..turn(1, 0, 0, "usb")
        },
        turn(2, 2, 3, "usb"),
    ];

    // The real gap is 1.5s.
    assert_eq!(segment_conversations(&turns, 1.6), vec![vec![0, 1]]);
    assert_eq!(segment_conversations(&turns, 1.4), vec![vec![0], vec![1]]);
}

// --- the conversation summary the list shows (`fold`) ------------------------

/// A stored row, with everything the summary ignores left empty.
fn segment(id: i64, start: i64, end: i64, text: &str) -> recalld::reads::Segment {
    recalld::reads::Segment {
        id: LineId::from_stored(id),
        start_utc: Stamp::of(at(start)),
        end_utc: Stamp::of(at(end)),
        span: millis(start * 1_000, end * 1_000),
        text: text.to_owned(),
        language: None,
        asr_confidence: None,
        asr_model: Some("whisper".to_owned()),
        speaker: None,
        speaker_cluster: None,
        tier: recalld::line::Stage::Transcribed,
        hidden_reason: None,
        source_id: Some(SourceId::parse("usb").expect("source id")),
        audio_segment_id: None,
        words_checked: false,
        words: Vec::new(),
    }
}

fn named(mut s: recalld::reads::Segment, who: &str) -> recalld::reads::Segment {
    s.speaker = Some(Attribution::Named(Name::new(who).expect("a name")));
    s
}

fn confident(mut s: recalld::reads::Segment, confidence: f64) -> recalld::reads::Segment {
    s.asr_confidence = Some(confidence);
    s
}

#[test]
fn a_conversation_reports_its_span_its_turn_count_and_its_confirmed_speakers() {
    let segments = vec![
        named(segment(1, 0, 2, "first"), "Carol"),
        named(segment(2, 3, 5, "second"), "Alice"),
        named(segment(3, 7, 9, "third"), "Carol"),
        // No confirmed name: counted as a turn, absent from the speaker list.
        segment(4, 10, 12, "fourth"),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(out.items.len(), 1, "one conversation");
    let conv = &out.items[0];
    assert_eq!(conv.turn_count, 4);
    assert_eq!(conv.start, reads_iso(0));
    assert_eq!(conv.end, reads_iso(12));
    // Distinct, first-seen order, and nothing for the unnamed turn.
    assert_eq!(conv.speakers, vec!["Carol".to_owned(), "Alice".to_owned()]);
}

fn from_mic(mut s: recalld::reads::Segment, mic: &str) -> recalld::reads::Segment {
    s.source_id = Some(SourceId::parse(mic).expect("source id"));
    s
}

/// The count is of lines a person sees: one sentence heard by two mics is one.
#[test]
fn the_turn_count_is_of_the_lines_shown_not_every_mics_copy() {
    let segments = vec![
        confident(segment(1, 0, 5, "hello there"), 0.9),
        from_mic(confident(segment(2, 0, 5, "hello hair"), 0.4), "pixel"),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(out.items[0].turn_count, 1);
}

#[test]
fn the_preview_is_from_the_mic_shown() {
    let segments = vec![
        from_mic(
            confident(segment(1, 0, 5, "mumbled words here"), 0.6),
            "pixel",
        ),
        confident(segment(2, 0, 5, "Alex speaking"), 0.9),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(out.items[0].preview, "Alex speaking");
}

/// A card is headed by its first line above `PREVIEW_MIN_CONFIDENCE`.
#[test]
fn the_preview_skips_a_low_confidence_opening_line() {
    let segments = vec![
        confident(segment(1, 0, 2, "mumbled nonsense"), 0.1),
        confident(segment(2, 3, 5, "the line worth showing"), 0.9),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(out.items[0].preview, "the line worth showing");
}

/// When nothing clears the bar the card still gets a heading.
#[test]
fn a_conversation_with_nothing_confident_still_previews_its_first_line() {
    let segments = vec![
        confident(segment(1, 0, 2, "mumbled nonsense"), 0.1),
        confident(segment(2, 3, 5, "more of the same"), 0.2),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(out.items[0].preview, "mumbled nonsense");
}

/// An unscored turn is not confident.
#[test]
fn an_unscored_line_does_not_clear_the_preview_bar() {
    let segments = vec![
        segment(1, 0, 2, "unscored"),
        confident(segment(2, 3, 5, "scored and good"), 0.9),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(out.items[0].preview, "scored and good");
}

/// The summary splits with `?gap=`.
#[test]
fn the_gap_is_tunable_and_the_summary_splits_with_it() {
    let segments = vec![segment(1, 0, 2, "before"), segment(2, 40, 42, "after")];

    assert_eq!(fold(&segments, 60.0, 200).items.len(), 1, "38s < 60s gap");
    assert_eq!(fold(&segments, 10.0, 200).items.len(), 2, "38s > 10s gap");
}

/// The instants are the stored strings, not reformatted.
fn reads_iso(seconds: i64) -> String {
    at(seconds).to_rfc3339()
}

// --- mics whose clocks disagree ----------------------------------------------

/// A line one mic heard: its words at their true times (seconds), stamped by a
/// clock running `late` seconds behind. The id is `mic * 10 + slot`, so a test
/// can say which spoken line a row is.
fn heard(mic: usize, slot: i64, late: f64, words: &[(f64, f64, &str)]) -> recalld::reads::Segment {
    let base = at(0).timestamp_micros();
    let us = |t: f64| base + ((t + late) * 1e6).round() as i64;
    let stamp = |t: f64| Stamp::of(DateTime::from_timestamp_micros(us(t)).expect("in range"));
    let (first, last) = (words[0].0, words[words.len() - 1].1);
    let mut s = from_mic(
        confident(
            segment(
                i64::try_from(mic).expect("a few mics") * 10 + slot,
                0,
                0,
                "",
            ),
            0.9,
        ),
        ["usb", "geb", "phone-a", "phone-b", "phone-c", "phone-d"][mic],
    );
    s.start_utc = stamp(first);
    s.end_utc = stamp(last);
    s.span = Span::new(
        Instant::from_micros(us(first)).expect("in range"),
        Instant::from_micros(us(last)).expect("in range"),
    )
    .expect("in order");
    s.text = words.iter().map(|w| w.2).collect::<Vec<_>>().join(" ");
    s.words = words
        .iter()
        .map(|&(a, b, w)| recalld::line::WordTiming {
            start_us: us(a),
            end_us: us(b),
            text: format!(" {w}"),
        })
        .collect();
    s
}

/// Words spoken one after another from `from`, half a second each.
fn said_from(from: f64, text: &str) -> Vec<(f64, f64, &str)> {
    text.split(' ')
        .enumerate()
        .map(|(i, w)| (from + 0.5 * i as f64, from + 0.5 * i as f64 + 0.45, w))
        .collect()
}

/// Six mics' clocks, in seconds behind the first, as measured on a real call.
const LATE: [f64; 6] = [0.0, 0.36, 0.76, 0.84, 1.66, 2.12];

/// Every moment as its shown line's slot and its versions' slots.
fn slots(out: &recalld::conversations::ConversationsOut) -> Vec<(i64, Vec<i64>)> {
    out.items[0]
        .moments
        .iter()
        .map(|m| {
            let mut alts: Vec<i64> = m.alternates.iter().map(|a| a.id.stored() % 10).collect();
            alts.sort_unstable();
            (m.primary.id.stored() % 10, alts)
        })
        .collect()
}

/// A short reply heard by six mics whose clocks sit up to 2.1 s apart: their
/// stamps do not overlap, but the words the mics share say how far apart the
/// clocks are, so the reply is one line.
#[test]
fn a_reply_six_mics_stamp_seconds_apart_is_one_line() {
    let mut segments = Vec::new();
    for (mic, &late) in LATE.iter().enumerate() {
        segments.push(heard(
            mic,
            1,
            late,
            &said_from(0.0, "how is the pain today compared with yesterday"),
        ));
        segments.push(heard(mic, 2, late, &[(4.5, 4.8, "Yeah.")]));
        segments.push(heard(
            mic,
            3,
            late,
            &said_from(5.2, "good and are you eating and drinking normally"),
        ));
    }
    segments.sort_by(|a, b| a.start_utc.cmp(&b.start_utc));

    let out = fold(&segments, 60.0, 200);

    assert_eq!(
        slots(&out),
        vec![(1, vec![1; 5]), (2, vec![2; 5]), (3, vec![3; 5])],
        "each spoken line once, with the other five mics' versions"
    );
}

/// Two replies a second apart are two lines, on every mic.
#[test]
fn two_replies_a_second_apart_stay_two_lines() {
    let mut segments = Vec::new();
    for (mic, &late) in LATE.iter().enumerate() {
        segments.push(heard(
            mic,
            1,
            late,
            &said_from(0.0, "how is the pain today compared with yesterday"),
        ));
        segments.push(heard(mic, 2, late, &[(4.5, 4.8, "Yeah.")]));
        segments.push(heard(mic, 3, late, &[(5.5, 5.8, "Yeah.")]));
        segments.push(heard(
            mic,
            4,
            late,
            &said_from(6.2, "good and are you eating and drinking normally"),
        ));
    }
    segments.sort_by(|a, b| a.start_utc.cmp(&b.start_utc));

    let out = fold(&segments, 60.0, 200);

    assert_eq!(
        slots(&out),
        vec![
            (1, vec![1; 5]),
            (2, vec![2; 5]),
            (3, vec![3; 5]),
            (4, vec![4; 5])
        ]
    );
}

/// One shared word is no evidence of a clock: a mic keeps its own stamps.
#[test]
fn one_shared_word_does_not_move_a_clock() {
    let segments = vec![
        heard(0, 1, 0.0, &[(0.0, 0.3, "Yeah.")]),
        heard(1, 1, 2.0, &[(0.0, 0.3, "Yeah.")]),
    ];

    let out = fold(&segments, 60.0, 200);

    assert_eq!(slots(&out), vec![(1, vec![]), (1, vec![])]);
}
