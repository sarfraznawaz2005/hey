//! Voice input (PLAN 16): the mic button records with cpal, keeps the audio in memory, and
//! `hey::voice::transcribe` turns it into text. One recording at a time, for both windows.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hey::voice;
use hey_core::settings::Settings;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, WebviewWindow};

type Res<T> = Result<T, String>;

/// What a recording thread hands back: interleaved samples, channels, sample rate.
type Captured = (Vec<f32>, u16, u32);

struct Rec {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Res<Captured>>,
}

#[derive(Default)]
pub struct VoiceState(Mutex<Option<Rec>>);

fn device_name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|x| x.name().to_string())
}

/// For Settings > Voice and the mic button: on/off, models, microphones, max length.
#[tauri::command]
pub fn voice_info() -> Res<Value> {
    let s = Settings::load()?;
    let dir = s.voice_models_dir();
    let devices: Vec<String> = cpal::default_host()
        .input_devices()
        .map(|it| it.filter_map(|d| device_name(&d)).collect())
        .unwrap_or_default();
    Ok(json!({
        "on": s.voice,
        "models": voice::installed(&dir).into_iter().map(|(file, size)| json!({"file": file, "size": size})).collect::<Vec<_>>(),
        "model": voice::pick_model(&dir, s.voice_model.as_deref()).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
        "devices": devices,
        "max_secs": s.voice_max_secs,
        "engine": s.whisper_dir().join("whisper-cli.exe").is_file(),
    }))
}

/// Starts recording. Every 100 ms the window gets `hey://voice-level` {level, secs};
/// at the max length the recording stops by itself and sends `hey://voice-max`.
#[tauri::command]
pub fn voice_start(win: WebviewWindow, st: tauri::State<'_, VoiceState>) -> Res<()> {
    let mut cur = st.0.lock().unwrap();
    if cur.is_some() {
        return Err("Hey is already recording (in the other window?).".into());
    }
    let s = Settings::load()?;
    if !s.voice {
        return Err("Voice input is off. Turn it on in Settings > Voice.".into());
    }
    if voice::pick_model(&s.voice_models_dir(), s.voice_model.as_deref()).is_none() {
        return Err("No voice model yet. Get one in Settings > Voice.".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Res<()>>();
    let stop2 = stop.clone();
    let max = Duration::from_secs(s.voice_max_secs as u64);
    let device = s.voice_device.clone();
    let thread = std::thread::spawn(move || record(win, device, max, stop2, ready_tx));
    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => {
            *cur = Some(Rec { stop, thread });
            Ok(())
        }
        Ok(Err(e)) => Err(e),
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err("The microphone did not start in 10 s.".into())
        }
    }
}

