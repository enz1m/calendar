//! Windowless reminder residency and wake-up planning.

use super::*;
use crate::model::{Event, MinuteOfDay, Recurrence};
use crate::reminders::{ReminderKey, abs_minute};
use crate::state::{AppState, Overlay};
use enzui_core::civil_date::Date;

fn day() -> Date {
    Date::new(2026, 6, 10).unwrap()
}

fn utc_of(date: Date, minute: i32) -> i64 {
    match crate::sysclock::local_minute_to_utc(abs_minute(date, minute)) {
        crate::sysclock::LocalInstant::Utc(utc) | crate::sysclock::LocalInstant::Ambiguous(utc) => {
            utc
        }
        crate::sysclock::LocalInstant::Unresolvable => panic!("fixture time exists"),
    }
}

fn instant(utc_minute: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(utc_minute).unwrap() * 60)
}

fn weekly_state(now: i32) -> AppState {
    let mut state = AppState::empty(day(), now);
    state.events.push(Event {
        title: "Standup".into(),
        start_minute: MinuteOfDay::hm(10, 0),
        end_minute: MinuteOfDay::hm(10, 30),
        alert: Some(15),
        recurrence: Recurrence::Weekly,
        ..Event::new(1, "cal.home", day())
    });
    state.reminders.last_checked = Some(abs_minute(day(), now));
    crate::sysclock::TEST_UTC_MINUTE.set(Some(utc_of(day(), now)));
    state
}

fn next(state: &AppState) -> Option<SystemTime> {
    crate::reminder_activation::desired(state)
        .unwrap()
        .map(|desired| desired.instant())
}

#[test]
fn the_next_wake_is_the_earliest_unfired_reminder_of_a_series() {
    let mut state = weekly_state(9 * 60 + 30);
    assert_eq!(next(&state), Some(instant(utc_of(day(), 9 * 60 + 45))));
    assert!(reminder_due_later(&state));

    state.reminders.mark_fired(ReminderKey {
        event_id: 1,
        on: day(),
    });
    assert_eq!(
        next(&state),
        Some(instant(utc_of(day().add_days(7), 9 * 60 + 45))),
        "a fired occurrence is not delivered again; the series continues"
    );
}

#[test]
fn a_snooze_due_before_the_next_occurrence_wakes_first() {
    let mut state = weekly_state(9 * 60 + 50);
    let key = ReminderKey {
        event_id: 1,
        on: day(),
    };
    state.reminders.mark_fired(key);
    let snooze_utc = utc_of(day(), 9 * 60 + 55);
    state.reminders.snooze(key, snooze_utc);
    assert_eq!(next(&state), Some(instant(snooze_utc)));
}

#[test]
fn a_worker_leaves_when_no_reminder_remains() {
    let mut state = weekly_state(9 * 60 + 30);
    state.events[0].recurrence = Recurrence::None;
    state.reminders.mark_fired(ReminderKey {
        event_id: 1,
        on: day(),
    });
    assert!(!reminder_due_later(&state));

    let mut hidden = weekly_state(9 * 60 + 30);
    for calendar in &mut hidden.calendars {
        calendar.visible = false;
    }
    assert!(
        !reminder_due_later(&hidden),
        "hidden calendars never interrupt"
    );
}

#[test]
fn a_windowless_delivery_releases_the_dialog_and_raises_the_next_reminder() {
    let (mut app, _) = App::test_new();
    app.state = weekly_state(10 * 60 + 5);
    app.state.reminders.last_checked = Some(abs_minute(day(), 9 * 60));
    app.state.events.push(Event {
        title: "Review".into(),
        start_minute: MinuteOfDay::hm(10, 5),
        alert: Some(0),
        ..Event::new(2, "cal.home", day())
    });
    let tasks = Arc::new(TaskHost::spawn().unwrap());
    app.agent = AgentProcess::windowless(None, tasks);
    assert!(crate::reminders::check_alerts(&mut app.state));
    assert!(matches!(
        app.state.overlay,
        Overlay::ReminderAlert { event_id: 1, .. }
    ));

    let _ = app.release_windowless_reminder();
    assert!(
        matches!(
            app.state.overlay,
            Overlay::ReminderAlert { event_id: 2, .. }
        ),
        "the delivered reminder no longer blocks the next one: {:?}",
        app.state.overlay
    );
    assert!(app.state.reminders.has_fired(ReminderKey {
        event_id: 1,
        on: day(),
    }));

    let _ = app.release_windowless_reminder();
    assert_eq!(app.state.overlay, Overlay::None);
    assert!(!crate::reminders::check_alerts(&mut app.state));
}

#[test]
fn a_windowless_reminder_waits_for_its_notification_before_release() {
    let (mut app, _) = App::test_new();
    app.state = weekly_state(10 * 60 + 5);
    app.state.reminders.last_checked = Some(abs_minute(day(), 9 * 60));
    let tasks = Arc::new(TaskHost::spawn().unwrap());
    app.agent = AgentProcess::windowless(None, tasks);
    assert!(crate::reminders::check_alerts(&mut app.state));
    app.announce_after_settings = true;
    let _ = app.release_windowless_reminder();
    assert!(
        matches!(app.state.overlay, Overlay::ReminderAlert { .. }),
        "the reminder is kept until its notification is posted"
    );
}

#[test]
fn a_window_keeps_its_reminder_dialog() {
    let (mut app, _) = App::test_new();
    app.state = weekly_state(9 * 60 + 46);
    app.state.reminders.last_checked = Some(abs_minute(day(), 9 * 60 + 44));
    assert!(crate::reminders::check_alerts(&mut app.state));
    let _ = app.release_windowless_reminder();
    assert!(matches!(app.state.overlay, Overlay::ReminderAlert { .. }));
}
