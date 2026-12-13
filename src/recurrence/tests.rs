use super::*;
use crate::model::{Event, Recurrence};
use enzui_core::civil_date::Date;

fn d(year: i32, month: u32, day: u32) -> Date {
    Date::new(year, month, day).unwrap()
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
