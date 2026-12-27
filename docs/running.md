# Running recall

Everything operational is a Rust binary: `audiod` (capture, ingest, upload),
`recalld` (the fleet daemon), `doctor`, `runner` and `recall-live`,
`recall-cli`. The agents run the Python model floor from the uv2nix ML
environment (`nix build .#ml-env`); `.venv` is the same set for working by hand
(see the [README](../README.md)). The Mac's data root is
`/Volumes/Backup/recall` (encrypted).

## The Mac's agents

`deploy/hm-agents.nix` defines them; home-manager installs them. Apply a change
with: commit here, then in `~/.config/home-manager` run
`nix flake update recall && home-manager switch --flake .#$USER`. An agent
runs the pinned store revision, so editing the tree changes nothing until that
switch. Restart one with `launchctl kickstart -k gui/$(id -u)/<label>`. Logs are
in `~/Library/Logs/recall/<agent>.{out,err}.log`; `recall-logrotate` caps them.

| agent | does |
|---|---|
| `recall-capture` | USB mic → gap-free FLAC segments; always on |
| `recall-ingest` | one TCP server (port 9999) for every phone mic |
| `recall-upload` | closed segments → recalld, receipts re-hashed before anything counts as delivered |
| `recall-capture-mirror` | reports what capture applied and long-polls Isis for the recording window, mirrored onto the local gate file |
| `recall-live` | the tap → speech detection → transcribe what was just said → `POST /sync/live` |
| `recall-runner` | leases `transcribe-*` jobs, drives the `asr` shim, pushes the result; when recall's queue is empty, one from messages' |
| `recall-voices` | leases `diarize-segment`, `enroll-speaker` and `embed-lines`, drives the `voices` shim |
| `recall-doctor` | the health checks, every five minutes, reported to fleetwatch |
| `recall-beat-relay` | accepts a mic app's heartbeat on the LAN (port 8000) and forwards it to Isis |
| `recall-logrotate` | bounds the agents' logs, hourly |

The agents read `~/.config/recall/env` (0600, on the internal disk), not the
repository's `.env`, so reading a credential never waits on the volume: a
launchd job without the volume grant is denied or hangs on its first touch, and
every agent here gets the grant only by running as a child of the one bash that
holds it (`deploy/hm-agents.nix`). Keep the two files in step
by hand. `recall-upload` needs `RECALL_INGEST_TOKEN`; the mirror, the runners
and the doctor need `RECALL_SYNC_TOKEN`; the doctor also needs the fleetwatch
token. Messages' queue is served only once `MESSAGES_TRANSCRIBER_TOKEN` is in
`~/.config/messages/transcriber.env`, a separate file: that token is not recall's.

### The doctor runs itself twice

`doctor` starts a child (`--collect`) that does every read of the archive
volume, the gate file included, and prints its checks as JSON; the parent
touches only launchd, `~/.config` and Isis. A child silent for 60 s is abandoned
and reported as `archive answers: no answer`, with its pid and state on stderr;
in `U` state it cannot be killed and exits when the volume answers. The stalls
come from other writers on the volume.

### The doctor asks Isis how it is

`GET /sync/record/health` answers with failed requests, minutes shown twice,
minutes deleted on purpose (`forget-span`; speech-loss counts them as
explained), speech no microphone's transcript covers (over three hours after it
arrived, a failure), the jobs waiting for each model (a day, a failure) and each
background pass: when it last ended, and since when it has been failing.
A pass failing or quiet past three of its intervals (at least 10 min), or one
run past an hour, fails. Every other server check skips when Isis does not
answer, and with capture off nothing else goes red, so the doctor keeps
when Isis last answered in `~/.local/state/recall-doctor/fleet-reached`: one
miss warns, 15 min of them fail.

### The runner leaves a pulse

`<data root>/worker-heartbeat.json` is stamped after every job and the doctor
grades its age (warn 30 min, fail 1 h). The name predates the runner; the
fleet's history keys on it. An empty queue stamps too.

Only capture needs the microphone grant. A denied grant is digital silence, not
an error: segments are written and every one is silent. Look at levels, not
logs: `doctor --out <root> --collect` prints them.

## The fleet

recalld runs in one container on Isis, on one port behind isis's front door:
`https://recall.xinutec.org`, on the VPN only, serves the app (behind the
Nextcloud sign-in), ingest, sync and the job queue ([k8s](../deploy/k8s/README.md)).
Shipping a change: push to `main`, CI builds `xinutec/recall:latest`, then
`ssh root@10.100.0.2 'kubectl -n recall rollout restart deployment/recall'`.

`recalld --root <root> verify` checks an archive against its own records: every
stored file present with the size and sha256 its row recorded, every audio row
naming a file. The weekly restore drill on odin asks it of a restored copy
(`xinutec-infra/drill/README.md`); it reads every byte.

