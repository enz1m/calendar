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
