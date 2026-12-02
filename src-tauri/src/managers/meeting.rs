//! Meeting mode: record the microphone (and optionally the computer's audio
//! output) for a whole meeting, transcribe it in chunks while it runs, and
//! keep the transcript in the history database.
//!
//! Pipeline:
//! ```text
//! mic capture ──┐ (native rate, mono)          ┌─> mic Chunker ────┐
//!               ├─> chunker thread: resample ──┤                   ├─> queue
//! system audio ─┘   to 16 kHz, align clocks    └─> system Chunker ─┘     │
//!                worker thread: TranscriptionManager::transcribe per chunk <┘
//!                  -> echo guard -> meeting_segments row + `meeting-segment` event
//! ```
//! The two sources are never mixed: each is chunked and transcribed on its
//! own, so speech that overlaps is not lost to the louder voice, and every
//! segment records who spoke (`you` for the microphone, `others` for the
//! system audio; unset in microphone-only meetings). Chunks are short (a
//! few seconds, cut at pauses), so the transcript follows the conversation.
//! Stopping closes the captures, which ends the chunker thread (it flushes
//! the tails into last chunks), which ends the worker once the queue is
//! drained.
//! With "Tell voices apart on calls" on, the worker also hands each stored
//! system-audio segment's audio to the `meeting-voices` thread
//! ([`voices`]), which works out who on the call said it; it ends after the
//! worker.
//! Dictation keeps working meanwhile: it has its own recorder stream, and
//! `TranscriptionManager::transcribe` serialises the two callers.

pub mod chunker;
pub mod sources;
pub mod store;
pub mod types;

// Screenshots during a meeting, and markdown export.
pub mod assets;
pub mod screenshot;

// Region screenshots (the snip overlay) and the annotation editor.
pub mod editor;
pub mod snip;

// Notes the user types during or after a meeting.
pub mod notes;

// Who spoke: speakers, and the calendar event and attendees of a meeting.
pub mod speakers;

// Telling voices apart on calls, and remembered voices.
pub mod voices;
// Naming speakers from Teams live captions (read on Windows only).
pub mod captions;
pub mod teams_captions;

pub use types::{MeetingDetail, MeetingSegment, MeetingState, MeetingStatus, MeetingSummary};

use crate::managers::call_detect::rules::CallApp;

use crate::audio_toolkit::audio::capture::{self, CaptureStream};
use crate::audio_toolkit::audio::FrameResampler;
use crate::audio_toolkit::constants::WHISPER_SAMPLE_RATE;
use crate::managers::audio::AudioRecordingManager;
use crate::managers::history::HistoryManager;
use crate::managers::model::ModelManager;
use crate::managers::transcription::TranscriptionManager;
use crate::settings::get_settings;
use chunker::{AudioChunk, Chunker, ChunkerConfig};
use log::{debug, error, info, warn};
use sources::{next_job, ClockAligner, EchoGuard, QueueItem, Source, SourcedChunk};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Event carrying a [`MeetingStatus`] whenever the meeting state changes or a
/// segment is added.
pub const STATUS_EVENT: &str = "meeting-status-changed";
/// Event carrying each newly transcribed [`MeetingSegment`].
pub const SEGMENT_EVENT: &str = "meeting-segment";
/// Event carrying a [`MeetingErrorEvent`] when something fails outside a
/// command call (tray/CLI toggles, chunk transcription), so the UI can tell
/// the user instead of the failure only reaching the log.
pub const ERROR_EVENT: &str = "meeting-error";
/// Event carrying a meeting's [`types::MeetingPeople`] whenever its speakers,
/// attendees or matched calendar event change (calendar match, rename).
pub const PEOPLE_EVENT: &str = "meeting-people-changed";

/// Announce a meeting's speakers and attendees as they are now stored.
pub(crate) fn emit_people(app: &AppHandle, people: &types::MeetingPeople) {
    if let Err(e) = app.emit(PEOPLE_EVENT, people) {
        warn!("Failed to emit {}: {}", PEOPLE_EVENT, e);
    }
}

/// Payload of [`ERROR_EVENT`]. `kind` is `start_failed`, `stop_failed` or
/// `transcription_failed`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct MeetingErrorEvent {
    pub kind: &'static str,
    pub detail: String,
}

