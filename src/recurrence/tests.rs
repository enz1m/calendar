use super::*;
use crate::model::{Event, Recurrence};
use enzui_core::civil_date::Date;

fn d(year: i32, month: u32, day: u32) -> Date {
    Date::new(year, month, day).unwrap()
}

#[test]
fn calendar_recurrence_skips_unrepresentable_dates() {
    for (base, frequency, hit, miss) in [
        (
            d(2026, 1, 31),
            Recurrence::Monthly,
            d(2026, 3, 31),
            d(2026, 2, 28),
        ),
        (
            d(2024, 2, 29),
            Recurrence::Yearly,
            d(2028, 2, 29),
            d(2025, 3, 1),
        ),
    ] {
        let event = Event {
            recurrence: frequency,
            ..Event::new(1, "cal.home", base)
        };
        assert!(event.occurs_on(hit));
        assert!(!event.occurs_on(miss));
    }
}

#[test]
fn expansion_obeys_interval_count_window_and_exceptions() {
    let event = Event {
        recurrence: Recurrence::Daily,
        recurrence_interval: 2,
        recurrence_count: Some(4),
        exceptions: vec![d(2026, 1, 3)],
        ..Event::new(1, "cal.home", d(2026, 1, 1))
    };
    assert_eq!(
        occurrences_in_range(&event, d(2026, 1, 2), d(2026, 2, 1)),
        vec![d(2026, 1, 5), d(2026, 1, 7)]
    );
    assert_eq!(next_on_or_after(&event, d(2026, 1, 2)), Some(d(2026, 1, 5)));
    assert_eq!(next_on_or_after(&event, d(2026, 1, 8)), None);

    let mut state = crate::state::AppState::empty(d(2026, 1, 1), 600);
    state.events.push(Event {
        end_date: d(2026, 1, 2),
        ..event
    });
    for (day, expected_starts) in [(4, vec![]), (6, vec![5]), (8, vec![7]), (9, vec![])] {
        let date = d(2026, 1, day);
        assert_eq!(state.has_events_on(date), !expected_starts.is_empty());
        assert_eq!(
            state
                .events_on(date)
                .iter()
                .map(|event| event.date.day())
                .collect::<Vec<_>>(),
            expected_starts
        );
    }
    state.events[0].recurrence_until = Some(d(2026, 1, 5));
    assert!(!state.has_events_on(d(2026, 1, 7)));
    state.toggle_calendar("cal.home");
    assert!(!state.has_events_on(d(2026, 1, 6)));
}

fn assert_range_matches_days(state: &crate::state::AppState, start: Date, end: Date) {
    let occupied = state.days_with_events_in_range(start, end);
    let all = state.range_events(start, end, None);
    let month = state.range_events(start, end, Some(2));
    assert_eq!(
        all.by_day.len(),
        (end.to_days() - start.to_days() + 1) as usize
    );
    assert_eq!(occupied.len(), all.by_day.len());
    assert_eq!(
        month.spans,
        state
            .events_intersecting(start, end)
            .into_iter()
            .filter(|event| event.all_day && event.end_date > event.date)
            .collect::<Vec<_>>(),
    );
    for (offset, day) in all.by_day.iter().enumerate() {
        let date = start.add_days(offset as i32);
        let expected = state.events_on(date);
        assert_eq!(day.events, expected, "{date}");
        assert_eq!(occupied[offset], state.has_events_on(date), "{date}");
        let chips: Vec<_> = expected
            .into_iter()
            .filter(|event| !event.all_day || event.end_date == event.date)
            .collect();
        assert_eq!(month.by_day[offset].chip_count, chips.len(), "{date}");
        assert_eq!(
            month.by_day[offset].events,
            chips[..chips.len().min(2)],
            "{date}"
        );
    }
}

