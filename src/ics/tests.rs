use super::*;
use enzui_core::civil_date::{Date, Weekday};

fn d(y: i32, m: u32, day: u32) -> Date {
    Date::new(y, m, day).expect("valid fixture date")
}

fn zone(name: &str) -> Zone {
    Zone::iana(name).expect("fixture zone in the IANA database")
}

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ics")
        .join(name);
    std::fs::read_to_string(path).expect("ics fixture")
}

fn utc_start(event: &Event) -> (Date, i32) {
    assert_eq!(
        event.tz_anchor,
        crate::model::TzAnchor::FixedUtc {
            start_minutes: 0,
            end_minutes: 0
        },
        "a zoned single event is anchored to UTC before local projection"
    );
    (event.date, event.start_minute.get())
}

fn by_title<'a>(parsed: &'a ParsedIcs, title: &str) -> &'a Event {
    parsed
        .events
        .iter()
        .find(|event| event.title == title)
        .unwrap_or_else(|| panic!("{title} was imported"))
}

#[test]
fn seasonal_vtimezone_onsets_resolve_each_date_time() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VTIMEZONE\r\nTZID:Fixture/Seasonal\r\n\
        BEGIN:STANDARD\r\nDTSTART:20251102T020000\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\nEND:STANDARD\r\n\
        BEGIN:DAYLIGHT\r\nDTSTART:20260308T020000\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n\
        BEGIN:VEVENT\r\nUID:winter@example.com\r\nDTSTART;TZID=Fixture/Seasonal:20260115T140000\r\nSUMMARY:Winter\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:spring@example.com\r\nDTSTART;TZID=Fixture/Seasonal:20260401T140000\r\nSUMMARY:Spring\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = parse_ics(text, "cal.home").unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(
        utc_start(by_title(&parsed, "Winter")),
        (d(2026, 1, 15), 19 * 60)
    );
    assert_eq!(
        utc_start(by_title(&parsed, "Spring")),
        (d(2026, 4, 1), 18 * 60)
    );
    let (exported, _, _) =
        crate::ics_export::serialize_calendar_checked(&parsed.events, d(2026, 1, 15));
    assert!(exported.contains("DTSTART:20260115T190000Z"));
}

#[test]
fn unknown_zone_names_are_still_refused() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:lost@example.com\r\nDTSTART;TZID=Fixture/Nowhere:20260115T140000\r\nSUMMARY:Lost\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:kept@example.com\r\nDTSTART:20260115T090000\r\nSUMMARY:Kept\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = parse_ics(text, "cal.home").unwrap();
    assert_eq!(parsed.events.len(), 1, "an unknown zone is never guessed");
    assert_eq!(parsed.events[0].title, "Kept");
    assert!(
        parsed
            .warnings
            .iter()
            .any(|warning| warning.contains("Fixture/Nowhere"))
    );
}

#[test]
fn google_weekly_invite_in_a_dst_zone_keeps_its_local_time_across_the_change() {
    let parsed = parse_ics_in(
        &fixture("google-budapest-weekly.ics"),
        "cal.home",
        &zone("Europe/Budapest"),
    )
    .unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let event = by_title(&parsed, "Weekly Standup");
    assert_eq!(event.tz_anchor, crate::model::TzAnchor::Floating);
    assert_eq!(event.date, d(2026, 10, 22));
    assert_eq!(event.start_minute.get(), 10 * 60);
    assert_eq!(event.end_minute.get(), 10 * 60 + 30);
    assert_eq!(event.recurrence, Recurrence::Weekly);
    assert_eq!(event.recurrence_weekdays, vec![Weekday::Thursday]);
    assert_eq!(event.exceptions, vec![d(2026, 11, 5)]);
    assert_eq!(event.alert, Some(10));
    assert!(event.occurs_on(d(2026, 10, 29)), "after the October change");
    assert!(!event.occurs_on(d(2026, 11, 5)), "EXDATE in the zone");
    assert!(event.occurs_on(d(2027, 4, 1)), "after the March change");
}