pub(crate) fn emit_error(app: &AppHandle, kind: &'static str, detail: String) {
    let payload = MeetingErrorEvent { kind, detail };
    if let Err(e) = app.emit(ERROR_EVENT, &payload) {
        warn!("Failed to emit {}: {}", ERROR_EVENT, e);
    }
}

/// How far one source may run ahead of the other before the one behind is
/// padded with silence (0.5 s at 16 kHz). Keeps both clocks on meeting time
/// when a source stops delivering (WASAPI loopback is silent while nothing
/// plays).
const MAX_SOURCE_LAG_SAMPLES: usize = WHISPER_SAMPLE_RATE as usize / 2;
/// When more than this much audio (20 s) is queued behind the next chunk,
/// the worker is falling behind and merges queued chunks of one source into
/// a single transcription call to catch up.
const BACKLOG_SAMPLES: usize = WHISPER_SAMPLE_RATE as usize * 20;
/// Longest merged transcription (30 s), so one call stays within what every
/// engine handles well.
const MAX_MERGED_SAMPLES: usize = WHISPER_SAMPLE_RATE as usize * 30;
/// Chunks shorter than 1 s are padded (as dictation does) so every engine
/// accepts them.
const MIN_CHUNK_SAMPLES: usize = WHISPER_SAMPLE_RATE as usize;
const PADDED_CHUNK_SAMPLES: usize = WHISPER_SAMPLE_RATE as usize * 5 / 4;

enum AudioMsg {
    Mic(Vec<f32>),
    System(Vec<f32>),
}

/// Threads and streams of a meeting being recorded.
struct Running {
    mic: CaptureStream,
    system: Option<CaptureStream>,
    chunker: JoinHandle<()>,
    worker: JoinHandle<()>,
    /// Works out who spoke on the call (system audio only, when on).
    voices: Option<JoinHandle<()>>,
}

struct Session {
    state: MeetingState,
    meeting_id: Option<i64>,
    started_at: Option<i64>,
    started: Option<Instant>,
    /// Elapsed time frozen at stop, reported while finalising.
    stopped_elapsed: Option<u64>,
    system_audio: bool,
    running: Option<Running>,
}

impl Session {
    fn idle() -> Self {
        Self {
            state: MeetingState::Idle,
            meeting_id: None,
            started_at: None,
            started: None,
            stopped_elapsed: None,
            system_audio: false,
            running: None,
        }
    }
}

pub struct MeetingManager {
    app: AppHandle,
    session: Mutex<Session>,
    /// Mirrors `state != Idle` without taking the session lock (read from
    /// the transcription manager's unload checks).
    active: AtomicBool,
    segments: Arc<AtomicU32>,
}

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The title a new meeting gets. A calendar match replaces it only while the
/// meeting still has it.
pub(crate) fn default_title(started_at: i64) -> String {
    let when = chrono::DateTime::from_timestamp(started_at, 0)
        .map(|utc| {
            utc.with_timezone(&chrono::Local)
                .format("%B %e, %Y %l:%M%p")
                .to_string()
        })
        .unwrap_or_else(|| started_at.to_string());
    let when = when.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("Meeting {when}")
}

impl MeetingManager {
    pub fn new(app: &AppHandle) -> Self {
        Self {
            app: app.clone(),
            session: Mutex::new(Session::idle()),
            active: AtomicBool::new(false),
            segments: Arc::new(AtomicU32::new(0)),
        }
    }

    fn lock_session(&self) -> MutexGuard<'_, Session> {
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Recording or finalising.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> MeetingStatus {
        let s = self.lock_session();
        if s.state == MeetingState::Idle {
            return MeetingStatus::idle();
        }
        let elapsed_secs = s
            .stopped_elapsed
            .or_else(|| s.started.map(|t| t.elapsed().as_secs()))
            .unwrap_or(0);
        MeetingStatus {
            state: s.state,
            meeting_id: s.meeting_id,
            started_at: s.started_at,
            elapsed_secs,
            system_audio: s.system_audio,
            segments_transcribed: self.segments.load(Ordering::SeqCst),
        }
    }

