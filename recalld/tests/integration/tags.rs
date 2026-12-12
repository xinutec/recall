//! Tags: made once by their owner, with a colour and a description, and put on
//! that owner's sessions by id.

use recalld::tags::{
    self, Color, Name, SessionTag, Spec, TagError, add_for_upload, create, delete, set_for_session,
    update,
};
use rusqlite::Connection;

fn db() -> Connection {
    let conn = Connection::open_in_memory().expect("open");
    recalld::meaning_schema::ensure(&conn).expect("schema");
    conn.execute_batch(
        "INSERT INTO sources (id, name, kind, owner) VALUES
             ('meeting-a1', 'm', 'upload', 'a'), ('meeting-a2', 'm', 'upload', 'a'),
             ('meeting-b1', 'm', 'upload', 'b'), ('usb', 'usb', 'coreaudio', 'a');",
    )
    .expect("sessions");
    conn
}

fn spec(name: &str, color: &str) -> Spec {
    Spec::parse(name, color, "").expect("spec")
}

fn names(tags: &[SessionTag]) -> Vec<&str> {
    tags.iter().map(|t| t.name.as_str()).collect()
}

#[test]
fn a_name_is_trimmed_and_a_colour_is_six_hex_digits() {
    assert_eq!(
        Name::parse("  budget   review ").expect("name").as_str(),
        "budget review"
    );
    assert!(Name::parse("   ").is_err());
    assert!(Name::parse(&"x".repeat(Name::MAX_CHARS + 1)).is_err());
    assert_eq!(Color::parse("#1F883D").expect("colour").as_str(), "1f883d");
    for bad in ["1f883", "1f883dd", "zzzzzz", "", "#"] {
        assert!(Color::parse(bad).is_err(), "{bad:?}");
    }
    assert!(Spec::parse("work", "1f883d", &"d".repeat(101)).is_err());
}

#[test]
fn a_sessions_tags_are_listed_by_name_with_their_colours() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    let budget = create(&conn, Some("a"), &spec("Budget", "d73a4a")).expect("budget");

    set_for_session(&conn, "meeting-a1", &[work, budget]).expect("tagged");
    // Listed only with audio.
    conn.execute(
        "INSERT INTO audio_segments (source_id, path, start_utc, end_utc, sample_rate, channels)
         VALUES ('meeting-a1', 'x', '2026-07-03T09:50:00+00:00', '2026-07-03T10:20:00+00:00', 16000, 1)",
        [],
    )
    .expect("audio");

    let listed = tags::of_session(&conn, "meeting-a1").expect("listed");
    assert_eq!(names(&listed), ["Budget", "work"]);
    assert_eq!(listed[1].color, "1f883d");
    let out = recalld::sessions::sessions(&conn).expect("sessions");
    let a1 = out.items.iter().find(|s| s.id == "meeting-a1").expect("a1");
    assert_eq!(names(&a1.tags), ["Budget", "work"]);
}

#[test]
fn renaming_or_recolouring_a_tag_changes_every_session_that_has_it() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    set_for_session(&conn, "meeting-a1", &[work]).expect("a1");
    set_for_session(&conn, "meeting-a2", &[work]).expect("a2");

    update(&conn, Some("a"), work, &spec("Day job", "0969da")).expect("updated");

    for source in ["meeting-a1", "meeting-a2"] {
        let listed = tags::of_session(&conn, source).expect("listed");
        assert_eq!(names(&listed), ["Day job"], "{source}");
        assert_eq!(listed[0].color, "0969da");
    }
}

#[test]
fn one_name_per_owner_whatever_its_case_but_two_people_may_share_one() {
    let conn = db();
    create(&conn, Some("a"), &spec("work", "1f883d")).expect("a's");

    let again = create(&conn, Some("a"), &spec("Work", "d73a4a"));
    assert!(matches!(again, Err(TagError::Taken)), "{again:?}");
    create(&conn, Some("b"), &spec("work", "d73a4a")).expect("b's own");

    let other = create(&conn, Some("a"), &spec("planning", "d73a4a")).expect("planning");
    let renamed = update(&conn, Some("a"), other, &spec("WORK", "d73a4a"));
    assert!(matches!(renamed, Err(TagError::Taken)), "{renamed:?}");
}

