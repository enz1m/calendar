//! Explicit native synchronization of a single, dedicated calendar.
//! The durable checkpoint and the events it describes share one publication.
mod dav;
mod merge;
#[cfg(test)]
mod tests;

use crate::model::{Calendar, Event};
use crate::state::AppState;
use crate::{ics_export, ics_import, persistence};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::Arc;

type Result<T> = std::result::Result<T, &'static str>;
const ID: &str = "cal.caldav";
const INVALID: &str = "invalid or unsupported calendar resource";
const CONFLICT: &str = "both copies changed, retry with --keep-both to archive the local edit";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Index {
    endpoint: String,
    token: Option<String>,
    items: BTreeMap<String, Base>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Base {
    name: String,
    etag: String,
    digest: String,
}

fn hash(data: &str) -> String {
    format!("{:x}", Sha256::digest(data.as_bytes()))
}

fn encode(events: &[Event]) -> Result<String> {
    let (data, skipped, omitted) =
        ics_export::serialize_calendar_checked(events, enzui_core::civil_date::Date::from_days(0));
    if skipped.is_empty() && omitted.is_empty() {
        Ok(data)
    } else {
        Err(INVALID)
    }
}

fn digest(events: &[Event]) -> Result<String> {
    if events.is_empty() {
        Ok(String::new())
    } else {
        Ok(hash(&encode(events)?))
    }
}

// A cancelled event that the server keeps has a UID and no events to show.
fn decode(scratch: &mut AppState, data: &str) -> Result<(String, Vec<Event>)> {
    let (uid, mut events) = decode_ordered(scratch, data)?;
    events.sort_by_key(|e| e.recurrence_id);
    Ok((uid, events))
}

fn decode_ordered(scratch: &mut AppState, data: &str) -> Result<(String, Vec<Event>)> {
    if data.len() > ics_import::MAX_ICS_BYTES {
        return Err(INVALID);
    }
    let mut counts = ics_import::ImportCounters::default();
    ics_import::preflight(data, &mut counts).map_err(|_| INVALID)?;
    let parsed = crate::ics::parse_ics(data, ID).map_err(|_| INVALID)?;
    if !parsed.warnings.is_empty()
        || parsed.cancelled_events > 1
        || parsed.cancelled_uids.len() != parsed.cancelled_events
    {
        return Err(INVALID);
    }
    let cancelled = parsed.cancelled_uids.first().cloned();
    let uid = cancelled
        .clone()
        .or_else(|| parsed.events.first().and_then(|e| e.uid.clone()))
        .ok_or(INVALID)?;
    if parsed.events.iter().any(|e| e.uid.as_ref() != Some(&uid))
        || parsed
            .cancelled_occurrences
            .iter()
            .any(|(id, _)| id != &uid)
    {
        return Err(INVALID);
    }
    if cancelled.is_some() {
        // Cancelling the series takes its changed dates with it.
        return if parsed.events.iter().all(|e| e.recurrence_id.is_some()) {
            Ok((uid, Vec::new()))
        } else {
            Err(INVALID)
        };
    }
    // Keep parent lookup bounded to one resource, including detached instances.
    let report = scratch.commit_import(parsed, ID);
    let events = std::mem::take(&mut scratch.events);
    if report.skipped_duplicates > 0
        || report.unsupported > 0
        || report.refused_id_exhaustion
        || events.first().is_none_or(|e| e.recurrence_id.is_some())
    {
        return Err(INVALID);
    }
    Ok((uid, events))
}

fn calendar(id: &str, name: &str) -> Calendar {
    Calendar {
        id: id.into(),
        name: name.into(),
        section: "CalDAV".into(),
        visible: true,
        color: "teal".into(),
    }
}

pub(crate) fn command() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str()? != "--caldav-sync" {
        return None;
    }
    let args: Vec<_> = args.map(|v| v.into_string().unwrap_or_default()).collect();
    let result = match args.as_slice() {
        [url, netrc, flags @ ..]
            if flags
                .iter()
                .all(|v| matches!(v.as_str(), "--keep-both" | "--allow-deletes")) =>
        {
            run(
                url,
                netrc,
                flags.iter().any(|v| v == "--keep-both"),
                flags.iter().any(|v| v == "--allow-deletes"),
            )
        }
        _ => Err("usage: --caldav-sync COLLECTION_URL NETRC_FILE [--keep-both] [--allow-deletes]"),
    };
    Some(match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("Calendar: {message}");
            ExitCode::FAILURE
        }
    })
}

