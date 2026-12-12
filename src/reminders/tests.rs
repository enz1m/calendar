use super::*;
use crate::{
    App,
    message::Message,
    model::{Event, MinuteOfDay},
    state::{AppState, Overlay},
};
use enzui_core::civil_date::Date;

fn app() -> App {
    let date = Date::new(2026, 5, 13).unwrap();
    let mut app = App::test_new().0;
    app.state = AppState::empty(date, 580);
    app.state.events.push(Event {
        title: "Standup".into(),
        start_minute: MinuteOfDay::hm(10, 0),
        alert: Some(15),
        recurrence: crate::model::Recurrence::Weekly,
        ..Event::new(1, "cal.home", date)
    });
    app.state.reminders.last_checked = Some(abs_minute(date, 580));
    app
}

#[test]
fn missed_reminders_catch_up_once_despite_backward_ticks() {
    let mut app = app();
    let date = app.state.today;
    app.step(Message::MinuteTick(date, 605));
    assert!(matches!(
        app.state.overlay,
        Overlay::ReminderAlert { event_id: 1, .. }
    ));
    app.step(Message::DismissReminder);
    app.step(Message::MinuteTick(date, 580));
    app.step(Message::MinuteTick(date, 606));
    assert_eq!(app.state.overlay, Overlay::None);
}

#[test]
fn deleting_a_snoozed_occurrence_cancels_its_reminder() {
    let mut app = app();
    let date = app.state.today;
    app.step(Message::MinuteTick(date, 585));
    assert!(matches!(app.state.overlay, Overlay::ReminderAlert { .. }));
    app.step(Message::SnoozeReminder);
    assert_eq!(app.state.reminders.snoozed.len(), 1);
    app.step(Message::DeleteOccurrence { id: 1, on: date });
    app.step(Message::RecurrenceChoiceThis);
    app.step(Message::MinuteTick(date, 590));
    assert_eq!(app.state.overlay, Overlay::None);
    assert!(app.state.event(1).unwrap().occurs_on(date.add_days(7)));
}

#[test]
fn utc_snoozes_follow_elapsed_minutes_through_folds_and_gaps() {
    let cases = [
        (Date::new(2026, 11, 1).unwrap(), 6 * 60 + 25, 85, 90),
        (Date::new(2026, 11, 1).unwrap(), 5 * 60 + 58, 118, 63),
        (Date::new(2026, 3, 8).unwrap(), 6 * 60 + 58, 118, 183),
    ];
    for (date, start_utc, start_local, due_local) in cases {
        let key = ReminderKey {
            event_id: 1,
            on: date,
        };
        let mut state = AppState::empty(date, start_local);
        state.events.push(Event {
            alert: Some(0),
            ..Event::new(key.event_id, "cal.home", date)
        });
        state.reminders.mark_fired(key);
        let start = abs_minute(date, start_utc);
        crate::sysclock::TEST_UTC_MINUTE.set(Some(start));
        snooze(&mut state, key);
        assert_eq!(state.reminders.snoozed_until(key), Some(start + 5));

        crate::sysclock::TEST_UTC_MINUTE.set(Some(start + 4));
        assert!(!check_alerts(&mut state));
        state.now_minute = due_local;
        crate::sysclock::TEST_UTC_MINUTE.set(Some(start + 5));
        assert!(matches!(apply_claimed(&mut state, key), Claim::Applied));
        state.overlay = Overlay::None;
        state.reminders.snooze(key, start + 5);
        assert!(
            check_alerts(&mut state),
            "due snooze at {date:?} {due_local}"
        );
        assert!(state.reminders.snoozed.is_empty());
    }
}

fn missed_state(minutes: &[i32], now: i32) -> AppState {
    let date = Date::new(2026, 12, 6).unwrap();
    let mut state = AppState::empty(date, now);
    state.reminders.last_checked = Some(abs_minute(date, 8 * 60));
    for (index, minute) in minutes.iter().enumerate() {
        state.events.push(Event {
            title: format!("Missed {}", index + 1),
            start_minute: MinuteOfDay::new(*minute),
            alert: Some(0),
            ..Event::new(index as u64 + 1, "cal.home", date)
        });
    }
    crate::sysclock::TEST_UTC_MINUTE.with(|cell| cell.set(Some(abs_minute(date, now))));
    state
}

fn grouped(state: &AppState) -> Vec<u64> {
    match &state.overlay {
        Overlay::MissedReminders(missed) => missed.iter().map(|item| item.key.event_id).collect(),
        other => panic!("expected the grouped notice, got {other:?}"),
    }
}

#[test]
fn several_missed_reminders_raise_one_grouped_notice() {
    let mut state = missed_state(&[510, 570, 630, 690, 700], 12 * 60);
    assert!(check_alerts(&mut state));
    assert_eq!(grouped(&state), [1, 2, 3, 4, 5], "oldest first");
    for id in 1..=5 {
        assert!(
            state.reminders.has_fired(ReminderKey {
                event_id: id,
                on: state.today
            }),
            "reminder {id} is marked fired once the notice is raised"
        );
    }
    state.overlay = Overlay::None;
    assert!(!check_alerts(&mut state), "nothing is shown twice");
    crate::sysclock::TEST_UTC_MINUTE.with(|cell| cell.set(None));
}

