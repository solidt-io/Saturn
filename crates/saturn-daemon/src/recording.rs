//! Prepare a recording on its owning machine. Only the sampled images and
//! transcript enter the conversation. The video stays in session storage.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use saturn_base::protocol::{ImageUpload, SessionView, SnapshotKind};
use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;

use crate::core::Core;

async fn run(command: &mut Command, seconds: u64) -> Result<Vec<u8>> {
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(seconds),
        command
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Recording processing timed out")?
    .with_context(|| format!("Could not run {program} on the session machine"))?;
    ensure!(
        output.status.success(),
        "{program} could not process the recording"
    );
    Ok(output.stdout)
}

#[derive(Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Auto,
    Da,
    En,
}

impl Language {
    fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Da => "da",
            Self::En => "en",
        }
    }
}

pub async fn dictate(data: &str, m4a: bool, language: Language) -> Result<String> {
    ensure!(data.len() <= 2_560_000, "Dictation exceeds one minute");
    let samples = STANDARD.decode(data)?;
    ensure!(
        m4a || (samples.len() >= 3200 && samples.len() % 2 == 0),
        "Invalid 16 kHz microphone audio"
    );
    let dir = tempfile::tempdir()?;
    let raw = dir.path().join("input.pcm");
    std::fs::write(&raw, samples)?;
    transcribe(&raw, false, m4a, language).await
}

async fn transcribe(path: &Path, video: bool, m4a: bool, language: Language) -> Result<String> {
    let model = std::env::var_os("SATURN_WHISPER_MODEL")
        .context("Configure SATURN_WHISPER_MODEL and whisper-cli on the selected machine")?;
    let dir = tempfile::tempdir()?;
    let wav = dir.path().join("audio.wav");
    let mut ffmpeg = Command::new("ffmpeg");
    ffmpeg.args(["-v", "error", "-protocol_whitelist", "file"]);
    if video || m4a {
        ffmpeg.args(["-format_whitelist", "mov"]);
    } else {
        ffmpeg.args(["-f", "s16le", "-ar", "16000", "-ac", "1"]);
    }
    ffmpeg.arg("-i").arg(path);
    if !video {
        ffmpeg.args(["-t", "60"]);
    }
    run(
        ffmpeg.args(["-vn", "-ac", "1", "-ar", "16000"]).arg(&wav),
        60,
    )
    .await?;
    let mut whisper = Command::new("whisper-cli");
    if !video {
        whisper.arg("--no-timestamps");
    }
    let bytes = run(
        whisper
            .arg("-m")
            .arg(model)
            .args(["-l", language.code(), "-f"])
            .arg(wav),
        600,
    )
    .await?;
    let text = std::str::from_utf8(&bytes)?.trim();
    ensure!(!text.is_empty(), "No speech was transcribed");
    Ok(text.to_owned())
}

