use super::*;
use crate::model::{Event, Recurrence};

fn weekly() -> (App, Date) {
    let date = Date::new(2026, 5, 13).unwrap();
    let mut app = App::test_new().0;
    app.state = AppState::empty(date, 680);
    app.state.events.push(Event {
        title: "Standup".into(),
        recurrence: Recurrence::Weekly,
        ..Event::new(1, "cal.home", date)
    });
    app.state.next_id = 2;
    (app, date)
}

#[test]
fn recurring_deletion_respects_the_chosen_scope() {
    for (choice, expected) in [
        (Message::RecurrenceChoiceThis, [true, false, true]),
        (Message::RecurrenceChoiceFollowing, [true, false, false]),
        (Message::RecurrenceChoiceAll, [false, false, false]),
    ] {
        let (mut app, date) = weekly();
        app.step(Message::DeleteOccurrence {
            id: 1,
            on: date.add_days(7),
        });
        assert!(matches!(app.state.overlay, Overlay::RecurrencePrompt(_)));
        assert!(app.state.event(1).is_some());
        app.step(choice);
        assert_eq!(
            [0, 7, 14].map(|days| app
                .state
                .events
                .iter()
                .any(|event| event.occurs_on(date.add_days(days)))),
            expected
        );
    }
}

#[test]
fn recurring_edits_preserve_earlier_occurrences() {
    for (choice, repeats) in [
        (Message::RecurrenceChoiceThis, false),
        (Message::RecurrenceChoiceFollowing, true),
    ] {
        let (mut app, date) = weekly();
        let on = date.add_days(7);
        app.step(Message::OpenOccurrenceEditor { id: 1, on });
        app.step(Message::EditTitle("Revised standup".into()));
        app.step(Message::SaveEvent);
        assert_eq!(app.state.event(1).unwrap().title, "Standup");
        app.step(choice);
        let original = app.state.event(1).unwrap();
        assert!(original.occurs_on(date));
        assert!(!original.occurs_on(on));
        let edited = app.state.events.iter().find(|event| event.id != 1).unwrap();
        assert_eq!(edited.title, "Revised standup");
        assert!(edited.occurs_on(on));
        assert_eq!(edited.occurs_on(on.add_days(7)), repeats);
    }
}

#[test]
fn paging_retires_occurrence_actions_without_reusing_their_identity() {
    let (mut app, date) = weekly();
    let first = crate::view::schedule::blocks_for_dates(&app.state, &[date])[0].id;
    for page in 1..=300 {
        let on = date.add_days(page * 7);
        let blocks = crate::view::schedule::blocks_for_dates(&app.state, &[on]);
        assert_eq!(
            app.state.schedule_occurrence(blocks[0].id.get()),
            Some((1, on))
        );
        assert_eq!(app.state.schedule_occurrence(first.get()), None);
    }
    let returned = crate::view::schedule::blocks_for_dates(&app.state, &[date])[0].id;
    assert_ne!(returned, first);
    drop(app.on_schedule(SchedEvent::BlockActivated {
        id: first,
        at: None,
    }));
    assert!(matches!(app.state.overlay, Overlay::None));
    drop(app.on_schedule(SchedEvent::BlockActivated {
        id: returned,
        at: None,
    }));
    assert!(
        matches!(app.state.overlay, Overlay::Details { id: 1, on: Some(on), .. } if on == date)
    );

    app.state.events[0].all_day = true;
    app.state.events[0].end_date = date.add_days(2);
    app.state.focus = date;
    drop(crate::view::month::month(&app.state));
    assert_eq!(
        app.state.schedule_occurrence(returned.get()),
        Some((1, date))
    );
    app.state.focus = date.add_months(1);
    drop(crate::view::month::month(&app.state));
    assert_eq!(app.state.schedule_occurrence(returned.get()), None);
}

#[test]
fn following_edit_of_a_counted_series_keeps_its_end_after_deletions() {
    let (mut app, date) = weekly();
    app.state.events[0].recurrence_count = Some(6);
    app.state.events[0].exceptions = vec![date.add_days(7), date.add_days(14)];
    let last = date.add_days(35);
    let on = date.add_days(21);
    app.step(Message::OpenOccurrenceEditor { id: 1, on });
    app.step(Message::EditTitle("Revised standup".into()));
    app.step(Message::SaveEvent);
    app.step(Message::RecurrenceChoiceFollowing);
    let edited = app.state.events.iter().find(|event| event.id != 1).unwrap();
    assert_eq!(edited.recurrence_count, Some(3));
    assert!(edited.occurs_on(last));
    assert!(
        !app.state
            .events
            .iter()
            .any(|event| event.occurs_on(last.add_days(7)))
    );
}

