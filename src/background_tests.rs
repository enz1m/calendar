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