#[test]
fn a_series_keeps_its_instant_between_the_source_and_local_dst_changes() {
    let parsed = parse_ics_in(
        &fixture("google-budapest-weekly.ics"),
        "cal.home",
        &zone("America/New_York"),
    )
    .unwrap();
    let event = by_title(&parsed, "Weekly Standup");
    let local = zone("America/New_York");
    for (date, local_hour, utc_hour) in [
        (d(2026, 10, 22), 4, 8),
        (d(2026, 10, 29), 5, 9),
        (d(2026, 11, 12), 4, 9),
        (d(2027, 3, 25), 5, 9),
        (d(2027, 4, 1), 4, 8),
    ] {
        let occurrence = event.project_occurrence(date, &local);
        assert_eq!(occurrence.occurrence_key(), date);
        assert_eq!(occurrence.start_minute.get(), local_hour * 60, "{date}");
        assert_eq!(occurrence.end_minute.get(), local_hour * 60 + 30, "{date}");
        assert_eq!(
            crate::reminders::occurrence_utc_minute(event, date),
            Some(crate::reminders::abs_minute(date, utc_hour * 60 - 10)),
        );
    }
    assert_eq!(event.recurrence_weekdays, vec![Weekday::Thursday]);
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);

    let mut state = crate::state::AppState::empty(d(2026, 10, 22), 0);
    state.commit_import(parsed, "cal.home");
    let raw = serde_json::to_string(&crate::persistence::snapshot(&state)).unwrap();
    let restored =
        crate::persistence::restore(state.today, 0, &serde_json::from_str(&raw).unwrap());
    let restored = restored.events.first().unwrap();
    let shifted = restored.project_occurrence(d(2026, 10, 29), &local);
    assert_eq!(shifted.start_minute.get(), 5 * 60);
    let (exported, skipped, _) =
        crate::ics_export::serialize_calendar_checked(std::slice::from_ref(restored), state.today);
    assert!(skipped.is_empty());
    assert!(exported.contains("BEGIN:VTIMEZONE\r\nTZID:Europe/Budapest\r\n"));
    let reimported = parse_ics_in(&exported, "cal.home", &local).unwrap();
    let reimported_event = by_title(&reimported, "Weekly Standup");
    assert_eq!(
        reimported_event
            .project_occurrence(d(2026, 10, 29), &local)
            .start_minute
            .get(),
        5 * 60
    );
}

#[test]
fn an_occurrence_across_midnight_keeps_its_source_identity() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:late@example.com\r\n\
        DTSTART;TZID=America/Los_Angeles:20270104T200000\r\n\
        DTEND;TZID=America/Los_Angeles:20270104T210000\r\n\
        RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=6\r\n\
        EXDATE;TZID=America/Los_Angeles:20270118T200000\r\n\
        SUMMARY:Late call\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = parse_ics_in(text, "cal.home", &zone("Europe/Budapest")).unwrap();
    let event = by_title(&parsed, "Late call");
    // Monday 20:00 PST is Tuesday 04:00 UTC and 05:00 CET.
    let projected = event.project_occurrence(event.date, &zone("Europe/Budapest"));
    assert_eq!(
        (projected.date, projected.start_minute.get()),
        (d(2027, 1, 5), 5 * 60)
    );
    assert_eq!(projected.end_minute.get(), 6 * 60);
    assert_eq!(projected.occurrence_key(), d(2027, 1, 4));
    assert_eq!(event.recurrence_weekdays, vec![Weekday::Monday]);
    assert_eq!(event.exceptions, vec![d(2027, 1, 18)]);
    assert!(event.occurs_on(d(2027, 1, 11)));
    assert!(!event.occurs_on(d(2027, 1, 18)));
}