#[test]
fn deleting_a_tag_takes_it_off_every_session() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    let budget = create(&conn, Some("a"), &spec("budget", "d73a4a")).expect("budget");
    set_for_session(&conn, "meeting-a1", &[work, budget]).expect("a1");

    delete(&conn, Some("a"), work).expect("deleted");

    assert_eq!(
        names(&tags::of_session(&conn, "meeting-a1").expect("a1")),
        ["budget"]
    );
    let left: i64 = conn
        .query_row("SELECT count(*) FROM tags", [], |r| r.get(0))
        .expect("count");
    assert_eq!(left, 1);
}

#[test]
fn nobody_changes_or_deletes_another_persons_tag() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    set_for_session(&conn, "meeting-a1", &[work]).expect("a1");

    let changed = update(&conn, Some("b"), work, &spec("taken", "000000"));
    assert!(matches!(changed, Err(TagError::Missing)), "{changed:?}");
    let deleted = delete(&conn, Some("b"), work);
    assert!(matches!(deleted, Err(TagError::Missing)), "{deleted:?}");

    assert_eq!(
        names(&tags::of_session(&conn, "meeting-a1").expect("a1")),
        ["work"]
    );
}

#[test]
fn a_session_takes_only_its_owners_tags_and_a_refusal_changes_nothing() {
    let conn = db();
    let mine = create(&conn, Some("a"), &spec("work", "1f883d")).expect("a's");
    let theirs = create(&conn, Some("b"), &spec("secret", "d73a4a")).expect("b's");
    set_for_session(&conn, "meeting-a1", &[mine]).expect("a1");

    let refused = set_for_session(&conn, "meeting-a1", &[theirs]);

    assert!(
        matches!(refused, Err(TagError::Unknown(id)) if id == theirs),
        "{refused:?}"
    );
    assert_eq!(
        names(&tags::of_session(&conn, "meeting-a1").expect("a1")),
        ["work"]
    );
}

#[test]
fn tagging_again_replaces_and_none_clears() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    let budget = create(&conn, Some("a"), &spec("budget", "d73a4a")).expect("budget");
    set_for_session(&conn, "meeting-a1", &[work, budget]).expect("both");

    set_for_session(&conn, "meeting-a1", &[budget]).expect("one");
    assert_eq!(
        names(&tags::of_session(&conn, "meeting-a1").expect("a1")),
        ["budget"]
    );
    set_for_session(&conn, "meeting-a1", &[]).expect("none");
    assert!(
        tags::of_session(&conn, "meeting-a1")
            .expect("a1")
            .is_empty()
    );
}

#[test]
fn tagging_the_household_archive_is_refused() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");

    let refused = set_for_session(&conn, "usb", &[work]);

    assert!(matches!(refused, Err(TagError::NotAnUpload)), "{refused:?}");
}

#[test]
fn an_upload_adds_its_owners_tags_and_passes_over_any_other() {
    // A tag deleted while the recording waited on the phone is gone; another
    // person's is never theirs to give.
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    let budget = create(&conn, Some("a"), &spec("budget", "d73a4a")).expect("budget");
    let theirs = create(&conn, Some("b"), &spec("secret", "000000")).expect("b's");
    set_for_session(&conn, "meeting-a1", &[budget]).expect("set since");

    add_for_upload(
        &conn,
        "meeting-a1",
        &[work, theirs, tags::TagId::from_stored(9999)],
    )
    .expect("added");

    assert_eq!(
        names(&tags::of_session(&conn, "meeting-a1").expect("a1")),
        ["budget", "work"]
    );
}

#[test]
fn the_catalog_counts_each_tags_sessions() {
    let conn = db();
    let work = create(&conn, Some("a"), &spec("work", "1f883d")).expect("work");
    create(&conn, Some("a"), &spec("unused", "d73a4a")).expect("unused");
    set_for_session(&conn, "meeting-a1", &[work]).expect("a1");
    set_for_session(&conn, "meeting-a2", &[work]).expect("a2");

    let out = tags::catalog(&conn).expect("catalog");

    let counts: Vec<(&str, i64)> = out
        .items
        .iter()
        .map(|t| (t.name.as_str(), t.sessions))
        .collect();
    assert_eq!(counts, [("unused", 0), ("work", 2)]);
}