    /// Emit the current status and refresh the tray's start/stop label. Must
    /// not be called with the session lock held.
    fn publish_status(&self) {
        let status = self.status();
        if let Err(e) = self.app.emit(STATUS_EVENT, &status) {
            warn!("Failed to emit {}: {}", STATUS_EVENT, e);
        }
        crate::tray::refresh_tray_menu(&self.app);
    }

    /// The id of the meeting being recorded and how far into it we are, in
    /// milliseconds. `None` unless a meeting is recording (not finalising).
    pub fn recording_position(&self) -> Option<(i64, u64)> {
        let s = self.lock_session();
        if s.state != MeetingState::Recording {
            return None;
        }
        let elapsed_ms = s.started?.elapsed().as_millis();
        Some((s.meeting_id?, u64::try_from(elapsed_ms).unwrap_or(u64::MAX)))
    }

    /// Like [`Self::recording_position`], but also covers a meeting that is
    /// being finalised (its clock then stands where recording stopped).
    pub fn timeline_position(&self) -> Option<(i64, u64)> {
        let s = self.lock_session();
        let elapsed_ms = match s.state {
            MeetingState::Idle => return None,
            MeetingState::Recording => {
                u64::try_from(s.started?.elapsed().as_millis()).unwrap_or(u64::MAX)
            }
            MeetingState::Finalising => s.stopped_elapsed?.saturating_mul(1000),
        };
        Some((s.meeting_id?, elapsed_ms))
    }

    pub fn start(&self, include_system_audio: bool) -> Result<(), String> {
        self.start_for(include_system_audio, None)
    }

    /// Start a meeting. `call` is the meeting app a call was detected in
    /// (auto-record), which helps pick the right calendar event.
    pub fn start_for(
        &self,
        include_system_audio: bool,
        call: Option<CallApp>,
    ) -> Result<(), String> {
        let meeting_id = self.start_recording(include_system_audio)?;
        // Name the people in it from the calendar, in the background. Does
        // nothing unless the device is paired with Agent System.
        crate::agent_system::calendar_match::attach_in_background(&self.app, meeting_id, call);
        Ok(())
    }

