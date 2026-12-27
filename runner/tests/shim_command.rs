//! `--shim`'s words, as both binaries read them, and how long the program they
//! name is kept running.

use runner::shim::{Model, command};
use std::time::Duration;

#[test]
fn no_words_run_the_transcribing_shim() {
    assert_eq!(
        command(&[]),
        (
            "python".to_owned(),
            vec!["-m".to_owned(), "recall.shim_asr".to_owned()]
        )
    );
}

#[test]
fn the_first_word_is_the_program_and_the_rest_its_arguments() {
    let words = ["uv", "run", "-m", "recall.shim_voices"].map(str::to_owned);
    assert_eq!(
        command(&words),
        (
            "uv".to_owned(),
            ["run", "-m", "recall.shim_voices"]
                .map(str::to_owned)
                .to_vec()
        )
    );
}

/// A shim that answers with its own process number.
fn numbered() -> (String, Vec<String>) {
    let script = "import json, os, sys\n\
                  for line in sys.stdin:\n    \
                      print(json.dumps({'id': json.loads(line)['id'], 'ok': True, 'result': os.getpid()}), flush=True)";
    (
        "python3".to_owned(),
        vec!["-c".to_owned(), script.to_owned()],
    )
}

/// Which process does the work now.
fn process(model: &mut Model) -> u64 {
    model
        .ready()
        .expect("started")
        .request("who", &serde_json::json!({}))
        .expect("an answer")
        .as_u64()
        .expect("a number")
}

/// A loaded model holds gigabytes: it is kept through a pause, let go after a
/// long one, and back when there is work again.
#[test]
fn an_idle_model_is_let_go_and_started_again_for_the_next_work() {
    let (program, args) = numbered();
    let keep = Duration::from_millis(300);
    let mut model = Model::new(&program, &args, keep);
    let first = process(&mut model);

    model.rest();
    assert_eq!(process(&mut model), first, "still wanted a moment ago");

    std::thread::sleep(keep);
    model.rest();
    assert_ne!(process(&mut model), first, "let go, and started again");
}

#[test]
fn a_discarded_model_is_replaced_by_the_next_work() {
    let (program, args) = numbered();
    let mut model = Model::new(&program, &args, Duration::from_mins(1));
    let first = process(&mut model);

    model.discard();

    assert_ne!(process(&mut model), first);
}
