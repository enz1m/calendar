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
