//! End-to-end regression tests for findings 1, 3 and 4 against a local fake
//! provider: nothing sensitive reaches logs or error strings, redirects never
//! forward credentials, and every path is gated.

use super::external_gate::{authorize_external_request, Purpose};
use super::managed_policy::ManagedPolicy;
use super::secret_store::testing::MemoryBackend;
use super::secret_store::{self};
use crate::settings::{get_default_settings, AppSettings, LLMPrompt};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

const SECRET_KEY: &str = "sk-LEAKTEST-api-key-7f3a";
const TRANSCRIPT: &str = "LEAKTEST transcript about the Nightjar acquisition";
const VOCAB: &str = "LEAKTESTVocabWord";
const PROMPT: &str = "LEAKTEST custom prompt text ${output}";
const BODY: &str = "LEAKTEST-provider-body echo: you said LEAKTEST transcript";

// ---- log capture -------------------------------------------------------

struct CaptureLogger;
static CAPTURED: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

impl log::Log for CaptureLogger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        CAPTURED
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .push(format!("{} {}", record.level(), record.args()));
    }
    fn flush(&self) {}
}

fn install_logger() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let _ = log::set_boxed_logger(Box::new(CaptureLogger));
        log::set_max_level(log::LevelFilter::Trace);
    });
}

fn assert_no_leak(text: &str, context: &str) {
    for needle in ["LEAKTEST", SECRET_KEY, "Nightjar", VOCAB] {
        assert!(
            !text.contains(needle),
            "{context} leaked `{needle}`: {text}"
        );
    }
}

fn assert_logs_clean() {
    let logs = CAPTURED.get_or_init(Default::default).lock().unwrap();
    for line in logs.iter() {
        assert_no_leak(line, "log record");
    }
}

// ---- fake provider -----------------------------------------------------

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<String>>>);

