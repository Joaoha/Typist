//! Name the people in a meeting from the user's calendar.
//!
//! When a meeting starts (by hand or auto-record) and this device is paired,
//! the events around now are fetched (`/calendar/upcoming?pastHours=1&hours=1`)
//! and the one the meeting belongs to is picked: it must overlap now (or
//! start within a few minutes), an event whose join link is for the call app
//! that was detected wins, then the one starting closest to now. Its title
//! and attendees are stored on the meeting, the user is labelled with their
//! own name, and when exactly one other person was invited the `others`
//! speaker takes their name (see `speakers::apply_calendar`).
//!
//! Everything here fails quietly: unpaired, offline, no calendar connected
//! or no matching event just leaves the meeting as it was. Attendee names
//! and emails are never logged.

use super::client::{self, SHORT_TIMEOUT};
use super::commands::{handle_error, is_paired, signed_context};
use super::contract::{parse_timestamp_ms, CalendarResponse, MeResponse, WireCalendarEvent};
use super::state;
use crate::managers::call_detect::rules::CallApp;
use crate::managers::history::HistoryManager;
use crate::managers::meeting::speakers::{self, CalendarEventInfo, NewAttendee};
use crate::managers::meeting::{default_title, emit_people};
use reqwest::Method;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use tauri::{AppHandle, Manager};

/// The calendar query: events from an hour ago to an hour ahead.
const CALENDAR_QUERY: &str = "pastHours=1&hours=1";
/// A meeting started this long before an event still belongs to it.
const EARLY_START_MS: i64 = 10 * 60 * 1000;
/// Events longer than this (all-day, holidays, out of office) never match.
const MAX_EVENT_MS: i64 = 12 * 60 * 60 * 1000;

/// The meeting app a join link (or the event's provider) points at.
pub fn event_app(event: &WireCalendarEvent) -> Option<CallApp> {
    let from_url = event
        .join_url
        .as_deref()
        .and_then(|u| url::Url::parse(u.trim()).ok())
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .and_then(|host| app_for_host(&host));
    from_url.or_else(|| {
        let provider = event.provider.to_ascii_lowercase();
        if provider.contains("teams") {
            Some(CallApp::Teams)
        } else if provider.contains("zoom") {
            Some(CallApp::Zoom)
        } else if provider.contains("meet") {
            Some(CallApp::Meet)
        } else if provider.contains("webex") {
            Some(CallApp::Webex)
        } else if provider.contains("slack") {
            Some(CallApp::Slack)
        } else {
            None
        }
    })
}

fn app_for_host(host: &str) -> Option<CallApp> {
    let is = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if is("teams.microsoft.com") || is("teams.live.com") || is("teams.microsoft.us") {
        Some(CallApp::Teams)
    } else if is("zoom.us") || is("zoomgov.com") {
        Some(CallApp::Zoom)
    } else if is("meet.google.com") {
        Some(CallApp::Meet)
    } else if is("webex.com") {
        Some(CallApp::Webex)
    } else if is("slack.com") {
        Some(CallApp::Slack)
    } else {
        None
    }
}

fn event_times(event: &WireCalendarEvent) -> Option<(i64, i64)> {
    let start = parse_timestamp_ms(&Value::String(event.start.clone()))?;
    let end = parse_timestamp_ms(&Value::String(event.end.clone()))?;
    (end > start && end - start <= MAX_EVENT_MS).then_some((start, end))
}

/// The event a meeting starting at `now_ms` belongs to, if any.
pub fn pick_event(
    events: &[WireCalendarEvent],
    now_ms: i64,
    call: Option<CallApp>,
) -> Option<&WireCalendarEvent> {
    events
        .iter()
        .filter_map(|e| event_times(e).map(|(start, end)| (e, start, end)))
        .filter(|(_, start, end)| start - EARLY_START_MS <= now_ms && now_ms < *end)
        .min_by_key(|(e, start, _)| {
            let app = event_app(e);
            // Lower sorts first: the detected app's event, then any online
            // meeting, then the closest start.
            let wrong_app = match call {
                Some(call) => app != Some(call),
                None => false,
            };
            let offline = !(e.is_online_meeting.unwrap_or(false)
                || e.join_url.as_deref().is_some_and(|u| !u.trim().is_empty())
                || app.is_some());
            (wrong_app, offline, (start - now_ms).abs())
        })
        .map(|(e, _, _)| e)
}

