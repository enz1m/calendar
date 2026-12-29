//! Editable time drafts for event editors and quick-add popovers.

use enzui_core::schedule::format_duration;
use enzui_core::time_of_day::{TimeFormat, TimeOfDay};
use enzui_widgets::time_field::TimeFieldEvent;

use crate::model::{Event, MINUTES_PER_DAY, MinuteOfDay};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TimeDrafts {
    pub format: Option<TimeFormat>,
    pub start: String,
    pub end: String,
    pub start_error: Option<String>,
    pub end_error: Option<String>,
}

impl TimeDrafts {
    #[must_use]
    pub(crate) fn seeded(event: &Event, fmt: &TimeFormat) -> Self {
        Self {
            format: Some(fmt.clone()),
            start: event.start_minute.format(fmt),
            end: work_hour_text(event.end_minute.get(), fmt),
            start_error: None,
            end_error: None,
        }
    }

    pub(crate) fn reseed(&mut self, event: &Event, fmt: &TimeFormat) {
        if self.start_error.is_none() {
            self.start = event.start_minute.format(fmt);
        }
        if self.end_error.is_none() {
            self.end = work_hour_text(event.end_minute.get(), fmt);
        }
    }

    pub(crate) fn valid_range(&self, event: &Event) -> bool {
        event.has_valid_range()
            && (event.all_day || (self.start_error.is_none() && self.end_error.is_none()))
    }
}

#[must_use]
pub(crate) fn refusal_hint(fmt: &TimeFormat) -> String {
    crate::l10n::format(
        "Enter a time like {}",
        &[(
            "arg0",
            fmt.format(TimeOfDay::hm(14, 5).expect("14:05 is a time"))
                .into(),
        )],
    )
}

// Time-field commits discard seconds because event times have minute precision.
fn minute_of(time: TimeOfDay) -> MinuteOfDay {
    let hour = i32::try_from(time.hour()).unwrap_or(0);
    let minute = i32::try_from(time.minute()).unwrap_or(0);
    MinuteOfDay::hm(hour, minute)
}

pub(crate) fn apply_start(
    event: &mut Event,
    drafts: &mut TimeDrafts,
    fmt: &TimeFormat,
    outcome: TimeFieldEvent,
) {
    match outcome {
        TimeFieldEvent::Drafted(text) => {
            drafts.start_error = fmt.parse(&text).err().map(|_| refusal_hint(fmt));
            drafts.start = text;
        }
        TimeFieldEvent::Committed(time) => {
            let duration = event.duration_minutes();
            event.start_minute = minute_of(time);
            event.set_duration_minutes(duration);
            drafts.start_error = None;
            drafts.reseed(event, fmt);
        }
        TimeFieldEvent::Refused(_) => drafts.start_error = Some(refusal_hint(fmt)),
    }
}

pub(crate) fn apply_end(
    event: &mut Event,
    drafts: &mut TimeDrafts,
    fmt: &TimeFormat,
    outcome: TimeFieldEvent,
) {
    match outcome {
        TimeFieldEvent::Drafted(text) => {
            drafts.end_error = fmt.parse(&text).err().map(|_| refusal_hint(fmt));
            drafts.end = text;
        }
        TimeFieldEvent::Committed(time) => {
            event.end_minute = minute_of(time);
            if event.end_date == event.date
                && event.end_minute.get() == 0
                && event.start_minute.get() > 0
            {
                event.end_minute = MinuteOfDay::new(MINUTES_PER_DAY);
            }
            drafts.end_error = None;
            drafts.reseed(event, fmt);
        }
        TimeFieldEvent::Refused(_) => drafts.end_error = Some(refusal_hint(fmt)),
    }
}

// Display the end-of-day bound as midnight instead of clamping it to 23:59.
#[must_use]
pub(crate) fn work_hour_text(minute: i32, fmt: &TimeFormat) -> String {
    if minute >= MINUTES_PER_DAY {
        fmt.format(TimeOfDay::MIDNIGHT)
    } else {
        MinuteOfDay::new(minute).format(fmt)
    }
}

// Midnight denotes 24:00 for an end bound and 00:00 for a start bound.
#[must_use]
pub(crate) fn parse_work_hour(text: &str, fmt: &TimeFormat, end: bool) -> Option<i32> {
    let minute = minute_of(fmt.parse(text).ok()?).get();
    Some(if end && minute == 0 {
        MINUTES_PER_DAY
    } else {
        minute
    })
}

#[must_use]
pub(crate) fn duration_label(event: &Event) -> String {
    format_duration(event.duration_minutes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, Message, Overlay};

    #[test]
    fn committing_start_preserves_an_invalid_end_and_blocks_save() {
        for (existing, details, text) in [
            (false, false, "99:99"),
            (false, true, "25:70"),
            (true, true, "99:99"),
        ] {
            let mut app = App::test_new().0;
            if existing {
                app.step(Message::OpenEditor(app.state.events[0].id));
            } else {
                app.step(Message::NewEvent);
                if details {
                    app.step(Message::EditorShowDetails);
                }
            }
            app.step(Message::EditEndTime(TimeFieldEvent::Drafted(text.into())));
            app.step(Message::EditStartTime(TimeFieldEvent::Committed(
                TimeOfDay::hm(4, 0).unwrap(),
            )));
            app.step(Message::SaveEvent);
            assert!(matches!(app.state.overlay, Overlay::Editor(_)));
            assert_eq!(app.state.time_drafts.end, text);
            assert!(app.state.time_drafts.end_error.is_some());
            app.step(Message::EditEndTime(TimeFieldEvent::Committed(
                TimeOfDay::hm(5, 0).unwrap(),
            )));
            assert!(app.state.time_drafts.end_error.is_none());
        }
    }
}
