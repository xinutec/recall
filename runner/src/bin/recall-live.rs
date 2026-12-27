//! `recall-live`: the instant feed (see `runner::live`). A turn reaches the
//! timeline two or three seconds after it is said; the archive pass replaces
//! it within the hour.

use audiocore::instant::python_isoformat_utc;
use audiocore::work::LiveTurn;
use chrono::Utc;
use clap::Parser;
use runner::client::Client;
use runner::live::{self, Cutter, LIVE_MODEL, Tap, Utterance, spoken};
use runner::shim::{self, Model};
use std::time::{Duration, Instant};

/// Pause before reopening the tap. Short: the tap ends whenever capture
/// restarts.
const REOPEN: Duration = Duration::from_secs(5);
/// How often the vocabulary is re-read, so a name added in the UI applies
/// without a restart.
const PROMPT_EVERY: Duration = Duration::from_mins(5);

struct Config {
    base: String,
    token: String,
    tap: String,
    source: String,
    program: String,
    args: Vec<String>,
}

/// Transcribe audiod's live tap, one utterance at a time, and push each to
/// recall. Needs `RECALL_SYNC_TOKEN`; a device token cannot write live turns.
#[derive(Parser)]
#[command(name = "recall-live")]
struct Cli {
    /// The recall server.
    #[arg(long, default_value = "https://recall.xinutec.org")]
    url: String,
    /// The UDP tap to listen on.
    #[arg(long, value_name = "UDP_URL", default_value = live::TAP)]
    tap: String,
    /// The source whose capture feeds the tap: its owner's names and glossary
    /// bias the transcription.
    #[arg(long, default_value = "usb")]
    source: String,
    /// The shim and its arguments: everything after it, verbatim [default:
    /// `python -m recall.shim_asr`].
    #[arg(long, num_args = 1.., allow_hyphen_values = true, value_name = "PROGRAM [ARGS]")]
    shim: Vec<String>,
}

fn parse_args() -> Config {
    let cli = Cli::parse();
    let Ok(token) = std::env::var("RECALL_SYNC_TOKEN") else {
        eprintln!("recall-live: RECALL_SYNC_TOKEN must be set");
        std::process::exit(2)
    };
    let (program, args) = shim::command(&cli.shim);
    Config {
        base: cli.url,
        token,
        tap: cli.tap,
        source: cli.source,
        program,
        args,
    }
}

/// How long the model is kept once nobody speaks: recording is off most of the
/// day. The first words after that wait for it to load.
const KEEP_MODEL: Duration = Duration::from_mins(10);
/// How often a silent feed looks at whether to let the model go.
const QUIET: Duration = Duration::from_mins(1);

/// Transcribe one utterance and push what it said.
fn handle(
    model: &mut Model,
    client: &Client,
    prompt: Option<&str>,
    utterance: &Utterance,
) -> Result<(), Box<dyn std::error::Error>> {
    let clip = tempfile::Builder::new().suffix(".wav").tempfile()?;
    audiocore::wav::write_mono16(clip.path(), audiocore::vad::RATE, &utterance.samples)?;
    let result = model.ready()?.transcribe(clip.path(), None, prompt)?.reply;
    let Some((text, language)) = spoken(&result) else {
        return Ok(());
    };
    let stored = client.push_live(&[LiveTurn {
        start: python_isoformat_utc(utterance.start),
        end: python_isoformat_utc(utterance.end),
        text,
        asr_model: LIVE_MODEL.to_owned(),
        language,
    }])?;
    tracing::info!(stored, "live turn pushed");
    Ok(())
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let config = parse_args();
    let client = Client::new(&config.base, &config.token);
    let (to_shim, utterances) = live::channel();

    // The transcriber thread owns the shim and the client; the reader below
    // owns the tap and the detector. They share only the channel.
    let program = config.program.clone();
    let args = config.args.clone();
    let worker = std::thread::spawn(move || {
        let mut model = Model::new(&program, &args, KEEP_MODEL);
        let shim = match model.ready() {
            Ok(shim) => shim,
            Err(err) => {
                tracing::error!(%err, "cannot start the shim; the instant feed is off");
                return;
            }
        };
        match shim.hello() {
            Ok(name) if name == "asr" => {}
            Ok(name) => {
                tracing::error!(shim = %name, "the instant feed needs the asr shim");
                return;
            }
            Err(err) => {
                tracing::error!(%err, "the shim did not answer hello");
                return;
            }
        }
        // Unlike the runner, not fatal: a live turn is replaced within the
        // hour anyway.
        let mut prompt = client.prompt(&config.source).unwrap_or_else(|err| {
            tracing::warn!(%err, "no vocabulary; the live feed is unbiased for now");
            None
        });
        let mut refreshed = Instant::now();
        live::drain(&utterances, QUIET, |utterance| {
            let Some(utterance) = utterance else {
                model.rest();
                return;
            };
            if refreshed.elapsed() >= PROMPT_EVERY {
                refreshed = Instant::now();
                if let Ok(fresh) = client.prompt(&config.source) {
                    prompt = fresh;
                }
            }
            if let Err(err) = handle(&mut model, &client, prompt.as_deref(), &utterance) {
                tracing::warn!(%err, at = %utterance.start, "live utterance failed; continuing");
                // A refusal is the clip's fault, a failed push the server's;
                // anything else from the shim may mean it is dead.
                match err.downcast_ref::<shim::Error>() {
                    None | Some(shim::Error::Refused(_)) => {}
                    Some(_) => model.discard(),
                }
            }
        });
    });

    // One cutter for the process, not one per tap: the detector holds a
    // process-wide lock, so a second would deadlock. Each tap's end flushes
    // it.
    let mut cutter = match Cutter::open() {
        Ok(cutter) => cutter,
        Err(err) => {
            tracing::error!(%err, "cannot load the detector");
            std::process::exit(1);
        }
    };
    tracing::info!(url = %config.base, tap = %config.tap, "recall-live: reading the tap");
    loop {
        match Tap::open(&config.tap) {
            Ok(mut tap) => {
                let read = tap.windows(|window| match cutter.feed(window, Utc::now()) {
                    Ok(Some(utterance)) => live::offer(&to_shim, utterance),
                    Ok(None) => true,
                    Err(err) => {
                        tracing::error!(%err, "the detector failed");
                        false
                    }
                });
                if let Some(last) = cutter.flush(Utc::now()) {
                    live::offer(&to_shim, last);
                }
                if read == 0 {
                    tracing::debug!("the tap is idle; capture is not running");
                } else {
                    tracing::info!(windows = read, "the tap ended; reopening");
                }
            }
            Err(err) => tracing::warn!(%err, "cannot open the tap"),
        }
        if worker.is_finished() {
            tracing::error!("the transcriber is gone; exiting so KeepAlive restarts us");
            std::process::exit(1);
        }
        std::thread::sleep(REOPEN);
    }
}