fn run(url: &str, netrc: &str, keep: bool, deletes: bool) -> Result<()> {
    let client = dav::Client::new(url, netrc)?;
    #[cfg(feature = "center")]
    let claim = || {
        enzui_agent_app::claim_background(crate::center::CENTER_APP_ID)
            .map_err(|_| "desktop session unavailable")?
            .ok_or("close Calendar before syncing")
    };
    #[cfg(feature = "center")]
    drop(claim()?);
    let resolver = enzui_core::app_data::AppDataResolver::from_env();
    let path = persistence::resolve_state_location(&resolver)
        .map_err(|_| "calendar storage unavailable")?;
    let _sync_lock =
        enzui_core::atomic_state::StateLock::acquire(&path.with_file_name("caldav-sync"))
            .map_err(|_| "cannot acquire sync lock")?;
    let (today, now) = crate::sysclock::local_now();
    let (mut state, mut persist, origin) =
        persistence::boot_at(&path, today, now, persistence::FirstRun::Empty);
    if !matches!(
        origin,
        persistence::Origin::FreshStart | persistence::Origin::Restored
    ) || !persist.is_enabled()
    {
        return Err("cannot open calendar for writing");
    }
    let endpoint = hash(url);
    if let Some(index) = &state.sync_index {
        if index.endpoint != endpoint || !state.calendars.iter().any(|c| c.id == ID) {
            return Err("different or missing CalDAV calendar");
        }
    } else {
        if state.calendars.iter().any(|c| c.id == ID)
            || state.events.iter().any(|e| e.calendar_id == ID)
        {
            return Err("calendar identity already in use");
        }
        state.calendars.push(calendar(ID, "CalDAV"));
    }
    let mut index = state.sync_index.take().map_or_else(
        || Index {
            endpoint,
            token: None,
            items: BTreeMap::new(),
        },
        Arc::unwrap_or_clone,
    );
    if state.reminders.last_checked.is_none() {
        state.reminders.last_checked = Some(crate::reminders::abs_minute(today, now) - 1);
        state.reminders.last_checked_utc = Some(crate::sysclock::utc_minute_now() - 1);
    }
    merge::sync(&client, &mut state, &mut index, keep, deletes)?;
    // Do not own the desktop endpoint during network I/O. A due reminder can
    // still launch Calendar. Publication refuses a replaced state file.
    #[cfg(feature = "center")]
    let _owner = claim()?;
    (state.today, state.now_minute) = crate::sysclock::local_now();
    state.sync_index = Some(Arc::new(index));
    let queue = persistence::PersistenceQueue::default();
    if let Some(save) = persist.prepare(&state, &queue) {
        if !matches!(
            save.complete(&queue),
            persistence::PersistenceCompletion::Saved
        ) {
            return Err("cannot save calendar, retry sync");
        }
    } else {
        // A reminder may have fired while an unchanged report was in flight.
        let (current, _, origin) = persistence::boot_at(
            &path,
            state.today,
            state.now_minute,
            persistence::FirstRun::Empty,
        );
        if !matches!(origin, persistence::Origin::Restored) {
            return Err("calendar changed, retry sync");
        }
        state = current;
    }
    eprintln!(
        "CalDAV: {} events",
        state.events.iter().filter(|e| e.calendar_id == ID).count()
    );
    crate::reminder_activation::after_sync(&state)
        .map_err(|_| "calendar saved but reminder scheduling failed, open Calendar to retry")
}
