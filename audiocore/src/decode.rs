//! Decoding archived segments to PCM. ffmpeg does the codec work, the same
//! binary the segmenters use.

use std::path::Path;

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
