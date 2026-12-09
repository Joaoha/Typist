//! Continuous (streaming) capture for meeting mode.
//!
//! Unlike [`super::AudioRecorder`], which buffers one dictation and hands the
//! whole recording back on stop, these streams deliver mono `f32` blocks at
//! the device's native rate to a callback for as long as they are open.
//! Resampling and mixing happen in the caller.
//!
//! System audio ("what the computer is playing"):
//! - Windows: WASAPI loopback. cpal 0.16 enables `AUDCLNT_STREAMFLAGS_LOOPBACK`
//!   transparently when an input stream is built on an output (render)
//!   device, so we open the default output device as an input.
//! - Linux: an ALSA capture device whose name contains "monitor" (a
//!   PulseAudio/PipeWire monitor exposed through ALSA), otherwise `parec`
//!   recording the default sink's monitor (`@DEFAULT_MONITOR@`), which works
//!   on both PulseAudio and PipeWire (pipewire-pulse).
//! - macOS 14.4+: a Core Audio process tap of every other process, read
//!   through a private aggregate device (see [`super::macos_tap`]).

use std::sync::mpsc;
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Sample, SizedSample};

use super::AudioRecorder;

/// Receives mono samples at the stream's native sample rate.
pub type SampleSink = Box<dyn FnMut(&[f32]) + Send + 'static>;

/// A running capture. Stops (and joins its thread) on [`CaptureStream::stop`]
/// or when dropped. Once stopped, the sink has been dropped.
pub struct CaptureStream {
    stop_tx: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    child: Option<std::process::Child>,
    #[cfg(target_os = "macos")]
    tap: Option<super::macos_tap::SystemTap>,
    sample_rate: u32,
    description: String,
}

