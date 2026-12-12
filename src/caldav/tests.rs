use super::*;
use enzui_core::civil_date::Date;

const MEETING: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:one\r\nSUMMARY:Meeting\r\nDTSTART;TZID=America/New_York:20300303T090000\r\nDTEND;TZID=America/New_York:20300303T100000\r\nRRULE:FREQ=WEEKLY;COUNT=5\r\nEXDATE;TZID=America/New_York:20300317T090000\r\nORGANIZER;CN=Host:Mailto:host@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:guest@example.org\r\nX-OPAQUE:private\r\nBEGIN:VALARM\r\nTRIGGER:-PT15M\r\nACTION:DISPLAY\r\nDESCRIPTION:Alarm\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:one\r\nRECURRENCE-ID:20300324T130000Z\r\nDTSTART:20300324T150000Z\r\nSUMMARY:Moved\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn empty() -> AppState {
    AppState::empty(Date::from_days(0), 0)
}

#[test]
fn series_edit_keeps_invitation_alarm_and_original_occurrence() {
    let mut scratch = empty();
    let (_, events) = decode(&mut scratch, MEETING).unwrap();
    let series = &events[0];
    assert_eq!(series.organizer, "host@example.org");
    assert_eq!(series.invitees, "guest@example.org");
    assert_eq!(series.alert, Some(15));
    assert_eq!(
        series.source_start_utc(series.date.add_days(7)).unwrap()
            - series.source_start_utc(series.date).unwrap(),
        7 * 1440 - 60
    );
    assert!(!series.occurs_on(series.date.add_days(14)));
    assert!(!series.occurs_on(series.date.add_days(21)));
    assert_eq!(events[1].recurrence_id, Some(series.date.add_days(21)));
    let mut edited = events.clone();
    edited[0].notes = "New notes".into();
    edited[0].alert = Some(30);
    let data = merge::patch(MEETING, &events, &edited).unwrap();
    let (_, actual) = decode(&mut scratch, &data).unwrap();
    assert_eq!(encode(&actual), encode(&edited));
    assert!(data.contains("ATTENDEE;PARTSTAT=ACCEPTED:"));
    assert!(data.contains("X-OPAQUE:private"));
    assert!(data.contains("DESCRIPTION:Alarm"));
}

#[test]
fn incomplete_and_mixed_uid_resources_are_refused() {
    assert!(decode(&mut empty(), &MEETING.replace("END:VCALENDAR", "")).is_err());
    assert!(decode(&mut empty(), &MEETING.replacen("UID:one", "UID:two", 1)).is_err());
}

// A small loopback peer exercises the actual HTTP request headers, including
// the uncertain outcome of a conditional write whose acknowledgement is lost.
fn peer(replies: Vec<(u16, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a/", socket.local_addr().unwrap());
    socket.set_nonblocking(true).unwrap();
    let thread = std::thread::spawn(move || {
        let mut requests = vec![];
        for (code, body) in replies {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut stream = loop {
                match socket.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => return requests,
                }
            };
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
            }
            let len = headers
                .lines()
                .find_map(|s| s.strip_prefix("Content-Length: "))
                .unwrap_or("0")
                .parse()
                .unwrap();
            let mut data = vec![0; len];
            reader.read_exact(&mut data).unwrap();
            requests.push(headers + &String::from_utf8(data).unwrap());
            if code != 0 {
                write!(
                    stream,
                    "HTTP/1.1 {code} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        }
        requests
    });
    (url, thread)
}

fn report(title: &str, tag: &str) -> (u16, String) {
    (
        207,
        format!(
            r#"<multistatus xmlns="DAV:"><response><href>/a/s.ics</href><propstat><prop><getetag>"{tag}"</getetag><calendar-data xmlns="urn:ietf:params:xml:ns:caldav"><![CDATA[BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
UID:one
DTSTART;VALUE=DATE:20300303
DTEND;VALUE=DATE:20300306
SUMMARY:{title}
END:VEVENT
END:VCALENDAR
]]></calendar-data></prop><status>HTTP/1.1 200 OK</status></propstat></response><sync-token>{tag}</sync-token></multistatus>"#
        ),
    )
}

fn exchange(
    replies: Vec<(u16, String)>,
    state: &mut AppState,
    index: &mut Index,
    keep: bool,
) -> (Result<()>, Vec<String>) {
    let (url, thread) = peer(replies);
    let netrc = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        netrc.path(),
        "machine 127.0.0.1 login fixture password example\n",
    )
    .unwrap();
    let client = dav::Client::new(&url, netrc.path().to_str().unwrap()).unwrap();
    let result = merge::sync(&client, state, index, keep, false);
    (result, thread.join().unwrap())
}

fn initial() -> (AppState, Index) {
    let mut state = empty();
    let mut index = Index {
        endpoint: String::new(),
        token: None,
        items: BTreeMap::new(),
    };
    exchange(
        vec![report("Original", "v1")],
        &mut state,
        &mut index,
        false,
    )
    .0
    .unwrap();
    assert_eq!(state.events[0].span_days(), 2);
    state.events[0].title = "Offline".into();
    (state, index)
}

