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

#[test]
fn a_reminder_the_desktop_refuses_stays_due_until_it_is_shown() {
    let state = &mut app().state;
    let date = state.today;
    let key = ReminderKey {
        event_id: 1,
        on: date,
    };
    state.reminders.desktop_only = true;
    state.now_minute = 585;
    assert!(check_alerts(state));
    assert!(!state.reminders.has_fired(key));

    let now_utc = crate::sysclock::utc_minute_now();
    for wait in [1, 2, 4, 8] {
        state.reminders.refuse(key, abs_minute(date, 585), now_utc);
        assert_eq!(state.reminders.retry_utc(key), Some(Some(now_utc + wait)));
    }
    state.reminders.refuse(key, abs_minute(date, 585), now_utc);
    assert_eq!(state.reminders.retry_utc(key), Some(None));
    state.overlay = Overlay::None;
    state.now_minute = 660;
    assert!(!check_alerts(state));

    state.reminders.desktop_only = false;
    assert!(check_alerts(state));
    assert_eq!(raised(&state.overlay), [key]);
    assert!(state.reminders.has_fired(key));
}