// Prefer completed strokes, then fill gaps with evenly spaced context.
// Times are relative to the recorder start, independent of the wall clock.
fn frame_times(duration: f64, marks: &[u32]) -> Vec<f64> {
    let count = ((duration / 3.0).ceil() as usize).clamp(1, 8);
    let mut times: Vec<_> = marks
        .iter()
        .map(|&ms| f64::from(ms) / 1000.0)
        .filter(|&t| t <= duration + 0.5)
        .map(|t| (t + 0.2).min((duration - 0.15).max(0.0)))
        .collect();
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    if times.len() > 8 {
        return (0..8).map(|i| times[i * (times.len() - 1) / 7]).collect();
    }
    let mut context: Vec<_> = (0..count)
        .map(|i| (i as f64 + 0.5) * duration / count as f64)
        .collect();
    while times.len() < 8 && !context.is_empty() {
        let distance = |t: f64| {
            times
                .iter()
                .map(|v| (v - t).abs())
                .fold(f64::INFINITY, f64::min)
        };
        let (index, gap) = context
            .iter()
            .enumerate()
            .map(|(i, &t)| (i, distance(t)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if gap < 0.5 {
            break;
        }
        times.push(context.swap_remove(index));
    }
    times.sort_by(f64::total_cmp);
    times
}

async fn prepare(
    path: &Path,
    microphone: bool,
    marks: &[u32],
    language: Language,
) -> Result<(String, Vec<ImageUpload>)> {
    let bytes = run(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                "mov",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(path),
        15,
    )
    .await?;
    let duration: f64 = std::str::from_utf8(&bytes)?.trim().parse()?;
    ensure!(
        duration.is_finite() && duration > 0.0 && duration <= 3600.0,
        "Invalid video duration"
    );
    let mut images = Vec::new();
    let mut times = Vec::new();
    for timestamp in frame_times(duration, marks) {
        let output = run(
            Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file",
                    "-format_whitelist",
                    "mov",
                    "-ss",
                    &format!("{timestamp:.3}"),
                    "-i",
                ])
                .arg(path)
                .args([
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=w='min(iw,2000)':h='min(ih,1440)':force_original_aspect_ratio=decrease",
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "mjpeg",
                    "-q:v",
                    "2",
                    "-",
                ]),
            20,
        )
        .await?;
        if !output.is_empty() {
            times.push(format!("{timestamp:.2}s"));
            images.push(ImageUpload {
                media_type: "image/jpeg".into(),
                data: STANDARD.encode(output),
            });
        }
    }
    ensure!(
        !images.is_empty(),
        "No frames could be read. The recording is still available in Snapshots."
    );
    let mut text = format!(
        "Review my screen recording. The frames are in order at {}. Describe the relevant UI or bug and ask if my intent is unclear.",
        times.join(", ")
    );
    if microphone {
        let transcript = transcribe(path, true, false, language).await?;
        text.push_str(&format!("\n\nTimestamped narration:\n{transcript}"));
    }
    Ok((text, images))
}

pub async fn send(
    core: &Core,
    sid: &str,
    name: &str,
    microphone: bool,
    marks: &[u32],
    language: Language,
) -> Result<()> {
    let original = core.session(sid)?;
    ensure!(
        original.view == SessionView::Chat && !original.archived,
        "Open an active chat first"
    );
    ensure!(
        name.ends_with(".mp4") && saturn_tools::snapshots::kind(name) == Some(SnapshotKind::Video),
        "Select an MP4 recording"
    );
    let path = saturn_tools::snapshots::dir(&core.paths.state, sid)?.join(name);
    let (text, images) = prepare(&path, microphone, marks, language).await?;
    let session = core.session(sid)?;
    ensure!(
        !session.archived
            && session.settled_at.is_none()
            && session.agent == original.agent
            && session.view == SessionView::Chat,
        "Session changed while processing. Recording was not sent."
    );
    ensure!(
        !core.chat.busy(sid),
        "The agent is busy. Retry from Snapshots when ready."
    );
    core.chat_setup(&session).await;
    core.send_chat(
        sid,
        saturn_chat::driver::Prompt {
            plan: false,
            text,
            images: core.upload(&images)?,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_strokes_in_long_recordings() {
        let times = frame_times(300.0, &[5_000, 5_000, 240_000, u32::MAX]);
        assert_eq!(times.len(), 8);
        assert!(times.contains(&5.2) && times.contains(&240.2));
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
        let many = frame_times(300.0, &(1..=90).map(|i| i * 1000).collect::<Vec<_>>());
        assert_eq!(many.len(), 8);
        assert_eq!(many[0], 1.2);
        assert_eq!(many[7], 90.2);
    }

    #[tokio::test]
    async fn samples_short_video() -> Result<()> {
        if Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .is_err()
        {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("clip.mp4");
        run(
            Command::new("ffmpeg")
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=red:s=320x240:d=4",
                    "-c:v",
                    "mpeg4",
                ])
                .arg(&path),
            15,
        )
        .await?;
        let (text, images) = prepare(&path, false, &[], Language::Auto).await?;
        assert!(text.contains("1.00s, 3.00s"));
        assert_eq!(images.len(), 2);
        assert!(STANDARD.decode(&images[0].data)?.starts_with(&[255, 216]));
        Ok(())
    }
}