    fn start_recording(&self, include_system_audio: bool) -> Result<i64, String> {
        let meeting_id = {
            let mut session = self.lock_session();
            match session.state {
                MeetingState::Idle => {}
                MeetingState::Recording => {
                    return Err("A meeting is already being recorded".to_string())
                }
                MeetingState::Finalising => {
                    return Err("The previous meeting is still being finalised".to_string())
                }
            }
            if include_system_audio && !capture::is_system_audio_capture_supported() {
                return Err("System audio capture is not supported on this system".to_string());
            }

            let settings = get_settings(&self.app);
            let model_ready = self
                .app
                .state::<Arc<ModelManager>>()
                .get_model_info(&settings.selected_model)
                .is_some_and(|info| info.is_downloaded);
            if !model_ready {
                return Err(
                    "No transcription model is ready. Download and select a model first."
                        .to_string(),
                );
            }
            // Same as dictation: start loading now so the first chunk does
            // not wait for it (transcribe() waits if it is still loading).
            self.app
                .state::<Arc<TranscriptionManager>>()
                .initiate_model_load();

            let (audio_tx, audio_rx) = mpsc::channel::<AudioMsg>();

            let mic_device = self
                .app
                .state::<Arc<AudioRecordingManager>>()
                .get_effective_microphone_device(&settings);
            let mic_tx = audio_tx.clone();
            let mic = capture::open_input_capture(
                mic_device,
                Box::new(move |samples: &[f32]| {
                    let _ = mic_tx.send(AudioMsg::Mic(samples.to_vec()));
                }),
            )
            .map_err(|e| format!("Could not open the microphone: {e}"))?;

            let system = if include_system_audio {
                let sys_tx = audio_tx.clone();
                let stream = capture::open_system_capture(Box::new(move |samples: &[f32]| {
                    let _ = sys_tx.send(AudioMsg::System(samples.to_vec()));
                }))
                .map_err(|e| format!("Could not capture system audio: {e}"))?;
                Some(stream)
            } else {
                None
            };
            // Only the capture callbacks hold senders now, so the chunker
            // thread ends when the captures are closed.
            drop(audio_tx);

            let started_at = now_unix();
            let has_system = system.is_some();
            let meeting_id = self
                .app
                .state::<Arc<HistoryManager>>()
                .open_connection()
                .and_then(|conn| {
                    store::create_meeting(&conn, &default_title(started_at), started_at, has_system)
                })
                .map_err(|e| format!("Failed to create the meeting record: {e}"))?;

            let mic_rate = mic.sample_rate();
            let system_rate = system.as_ref().map(|s| s.sample_rate());
            info!(
                "Meeting {} started (mic: {} @ {} Hz, system audio: {})",
                meeting_id,
                mic.description(),
                mic_rate,
                system
                    .as_ref()
                    .map(|s| format!("{} @ {} Hz", s.description(), s.sample_rate()))
                    .unwrap_or_else(|| "off".to_string())
            );

            let (queue_tx, queue_rx) = mpsc::channel::<QueueItem>();
            let chunker = std::thread::Builder::new()
                .name("meeting-chunker".into())
                .spawn(move || run_chunker(audio_rx, mic_rate, system_rate, queue_tx))
                .map_err(|e| format!("Failed to start the meeting chunker: {e}"))?;

            // Voices are told apart on the system audio only: the
            // microphone is the user.
            let (voice_tx, voices) = if has_system && settings.meeting_voice_speakers {
                voices::start(&self.app, meeting_id).unzip()
            } else {
                (None, None)
            };

            self.segments.store(0, Ordering::SeqCst);
            let worker_app = self.app.clone();
            let worker_segments = self.segments.clone();
            let worker = std::thread::Builder::new()
                .name("meeting-transcriber".into())
                .spawn(move || {
                    run_worker(
                        worker_app,
                        meeting_id,
                        has_system,
                        queue_rx,
                        worker_segments,
                        voice_tx,
                    )
                })
                .map_err(|e| format!("Failed to start the meeting transcriber: {e}"))?;

            *session = Session {
                state: MeetingState::Recording,
                meeting_id: Some(meeting_id),
                started_at: Some(started_at),
                started: Some(Instant::now()),
                stopped_elapsed: None,
                system_audio: has_system,
                running: Some(Running {
                    mic,
                    system,
                    chunker,
                    worker,
                    voices,
                }),
            };
            self.active.store(true, Ordering::SeqCst);
            meeting_id
        };
        self.publish_status();
        Ok(meeting_id)
    }

    /// Stop recording, transcribe what is still queued, and return the
    /// meeting id once everything is saved. Blocks until then.
    pub fn stop(&self) -> Result<i64, String> {
        let (running, meeting_id, elapsed) = {
            let mut session = self.lock_session();
            match session.state {
                MeetingState::Recording => {}
                MeetingState::Idle => return Err("No meeting is being recorded".to_string()),
                MeetingState::Finalising => {
                    return Err("The meeting is already being finalised".to_string())
                }
            }
            let meeting_id = session
                .meeting_id
                .ok_or_else(|| "Meeting state is inconsistent (no id)".to_string())?;
            let running = session
                .running
                .take()
                .ok_or_else(|| "Meeting state is inconsistent (not running)".to_string())?;
            let elapsed = session.started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
            session.state = MeetingState::Finalising;
            session.stopped_elapsed = Some(elapsed);
            (running, meeting_id, elapsed)
        };
        self.publish_status();
        info!("Meeting {} stopping after {}s", meeting_id, elapsed);

        let Running {
            mic,
            system,
            chunker,
            worker,
            voices,
        } = running;
        // Closing the captures drops their senders, which lets the chunker
        // flush its tails and exit, which in turn ends the worker's queue.
        drop(mic);
        drop(system);
        if chunker.join().is_err() {
            error!("Meeting chunker thread panicked");
        }
        if worker.join().is_err() {
            error!("Meeting transcription thread panicked");
        }
        // The worker held the voice queue's sender: the voice thread now
        // finishes what is queued and ends.
        if let Some(voices) = voices {
            if voices.join().is_err() {
                error!("Meeting voice thread panicked");
            }
        }

        if let Err(e) = self
            .app
            .state::<Arc<HistoryManager>>()
            .open_connection()
            .and_then(|conn| store::finish_meeting(&conn, meeting_id, now_unix(), elapsed))
        {
            error!("Failed to finalise meeting {}: {}", meeting_id, e);
        }

        *self.lock_session() = Session::idle();
        self.active.store(false, Ordering::SeqCst);
        self.publish_status();
        info!(
            "Meeting {} finalised ({} segments)",
            meeting_id,
            self.segments.load(Ordering::SeqCst)
        );

        // The model was kept loaded for the meeting; honour "unload
        // immediately" now that it is over.
        self.app
            .state::<Arc<TranscriptionManager>>()
            .maybe_unload_immediately("meeting");

        // Every way of stopping (the button, the tray, the CLI, auto-record)
        // ends here, so this is where the user is offered to send the meeting.
        crate::agent_system::prompt::after_meeting_saved(&self.app, meeting_id);
        Ok(meeting_id)
    }
}

