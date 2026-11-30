//! Agent System connector: pair this device with an Agent System deployment
//! and send meeting and dictation transcripts to a project.
//!
//! Implements the pinned `/typist/v1` connector contract:
//!
//! - [`signature`]: the pure request-signing scheme (HMAC-SHA256).
//! - [`contract`]: request and response wire types.
//! - [`client`]: HTTP transport (URL policy, no redirects, signed headers).
//! - [`markdown`]: the transcript markdown body and `POST /transcripts` body.
//! - [`images`]: image attachments, read from the meeting's screenshot
//!   assets.
//! - [`state`]: install id, pairing metadata, sent records, and the device
//!   secret in the OS credential store.
//! - [`prompt`]: the after-meeting prompt that offers to send a meeting.
//! - [`brand`]: the build-time brand profile (`TYPIST_BRAND`).
//! - [`commands`]: Tauri commands used by the settings, history and meeting
//!   views.
//! - [`calendar_match`]: names a meeting's people from the calendar event it
//!   belongs to.

pub mod brand;
pub mod calendar_match;
pub mod client;
pub mod codec;
pub mod commands;
pub mod contract;
pub mod images;
pub mod markdown;
pub mod prompt;
pub mod signature;
pub mod state;
pub mod types;