/// The cpal stream is not Send, so it lives on this thread from start to stop.
fn record(
    win: WebviewWindow,
    device: Option<String>,
    max: Duration,
    stop: Arc<AtomicBool>,
    ready: std::sync::mpsc::Sender<Res<()>>,
) -> Res<Captured> {
    let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
    let fail = |e: String| {
        let _ = ready.send(Err(e.clone()));
        Err(e)
    };
    // Dev QA only: HEY_VOICE_FAKE=<16 kHz mono wav> stands in for the microphone, in real time.
    if let Some(fake) = std::env::var_os("HEY_VOICE_FAKE").filter(|_| hey_core::paths::is_dev()) {
        let bytes = std::fs::read(&fake).map_err(|e| e.to_string())?;
        let all: Vec<f32> = bytes
            .get(44..)
            .unwrap_or_default()
            .chunks(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();
        let _ = ready.send(Ok(()));
        return pump(&win, &buf, &stop, max, Some(all))
            .map(|_| (std::mem::take(&mut *buf.lock().unwrap()), 1, voice::RATE));
    }
    let host = cpal::default_host();
    let dev = match &device {
        Some(name) => host
            .input_devices()
            .ok()
            .and_then(|mut it| it.find(|d| device_name(d).as_deref() == Some(name.as_str()))),
        None => host.default_input_device(),
    };
    let Some(dev) = dev else {
        return fail(voice::mic_error(&format!(
            "no input device available{}",
            device
                .map(|d| format!(" ({d} not found)"))
                .unwrap_or_default()
        )));
    };
    let cfg = match dev.default_input_config() {
        Ok(c) => c,
        Err(e) => return fail(voice::mic_error(&e.to_string())),
    };
    let (channels, rate) = (cfg.channels(), cfg.sample_rate());
    let err_fn = |e| eprintln!("microphone: {e}");
    let b = buf.clone();
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => dev.build_input_stream(
            cfg.config(),
            move |d: &[f32], _: &_| b.lock().unwrap().extend_from_slice(d),
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => dev.build_input_stream(
            cfg.config(),
            move |d: &[i16], _: &_| {
                b.lock()
                    .unwrap()
                    .extend(d.iter().map(|v| *v as f32 / 32768.0))
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::I32 => dev.build_input_stream(
            cfg.config(),
            move |d: &[i32], _: &_| {
                b.lock()
                    .unwrap()
                    .extend(d.iter().map(|v| *v as f32 / 2147483648.0))
            },
            err_fn,
            None,
        ),
        f => {
            return fail(format!(
                "The microphone sends {f} samples, which Hey cannot read."
            ));
        }
    };
    let stream = match stream.and_then(|s| s.play().map(|_| s)) {
        Ok(s) => s,
        Err(e) => return fail(voice::mic_error(&e.to_string())),
    };
    let _ = ready.send(Ok(()));
    pump(&win, &buf, &stop, max, None)?;
    drop(stream);
    let data = std::mem::take(&mut *buf.lock().unwrap());
    Ok((data, channels, rate))
}

/// Sends the level 10 times a second until stop or the max length. `fake` feeds samples in real time.
fn pump(
    win: &WebviewWindow,
    buf: &Mutex<Vec<f32>>,
    stop: &AtomicBool,
    max: Duration,
    fake: Option<Vec<f32>>,
) -> Res<()> {
    let start = Instant::now();
    let mut seen = 0;
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(all) = &fake {
            let upto =
                ((start.elapsed().as_secs_f64() * voice::RATE as f64) as usize).min(all.len());
            let mut b = buf.lock().unwrap();
            let have = b.len();
            b.extend_from_slice(&all[have..upto]);
        }
        let level = {
            let b = buf.lock().unwrap();
            let l = voice::level(&b[seen.min(b.len())..]);
            seen = b.len();
            l
        };
        let secs = start.elapsed().as_secs_f32();
        let _ = win.emit_to(
            win.label(),
            "hey://voice-level",
            json!({"level": level, "secs": secs}),
        );
        if start.elapsed() >= max {
            let _ = win.emit_to(win.label(), "hey://voice-max", ());
            break;
        }
    }
    Ok(())
}

fn finish(st: &VoiceState) -> Res<Captured> {
    let rec = st.0.lock().unwrap().take().ok_or("Hey is not recording.")?;
    rec.stop.store(true, Ordering::SeqCst);
    rec.thread
        .join()
        .map_err(|_| "The recording stopped with an error.".to_string())?
}

/// Stops and returns the text. The audio is dropped here; it never touches the disk.
#[tauri::command]
pub async fn voice_stop(st: tauri::State<'_, VoiceState>) -> Res<String> {
    let (data, channels, rate) = finish(&st)?;
    tauri::async_runtime::spawn_blocking(move || {
        let samples = voice::to_16k_mono(&data, channels, rate);
        drop(data);
        let s = Settings::load()?;
        let model = voice::pick_model(&s.voice_models_dir(), s.voice_model.as_deref())
            .ok_or("No voice model yet. Get one in Settings > Voice.")?;
        voice::transcribe(&s.whisper_dir(), &model, s.threads(), &samples)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Esc: stops and throws the audio away.
#[tauri::command]
pub fn voice_cancel(st: tauri::State<'_, VoiceState>) {
    let _ = finish(&st);
}