```sh
./scripts/recall-build-frontend.sh                          # the image's frontend build, locally
nix develop --command bash -c 'cd frontend && pnpm start'   # dev server, proxies /api
```

## Capture

The USB mic is pinned by CoreAudio device name in `deploy/hm-agents.nix`. Never
record from the default input: macOS re-points it at whatever connects. A
renamed or missing device makes sox fail and the agent crash-loop, visibly.

Capture is off unless a person opens a recording window: record until a time
(at most a day ahead), which they can stop, or pause and unpause up to its end
(`audiocore::capture::Window`). With no window open a recorder records nothing:
the ingest server closes its listener and drops active streams, finalising the
current segment. The web app's window is mirrored to the Mac within seconds onto
the gate file, `capture_window`, which every recording agent checks; `audiod
record --root <root> --minutes <n>`, `stop`, `pause` and `unpause` are the
break-glass when Isis cannot be reached. A gate file that is missing or does not
read is a fault: it records, since a broken file must not lose a call, and the
doctor's `gate` check fails until it is fixed.

Deleting a span of capture (a test, say) is an operator act on Isis, with
capture off: `recalld --root /data forget-span --from <instant> --to <instant>` in
the pod says what the span holds, and `--apply` deletes it. It leaves the
recorders' own copies, which no recorder deletes because the server said so: a
recorder still holding one is refused it (410) and stops sending it (`gone` in
`upload-state.sqlite`; `conflict/` on a phone). Delete them by hand: on the
Mac under `/Volumes/Backup/recall/<source>/`, on geb under
`/var/lib/recall/geb/`.

Renaming a source keeps its history under the new id, with capture off:
`recalld --root /data rename-source --from <id> --to <id>` in the pod says what
the source holds, and `--apply` moves its rows in both planes, its files and
its directories, and its recorder's heartbeat and outbox rows. The recorder is
not renamed: set its id before it next delivers, or it starts a new source
under the old name. `forget-device --id <id>` drops the heartbeat and outbox
rows of an id no recorder uses any more, which fleetwatch otherwise reads as a
silent phone.

Each source and each named person belongs to one sign-in user: an upload to
its uploader, a device to the `--owner` it was declared with, a name to the
owner of the recording it was given on. `claim-unowned --owner <user>` counts
what nobody owns (what was recorded before owners existed), and `--apply`
gives it to that user, glossary terms included.

A signed-in person sees and changes only their own: every browsing route reads
through views of the tables filtered to the person (`reads::open_as`), and a
route aimed at one line, correction, session, clip or device answers 404 for
anyone else's, as for one that does not exist. A voice is guessed only among
its recording's owner's people. Live lines carry no source and are shown to
the owner of the Mac's own mic (a `coreaudio` source). A device's status rows
are its source's owner's; a row whose id has no source at all is anyone's to
clear. The recording window is per person: the household's (asked by nobody in
particular, or by whoever owns the Mac's own mic) is the one the Mac applies and
confirms; anyone else's is their own, applied by their own phone
(`capture::Whose`). The glossary is per person too: a recording is transcribed
with its owner's names and terms only (`labels::prompt_for`). A recorder
says whose it is with its own segment token (the ingest token table): on the
routes open to devices it speaks for its source's owner, so its list of
recorders is theirs and a meeting it uploads is theirs; with no identity at all
the list is empty. The phones' shared device token speaks for the one person
allowed to sign in, and is refused once several may. With
more than one person able to sign in, recalld refuses to start while anything
belongs to nobody. `recalld/tests/integration/separation.rs` calls every
route in `recalld/src/app.rs` as one person against another's things.

Phones: [android](../android/README.md), [ios](../ios/README.md); protocol and
liveness: [devices.md](devices.md).

## Speakers and vocabulary

Naming a voice in the app files a correction that enrols it; recalld derives an
`enroll-speaker` job and the voiceprint is built on the Mac. There is no
separate enrol screen. Names, places and terms the transcriber should spell
right are managed on the Labels page and applied as Whisper's `initial_prompt`
from the next job. Diarization and embeddings are gated models: accept the
terms on `pyannote/speaker-diarization-3.1`, `pyannote/segmentation-3.0` and
`pyannote/embedding`, and put a read token in the env file as `HF_TOKEN`.

## The golden ASR check

```sh
nix develop --command env PYTHONPATH=src .venv/bin/python -m recall.score_asr
```

Transcribes the three committed fixtures with the real model and fails if word
error rate drifts past each one's threshold or the language is mis-detected.
On demand, not in the gate: it loads the model.

## The shim by hand

```sh
echo '{"id":"1","op":"transcribe","audio":"tests/fixtures/speech/public-domain-en.flac"}' \
  | PYTHONPATH=src .venv/bin/python -m recall.shim_asr
```

Its stdout is the protocol; model chatter goes to stderr.
