//! Decoding archived segments to PCM. ffmpeg does the codec work, the same
//! binary the segmenters use.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

/// Run `ffmpeg`, which writes s16le to stdout, handing its output over in
/// blocks of `bytes` as it comes; the last may be shorter. Nothing is held: a
/// meeting of hours is hundreds of megabytes decoded. `None` if ffmpeg failed.
pub fn in_blocks(ffmpeg: &mut Command, bytes: usize, mut each: impl FnMut(&[u8])) -> Option<()> {
    let mut child = ffmpeg
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut pcm = child.stdout.take()?;
    let mut block = Vec::with_capacity(bytes);
    let read = loop {
        block.clear();
        match pcm.by_ref().take(bytes as u64).read_to_end(&mut block) {
            Ok(0) => break true,
            Ok(_) => each(&block),
            Err(_) => break false,
        }
    };
    drop(pcm);
    (child.wait().ok()?.success() && read).then_some(())
}

/// One archived segment as mono f32 samples at `rate`, in blocks of `samples`.
/// `None` if ffmpeg failed.
pub fn samples_in_blocks(
    path: &Path,
    rate: u32,
    samples: usize,
    mut each: impl FnMut(&[f32]),
) -> Option<()> {
    let mut ffmpeg = Command::new("ffmpeg");
    ffmpeg
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-ac", "1", "-ar", &rate.to_string(), "-f", "s16le", "-"]);
    in_blocks(&mut ffmpeg, samples * 2, |pcm| each(&to_f32(pcm)))
}

/// Decode one archived segment to s16le mono at `rate`.
pub fn decode_s16(path: &Path, rate: u32) -> Option<Vec<u8>> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-ac", "1", "-ar", &rate.to_string(), "-f", "s16le", "-"])
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Decode to s16le mono at the file's native rate: the dead-segment watchdog
/// looks for exact zeros, which resampling would dither.
pub fn decode_native_s16(path: &Path) -> Option<Vec<u8>> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-ac", "1", "-f", "s16le", "-"])
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// s16le bytes to f32 samples in [-1, 1].
pub fn to_f32(pcm: &[u8]) -> Vec<f32> {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
        .collect()
}
