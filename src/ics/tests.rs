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

fn by_title<'a>(parsed: &'a ParsedIcs, title: &str) -> &'a Event {
    parsed
        .events
        .iter()
        .find(|event| event.title == title)
        .unwrap_or_else(|| panic!("{title} was imported"))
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
