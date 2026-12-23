//! Voice input (PLAN 16): speech to text with whisper.cpp's `whisper-cli`, run once per recording.
//! The audio goes in through stdin and the text comes out on stdout: nothing is written to disk,
//! and whisper is gone from RAM when the process ends. The desktop app records the microphone.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// whisper.cpp wants 16 kHz mono.
pub const RATE: u32 = 16_000;
/// The default model, measured in TASK-072: 2.7 s for 10 s of speech on an i5-8250U.
pub const DEFAULT_MODEL: &str = "ggml-base.en.bin";

/// Voice model files (ggml `.bin`), sorted, with sizes. `.part` downloads are left out.
pub fn installed(dir: &Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            (f.path().is_file() && name.to_ascii_lowercase().ends_with(".bin"))
                .then(|| (name, f.metadata().map_or(0, |m| m.len())))
        })
        .collect();
    out.sort();
    out
}

/// The setting's model if it is there, else base.en, else the first one.
pub fn pick_model(dir: &Path, setting: Option<&str>) -> Option<PathBuf> {
    let have = installed(dir);
    let has = |n: &str| have.iter().any(|(f, _)| f == n);
    setting
        .filter(|n| has(n))
        .or_else(|| has(DEFAULT_MODEL).then_some(DEFAULT_MODEL))
        .or_else(|| have.first().map(|(n, _)| n.as_str()))
        .map(|n| dir.join(n))
}

/// Interleaved f32 samples at any rate and channel count -> 16 kHz mono i16 (linear interpolation).
pub fn to_16k_mono(data: &[f32], channels: u16, rate: u32) -> Vec<i16> {
    let ch = channels.max(1) as usize;
    let mono: Vec<f32> = data
        .chunks(ch)
        .map(|f| f.iter().sum::<f32>() / f.len() as f32)
        .collect();
    if mono.is_empty() || rate == 0 {
        return Vec::new();
    }
    let n = (mono.len() as u64 * RATE as u64 / rate as u64) as usize;
    let step = rate as f64 / RATE as f64;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let j = x as usize;
            let a = mono[j.min(mono.len() - 1)];
            let b = mono[(j + 1).min(mono.len() - 1)];
            let v = a + (b - a) * (x - j as f64) as f32;
            (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
        })
        .collect()
}

/// Loudness 0-1 for the level meter (RMS, scaled so normal speech fills about half).
pub fn level(data: &[f32]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let rms = (data.iter().map(|v| v * v).sum::<f32>() / data.len() as f32).sqrt();
    (rms * 4.0).min(1.0)
}