/// Serve `responses` (one per connection) on a loopback port and record the
/// raw requests received.
fn serve(responses: Vec<String>) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let seen_clone = seen.clone();
    thread::spawn(move || {
        for response in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let req = read_request(&mut stream);
            seen_clone.0.lock().unwrap().push(req);
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (port, seen)
}

fn read_request(stream: &mut TcpStream) -> String {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(idx) = text.find("\r\n\r\n") {
            let len = text[..idx]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            if buf.len() >= idx + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn http(status: &str, body: &str, extra: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    )
}

fn settings_for(port: u16) -> AppSettings {
    let mut s = get_default_settings();
    s.post_process_enabled = true;
    s.post_process_provider_id = "custom".into();
    s.post_process_provider_mut("custom").unwrap().base_url = format!("http://127.0.0.1:{port}/v1");
    s.post_process_models.insert("custom".into(), "m".into());
    s.custom_words = vec![VOCAB.into()];
    s.post_process_prompts = vec![LLMPrompt {
        id: "p".into(),
        name: "p".into(),
        prompt: PROMPT.into(),
    }];
    s.post_process_selected_prompt_id = Some("p".into());
    s
}

fn backend_with_key(port: u16) -> MemoryBackend {
    let b = MemoryBackend::default();
    secret_store::save_api_key(
        &b,
        "custom",
        &format!("http://127.0.0.1:{port}"),
        SECRET_KEY,
    )
    .unwrap();
    b
}

// ---- tests -------------------------------------------------------------

#[test]
fn provider_error_bodies_never_reach_errors_or_logs() {
    install_logger();
    let (port, seen) = serve(vec![
        http("500 Internal Server Error", BODY, ""),
        http("401 Unauthorized", BODY, ""),
    ]);
    let s = settings_for(port);
    let b = backend_with_key(port);
    let req = authorize_external_request(
        &s,
        &ManagedPolicy::none(),
        s.post_process_provider("custom").unwrap(),
        Purpose::Inference,
        &b,
    )
    .unwrap();

    let err = tauri::async_runtime::block_on(crate::llm_client::send_chat_completion(
        &req,
        "m",
        TRANSCRIPT.to_string(),
        None,
        None,
    ))
    .unwrap_err();
    assert_no_leak(&err.to_string(), "inference error");
    assert!(err.to_string().contains("500"));

    let err = tauri::async_runtime::block_on(crate::llm_client::fetch_models(&req)).unwrap_err();
    assert_no_leak(&err.to_string(), "model discovery error");
    assert!(err.to_string().contains("401"));

    // The key was sent to the bound origin (and only as a header).
    let requests = seen.0.lock().unwrap();
    assert!(requests[0].contains(&format!("Bearer {SECRET_KEY}")));
    assert_logs_clean();
}

#[test]
fn full_post_processing_pipeline_logs_no_content_on_failure() {
    install_logger();
    // Structured-output path fails, legacy fallback fails too.
    let (port, _seen) = serve(vec![
        http("500 Internal Server Error", BODY, ""),
        http("502 Bad Gateway", BODY, ""),
    ]);
    let mut s = settings_for(port);
    s.post_process_provider_mut("custom")
        .unwrap()
        .supports_structured_output = true;
    let b = backend_with_key(port);
    let out = tauri::async_runtime::block_on(crate::actions::post_process_transcription(
        &s,
        &ManagedPolicy::none(),
        &b,
        TRANSCRIPT,
    ));
    assert!(out.is_none());
    assert_logs_clean();
}

#[test]
fn full_post_processing_pipeline_logs_no_content_on_success() {
    install_logger();
    let reply = format!(
        r#"{{"choices":[{{"message":{{"content":"{}"}}}}]}}"#,
        "LEAKTEST transcript about the Nightjar acquisition."
    );
    let (port, _seen) = serve(vec![http("200 OK", &reply, "")]);
    let s = settings_for(port);
    let b = backend_with_key(port);
    let out = tauri::async_runtime::block_on(crate::actions::post_process_transcription(
        &s,
        &ManagedPolicy::none(),
        &b,
        TRANSCRIPT,
    ));
    assert!(out.is_some());
    assert_logs_clean();
}

#[test]
fn redirects_are_not_followed_and_do_not_forward_the_key() {
    install_logger();
    let (target_port, target_seen) = serve(vec![http("200 OK", r#"{"data":[]}"#, "")]);
    let (port, _seen) = serve(vec![
        http(
            "307 Temporary Redirect",
            "",
            &format!("Location: http://127.0.0.1:{target_port}/v1/models\r\n"),
        ),
        http(
            "302 Found",
            "",
            &format!("Location: http://127.0.0.1:{target_port}/v1/chat/completions\r\n"),
        ),
    ]);
    let s = settings_for(port);
    let b = backend_with_key(port);
    let req = authorize_external_request(
        &s,
        &ManagedPolicy::none(),
        s.post_process_provider("custom").unwrap(),
        Purpose::ModelDiscovery,
        &b,
    )
    .unwrap();
    let err = tauri::async_runtime::block_on(crate::llm_client::fetch_models(&req)).unwrap_err();
    assert!(err.to_string().contains("redirect"), "{err}");
    let err = tauri::async_runtime::block_on(crate::llm_client::send_chat_completion(
        &req,
        "m",
        TRANSCRIPT.into(),
        None,
        None,
    ))
    .unwrap_err();
    assert!(err.to_string().contains("redirect"), "{err}");
    thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        target_seen.0.lock().unwrap().is_empty(),
        "redirect target must never be contacted"
    );
}

#[test]
fn disabled_or_offline_pipeline_sends_nothing() {
    install_logger();
    // A listener that would record any connection.
    let (port, seen) = serve(vec![http("200 OK", "{}", "")]);
    let b = backend_with_key(port);

    // Post-processing off (the default): e.g. CLI --toggle-post-process,
    // SIGUSR1 or a history retry of an entry recorded with post-processing.
    let mut s = settings_for(port);
    s.post_process_enabled = false;
    let out = tauri::async_runtime::block_on(crate::actions::post_process_transcription(
        &s,
        &ManagedPolicy::none(),
        &b,
        TRANSCRIPT,
    ));
    assert!(out.is_none());

    // Enabled by the user but offline-only by policy.
    let s = settings_for(port);
    let mut policy = ManagedPolicy::none();
    policy.disable_external_processing = true;
    let out = tauri::async_runtime::block_on(crate::actions::post_process_transcription(
        &s, &policy, &b, TRANSCRIPT,
    ));
    assert!(out.is_none());

    // Invalid policy: fail closed.
    let policy =
        ManagedPolicy::fail_closed(super::managed_policy::PolicySource::WindowsRegistry, "x");
    let out = tauri::async_runtime::block_on(crate::actions::post_process_transcription(
        &s, &policy, &b, TRANSCRIPT,
    ));
    assert!(out.is_none());

    thread::sleep(std::time::Duration::from_millis(100));
    assert!(seen.0.lock().unwrap().is_empty(), "no request may be sent");
    assert_logs_clean();
}