#[test]
fn a_reminder_due_now_still_alerts_on_its_own_after_the_grouped_notice() {
    let mut state = missed_state(&[600, 610, 12 * 60], 12 * 60);
    assert!(check_alerts(&mut state));
    assert_eq!(grouped(&state), [1, 2]);
    assert!(!state.reminders.has_fired(ReminderKey {
        event_id: 3,
        on: state.today
    }));
    state.overlay = Overlay::None;
    assert!(check_alerts(&mut state));
    assert!(matches!(
        state.overlay,
        Overlay::ReminderAlert { event_id: 3, .. }
    ));
    crate::sysclock::TEST_UTC_MINUTE.with(|cell| cell.set(None));
}

#[test]
fn a_single_missed_reminder_keeps_its_own_alert() {
    let mut state = missed_state(&[600], 12 * 60);
    assert!(check_alerts(&mut state));
    assert!(matches!(
        state.overlay,
        Overlay::ReminderAlert { event_id: 1, .. }
    ));
    crate::sysclock::TEST_UTC_MINUTE.with(|cell| cell.set(None));
}

#[test]
fn dismiss_all_closes_the_grouped_notice() {
    let mut app = App::test_new().0;
    app.state = missed_state(&[600, 610], 12 * 60);
    assert!(check_alerts(&mut app.state));
    app.step(Message::DismissMissedReminders);
    assert_eq!(app.state.overlay, Overlay::None);
    crate::sysclock::TEST_UTC_MINUTE.with(|cell| cell.set(None));
}

#[test]
fn a_grouped_row_opens_its_event() {
    let mut app = App::test_new().0;
    app.state = missed_state(&[600, 610], 12 * 60);
    assert!(check_alerts(&mut app.state));
    let on = app.state.today;
    app.step(Message::OpenMissedReminder(ReminderKey { event_id: 2, on }));
    assert!(matches!(&app.state.overlay, Overlay::Editor(event) if event.id == 2));
    crate::sysclock::TEST_UTC_MINUTE.with(|cell| cell.set(None));
}

#[test]
fn the_grouped_notification_counts_and_lists_the_first_rows() {
    let on = Date::new(2026, 12, 6).unwrap();
    let missed: Vec<MissedReminder> = (1..=7)
        .map(|id| MissedReminder {
            key: ReminderKey { event_id: id, on },
            title: format!("Event {id}"),
            display_date: on,
            start_minute: id as i32 * 60,
            all_day: false,
        })
        .collect();
    let format = enzui_core::time_of_day::TimeFormat::new(enzui_core::time_of_day::HourCycle::H23);
    let notification = crate::l10n::for_locales(vec!["en-US".parse().unwrap()])
        .scope(|| crate::notify::missed_notification(&missed, on, &format));
    let plain = |text: &str| text.replace(['\u{2068}', '\u{2069}'], "");
    assert_eq!(plain(notification.title()), "7 missed reminders");
    let body = plain(notification.plain_body().unwrap());
    let body: Vec<&str> = body.lines().collect();
    assert_eq!(body.len(), 6);
    assert_eq!(body[0], "Event 1 — Today · 01:00");
    assert_eq!(body[5], "and 2 more");
    assert!(notification.id().as_str().starts_with("missed."));
    assert_eq!(notification.action_buttons().len(), 1);
    assert!(notification.default_activation().is_some());
}

#[test]
fn a_raised_reminder_formats_its_time_in_the_clock_it_is_shown_with() {
    use enzui_core::time_of_day::{HourCycle, TimeFormat};
    let when = ReminderWhen {
        display_date: Date::new(2026, 12, 6).unwrap(),
        start_minute: 13 * 60 + 5,
        all_day: false,
    };
    let text = |cycle| {
        crate::l10n::for_locales(vec!["en-US".parse().unwrap()])
            .scope(|| when.text(&TimeFormat::new(cycle)))
            .replace(['\u{2068}', '\u{2069}'], "")
    };
    assert!(text(HourCycle::H23).ends_with("13:05"));
    assert!(text(HourCycle::H12).ends_with("1:05 PM"));
}

#[test]
fn absolute_alarms_survive_backward_zone_change_and_restore_once() {
    let date = Date::new(2030, 11, 3).unwrap();
    let mut state = AppState::empty(date, 90);
    let mut event = Event::new(1, "cal.home", date);
    event.alert = Some(0);
    event.start_minute = MinuteOfDay::new(90);
    event.tz_anchor = crate::model::TzAnchor::FixedUtc {
        start_minutes: -300,
        end_minutes: -300,
    };
    state.events.push(event);
    let utc = abs_minute(date, 390);
    // The local checkpoint is later than the new wall time.
    state.reminders.last_checked = Some(abs_minute(date, 145));
    state.reminders.last_checked_utc = Some(utc - 5);
    let mut log = persistence_round_trip(&state);
    let wall = abs_minute(date, 90);
    let due = plan(&state.events, wall, utc, &log);
    assert_eq!(due.fire.len(), 1);
    log.mark_fired(due.fire[0].key);
    state.reminders = log;
    let restored = persistence_round_trip(&state);
    assert!(plan(&state.events, wall, utc, &restored).fire.is_empty());
}

fn persistence_round_trip(state: &AppState) -> ReminderLog {
    let data = serde_json::to_string(&crate::persistence::snapshot(state)).unwrap();
    crate::persistence::restore(
        state.today,
        state.now_minute,
        &serde_json::from_str(&data).unwrap(),
    )
    .reminders
}

#[test]
fn first_check_includes_this_minute_only() {
    let date = Date::from_days(1000);
    let mut event = Event::new(1, "cal.home", date);
    event.alert = Some(0);
    let now = abs_minute(date, event.start_minute.get());
    let log = ReminderLog::default();
    assert_eq!(plan([&event], now, now, &log).fire.len(), 1);
    assert!(plan([&event], now + 1, now + 1, &log).fire.is_empty());
}