#[test]
fn lost_acknowledgement_replays_as_one_event() {
    let (mut state, mut index) = initial();
    let saved = persistence::snapshot(&state);
    let mut tentative = index.clone();
    let (result, requests) = exchange(
        vec![
            report("Original", "v1"),
            report("Original", "v1"),
            (0, String::new()),
        ],
        &mut state,
        &mut tentative,
        false,
    );
    assert!(result.is_err());
    assert!(requests[2].contains("If-Match: \"v1\""));
    assert!(requests[2].contains("SUMMARY:Offline"));
    state = persistence::restore(state.today, 0, &saved);
    let id = state.events[0].id;
    let (result, requests) = exchange(vec![report("Offline", "v2")], &mut state, &mut index, false);
    result.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(state.events.len(), 1);
    assert_eq!(state.events[0].id, id);
    assert_eq!(index.token.as_deref(), Some("v2"));
}

#[test]
fn expired_token_and_divergent_edits_preserve_both_copies() {
    let (mut state, mut index) = initial();
    let saved = persistence::snapshot(&state);
    let (result, requests) = exchange(
        vec![(403, String::new()), report("Remote", "v2")],
        &mut state,
        &mut index,
        false,
    );
    assert_eq!(result, Err(CONFLICT));
    assert!(requests[1].contains("calendar-query"));
    assert_eq!(index.token.as_deref(), Some("v1"));
    state = persistence::restore(state.today, 0, &saved);
    let live_id = state.events[0].id;
    exchange(vec![report("Remote", "v2")], &mut state, &mut index, true)
        .0
        .unwrap();
    assert_eq!(state.events.len(), 2);
    assert!(
        state
            .events
            .iter()
            .any(|e| e.title == "Offline" && !state.is_visible(e))
    );
    assert!(
        state
            .events
            .iter()
            .any(|e| e.title == "Remote" && e.calendar_id == ID && e.id == live_id)
    );
}

#[test]
fn manifest_requires_complete_matching_multiget_before_advancing() {
    let manifest = (207,r#"<multistatus xmlns="DAV:"><response><href>/a/s.ics</href><propstat><prop><getetag>"v1"</getetag></prop><status>HTTP/1.1 200 OK</status></propstat></response><sync-token>initial</sync-token></multistatus>"#.to_owned());
    let mut state = empty();
    let mut index = Index {
        endpoint: String::new(),
        token: None,
        items: BTreeMap::new(),
    };
    let (result, requests) = exchange(
        vec![manifest.clone(), report("New", "v2")],
        &mut state,
        &mut index,
        false,
    );
    assert!(result.is_err());
    assert_eq!(index.token, None);
    assert!(!requests[0].contains("calendar-data"));
    assert!(requests[1].contains("calendar-multiget"));
    exchange(
        vec![manifest, report("Original", "v1")],
        &mut state,
        &mut index,
        false,
    )
    .0
    .unwrap();
    assert_eq!(index.token.as_deref(), Some("initial"));
    assert_eq!(state.events.len(), 1);
    let tombstone=(207,r#"<multistatus xmlns="DAV:"><response><href>/a/s.ics</href><status>HTTP/1.1 404 Not Found</status></response><sync-token>deleted</sync-token></multistatus>"#.to_owned());
    exchange(vec![tombstone], &mut state, &mut index, false)
        .0
        .unwrap();
    assert!(state.events.is_empty());
    assert!(index.items.is_empty());
}

#[test]
fn concurrent_edit_rejects_conditional_write() {
    let (mut state, mut index) = initial();
    let (result, requests) = exchange(
        vec![
            report("Original", "v1"),
            report("Original", "v1"),
            (412, String::new()),
        ],
        &mut state,
        &mut index,
        false,
    );
    assert!(result.is_err());
    assert!(requests[2].contains("If-Match: \"v1\""));
    assert_eq!(index.token.as_deref(), Some("v1"));
}

#[test]
fn cancellation_without_replacement_start_excludes_the_source_day() {
    let data = MEETING.replace("DTSTART:20300324T150000Z", "STATUS:CANCELLED");
    let (_, events) = decode(&mut empty(), &data).unwrap();
    assert_eq!(events.len(), 1);
    let series = &events[0];
    assert!(!series.occurs_on(series.date.add_days(21)));
    assert!(series.occurs_on(series.date.add_days(28)));
    for broken in [
        MEETING.replace("EXDATE;TZID=America/New_York", "EXDATE;TZID=Unknown/Zone"),
        MEETING.replace(
            "RECURRENCE-ID:20300324T130000Z",
            "RECURRENCE-ID;TZID=Unknown/Zone:20300324T090000",
        ),
    ] {
        assert!(decode(&mut empty(), &broken).is_err());
    }
}

#[test]
fn unavailable_collection_retries_only_the_report() {
    let mut state = empty();
    let mut index = Index {
        endpoint: String::new(),
        token: None,
        items: BTreeMap::new(),
    };
    let (result, requests) = exchange(
        vec![(503, String::new()), report("Ready", "v1")],
        &mut state,
        &mut index,
        false,
    );
    result.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(
        requests
            .iter()
            .all(|request| request.starts_with("REPORT "))
    );
    assert_eq!(state.events.len(), 1);
}