#[test]
fn a_utc_override_matches_the_source_date_after_local_midnight() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:early@example.com\r\n\
        DTSTART;TZID=Europe/Budapest:20261022T010000\r\n\
        RRULE:FREQ=WEEKLY;COUNT=3\r\nSUMMARY:Early call\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:early@example.com\r\n\
        RECURRENCE-ID:20261029T000000Z\r\n\
        DTSTART;TZID=Europe/Budapest:20261029T090000\r\n\
        SUMMARY:Late start\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = parse_ics_in(text, "cal.home", &zone("America/New_York")).unwrap();
    let mut state = crate::state::AppState::empty(d(2026, 10, 22), 0);
    state.commit_import(parsed, "cal.home");
    let parent = state
        .events
        .iter()
        .find(|event| event.title == "Early call")
        .unwrap();
    let changed = state
        .events
        .iter()
        .find(|event| event.title == "Late start")
        .unwrap();
    let source_date = d(2026, 10, 29);
    assert_eq!(parent.exceptions, [source_date]);
    assert!(!parent.occurs_on(source_date));
    assert_eq!(changed.recurrence_id, Some(source_date));
    let (export, _, _) = crate::ics_export::serialize_calendar_checked(&state.events, state.today);
    assert!(export.contains("RECURRENCE-ID;TZID=Europe/Budapest:20261029T010000"));
    assert!(!export.contains("EXDATE"));
}

#[test]
fn outlook_windows_zone_with_vtimezone_rules_resolves_both_seasons() {
    let parsed = parse_ics(&fixture("outlook-windows-zone.ics"), "cal.home").unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    // After the last Sunday of October the zone is +01:00.
    assert_eq!(
        utc_start(by_title(&parsed, "Quarterly Planning")),
        (d(2026, 10, 28), 13 * 60)
    );
    assert_eq!(by_title(&parsed, "Quarterly Planning").alert, Some(15));
    assert_eq!(
        utc_start(by_title(&parsed, "Summer Review")),
        (d(2026, 7, 15), 12 * 60)
    );
}

#[test]
fn windows_zone_names_without_vtimezone_map_to_iana() {
    let text = fixture("outlook-windows-zone.ics");
    let start = text.find("BEGIN:VTIMEZONE").unwrap();
    let end = text.find("END:VTIMEZONE\r\n").unwrap() + "END:VTIMEZONE\r\n".len();
    let without = format!(
        "{}{}",
        text.get(..start).expect("ASCII VTIMEZONE start"),
        text.get(end..).expect("ASCII VTIMEZONE end")
    );
    let parsed = parse_ics(&without, "cal.home").unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(
        utc_start(by_title(&parsed, "Quarterly Planning")),
        (d(2026, 10, 28), 13 * 60)
    );
}

#[test]
fn apple_export_resolves_its_zone_and_keeps_all_day_dates() {
    let parsed = parse_ics(&fixture("apple-icloud-export.ics"), "cal.home").unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    // After the spring transition, the zone is UTC−07:00.
    assert_eq!(
        utc_start(by_title(&parsed, "Design Sync")),
        (d(2026, 3, 10), 16 * 60)
    );
    let offsite = by_title(&parsed, "Offsite Day");
    assert!(offsite.all_day);
    assert_eq!(
        (offsite.date, offsite.end_date),
        (d(2026, 3, 20), d(2026, 3, 20))
    );
    assert_eq!(offsite.tz_anchor, crate::model::TzAnchor::Floating);
}

#[test]
fn iana_zone_without_vtimezone_utc_and_floating_values_all_import() {
    let parsed = parse_ics_in(
        &fixture("budapest-without-vtimezone.ics"),
        "cal.home",
        &zone("Europe/Budapest"),
    )
    .unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.events.len(), 3);
    let standup = by_title(&parsed, "QA Weekly Standup");
    assert_eq!(
        (standup.date, standup.start_minute.get()),
        (d(2026, 11, 26), 9 * 60 + 30)
    );
    assert_eq!(standup.recurrence_until, Some(d(2027, 4, 1)));
    assert!(
        standup.occurs_on(d(2027, 4, 1)),
        "UNTIL is the local occurrence day"
    );
    assert!(!standup.occurs_on(d(2027, 4, 8)));
    assert_eq!(
        utc_start(by_title(&parsed, "UTC Call")),
        (d(2026, 12, 3), 13 * 60)
    );
    let floating = by_title(&parsed, "Floating Breakfast");
    assert_eq!(floating.tz_anchor, crate::model::TzAnchor::Floating);
    assert_eq!(floating.start_minute.get(), 9 * 60);
}