#[test]
fn typed_dates_update_the_draft_and_an_invalid_end_blocks_saving() {
    use crate::state::DateField;
    let (mut app, date) = weekly();
    app.state
        .set_overlay(Overlay::Editor(Box::new(Event::new(2, "cal.home", date))));

    app.step(Message::EditDateText(DateField::Start, "2026-06-01".into()));
    app.step(Message::EditDateText(DateField::End, "2026-05-31".into()));
    app.step(Message::SaveEvent);
    assert!(
        matches!(&app.state.overlay, Overlay::Editor(event) if event.date == Date::new(2026, 6, 1).unwrap())
    );
    assert!(app.state.event(2).is_none());

    app.step(Message::EditDateText(DateField::End, "2026-06-02".into()));
    app.step(Message::SaveEvent);
    assert_eq!(
        app.state.event(2).unwrap().end_date,
        Date::new(2026, 6, 2).unwrap()
    );
}

fn mon_wed_series() -> AppState {
    let start = Date::new(2026, 12, 1).unwrap();
    let mut state = AppState::empty(start, 8 * 60);
    state.next_id = 100;
    state.events.push(Event {
        title: "Mon/Wed".into(),
        recurrence: Recurrence::Weekly,
        recurrence_weekdays: vec![Weekday::Monday, Weekday::Wednesday],
        exceptions: vec![Date::new(2026, 12, 16).unwrap()],
        ..Event::new(10, "cal.home", start)
    });
    state
}

fn moved(state: &AppState, from: Date, to: Date) -> (PendingRecurrenceChoice, Event) {
    let mut draft = state.event(10).unwrap().occurrence_on(from);
    draft.date = to;
    draft.end_date = to;
    let pending = PendingRecurrenceChoice {
        event_id: 10,
        occurrence: from,
        kind: RecurrenceActionKind::Edit,
        title: "Mon/Wed".into(),
    };
    (pending, draft)
}

fn listed(event: &Event, start: Date, end: Date) -> Vec<String> {
    crate::recurrence::occurrences_in_range(event, start, end)
        .into_iter()
        .map(|date| date.to_string())
        .collect()
}

#[test]
fn moving_all_weekly_byday_occurrences_shifts_the_weekdays() {
    let mut state = mon_wed_series();
    let d = |day| Date::new(2026, 12, day).unwrap();
    let (pending, draft) = moved(&state, d(7), d(8));
    apply_edit_to_all_occurrences(&mut state, &pending, draft);
    let event = state.event(10).unwrap();
    assert_eq!(
        event.recurrence_weekdays,
        [Weekday::Tuesday, Weekday::Thursday]
    );
    assert_eq!(event.exceptions, [d(17)]);
    assert_eq!(
        listed(event, d(1), d(24)),
        [
            "2026-12-02",
            "2026-12-03",
            "2026-12-08",
            "2026-12-10",
            "2026-12-15",
            "2026-12-22",
            "2026-12-24"
        ]
    );
}

#[test]
fn moving_all_weekly_byday_occurrences_backwards_wraps_the_weekdays() {
    let mut state = mon_wed_series();
    state.event_mut(10).unwrap().recurrence_count = Some(6);
    let d = |day| Date::new(2026, 12, day).unwrap();
    let (pending, draft) = moved(&state, d(7), d(6));
    apply_edit_to_all_occurrences(&mut state, &pending, draft);
    let event = state.event(10).unwrap();
    assert_eq!(
        event.recurrence_weekdays,
        [Weekday::Sunday, Weekday::Tuesday]
    );
    assert_eq!(event.recurrence_count, Some(6));
    assert_eq!(
        listed(event, Date::new(2026, 11, 29).unwrap(), d(31)),
        [
            "2026-11-30",
            "2026-12-01",
            "2026-12-06",
            "2026-12-08",
            "2026-12-13"
        ]
    );
}

#[test]
fn moving_following_weekly_byday_occurrences_shifts_only_the_successor() {
    let mut state = mon_wed_series();
    let d = |day| Date::new(2026, 12, day).unwrap();
    let (pending, draft) = moved(&state, d(7), d(8));
    apply_edit_to_following_occurrences(&mut state, &pending, draft);
    let earlier = state.event(10).unwrap();
    assert_eq!(
        earlier.recurrence_weekdays,
        [Weekday::Monday, Weekday::Wednesday]
    );
    assert_eq!(listed(earlier, d(1), d(24)), ["2026-12-01", "2026-12-02"]);
    let successor = state.event(100).unwrap();
    assert_eq!(
        successor.recurrence_weekdays,
        [Weekday::Tuesday, Weekday::Thursday]
    );
    assert_eq!(successor.exceptions, [d(17)]);
    assert_eq!(
        listed(successor, d(1), d(24)),
        [
            "2026-12-08",
            "2026-12-10",
            "2026-12-15",
            "2026-12-22",
            "2026-12-24"
        ]
    );
}

