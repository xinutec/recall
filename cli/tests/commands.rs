//! clap checks how a command is defined only when that command runs, so each one
//! runs here: `retranscribe` named an argument that does not exist, and crashed.

use std::process::Command;

fn help(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_recall-cli"))
        .args(args)
        .arg("--help")
        .output()
        .expect("recall-cli starts");
    assert!(
        out.status.success(),
        "{args:?} --help: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("help is text")
}

#[test]
fn every_command_explains_itself() {
    let top = help(&[]);
    let commands: Vec<&str> = top
        .lines()
        .skip_while(|line| *line != "Commands:")
        .skip(1)
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_whitespace().next())
        // clap's own, which has no `--help`.
        .filter(|command| *command != "help")
        .collect();
    assert!(commands.contains(&"retranscribe"), "found {commands:?}");
    for command in commands {
        help(&[command]);
    }
}