/// Start or stop a meeting (tray item, `--toggle-meeting`). Runs on its own
/// thread because stopping waits for the transcription queue. Starting
/// records system audio when the platform supports it, falling back to the
/// microphone alone if that capture cannot be opened.
pub fn toggle_meeting(app: &AppHandle, source: &str) {
    let Some(manager) = app.try_state::<Arc<MeetingManager>>() else {
        warn!(
            "Meeting manager not initialised; ignoring toggle from {}",
            source
        );
        return;
    };
    let manager = manager.inner().clone();
    let source = source.to_string();
    let app = app.clone();
    std::thread::spawn(move || match manager.status().state {
        MeetingState::Idle => {
            if let Err(e) = start_with_fallback(&manager, &source, None) {
                error!("Failed to start meeting: {}", e);
                emit_error(&app, "start_failed", e.to_string());
            }
        }
        MeetingState::Recording => {
            info!("Stopping meeting from {}", source);
            if let Err(e) = manager.stop() {
                error!("Failed to stop meeting: {}", e);
                emit_error(&app, "stop_failed", e.to_string());
            }
        }
        MeetingState::Finalising => {
            info!("Meeting is finalising; ignoring toggle from {}", source);
        }
    });
}

/// Start a meeting with system audio when the platform supports it, falling
/// back to the microphone alone if that capture cannot be opened.
/// `call` is the meeting app a call was detected in, when auto-recording.
pub fn start_with_fallback(
    manager: &MeetingManager,
    source: &str,
    call: Option<CallApp>,
) -> Result<(), String> {
    let with_system = capture::is_system_audio_capture_supported();
    info!(
        "Starting meeting from {} (system audio: {})",
        source, with_system
    );
    match manager.start_for(with_system, call) {
        Ok(()) => Ok(()),
        Err(e) if with_system => {
            warn!("{}; retrying with the microphone only", e);
            manager.start_for(false, call)
        }
        Err(e) => Err(e),
    }
}

fn tagged(source: Source, chunks: Vec<AudioChunk>) -> impl Iterator<Item = SourcedChunk> {
    chunks
        .into_iter()
        .map(move |chunk| SourcedChunk { source, chunk })
}