#[test]
fn a_utc_series_keeps_its_instant_when_local_clocks_change() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:utc-series@example.com\r\nDTSTART:20261001T080000Z\r\n\
        RRULE:FREQ=WEEKLY\r\nSUMMARY:UTC series\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let parsed = parse_ics_in(text, "cal.home", &zone("Europe/Budapest")).unwrap();
    let event = by_title(&parsed, "UTC series");
    let budapest = zone("Europe/Budapest");
    assert_eq!(
        event
            .project_occurrence(event.date, &budapest)
            .start_minute
            .get(),
        10 * 60
    );
    assert_eq!(
        event
            .project_occurrence(d(2026, 10, 29), &budapest)
            .start_minute
            .get(),
        9 * 60
    );
    assert_eq!(
        event
            .project_occurrence(event.date, &zone("Asia/Tokyo"))
            .start_minute
            .get(),
        17 * 60
    );
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
}

#[test]
fn skipped_and_repeated_wall_times_follow_rfc_5545() {
    for table in [
        ZoneTable::empty(),
        ZoneTable::from_lines(&unfold_lines(&fixture("google-budapest-weekly.ics"))),
    ] {
        let budapest = table.resolve("Europe/Budapest").unwrap();
        let at =
            |y, m, day, h, min| i64::from(d(y, m, day).to_days()) * 1440 + i64::from(h * 60 + min);
        // The local time falls in the spring gap, so use the pre-transition offset.
        assert_eq!(
            budapest.local_to_utc(at(2026, 3, 29, 2, 30)),
            Some(at(2026, 3, 29, 1, 30))
        );
        // The local time repeats in the autumn fold, so use its first occurrence.
        assert_eq!(
            budapest.local_to_utc(at(2026, 10, 25, 2, 30)),
            Some(at(2026, 10, 25, 0, 30))
        );
        assert_eq!(
            budapest.local_to_utc(at(2026, 7, 1, 12, 0)),
            Some(at(2026, 7, 1, 10, 0))
        );
        assert_eq!(
            budapest.local_to_utc(at(2026, 12, 1, 12, 0)),
            Some(at(2026, 12, 1, 11, 0))
        );
    }
}

#[test]
fn vendor_prefixed_and_windows_names_resolve() {
    let table = ZoneTable::empty();
    for name in [
        "/mozilla.org/20050126_1/Europe/Budapest",
        "Central Europe Standard Time",
        "Europe/Budapest",
    ] {
        let zone = table.resolve(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(zone.offset_at_utc(at_utc(2026, 7, 1)), Some(120), "{name}");
    }
    assert!(table.resolve("Fixture/Nowhere").is_none());
}

fn at_utc(y: i32, m: u32, day: u32) -> i64 {
    i64::from(d(y, m, day).to_days()) * 1440
}

#[test]
fn unknown_rrule_parts_are_preserved_re_emitted_and_warned() {
    let ics = "BEGIN:VCALENDAR\r\n\
        BEGIN:VEVENT\r\n\
        DTSTART:20260105T090000\r\n\
        SUMMARY:Last workday\r\n\
        RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;X-VENDOR=acme\r\n\
        END:VEVENT\r\n\
        END:VCALENDAR\r\n";
    let p = parse_ics(ics, "cal.home").expect("valid calendar");
    let e = &p.events[0];
    assert!(
        e.recurrence_weekdays.is_empty(),
        "a BYSETPOS rule is not partly expanded"
    );
    let raw = e.recurrence_raw.clone().expect("the raw rule is preserved");
    assert_eq!(
        raw,
        "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;X-VENDOR=acme"
    );
    assert!(!p.warnings.is_empty(), "unsupported parts must warn");

    let text = crate::ics_export::serialize_calendar(std::slice::from_ref(e), d(2026, 1, 1));
    assert!(
        text.contains("RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;X-VENDOR=acme"),
        "the unknown rule must round-trip byte-for-byte; got:\n{text}"
    );
}