impl CaptureStream {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Human-readable source description for logs (device name).
    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn stop(&mut self) {
        // Dropping the sender wakes the capture thread, which drops the
        // cpal stream (and with it the sink).
        self.stop_tx.take();
        #[cfg(target_os = "linux")]
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(target_os = "macos")]
        if let Some(mut tap) = self.tap.take() {
            tap.stop();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CaptureStream {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Open a continuous capture on an input device (`None` = default input).
pub fn open_input_capture(
    device: Option<cpal::Device>,
    sink: SampleSink,
) -> Result<CaptureStream, String> {
    use cpal::traits::HostTrait;
    let device = match device {
        Some(d) => d,
        None => crate::audio_toolkit::get_cpal_host()
            .default_input_device()
            .ok_or_else(|| "No input device found".to_string())?,
    };
    let config = AudioRecorder::get_preferred_config(&device)
        .map_err(|e| format!("Failed to fetch preferred config: {e}"))?;
    spawn_cpal_capture(device, config, sink)
}

/// Whether system-audio capture can work on this machine.
pub fn is_system_audio_capture_supported() -> bool {
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        find_in_path("parec").is_some() || find_alsa_monitor_device().is_some()
    }
    #[cfg(target_os = "macos")]
    {
        super::macos_tap::is_supported()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// Open a continuous capture of the computer's audio output.
pub fn open_system_capture(sink: SampleSink) -> Result<CaptureStream, String> {
    #[cfg(target_os = "windows")]
    {
        use cpal::traits::HostTrait;
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| "No audio output device found to capture".to_string())?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("Failed to read the output device format: {e}"))?;
        // Building an *input* stream on a render device = WASAPI loopback.
        spawn_cpal_capture(device, config, sink)
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(device) = find_alsa_monitor_device() {
            let config = AudioRecorder::get_preferred_config(&device)
                .map_err(|e| format!("Failed to fetch monitor device config: {e}"))?;
            return spawn_cpal_capture(device, config, sink);
        }
        if let Some(parec) = find_in_path("parec") {
            return spawn_parec_capture(&parec, sink);
        }
        Err(
            "No system audio source found. Install the PulseAudio utilities \
             (the `parec` command, e.g. package pulseaudio-utils) or expose your \
             output's monitor as an ALSA capture device."
                .to_string(),
        )
    }
    #[cfg(target_os = "macos")]
    {
        let tap = super::macos_tap::start(sink)?;
        Ok(CaptureStream {
            stop_tx: None,
            thread: None,
            sample_rate: tap.sample_rate(),
            description: tap.description(),
            tap: Some(tap),
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = sink;
        Err("System audio capture is not supported on this platform yet".to_string())
    }
}

/// Build and run a cpal input stream on its own thread (cpal streams are not
/// `Send` on every platform, so the stream must live where it was built).
fn spawn_cpal_capture(
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    sink: SampleSink,
) -> Result<CaptureStream, String> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let sample_rate = config.sample_rate().0;
    let channels = config.channels() as usize;
    let description = device.name().unwrap_or_else(|_| "Unknown".into());
    let thread_description = description.clone();

    let thread = std::thread::spawn(move || {
        let built = match config.sample_format() {
            cpal::SampleFormat::U8 => build_stream::<u8>(&device, &config, channels, sink),
            cpal::SampleFormat::I8 => build_stream::<i8>(&device, &config, channels, sink),
            cpal::SampleFormat::I16 => build_stream::<i16>(&device, &config, channels, sink),
            cpal::SampleFormat::I32 => build_stream::<i32>(&device, &config, channels, sink),
            cpal::SampleFormat::F32 => build_stream::<f32>(&device, &config, channels, sink),
            other => Err(format!("Unsupported sample format: {other:?}")),
        };
        let stream = match built {
            Ok(s) => s,
            Err(e) => {
                let _ = init_tx.send(Err(e));
                return;
            }
        };
        if let Err(e) = stream.play() {
            let _ = init_tx.send(Err(format!("Failed to start audio stream: {e}")));
            return;
        }
        log::info!(
            "Meeting capture started on {:?} ({} Hz, {} ch)",
            thread_description,
            sample_rate,
            channels
        );
        let _ = init_tx.send(Ok(()));
        // Block until stop() drops the sender.
        let _ = stop_rx.recv();
        drop(stream);
        log::debug!("Meeting capture stopped on {:?}", thread_description);
    });

    match init_rx.recv() {
        Ok(Ok(())) => Ok(CaptureStream {
            stop_tx: Some(stop_tx),
            thread: Some(thread),
            #[cfg(target_os = "linux")]
            child: None,
            #[cfg(target_os = "macos")]
            tap: None,
            sample_rate,
            description,
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(e) => {
            let _ = thread.join();
            Err(format!("Audio capture thread failed to start: {e}"))
        }
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    channels: usize,
    mut sink: SampleSink,
) -> Result<cpal::Stream, String>
where
    T: Sample + SizedSample + Send + 'static,
    f32: cpal::FromSample<T>,
{
    let mut mono: Vec<f32> = Vec::new();
    let channels = channels.max(1);
    let data_cb = move |data: &[T], _: &cpal::InputCallbackInfo| {
        mono.clear();
        if channels == 1 {
            mono.extend(data.iter().map(|&s| s.to_sample::<f32>()));
        } else {
            mono.extend(data.chunks_exact(channels).map(|frame| {
                frame.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / channels as f32
            }));
        }
        if !mono.is_empty() {
            sink(&mono);
        }
    };
    device
        .build_input_stream(
            &config.clone().into(),
            data_cb,
            |err| log::error!("Meeting capture stream error: {}", err),
            None,
        )
        .map_err(|e| format!("Failed to build input stream: {e}"))
}

/// Average the channels of each frame into `out` (cleared first). `planes`
/// are the buffers of one callback with their channel counts: a single
/// interleaved buffer, or one buffer per channel. Frames past the shortest
/// buffer are dropped.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn mix_down(planes: &[(&[f32], usize)], out: &mut Vec<f32>) {
    out.clear();
    let planes: Vec<(&[f32], usize)> = planes
        .iter()
        .copied()
        .filter(|(_, channels)| *channels > 0)
        .collect();
    let total: usize = planes.iter().map(|(_, channels)| channels).sum();
    let Some(frames) = planes.iter().map(|(data, ch)| data.len() / ch).min() else {
        return;
    };
    out.extend((0..frames).map(|frame| {
        let sum: f32 = planes
            .iter()
            .map(|(data, ch)| data[frame * ch..(frame + 1) * ch].iter().sum::<f32>())
            .sum();
        sum / total as f32
    }));
}

#[cfg(target_os = "linux")]
fn find_alsa_monitor_device() -> Option<cpal::Device> {
    crate::audio_toolkit::list_input_devices()
        .ok()?
        .into_iter()
        .find(|d| d.name.to_lowercase().contains("monitor"))
        .map(|d| d.device)
}

#[cfg(target_os = "linux")]
fn find_in_path(program: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

/// Sample rate requested from `parec` (the sound server resamples).
#[cfg(target_os = "linux")]
const PAREC_RATE: u32 = 16_000;

#[cfg(target_os = "linux")]
fn spawn_parec_capture(
    parec: &std::path::Path,
    mut sink: SampleSink,
) -> Result<CaptureStream, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let mut child = Command::new(parec)
        .args([
            "--device=@DEFAULT_MONITOR@",
            "--format=float32le",
            "--channels=1",
            "--raw",
            "--latency-msec=100",
        ])
        .arg(format!("--rate={PAREC_RATE}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start parec for system audio: {e}"))?;

    // parec exits straight away when there is no sound server or no monitor.
    std::thread::sleep(std::time::Duration::from_millis(250));
    match child.try_wait() {
        Ok(Some(status)) => {
            return Err(format!(
                "parec could not record the system audio monitor (exit status {status}). \
                 Is PulseAudio or PipeWire running?"
            ));
        }
        Ok(None) => {}
        Err(e) => {
            // A dropped Child is not killed; do not leave parec running.
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("Failed to check parec: {e}"));
        }
    }

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("parec produced no output pipe".to_string());
    };

    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut carry: Vec<u8> = Vec::with_capacity(4);
        let mut samples: Vec<f32> = Vec::with_capacity(buf.len() / 4 + 1);
        loop {
            // stop() kills the child, which ends the read with EOF.
            let n = match stdout.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    log::warn!("parec read failed: {}", e);
                    break;
                }
            };
            carry.extend_from_slice(&buf[..n]);
            let whole = carry.len() / 4 * 4;
            samples.clear();
            samples.extend(
                carry[..whole]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b)),
            );
            carry.drain(..whole);
            if !samples.is_empty() {
                sink(&samples);
            }
            if matches!(stop_rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)) {
                break;
            }
        }
        log::debug!("parec system-audio reader finished");
    });

    log::info!("Meeting system-audio capture started via parec (default monitor)");
    Ok(CaptureStream {
        stop_tx: Some(stop_tx),
        thread: Some(thread),
        child: Some(child),
        sample_rate: PAREC_RATE,
        description: "parec @DEFAULT_MONITOR@".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::mix_down;

    #[test]
    fn mix_down_averages_interleaved_frames() {
        let mut out = vec![9.0];
        mix_down(&[(&[1.0, 0.0, 0.5, 0.5, 0.2], 2)], &mut out);
        // The odd trailing sample is not a whole frame.
        assert_eq!(out, vec![0.5, 0.5]);
    }

    #[test]
    fn mix_down_averages_one_buffer_per_channel() {
        let mut out = Vec::new();
        mix_down(&[(&[1.0, -1.0, 0.0], 1), (&[0.0, -1.0], 1)], &mut out);
        assert_eq!(out, vec![0.5, -1.0]);
    }

    #[test]
    fn mix_down_with_no_audio_is_empty() {
        let mut out = vec![1.0];
        mix_down(&[], &mut out);
        assert!(out.is_empty());
        mix_down(&[(&[1.0], 0)], &mut out);
        assert!(out.is_empty());
    }
}