/// A 16-bit PCM mono WAV file, in memory.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let bytes = (samples.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + bytes as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + bytes).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes()); // bytes per second
    w.extend_from_slice(&2u16.to_le_bytes()); // block align
    w.extend_from_slice(&16u16.to_le_bytes()); // bits
    w.extend_from_slice(b"data");
    w.extend_from_slice(&bytes.to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// Runs `whisper-cli` on 16 kHz mono samples and returns the text (English, no timestamps).
pub fn transcribe(
    whisper_dir: &Path,
    model: &Path,
    threads: u32,
    samples: &[i16],
) -> Result<String, String> {
    let exe = whisper_dir.join("whisper-cli.exe");
    if !exe.is_file() {
        return Err(format!(
            "whisper-cli.exe was not found in {}. Set the folder: hey config set whisper_dir <folder>",
            whisper_dir.display()
        ));
    }
    if samples.len() < RATE as usize / 4 {
        return Ok(String::new()); // under 0.25 s: nothing was said
    }
    let mut child = Command::new(&exe)
        .args(["-m"])
        .arg(model)
        .args([
            "-t",
            &threads.max(1).to_string(),
            "-l",
            "en",
            "-nt",
            "-np",
            "-f",
            "-",
            "-otxt",
            "-of",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| format!("Could not start whisper-cli: {e}"))?;
    let audio = wav(samples);
    let mut stdin = child.stdin.take().expect("piped");
    // Write on a thread: whisper-cli reads all of stdin first, but a full stderr pipe must not block us.
    let writer = std::thread::spawn(move || stdin.write_all(&audio));
    let mut err = String::new();
    let mut stderr = child.stderr.take().expect("piped");
    let err_reader = std::thread::spawn(move || {
        let _ = stderr.read_to_string(&mut err);
        err
    });
    let mut out = String::new();
    child
        .stdout
        .take()
        .expect("piped")
        .read_to_string(&mut out)
        .map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    let _ = writer.join();
    let err = err_reader.join().unwrap_or_default();
    if !status.success() {
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no message");
        return Err(format!("Speech to text failed: {last}"));
    }
    Ok(clean(&out))
}

/// whisper's text -> one line. Drops markers like [BLANK_AUDIO] or (wind blowing).
pub fn clean(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let l = line.trim();
        let marker =
            (l.starts_with('[') && l.ends_with(']')) || (l.starts_with('(') && l.ends_with(')'));
        if l.is_empty() || marker {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(l);
    }
    out
}

/// A clear message for a microphone error (PLAN 16: Windows privacy can block desktop apps).
pub fn mic_error(e: &str) -> String {
    let low = e.to_ascii_lowercase();
    if low.contains("access") && low.contains("denied") || low.contains("0x80070005") {
        "Windows blocks the microphone. Turn it on in Settings > Privacy & security > Microphone > Let desktop apps access your microphone.".into()
    } else if low.contains("no input device")
        || low.contains("not found")
        || low.contains("device not available")
    {
        "No microphone was found. Plug one in, or pick another one in Settings > Voice.".into()
    } else {
        format!("The microphone did not start: {e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_turns_into_a_16k_mono_wav() {
        // 0.1 s of 48 kHz stereo: left 0.5, right 0 -> mono 0.25, 1600 samples.
        let data: Vec<f32> = (0..4800).flat_map(|_| [0.5f32, 0.0]).collect();
        let s = to_16k_mono(&data, 2, 48_000);
        assert_eq!(s.len(), 1600);
        assert!(s.iter().all(|v| (*v - 8191).abs() <= 1), "{:?}", &s[..3]);
        let w = wav(&s);
        assert_eq!(w.len(), 44 + 3200);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 3200);
        assert!(to_16k_mono(&[], 1, 44_100).is_empty());
        assert_eq!(level(&[0.0; 10]), 0.0);
        assert_eq!(level(&[1.0; 10]), 1.0);
    }

    #[test]
    fn models_text_and_errors() {
        let d = std::env::temp_dir().join(format!("hey-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(pick_model(&d, None), None);
        for f in ["ggml-tiny.en.bin", "ggml-base.en.bin.part", "notes.txt"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert_eq!(pick_model(&d, None), Some(d.join("ggml-tiny.en.bin")));
        std::fs::write(d.join(DEFAULT_MODEL), b"x").unwrap();
        assert_eq!(pick_model(&d, None), Some(d.join(DEFAULT_MODEL)));
        assert_eq!(
            pick_model(&d, Some("ggml-tiny.en.bin")),
            Some(d.join("ggml-tiny.en.bin"))
        );
        assert_eq!(
            pick_model(&d, Some("gone.bin")),
            Some(d.join(DEFAULT_MODEL))
        );
        assert_eq!(installed(&d).len(), 2);
        let _ = std::fs::remove_dir_all(&d);

        assert_eq!(
            clean("\n Hello there.\n[BLANK_AUDIO]\n How are you?\n(wind)\n"),
            "Hello there. How are you?"
        );
        assert!(
            mic_error("The requested device is not available: Access is denied. (0x80070005)")
                .starts_with("Windows blocks the microphone")
        );
        assert!(mic_error("no input device available").starts_with("No microphone"));
        assert!(
            transcribe(Path::new("Z:\\none"), Path::new("m.bin"), 4, &[0; 16000])
                .unwrap_err()
                .contains("whisper-cli.exe was not found")
        );
    }

    /// Real whisper: `cargo test -p hey voice -- --ignored` with HEY_WHISPER_DIR and HEY_VOICE_MODELS_DIR set.
    #[test]
    #[ignore]
    fn real_whisper_reads_the_fixture() {
        let s = hey_core::settings::Settings::default();
        let model = pick_model(&s.voice_models_dir(), None).expect("a voice model");
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/voice/short.wav"
        ))
        .unwrap();
        let samples: Vec<i16> = bytes[44..]
            .chunks(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        let t = std::time::Instant::now();
        let text = transcribe(&s.whisper_dir(), &model, s.threads(), &samples).unwrap();
        eprintln!("{:.1} s: {text}", t.elapsed().as_secs_f32());
        assert!(text.contains("meeting moves to Friday"), "{text}");
    }
}
