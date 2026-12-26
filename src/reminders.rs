//! Reminder planning, missed-reminder catch-up, snooze deadlines, and persisted fired marks.

use enzui_core::civil_date::Date;

use crate::model::Event;
use crate::state::{AppState, Overlay};

pub(crate) const MINUTES_PER_DAY: i64 = 1440;

pub(crate) const SNOOZE_MINUTES: i64 = 5;

pub(crate) const MISSED_WINDOW_MINUTES: i64 = 24 * 60;

/// A reminder this many minutes late or more counts as missed rather than due now.
pub(crate) const LATE_MINUTES: i64 = 2;

pub(crate) const LOG_RETENTION_DAYS: i32 = 30;

/// How often a reminder is offered to a desktop that refuses its notification.
const DESKTOP_ATTEMPTS: u8 = 5;

#[must_use]
pub(crate) fn abs_minute(date: Date, minute: i32) -> i64 {
    i64::from(date.to_days()) * MINUTES_PER_DAY + i64::from(minute)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ReminderKey {
    pub event_id: u64,
    pub on: Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Snoozed {
    pub key: ReminderKey,
    pub until_utc: i64,
}

/// A reminder the desktop did not accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refused {
    key: ReminderKey,
    attempts: u8,
    retry_utc: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReminderLog {
    pub fired: Vec<ReminderKey>,
    pub snoozed: Vec<Snoozed>,
    pub last_checked: Option<i64>,
    pub last_checked_utc: Option<i64>,
    pub reconciliation_debt: Vec<Snoozed>,
    /// No window shows reminders: one has fired only once the desktop accepted its notification.
    /// Not saved, like `refused`.
    pub desktop_only: bool,
    pub refused: Vec<Refused>,
}

impl ReminderLog {
    #[must_use]
    pub(crate) fn has_fired(&self, key: ReminderKey) -> bool {
        self.fired.contains(&key)
    }

    /// The desktop accepted the reminder, or a window showed it.
    pub(crate) fn shown(&mut self, key: ReminderKey) {
        self.mark_fired(key);
        self.clear_snooze(key);
        self.refused.retain(|refused| refused.key != key);
    }

    /// The desktop refused the reminder. It stays due, and is offered again after a wait that
    /// doubles each time.
    pub(crate) fn refuse(&mut self, key: ReminderKey, now: i64, now_utc: i64) {
        let attempts = self
            .refused
            .iter()
            .find(|refused| refused.key == key)
            .map_or(1, |refused| refused.attempts.saturating_add(1));
        self.refused.retain(|refused| refused.key != key);
        self.refused.push(Refused {
            key,
            attempts,
            retry_utc: now_utc + (1 << attempts.min(DESKTOP_ATTEMPTS)) / 2,
        });
        self.last_checked.get_or_insert(now - 1);
        self.last_checked_utc.get_or_insert(now_utc - 1);
    }

    /// When a refused reminder may be offered again: `None` once every attempt was used.
    pub(crate) fn retry_utc(&self, key: ReminderKey) -> Option<Option<i64>> {
        let refused = self.refused.iter().find(|refused| refused.key == key)?;
        Some((refused.attempts < DESKTOP_ATTEMPTS).then_some(refused.retry_utc))
    }

    fn waits_after_refusal(&self, key: ReminderKey, now_utc: i64) -> bool {
        self.retry_utc(key)
            .is_some_and(|retry| retry.is_none_or(|retry| retry > now_utc))
    }

    pub(crate) fn mark_fired(&mut self, key: ReminderKey) {
        if !self.has_fired(key) {
            self.fired.push(key);
        }
    }

    pub(crate) fn snooze(&mut self, key: ReminderKey, until_utc: i64) {
        self.clear_snooze(key);
        self.snoozed.push(Snoozed { key, until_utc });
    }

    pub(crate) fn clear_snooze(&mut self, key: ReminderKey) {
        self.snoozed.retain(|s| s.key != key);
    }

    pub(crate) fn remap_occurrence(&mut self, event_id: u64, from: Date, to: Date) {
        if from == to {
            return;
        }
        for key in &mut self.fired {
            if key.event_id == event_id && key.on == from {
                key.on = to;
            }
        }
        for snoozed in &mut self.snoozed {
            if snoozed.key.event_id == event_id && snoozed.key.on == from {
                // Rekey only the occurrence date; a snooze's UTC deadline is invariant.
                snoozed.key.on = to;
            }
        }
    }

    #[must_use]
    pub(crate) fn snoozed_until(&self, key: ReminderKey) -> Option<i64> {
        self.snoozed
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.until_utc)
    }

    pub(crate) fn prune(&mut self, today: Date, live_event_ids: &[u64]) {
        let horizon = today.add_days(-LOG_RETENTION_DAYS);
        self.fired.retain(|k| k.on >= horizon);
        self.snoozed
            .retain(|s| s.key.on >= horizon && live_event_ids.contains(&s.key.event_id));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Due {
    pub key: ReminderKey,
    pub display_date: Date,
    pub title: String,
    pub start_minute: i32,
    pub all_day: bool,
    pub at: i64,
    pub from_snooze: bool,
}

/// One row of the grouped missed-reminders notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissedReminder {
    pub key: ReminderKey,
    pub title: String,
    pub display_date: Date,
    pub start_minute: i32,
    pub all_day: bool,
}

impl From<&Due> for MissedReminder {
    fn from(due: &Due) -> Self {
        Self {
            key: due.key,
            title: due.title.clone(),
            display_date: due.display_date,
            start_minute: due.start_minute,
            all_day: due.all_day,
        }
    }
}

impl MissedReminder {
    /// When the reminder was for, formatted when shown so it follows the current clock setting.
    #[must_use]
    pub(crate) fn when(&self, today: Date, fmt: &enzui_core::time_of_day::TimeFormat) -> String {
        let day = match today.to_days() - self.display_date.to_days() {
            0 => crate::l10n::tr("Today"),
            1 => crate::l10n::tr("Yesterday"),
            _ => crate::model::date_label(self.display_date),
        };
        if self.all_day {
            format!("{day} · {}", crate::l10n::tr("All day"))
        } else {
            format!(
                "{day} · {}",
                crate::model::MinuteOfDay::new(self.start_minute).format(fmt)
            )
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub fire: Vec<Due>,
}

#[must_use]
pub(crate) fn floor_of(now: i64, log: &ReminderLog) -> i64 {
    log.last_checked
        .unwrap_or(now - 1)
        .clamp(now - MISSED_WINDOW_MINUTES, now)
}

// Project the elapsed interval into the current local clock. A wall-clock
// checkpoint alone can skip the second hour of a fold or replay a flight.
pub(crate) fn event_floor(event: &Event, now: i64, now_utc: i64, log: &ReminderLog) -> i64 {
    if (event.series_zone.is_some() || event.tz_anchor.is_anchored())
        && let Some(previous) = log.last_checked_utc
    {
        return now
            - now_utc
                .saturating_sub(previous)
                .clamp(0, MISSED_WINDOW_MINUTES);
    }
    floor_of(now, log)
}

#[must_use]
pub(crate) fn plan<'a>(
    events: impl IntoIterator<Item = &'a Event>,
    now: i64,
    now_utc: i64,
    log: &ReminderLog,
) -> Plan {
    let offset_now = now - now_utc;
    let mut eligible: Vec<Due> = Vec::new();

    for event in events {
        // the phone's calendars remind through the phone
        if crate::phone_calendars::is_phone(&event.calendar_id) {
            continue;
        }
        let Some(alert) = event.alert else {
            continue;
        };
        let floor = event_floor(event, now, now_utc, log);
        let lead = i64::from(alert);
        let start_minute = if event.all_day {
            0
        } else {
            event.start_minute.get()
        };
        // An alert in (floor, now] comes from a start in (floor + lead, now + lead].
        let zone_range = if event.series_zone.is_some() || event.tz_anchor.is_anchored() {
            2
        } else {
            0
        };
        let first_day = (floor + lead).div_euclid(MINUTES_PER_DAY) - zone_range;
        let last_day = (now + lead).div_euclid(MINUTES_PER_DAY) + zone_range;
        for day in first_day..=last_day {
            let Ok(day) = i32::try_from(day) else {
                continue;
            };
            let date = Date::from_days(day);
            if !event.occurs_on(date) {
                continue;
            }
            // Around a local fold, compare zoned alarms by their UTC instant.
            let at = if zone_range != 0 {
                let Some(utc) = occurrence_utc_minute(event, date) else {
                    continue;
                };
                utc + offset_now
            } else {
                abs_minute(date, start_minute) - lead
            };
            if at <= floor || at > now {
                continue;
            }
            let key = ReminderKey {
                event_id: event.id,
                on: date,
            };
            if log.has_fired(key) {
                continue;
            }
            let occurrence = event.occurrence_on(date);
            eligible.push(Due {
                key,
                display_date: occurrence.date,
                title: event.title.clone(),
                start_minute: occurrence.start_minute.get(),
                all_day: event.all_day,
                at,
                from_snooze: false,
            });
        }

        // Snooze can fire despite its fired mark, but only while its occurrence still exists.
        for snoozed in &log.snoozed {
            if snoozed.key.event_id != event.id {
                continue;
            }
            if !event.occurs_on(snoozed.key.on) {
                continue;
            }
            // Local projections order reminders; UTC deadlines determine when snoozes are due.
            if snoozed.until_utc < now_utc.saturating_sub(MISSED_WINDOW_MINUTES)
                || snoozed.until_utc > now_utc
            {
                continue;
            }
            let occurrence = event.occurrence_on(snoozed.key.on);
            eligible.push(Due {
                key: snoozed.key,
                display_date: occurrence.date,
                title: event.title.clone(),
                start_minute: occurrence.start_minute.get(),
                all_day: event.all_day,
                at: snoozed.until_utc + offset_now,
                from_snooze: true,
            });
        }
    }

    eligible.sort_by(|a, b| a.at.cmp(&b.at).then(a.key.cmp(&b.key)));
    eligible.dedup_by(|a, b| a.key == b.key && a.at == b.at);

    // Every missed reminder stays queued until it is shown; none is marked fired unseen.
    Plan { fire: eligible }
}

pub(crate) fn occurrence_utc_minute(event: &Event, on: Date) -> Option<i64> {
    let lead = i64::from(event.alert?);
    if event.series_zone.is_some() {
        return Some(event.source_start_utc(on)? - lead);
    }
    let wall = abs_minute(on, event.start_minute.get()) - lead;
    if let Some((start_offset, _)) = event.tz_anchor.offsets() {
        return Some(wall - i64::from(start_offset));
    }
    match crate::sysclock::local_minute_to_utc(wall) {
        crate::sysclock::LocalInstant::Utc(utc) | crate::sysclock::LocalInstant::Ambiguous(utc) => {
            Some(utc)
        }
        crate::sysclock::LocalInstant::Unresolvable => None,
    }
}

pub(crate) enum Claim {
    Applied,
    Pending,
    Stale,
}

pub(crate) fn apply_claimed(state: &mut AppState, key: ReminderKey) -> Claim {
    let snoozed_until = state.reminders.snoozed_until(key);
    if (state.reminders.has_fired(key) && snoozed_until.is_none())
        || !matches!(state.overlay, Overlay::None)
    {
        return Claim::Stale;
    }
    let Some(event) = state
        .event(key.event_id)
        .filter(|event| event.alert.is_some() && event.occurs_on(key.on) && state.is_visible(event))
        .cloned()
    else {
        return Claim::Stale;
    };
    let Some(due_at) = snoozed_until.or_else(|| occurrence_utc_minute(&event, key.on)) else {
        return Claim::Pending;
    };
    let now_utc = crate::sysclock::utc_minute_now();
    if due_at > now_utc {
        return Claim::Pending;
    }
    if due_at < now_utc.saturating_sub(MISSED_WINDOW_MINUTES) {
        return Claim::Stale;
    }
    let occurrence = event.occurrence_on(key.on);
    let due = Due {
        key,
        display_date: occurrence.date,
        title: event.title.clone(),
        start_minute: occurrence.start_minute.get(),
        all_day: event.all_day,
        at: due_at,
        from_snooze: snoozed_until.is_some(),
    };
    state.overlay = Overlay::ReminderAlert {
        event_id: key.event_id,
        on: key.on,
        title: event.title,
        when: ReminderWhen::from(&due),
    };
    if !state.reminders.desktop_only {
        mark_shown(state);
    }
    Claim::Applied
}

pub(crate) fn check_alerts(state: &mut AppState) -> bool {
    let now = abs_minute(state.today, state.now_minute);
    let live_ids: Vec<u64> = state.events.iter().map(|e| e.id).collect();
    state.reminders.prune(state.today, &live_ids);

    if !matches!(state.overlay, Overlay::None) {
        return false;
    }

    // Hidden calendars do not interrupt with reminders.
    let visible: Vec<&Event> = state
        .events
        .iter()
        .filter(|e| state.is_visible(e))
        .collect();
    let now_utc = crate::sysclock::utc_minute_now();
    let mut plan = plan(visible, now, now_utc, &state.reminders);
    let due = plan.fire.len();
    if state.reminders.desktop_only {
        plan.fire
            .retain(|due| !state.reminders.waits_after_refusal(due.key, now_utc));
    }
    let refused_remain = plan.fire.len() < due;

    // Two or more late reminders become one notice instead of a dialog each; a reminder due now
    // still alerts on its own, with Snooze.
    let late: Vec<&Due> = plan
        .fire
        .iter()
        .filter(|due| due.at <= now - LATE_MINUTES)
        .collect();
    if late.len() >= 2 {
        let missed: Vec<MissedReminder> = late.into_iter().map(MissedReminder::from).collect();
        state.overlay = Overlay::MissedReminders(missed);
        if !state.reminders.desktop_only {
            mark_shown(state);
        }
        return true;
    }
    let Some(due) = plan.fire.first().cloned() else {
        // A later floor would drop the reminders still to be shown.
        if !refused_remain {
            state.reminders.last_checked = Some(now);
            state.reminders.last_checked_utc = Some(now_utc);
        }
        return false;
    };
    state.overlay = Overlay::ReminderAlert {
        event_id: due.key.event_id,
        on: due.key.on,
        title: due.title.clone(),
        when: ReminderWhen::from(&due),
    };
    // A raised alert holds the catch-up floor until the queue drains; its durable fired mark
    // prevents repetition.
    if !state.reminders.desktop_only {
        mark_shown(state);
    }
    true
}

/// The due reminders that something open in the window keeps from being shown there.
pub(crate) fn due_behind_overlay(state: &AppState) -> Vec<Due> {
    if state.reminders.desktop_only
        || matches!(state.overlay, Overlay::None | Overlay::Booting { .. })
    {
        return Vec::new();
    }
    let now = abs_minute(state.today, state.now_minute);
    let now_utc = crate::sysclock::utc_minute_now();
    let visible = state.events.iter().filter(|event| state.is_visible(event));
    let mut due = plan(visible, now, now_utc, &state.reminders).fire;
    due.retain(|due| !state.reminders.waits_after_refusal(due.key, now_utc));
    due
}

/// The reminders in the open alert or missed-reminders notice.
pub(crate) fn raised(overlay: &Overlay) -> Vec<ReminderKey> {
    match overlay {
        Overlay::ReminderAlert { event_id, on, .. } => vec![ReminderKey {
            event_id: *event_id,
            on: *on,
        }],
        Overlay::MissedReminders(missed) => missed.iter().map(|item| item.key).collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn mark_shown(state: &mut AppState) {
    for key in raised(&state.overlay) {
        state.reminders.shown(key);
    }
}

#[must_use]
/// When a raised reminder is for, formatted when shown so it follows the current clock setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReminderWhen {
    pub display_date: Date,
    pub start_minute: i32,
    pub all_day: bool,
}

impl ReminderWhen {
    #[must_use]
    pub(crate) fn text(self, fmt: &enzui_core::time_of_day::TimeFormat) -> String {
        let date = crate::model::date_label(self.display_date);
        if self.all_day {
            format!("{date} · {}", crate::l10n::tr("All day"))
        } else {
            format!(
                "{date} · {}",
                crate::model::MinuteOfDay::new(self.start_minute).format(fmt)
            )
        }
    }
}

impl From<&Due> for ReminderWhen {
    fn from(due: &Due) -> Self {
        Self {
            display_date: due.display_date,
            start_minute: due.start_minute,
            all_day: due.all_day,
        }
    }
}

pub(crate) fn snooze(state: &mut AppState, key: ReminderKey) {
    // Snooze records a UTC instant so changing the system zone cannot reinterpret its deadline.
    let until_utc = crate::sysclock::utc_minute_now() + SNOOZE_MINUTES;
    state.reminders.snooze(key, until_utc);
    close_alert(state, key);
}

pub(crate) fn dismiss(state: &mut AppState, key: ReminderKey) {
    state.reminders.clear_snooze(key);
    state.reminders.mark_fired(key);
    close_alert(state, key);
}

/// Closes the alert of this reminder. A notification button can answer one while something else
/// is open.
fn close_alert(state: &mut AppState, key: ReminderKey) {
    if matches!(state.overlay, Overlay::ReminderAlert { .. }) && raised(&state.overlay) == [key] {
        state.overlay = Overlay::None;
    }
}

#[cfg(test)]
mod tests;