/// Resample each source to 16 kHz and cut it into chunks with its own
/// [`Chunker`], keeping the two clocks aligned. After each burst, tells the
/// worker how far the system audio has been cut (for the echo guard). Ends
/// (after flushing the tails) when every capture has been closed.
fn run_chunker(
    audio_rx: mpsc::Receiver<AudioMsg>,
    mic_rate: u32,
    system_rate: Option<u32>,
    queue_tx: mpsc::Sender<QueueItem>,
) {
    let target = WHISPER_SAMPLE_RATE as usize;
    let frame = Duration::from_millis(30);
    let mut mic_rs = FrameResampler::new(mic_rate as usize, target, frame);
    let mut mic = Chunker::new(ChunkerConfig::default());
    let mut system = system_rate.map(|rate| {
        (
            FrameResampler::new(rate as usize, target, frame),
            Chunker::new(ChunkerConfig::default()),
        )
    });
    let mut aligner = ClockAligner::new(MAX_SOURCE_LAG_SAMPLES);
    let mut committed_ms = 0;
    let mut ready: Vec<SourcedChunk> = Vec::new();

    let send = |items: &mut Vec<SourcedChunk>| {
        for item in items.drain(..) {
            debug!(
                "Meeting {:?} chunk ready: {}ms..{}ms",
                item.source, item.chunk.start_ms, item.chunk.end_ms
            );
            if queue_tx.send(QueueItem::Chunk(item)).is_err() {
                warn!("Meeting transcriber is gone; dropping chunk");
            }
        }
    };

    for msg in audio_rx {
        match msg {
            AudioMsg::Mic(samples) => mic_rs.push(&samples, |f: &[f32]| {
                aligner.record(Source::Mic, f.len());
                ready.extend(tagged(Source::Mic, mic.push(f)));
            }),
            AudioMsg::System(samples) => {
                if let Some((rs, sys)) = system.as_mut() {
                    rs.push(&samples, |f: &[f32]| {
                        aligner.record(Source::System, f.len());
                        ready.extend(tagged(Source::System, sys.push(f)));
                    });
                }
            }
        }
        if let Some((_, sys)) = system.as_mut() {
            if let Some((behind, gap)) = aligner.take_gap() {
                let silence = vec![0.0; gap];
                match behind {
                    Source::Mic => ready.extend(tagged(Source::Mic, mic.push(&silence))),
                    Source::System => ready.extend(tagged(Source::System, sys.push(&silence))),
                }
            }
        }
        send(&mut ready);
        if let Some((_, sys)) = system.as_ref() {
            let now = sys.committed_ms();
            if now > committed_ms {
                committed_ms = now;
                if queue_tx.send(QueueItem::SystemCommitted(now)).is_err() {
                    warn!("Meeting transcriber is gone");
                }
            }
        }
    }

    // All captures closed: flush resamplers and chunkers. The worker
    // releases whatever the echo guard still holds once the queue closes.
    mic_rs.finish(|f: &[f32]| ready.extend(tagged(Source::Mic, mic.push(f))));
    ready.extend(tagged(Source::Mic, mic.finish().into_iter().collect()));
    if let Some((rs, sys)) = system.as_mut() {
        rs.finish(|f: &[f32]| ready.extend(tagged(Source::System, sys.push(f))));
        ready.extend(tagged(Source::System, sys.finish().into_iter().collect()));
    }
    send(&mut ready);
    debug!("Meeting chunker finished");
}

/// Transcribe one chunk. `None` when it failed (reported once per meeting)
/// or produced no text.
fn transcribe_chunk(
    tm: &TranscriptionManager,
    app: &AppHandle,
    meeting_id: i64,
    chunk: AudioChunk,
    reported_failure: &mut bool,
) -> Option<String> {
    // The model may have been unloaded (idle timeout before the meeting,
    // manual unload from the tray): load it the way dictation does.
    if !tm.is_model_loaded() {
        tm.initiate_model_load();
    }
    let AudioChunk {
        start_ms,
        end_ms,
        samples: mut audio,
    } = chunk;
    if audio.len() < MIN_CHUNK_SAMPLES {
        audio.resize(PADDED_CHUNK_SAMPLES, 0.0);
    }
    let text = match tm.transcribe(audio) {
        Ok(text) => text.trim().to_string(),
        Err(e) => {
            error!(
                "Meeting {} chunk {}ms..{}ms failed to transcribe: {}",
                meeting_id, start_ms, end_ms, e
            );
            // A missing model fails every chunk, and one toast is enough.
            if !*reported_failure {
                *reported_failure = true;
                emit_error(app, "transcription_failed", e.to_string());
            }
            return None;
        }
    };
    if text.is_empty() {
        debug!(
            "Meeting {} chunk {}ms..{}ms produced no text",
            meeting_id, start_ms, end_ms
        );
        return None;
    }
    Some(text)
}