#[test]
fn edited_weekdays_are_kept_when_moving_a_series() {
    let mut state = mon_wed_series();
    let d = |day| Date::new(2026, 12, day).unwrap();
    let (pending, mut draft) = moved(&state, d(7), d(8));
    draft.recurrence_weekdays = vec![Weekday::Friday];
    apply_edit_to_all_occurrences(&mut state, &pending, draft);
    assert_eq!(
        state.event(10).unwrap().recurrence_weekdays,
        [Weekday::Friday]
    );
}

#[test]
fn moving_all_monthly_ordinal_occurrences_shifts_the_retained_weekday() {
    let start = Date::new(2026, 1, 13).unwrap();
    let mut state = AppState::empty(start, 8 * 60);
    state.next_id = 100;
    state.events.push(Event {
        title: "Second Tuesday".into(),
        recurrence: Recurrence::Monthly,
        recurrence_raw: Some("FREQ=MONTHLY;BYDAY=2TU".into()),
        ..Event::new(10, "cal.home", start)
    });
    let from = Date::new(2026, 2, 10).unwrap();
    let to = Date::new(2026, 2, 11).unwrap();
    let mut draft = state.event(10).unwrap().occurrence_on(from);
    draft.date = to;
    draft.end_date = to;
    let pending = PendingRecurrenceChoice {
        event_id: 10,
        occurrence: from,
        kind: RecurrenceActionKind::Edit,
        title: "Second Tuesday".into(),
    };
    apply_edit_to_all_occurrences(&mut state, &pending, draft);
    let event = state.event(10).unwrap();
    assert_eq!(
        event.recurrence_raw.as_deref(),
        Some("FREQ=MONTHLY;BYDAY=2WE")
    );
    assert_eq!(
        listed(
            event,
            Date::new(2026, 1, 1).unwrap(),
            Date::new(2026, 4, 30).unwrap()
        ),
        ["2026-01-14", "2026-02-11", "2026-03-11", "2026-04-08"]
    );
}

#[test]
fn moving_interval_weekly_series_across_the_week_boundary_preserves_occurrences() {
    for interval in [2, 3] {
        for delta in [-1, 1] {
            for following in [false, true] {
                let mut state = mon_wed_series();
                let start = Date::new(2026, 12, 7).expect("Monday");
                let series = state.event_mut(10).expect("original series");
                series.date = start;
                series.end_date = start;
                series.recurrence_interval = interval;
                series.recurrence_count = Some(8);
                series.recurrence_weekdays = vec![Weekday::Monday, Weekday::Sunday];
                series.exceptions = vec![start.add_days(7 * interval as i32)];
                let end = start.add_days(100);
                let before = crate::recurrence::occurrences_in_range(series, start, end);
                let weekday = if delta < 0 {
                    Weekday::Monday
                } else {
                    Weekday::Sunday
                };
                let from = *before
                    .iter()
                    .skip(1)
                    .find(|date| date.weekday() == weekday)
                    .expect("occurrence on the requested weekday");
                let (pending, draft) = moved(&state, from, from.add_days(delta));
                let expected: Vec<_> = before
                    .into_iter()
                    .filter(|&date| !following || date >= from)
                    .map(|date| date.add_days(delta))
                    .collect();
                let id = if following {
                    apply_edit_to_following_occurrences(&mut state, &pending, draft);
                    100
                } else {
                    apply_edit_to_all_occurrences(&mut state, &pending, draft);
                    10
                };
                let result = state.event(id).expect("moved series");
                assert_eq!(
                    crate::recurrence::occurrences_in_range(result, start.add_days(-1), end),
                    expected,
                    "interval {interval}, delta {delta}, following {following}"
                );
                for &date in &expected {
                    assert!(result.occurs_on(date));
                }
                let mut cursor = result.date;
                for date in expected {
                    assert_eq!(result.next_occurrence(cursor), Some(date));
                    cursor = date.add_days(1);
                }
                assert_eq!(result.next_occurrence(cursor), None);
            }
        }
    }
}