#[test]
fn range_queries_match_single_day_queries() {
    let start = d(2030, 3, 10);
    let end = d(2030, 3, 24);
    let mut state = crate::state::AppState::empty(start, 600);
    state.calendars.push(crate::model::Calendar {
        id: "cal.hidden".to_owned(),
        name: "Hidden".into(),
        section: "On This Device".into(),
        color: "red".into(),
        visible: false,
    });
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:weekly\r\nDTSTART;TZID=America/New_York:20300303T210000\r\n\
        DTEND;TZID=America/New_York:20300304T020000\r\n\
        RRULE:FREQ=WEEKLY;BYDAY=SU,WE;COUNT=8\r\n\
        EXDATE;TZID=America/New_York:20300313T210000\r\nSUMMARY:Late session\r\n\
        END:VEVENT\r\nEND:VCALENDAR\r\n";
    let mut zoned = crate::ics::parse_ics(text, "cal.home")
        .unwrap()
        .events
        .remove(0);
    zoned.id = 1;
    assert!(zoned.series_zone.is_some());
    assert!(zoned.occurs_on(d(2030, 3, 10)));
    assert!(!zoned.occurs_on(d(2030, 3, 13)));
    assert_eq!(
        zoned.source_start_utc(d(2030, 3, 10)).unwrap()
            - zoned.source_start_utc(d(2030, 3, 3)).unwrap(),
        7 * 1440 - 60,
    );
    state.events.push(zoned);

    let mut multi = Event::new(2, "cal.home", start.add_days(-2));
    multi.end_date = start;
    multi.all_day = true;
    multi.recurrence = Recurrence::Weekly;
    multi.exceptions = vec![start.add_days(5)];
    state.events.push(multi);

    let mut overnight = Event::new(3, "cal.home", end);
    overnight.end_date = end.add_days(1);
    state.events.push(overnight);
    state.events.push(Event::new(7, "cal.home", end));
    state.events.push(Event::new(6, "cal.home", end));
    state
        .events
        .push(Event::new(4, "cal.home", end.add_days(1)));
    state
        .events
        .push(Event::new(5, "cal.hidden", start.add_days(1)));

    assert_range_matches_days(&state, start, end);
    let days = end.to_days() - start.to_days() + 1;
    let expected: Vec<_> = (0..days)
        .filter_map(|offset| {
            let date = start.add_days(offset);
            let events = state.events_on(date);
            (!events.is_empty()).then_some((date, events))
        })
        .collect();
    assert_eq!(state.agenda(days), expected);
}

#[test]
fn long_monthly_spans_keep_the_per_day_recurrence_budget() {
    let start = d(1800, 1, 31);
    let mut state = crate::state::AppState::empty(start, 600);
    let mut monthly = Event::new(1, "cal.home", d(1100, 1, 31));
    monthly.recurrence = Recurrence::Monthly;
    monthly.end_date = start;
    assert!(needs_daily_queries(&monthly, start, start.add_days(1)));
    state.events.push(monthly);
    assert_range_matches_days(&state, start, start.add_days(1));
}

#[test]
fn restored_series_respects_the_source_date_window_of_each_day() {
    let start = d(2030, 3, 10);
    let mut state = crate::state::AppState::empty(start, 600);
    let mut event = Event::new(1, "cal.home", start);
    event.recurrence = Recurrence::Weekly;
    event.series_zone = crate::ics::SeriesZone::restore("UTC", None, Some(5 * 1440));
    assert!(event.series_zone.is_some());
    state.events.push(event);
    assert_range_matches_days(&state, start, start.add_days(7));
}

#[test]
fn long_weekly_spans_keep_the_per_day_recurrence_budget() {
    let base = Date::from_days(0);
    let span = 7 * (MONTH_WALK_GUARD as i32 - 1);
    let start = base.add_days(span);
    let end = start.add_days(7);
    let mut state = crate::state::AppState::empty(start, 600);
    state.events.push(Event {
        end_date: start,
        recurrence: Recurrence::Weekly,
        recurrence_weekdays: vec![base.weekday()],
        ..Event::new(1, "cal.home", base)
    });

    assert!(state.events_on(end).iter().any(|event| event.date == end));
    let days = state.range_events(start, end, None).by_day;
    assert!(days[7].events.iter().any(|event| event.date == end));
}