fn same_email(a: Option<&str>, b: Option<&str>) -> bool {
    match (a.map(str::trim), b.map(str::trim)) {
        (Some(a), Some(b)) if !a.is_empty() => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

/// The event's attendees, de-duplicated, with the user marked by email (or,
/// when the account has no email, by name).
pub fn event_attendees(
    event: &WireCalendarEvent,
    self_name: Option<&str>,
    self_email: Option<&str>,
) -> Vec<NewAttendee> {
    let self_email = self_email.map(str::trim).filter(|e| !e.is_empty());
    let self_name = self_name.map(str::trim).filter(|n| !n.is_empty());
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for a in &event.attendees {
        let email = a
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_string);
        let name = match a.name.split_whitespace().collect::<Vec<_>>().join(" ") {
            n if !n.is_empty() => n,
            _ => match email.as_deref() {
                Some(e) => e.split('@').next().unwrap_or(e).to_string(),
                None => continue,
            },
        };
        let identity = email
            .as_deref()
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| name.to_lowercase());
        if !seen.insert(identity) {
            continue;
        }
        let is_self = match self_email {
            Some(_) => same_email(email.as_deref(), self_email),
            None => self_name.is_some_and(|n| n.eq_ignore_ascii_case(&name)),
        };
        out.push(NewAttendee {
            name,
            email,
            is_organizer: a.is_organizer,
            response: a.response.clone(),
            is_self,
        });
    }
    out
}

/// What is stored on the meeting for a matched event.
pub fn event_info(
    event: &WireCalendarEvent,
    self_name: Option<&str>,
    self_email: Option<&str>,
) -> CalendarEventInfo {
    CalendarEventInfo {
        event_id: event.id.clone(),
        title: event.title.clone(),
        attendees: event_attendees(event, self_name, self_email),
    }
}

/// Look the meeting up in the calendar on the async runtime. Returns at once
/// and does nothing when the device is not paired.
pub fn attach_in_background(app: &AppHandle, meeting_id: i64, call: Option<CallApp>) {
    if !is_paired(app) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = attach(&app, meeting_id, call).await {
            log::info!(
                "Meeting {} was not matched to a calendar event: {}",
                meeting_id,
                e
            );
        }
    });
}