/// Store a segment and announce it (with its row id and speaker). Returns
/// the stored segment, or `None` when it could not be saved.
fn publish_segment(
    app: &AppHandle,
    hm: &HistoryManager,
    segments: &AtomicU32,
    segment: &MeetingSegment,
) -> Option<MeetingSegment> {
    let stored = match hm
        .open_connection()
        .and_then(|mut conn| store::insert_segment(&mut conn, segment))
    {
        Ok(stored) => stored,
        Err(e) => {
            error!(
                "Failed to save meeting {} segment: {}",
                segment.meeting_id, e
            );
            return None;
        }
    };
    segments.fetch_add(1, Ordering::SeqCst);

    if let Err(e) = app.emit(SEGMENT_EVENT, &stored) {
        warn!("Failed to emit {}: {}", SEGMENT_EVENT, e);
    }
    if let Some(manager) = app.try_state::<Arc<MeetingManager>>() {
        let status = manager.status();
        if let Err(e) = app.emit(STATUS_EVENT, &status) {
            warn!("Failed to emit {}: {}", STATUS_EVENT, e);
        }
    }
    Some(stored)
}

/// Transcribe queued chunks, store them as segments, and announce them.
/// With separate sources, microphone segments pass the echo guard first.
/// With `voice_tx`, each stored system-audio segment long enough to tell the
/// voice is queued there with its audio.
fn run_worker(
    app: AppHandle,
    meeting_id: i64,
    separate_sources: bool,
    queue_rx: mpsc::Receiver<QueueItem>,
    segments: Arc<AtomicU32>,
    voice_tx: Option<mpsc::Sender<voices::VoiceJob>>,
) {
    let tm = app.state::<Arc<TranscriptionManager>>().inner().clone();
    let hm = app.state::<Arc<HistoryManager>>().inner().clone();
    let mut reported_failure = false;
    let mut queue: VecDeque<QueueItem> = VecDeque::new();
    let mut guard = EchoGuard::new();
    let publish = |segment: &MeetingSegment| publish_segment(&app, &hm, &segments, segment);

    loop {
        if queue.is_empty() {
            match queue_rx.recv() {
                Ok(item) => queue.push_back(item),
                Err(_) => break,
            }
        }
        queue.extend(queue_rx.try_iter());
        let Some(item) = next_job(&mut queue, BACKLOG_SAMPLES, MAX_MERGED_SAMPLES) else {
            continue;
        };
        match item {
            QueueItem::SystemCommitted(ms) => {
                for segment in guard.system_committed(ms) {
                    publish(&segment);
                }
            }
            QueueItem::Chunk(SourcedChunk { source, chunk }) => {
                let (start_ms, end_ms) = (chunk.start_ms, chunk.end_ms);
                if !queue.is_empty() {
                    debug!(
                        "Meeting {} transcribing {:?} {}ms..{}ms ({} queued)",
                        meeting_id,
                        source,
                        start_ms,
                        end_ms,
                        queue.len()
                    );
                }
                // Kept for the voice thread (the chunk itself is consumed by
                // transcription).
                let voice_audio = match (&voice_tx, source) {
                    (Some(_), Source::System)
                        if chunk.samples.len() >= voices::cluster::MIN_VOICE_SAMPLES =>
                    {
                        let keep = chunk.samples.len().min(voices::cluster::MAX_VOICE_SAMPLES);
                        Some(chunk.samples[..keep].to_vec())
                    }
                    _ => None,
                };
                let Some(text) =
                    transcribe_chunk(&tm, &app, meeting_id, chunk, &mut reported_failure)
                else {
                    continue;
                };
                let segment = MeetingSegment {
                    id: 0,
                    meeting_id,
                    start_ms,
                    end_ms,
                    text,
                    speaker: source.speaker(separate_sources),
                    speaker_id: None,
                };
                match (separate_sources, source) {
                    (false, _) => {
                        publish(&segment);
                    }
                    (true, Source::System) => {
                        let stored = publish(&segment);
                        if let (Some(tx), Some(stored), Some(samples)) =
                            (voice_tx.as_ref(), stored, voice_audio)
                        {
                            let job = voices::VoiceJob {
                                segment_id: stored.id,
                                samples,
                            };
                            if tx.send(job).is_err() {
                                debug!("Meeting {} voice thread is gone", meeting_id);
                            }
                        }
                        guard.add_system(segment);
                    }
                    (true, Source::Mic) => {
                        for segment in guard.hold_mic(segment) {
                            publish(&segment);
                        }
                    }
                }
            }
        }
    }
    for segment in guard.finish() {
        publish(&segment);
    }
    debug!("Meeting {} transcriber finished", meeting_id);
}