fn imported(rrule: &str, dtstart: &str) -> (Event, Vec<String>) {
    let input = format!(
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:rule@example.test\r\nDTSTART:{dtstart}T090000\r\n\
         SUMMARY:Rule\r\nRRULE:{rrule}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let parsed = crate::ics::parse_ics(&input, "cal.home").expect("fixture parses");
    (parsed.events[0].clone(), parsed.warnings)
}

fn listed(event: &Event, from: Date, to: Date) -> Vec<String> {
    occurrences_in_range(event, from, to)
        .into_iter()
        .map(|date| date.to_string())
        .collect()
}

#[test]
fn monthly_byday_and_bysetpos_match_the_reference_expansion() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/fixtures/rrule/monthly.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let rrule = case["rrule"].as_str().unwrap();
        let (event, warnings) = imported(rrule, case["dtstart"].as_str().unwrap());
        let expected: Vec<String> = case["dates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|date| date.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            warnings.len(),
            1,
            "{rrule}: the rule is disclosed as not editable"
        );
        let (from, to) = (event.date.add_days(-40), d(2032, 12, 31));
        assert_eq!(
            listed(&event, from, to),
            expected,
            "{rrule}: range expansion"
        );
        let mut by_day = Vec::new();
        let mut day = from;
        while day <= to {
            if event.occurs_on(day) {
                by_day.push(day.to_string());
            }
            day = day.add_days(1);
        }
        assert_eq!(by_day, expected, "{rrule}: per-day membership");
        let mut walked = Vec::new();
        let mut cursor = Some(from);
        while let Some(next) = cursor.and_then(|c| next_on_or_after(&event, c)) {
            if next > to {
                break;
            }
            walked.push(next.to_string());
            cursor = Some(next.add_days(1));
        }
        assert_eq!(walked, expected, "{rrule}: next occurrence walk");
    }
}

#[test]
fn monthly_byday_counts_an_unmatched_dtstart_as_the_first_occurrence() {
    // RFC 5545 always counts DTSTART; the remaining dates follow the rule.
    let (event, _) = imported("FREQ=MONTHLY;BYDAY=2TU;COUNT=3", "20260105");
    assert_eq!(
        listed(&event, d(2026, 1, 1), d(2026, 12, 31)),
        ["2026-01-05", "2026-01-13", "2026-02-10"]
    );
}

#[test]
fn monthly_byday_exceptions_skip_dates_but_keep_their_count_position() {
    let (mut event, _) = imported("FREQ=MONTHLY;BYDAY=2TU;COUNT=4", "20260113");
    event.exceptions = vec![d(2026, 2, 10)];
    assert_eq!(
        listed(&event, d(2026, 1, 1), d(2026, 12, 31)),
        ["2026-01-13", "2026-03-10", "2026-04-14"]
    );
    assert!(!event.occurs_on(d(2026, 2, 10)));
}

#[test]
fn unrepresentable_rules_show_only_their_first_date() {
    for (rrule, dtstart) in [
        ("FREQ=MONTHLY;BYMONTHDAY=1,15", "20260101"),
        ("FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU", "20260329"),
        ("FREQ=MONTHLY;BYMONTHDAY=-1", "20260131"),
        ("FREQ=WEEKLY;BYDAY=1MO", "20260105"),
        ("FREQ=MONTHLY;BYSETPOS=1", "20260105"),
        ("FREQ=DAILY;BYHOUR=9,17", "20260105"),
    ] {
        let (event, warnings) = imported(rrule, dtstart);
        assert_eq!(
            listed(&event, d(2025, 1, 1), d(2030, 12, 31)),
            [event.date.to_string()],
            "{rrule}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("only the first date")),
            "{rrule}: {warnings:?}"
        );
        assert_eq!(
            next_on_or_after(&event, event.date.add_days(1)),
            None,
            "{rrule}"
        );
    }
}

#[test]
fn import_summary_counts_only_rules_that_lose_dates_as_unsupported() {
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:second@example.test\r\nDTSTART:20260113T090000\r\n\
        RRULE:FREQ=MONTHLY;BYDAY=2TU\r\nSUMMARY:Second Tuesday\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:twice@example.test\r\nDTSTART:20260101T090000\r\n\
        RRULE:FREQ=MONTHLY;BYMONTHDAY=1,15\r\nSUMMARY:1st and 15th\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n";
    let parsed = crate::ics::parse_ics(ics, "cal.home").unwrap();
    let mut state = crate::state::AppState::empty(d(2026, 1, 1), 0);
    let report = state.commit_import(parsed, "cal.home");
    assert_eq!((report.added, report.unsupported), (2, 1));
}

#[test]
fn rule_parts_restating_dtstart_keep_the_plain_expansion() {
    let (event, _) = imported("FREQ=MONTHLY;BYMONTHDAY=13;COUNT=3", "20260113");
    assert_eq!(
        listed(&event, d(2026, 1, 1), d(2026, 12, 31)),
        ["2026-01-13", "2026-02-13", "2026-03-13"]
    );
    let (event, _) = imported("FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=10;COUNT=2", "20260310");
    assert_eq!(
        listed(&event, d(2026, 1, 1), d(2028, 12, 31)),
        ["2026-03-10", "2027-03-10"]
    );
}