async fn attach(app: &AppHandle, meeting_id: i64, call: Option<CallApp>) -> Result<(), String> {
    let (endpoint, credential) = signed_context(app).map_err(|e| e.to_string())?;

    // Who the user is: fresh from /me, else what pairing stored.
    let stored = state::load(app).device.and_then(|d| d.user);
    let me: Option<MeResponse> = client::signed_json(
        &endpoint,
        &credential,
        Method::GET,
        "/me",
        None,
        None,
        SHORT_TIMEOUT,
    )
    .await
    .ok();
    let pick = |fresh: Option<String>, saved: Option<String>| {
        fresh
            .filter(|v| !v.trim().is_empty())
            .or(saved.filter(|v| !v.trim().is_empty()))
    };
    let (fresh_name, fresh_email) = match me {
        Some(me) => (me.user.display_name, me.user.email),
        None => (None, None),
    };
    let self_name = pick(fresh_name, stored.as_ref().map(|u| u.display_name.clone()));
    let self_email = pick(fresh_email, stored.as_ref().map(|u| u.email.clone()));

    // A failed lookup still names "you" below.
    let calendar: Option<CalendarResponse> = match client::signed_json(
        &endpoint,
        &credential,
        Method::GET,
        "/calendar/upcoming",
        Some(CALENDAR_QUERY),
        None,
        SHORT_TIMEOUT,
    )
    .await
    {
        Ok(response) => Some(response),
        Err(e) => {
            let e = handle_error(app, e);
            log::info!("Calendar lookup for meeting {} failed: {}", meeting_id, e);
            None
        }
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let event = calendar
        .as_ref()
        .filter(|c| c.connected)
        .and_then(|c| pick_event(&c.events, now_ms, call))
        .map(|e| event_info(e, self_name.as_deref(), self_email.as_deref()));
    log::info!(
        "Meeting {} calendar match: {}",
        meeting_id,
        match &event {
            Some(e) => format!("{} attendees", e.attendees.len()),
            None => "none".to_string(),
        }
    );

    let history = app.state::<Arc<HistoryManager>>().inner().clone();
    let people = tauri::async_runtime::spawn_blocking(move || {
        let mut conn = history.open_connection().map_err(|e| e.to_string())?;
        let started_at: i64 = conn
            .query_row(
                "SELECT started_at FROM meetings WHERE id = ?1",
                [meeting_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        let default = default_title(started_at);
        speakers::apply_calendar(
            &mut conn,
            meeting_id,
            Some(&default),
            event.as_ref(),
            self_name.as_deref(),
            self_email.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        speakers::people(&conn, meeting_id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    emit_people(app, &people);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_system::contract::WireAttendee;

    const NOW: i64 = 1_796_029_200_000; // 2026-11-30T09:00:00Z

    fn iso(ms: i64) -> String {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339()
    }

    fn event(id: &str, start_min: i64, end_min: i64, join_url: Option<&str>) -> WireCalendarEvent {
        WireCalendarEvent {
            id: id.to_string(),
            title: format!("Event {id}"),
            start: iso(NOW + start_min * 60_000),
            end: iso(NOW + end_min * 60_000),
            join_url: join_url.map(str::to_string),
            provider: String::new(),
            attendees: Vec::new(),
            is_online_meeting: None,
        }
    }

    fn person(name: &str, email: Option<&str>, response: &str) -> WireAttendee {
        WireAttendee {
            name: name.to_string(),
            email: email.map(str::to_string),
            is_organizer: false,
            response: Some(response.to_string()),
        }
    }

    const TEAMS: &str = "https://teams.microsoft.com/l/meetup-join/abc";
    const ZOOM: &str = "https://acme.zoom.us/j/123";

    #[test]
    fn join_links_name_their_app() {
        assert_eq!(
            event_app(&event("a", 0, 30, Some(TEAMS))),
            Some(CallApp::Teams)
        );
        assert_eq!(
            event_app(&event("a", 0, 30, Some(ZOOM))),
            Some(CallApp::Zoom)
        );
        assert_eq!(
            event_app(&event(
                "a",
                0,
                30,
                Some("https://meet.google.com/abc-defg-hij")
            )),
            Some(CallApp::Meet)
        );
        assert_eq!(
            event_app(&event("a", 0, 30, Some("https://notzoom.us.example.com/x"))),
            None
        );
        let mut by_provider = event("a", 0, 30, None);
        by_provider.provider = "microsoftTeams".into();
        assert_eq!(event_app(&by_provider), Some(CallApp::Teams));
    }

    #[test]
    fn only_events_overlapping_now_match() {
        let events = [
            event("past", -60, -5, Some(TEAMS)),
            event("later", 20, 50, Some(TEAMS)),
            event("allday", -600, 840, Some(TEAMS)),
        ];
        assert!(pick_event(&events, NOW, None).is_none());

        // Started a few minutes early: still the meeting's event.
        let soon = [event("soon", 5, 35, None)];
        assert_eq!(pick_event(&soon, NOW, None).unwrap().id, "soon");

        let mut bad = event("bad", 0, 30, None);
        bad.start = "tomorrow".into();
        assert!(pick_event(&[bad], NOW, None).is_none());
    }

    #[test]
    fn the_detected_app_wins_then_the_closest_start() {
        let events = [
            event("zoom", -2, 30, Some(ZOOM)),
            event("teams", -25, 5, Some(TEAMS)),
            event("room", -1, 60, None),
        ];
        assert_eq!(
            pick_event(&events, NOW, Some(CallApp::Teams)).unwrap().id,
            "teams"
        );
        assert_eq!(
            pick_event(&events, NOW, Some(CallApp::Zoom)).unwrap().id,
            "zoom"
        );
        // Started by hand: an online meeting beats a room booking, then the
        // closest start.
        assert_eq!(pick_event(&events, NOW, None).unwrap().id, "zoom");
        // Detected app with no event of its own: the best of the rest.
        assert_eq!(
            pick_event(&events, NOW, Some(CallApp::Slack)).unwrap().id,
            "zoom"
        );
    }

    #[test]
    fn the_user_is_found_by_email_and_duplicates_dropped() {
        let mut e = event("a", 0, 30, Some(TEAMS));
        e.attendees = vec![
            person("Sam Example", Some("SAM@example.com"), "accepted"),
            person("Priya Shah", Some("priya@example.com"), "accepted"),
            person("Priya S.", Some("Priya@Example.com"), "accepted"),
            person("", Some("lee@example.com"), "none"),
            person("", None, "none"),
        ];
        let got = event_attendees(&e, Some("Sam Example"), Some("sam@example.com"));
        let summary: Vec<_> = got.iter().map(|a| (a.name.as_str(), a.is_self)).collect();
        assert_eq!(
            summary,
            [("Sam Example", true), ("Priya Shah", false), ("lee", false)]
        );

        // No account email: fall back to the name.
        let by_name = event_attendees(&e, Some("sam example"), None);
        assert!(by_name[0].is_self);
        // Nothing known about the user: no one is marked.
        assert!(event_attendees(&e, None, None).iter().all(|a| !a.is_self));
    }

    #[test]
    fn one_other_attendee_after_excluding_self_and_declined() {
        let mut e = event("a", 0, 30, Some(TEAMS));
        e.attendees = vec![
            person("Sam Example", Some("sam@example.com"), "accepted"),
            person("Priya Shah", Some("priya@example.com"), "tentative"),
            person("Lee Chan", Some("lee@example.com"), "declined"),
        ];
        let info = event_info(&e, None, Some("sam@example.com"));
        assert_eq!(info.event_id, "a");
        assert_eq!(
            speakers::single_other_attendee(&info.attendees).map(|a| a.name.as_str()),
            Some("Priya Shah")
        );

        // Without knowing who the user is, there are two others.
        let unknown = event_info(&e, None, None);
        assert!(speakers::single_other_attendee(&unknown.attendees).is_none());
    }
}
