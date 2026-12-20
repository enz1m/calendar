//! Calendar's enzui-center functions, behind the `center` feature.

use enzui_agent::center::{
    AppFunction, AppFunctionRegistry, AppMetadata, CenterFailure, CenterHost, CenterOutcome,
    CenterProvision, CenterTurn, ConnectorEvent, ConsentScope, FunctionRisk, FunctionSpec,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::*;

pub(crate) const CENTER_APP_ID: &str = crate::package::APP_ID;
pub(crate) const LIST_RANGE_DAYS: i32 = 62;
pub(crate) const LIST_LIMIT: usize = 200;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CenterCall {
    ListEvents { from: String, to: String },
    CreateEvent(CreateArgs),
    GoToDate { date: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RangeArgs {
    from: String,
    to: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateArgs {
    title: String,
    date: String,
    start: String,
    end: Option<String>,
    duration_minutes: Option<i32>,
    location: Option<String>,
}

fn local_minute(value: &str) -> Option<i32> {
    use chrono::Timelike;
    let time = chrono::NaiveTime::parse_from_str(value, "%H:%M").ok()?;
    (time.format("%H:%M").to_string() == value).then(|| (time.hour() * 60 + time.minute()) as i32)
}

impl CreateArgs {
    fn interval(&self) -> Result<(i32, i32), CenterFailure> {
        let invalid = || {
            CenterFailure::new(
                "invalid_arguments",
                "Use local HH:MM for start and either a later same-day end or duration_minutes (15–1440).",
            )
        };
        let start = local_minute(&self.start).ok_or_else(invalid)?;
        let duration = match (&self.end, self.duration_minutes) {
            (Some(end), None) => local_minute(end).ok_or_else(invalid)? - start,
            (None, Some(minutes)) => minutes,
            _ => return Err(invalid()),
        };
        if !(15..=1440).contains(&duration) {
            return Err(invalid());
        }
        Ok((start, duration))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DateArgs {
    date: String,
}

use enzui_agent::center::object_schema as object;

fn date_schema() -> Value {
    json!({"type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$"})
}

pub(crate) fn registry() -> AppFunctionRegistry<CenterCall> {
    let scopes = vec![
        ConsentScope::Once,
        ConsentScope::Session,
        ConsentScope::Always,
    ];
    let list = FunctionSpec::new(
        "list_events",
        "List events",
        "Lists event occurrences on visible calendars between two dates (inclusive, \
         at most 62 days), in start order.",
        object(
            json!({"from": date_schema(), "to": date_schema()}),
            &["from", "to"],
        ),
        object(
            json!({
                "events": {"type": "array", "items": object(json!({
                    "event_id": {"type": "integer"},
                    "title": {"type": "string"},
                    "calendar": {"type": "string"},
                    "location": {"type": "string"},
                    "date": {"type": "string"},
                    "all_day": {"type": "boolean"},
                    "start_minute": {"type": "integer"},
                    "end_minute": {"type": "integer"}
                }), &["event_id", "title", "calendar", "date", "all_day", "start_minute", "end_minute"])},
                "truncated": {"type": "boolean"}
            }),
            &["events", "truncated"],
        ),
        FunctionRisk::SensitiveRead,
        vec![
            ConsentScope::Once,
            ConsentScope::Session,
            ConsentScope::Always,
        ],
    );
    let time = json!({"type": "string", "pattern": "^([01][0-9]|2[0-3]):[0-5][0-9]$"});
    let mut create_input = object(
        json!({
            "title": {"type": "string", "minLength": 1, "maxLength": 200},
            "date": date_schema(),
            "start": time,
            "end": time,
            "duration_minutes": {"type": "integer", "minimum": 15, "maximum": 1440},
            "location": {"type": "string", "maxLength": 500}
        }),
        &["title", "date", "start"],
    );
    create_input["oneOf"] = json!([{"required":["end"]},{"required":["duration_minutes"]}]);
    let create = FunctionSpec::new(
        "create_event",
        "Create an event",
        "Create an event on the default calendar. Use local 24-hour HH:MM. For 10 AM to 10:15 AM use start=\"10:00\", end=\"10:15\" or start=\"10:00\", duration_minutes=15. Give exactly one of end (later the same day) or duration_minutes (15–1440, may cross midnight).",
        create_input,
        object(json!({"event_id": {"type": "integer"}}), &["event_id"]),
        FunctionRisk::Mutating,
        scopes.clone(),
    );
    let go_to = FunctionSpec::new(
        "go_to_date",
        "Go to a date",
        "Moves the calendar view to this date.",
        object(json!({"date": date_schema()}), &["date"]),
        object(json!({"date": {"type": "string"}}), &["date"]),
        FunctionRisk::Mutating,
        scopes,
    );
    AppFunctionRegistry::from_functions(vec![
        AppFunction::typed(list, |args: RangeArgs| CenterCall::ListEvents {
            from: args.from,
            to: args.to,
        })
        .expect("list_events spec"),
        AppFunction::typed(create, CenterCall::CreateEvent).expect("create_event spec"),
        AppFunction::typed(go_to, |args: DateArgs| CenterCall::GoToDate {
            date: args.date,
        })
        .expect("go_to_date spec"),
    ])
    .expect("the calendar registry is valid")
}

pub(crate) fn metadata() -> AppMetadata {
    AppMetadata {
        id: CENTER_APP_ID.into(),
        name: "Calendar".into(),
        description: "Calendars and events".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

pub(crate) fn parse_date(text: &str) -> Result<Date, CenterFailure> {
    let invalid = || CenterFailure::new("invalid_arguments", "dates are YYYY-MM-DD");
    let mut parts = text.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    let year: i32 = year.parse().map_err(|_| invalid())?;
    let month: u32 = month.parse().map_err(|_| invalid())?;
    let day: u32 = day.parse().map_err(|_| invalid())?;
    Date::new(year, month, day).ok_or_else(invalid)
}

impl App {
    pub(crate) fn request_center(&mut self) {
        self.center_requested = true;
        self.center_after_boot();
    }

    pub(crate) fn center_after_boot(&mut self) {
        if self.center_requested
            && self.center.is_none()
            && !matches!(self.state.overlay, Overlay::Booting { .. })
        {
            self.start_center();
        }
    }

    fn start_center(&mut self) {
        let Some(provision) = CenterProvision::discover(CENTER_APP_ID) else {
            return;
        };
        match CenterHost::spawn(provision, metadata(), registry()) {
            Ok(host) => self.center = Some(host),
            Err(error) => eprintln!("enzim-calendar: center connector disabled: {error}"),
        }
    }

    pub(crate) fn center_subscription(&self) -> Subscription<Message> {
        self.center
            .as_ref()
            .map_or_else(Subscription::none, |host| {
                host.subscription(Message::Center)
            })
    }

    pub(crate) fn shutdown_center(&mut self) {
        if let Some(host) = self.center.take() {
            host.shutdown();
        }
    }

    pub(crate) fn center_event(&mut self, event: ConnectorEvent) -> Task<Message> {
        let Some(host) = self.center.as_mut() else {
            return Task::none();
        };
        // Calls are applied and answered in this turn; no call-owned work survives to cancel.
        let CenterTurn::Call(call, request) = host.receive_with_ends(event).turn else {
            return Task::none();
        };
        if matches!(self.state.overlay, Overlay::Booting { .. }) {
            host.fail(call, "unavailable", "the calendar is still starting");
            return Task::none();
        }
        let (task, outcome) = self.apply_center_call(request);
        if let Some(host) = self.center.as_mut() {
            host.answer(call, outcome);
        }
        task
    }

    fn apply_center_call(&mut self, request: CenterCall) -> (Task<Message>, CenterOutcome) {
        match request {
            CenterCall::ListEvents { from, to } => {
                (Task::none(), self.list_center_events(&from, &to))
            }
            CenterCall::CreateEvent(args) => {
                let (start_minute, duration_minutes) = match args.interval() {
                    Ok(interval) => interval,
                    Err(failure) => return (Task::none(), Err(failure)),
                };
                let CreateArgs {
                    title,
                    date,
                    location,
                    ..
                } = args;
                let date = match parse_date(&date) {
                    Ok(date) => date,
                    Err(failure) => return (Task::none(), Err(failure)),
                };
                if title.trim().is_empty() {
                    return (
                        Task::none(),
                        Err(CenterFailure::new(
                            "invalid_arguments",
                            "an event needs a title",
                        )),
                    );
                }
                let before = self.state.next_id;
                let mut tasks = vec![self.update(Message::OpenQuickAdd {
                    date,
                    minute: start_minute,
                    at: iced::Point::ORIGIN,
                })];
                let Overlay::QuickAdd(draft) = &mut self.state.overlay else {
                    return (
                        Task::batch(tasks),
                        Err(CenterFailure::new(
                            "unavailable",
                            "a new event cannot be added now",
                        )),
                    );
                };
                draft.draft.location = location.unwrap_or_default();
                tasks.push(self.update(Message::QuickAddTitle(title)));
                tasks.push(self.update(Message::QuickAddDuration(duration_minutes)));
                tasks.push(self.update(Message::QuickAddSave));
                let created = self
                    .state
                    .events
                    .iter()
                    .find(|event| event.id >= before && self.state.selected == Some(event.id));
                let outcome = created
                    .map(|event| json!({ "event_id": event.id }))
                    .ok_or_else(|| CenterFailure::new("unavailable", "the event was not saved"));
                (Task::batch(tasks), outcome)
            }
            CenterCall::GoToDate { date } => {
                let parsed = match parse_date(&date) {
                    Ok(date) => date,
                    Err(failure) => return (Task::none(), Err(failure)),
                };
                let task = self.update(Message::JumpTo(parsed));
                let outcome = if self.state.focus == parsed {
                    Ok(json!({ "date": parsed.to_string() }))
                } else {
                    Err(CenterFailure::new("unavailable", "the view did not move"))
                };
                (task, outcome)
            }
        }
    }

    fn list_center_events(&self, from: &str, to: &str) -> CenterOutcome {
        let (from, to) = (parse_date(from)?, parse_date(to)?);
        if to < from {
            return Err(CenterFailure::new(
                "invalid_arguments",
                "`to` is before `from`",
            ));
        }
        if from.days_until(to) >= LIST_RANGE_DAYS {
            return Err(CenterFailure::new(
                "invalid_arguments",
                "the range may cover at most 62 days",
            ));
        }
        let mut occurrences: Vec<(Event, &str)> = Vec::new();
        for event in &self.state.events {
            let Some(calendar) = self
                .state
                .calendars
                .iter()
                .find(|calendar| calendar.id == event.calendar_id && calendar.visible)
            else {
                continue;
            };
            for occurrence in event.occurrences_intersecting(from, to) {
                occurrences.push((occurrence, &calendar.name));
            }
        }
        occurrences.sort_by_key(|(event, _)| (event.date, event.start_minute.get(), event.id));
        let truncated = occurrences.len() > LIST_LIMIT;
        let events: Vec<Value> = occurrences
            .into_iter()
            .take(LIST_LIMIT)
            .map(|(event, calendar)| {
                json!({
                    "event_id": event.id,
                    "title": event.title,
                    "calendar": calendar,
                    "location": event.location,
                    "date": event.date.to_string(),
                    "all_day": event.all_day,
                    "start_minute": event.start_minute.get(),
                    "end_minute": event.end_minute.get(),
                })
            })
            .collect();
        Ok(json!({ "events": events, "truncated": truncated }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{FirstRun, boot_at};

    #[test]
    fn local_times_reach_the_saved_event_without_rounding() {
        let dir = crate::support::TempDir::new("calendar-center");
        let day = Date::new(2027, 1, 8).expect("valid date");
        let mut app = App::start(boot_at(&dir.state_file(), day, 0, FirstRun::Empty)).0;
        let functions = registry();
        let create = functions.descriptor("create_event").expect("registered");
        assert_eq!(
            create.input_schema["required"],
            json!(["title", "date", "start"])
        );
        for (fields, start, end, days) in [
            (json!({"start":"10:00","end":"10:15"}), 600, 615, 0),
            (json!({"start":"10:00","duration_minutes":15}), 600, 615, 0),
            (json!({"start":"23:53","duration_minutes":20}), 1433, 13, 1),
        ] {
            let mut args = json!({"title":"Review","date":day.to_string()});
            args.as_object_mut()
                .expect("object")
                .extend(fields.as_object().expect("fields").clone());
            let call =
                CenterCall::CreateEvent(serde_json::from_value(args).expect("create arguments"));
            let result = app.apply_center_call(call).1.expect("saved");
            let event = app
                .state
                .events
                .iter()
                .find(|e| result["event_id"] == e.id)
                .expect("created event");
            assert_eq!(
                (
                    event.start_minute.get(),
                    event.end_minute.get(),
                    event.end_date
                ),
                (start, end, day.add_days(days))
            );
        }
    }

    #[test]
    fn rejects_ambiguous_or_invalid_intervals() {
        for mut args in [
            json!({"start_minute":10,"duration_minutes":15}),
            json!({"start":"10:00"}),
            json!({"start":"10:00","end":"10:15","duration_minutes":15}),
            json!({"start":"10 AM","duration_minutes":15}),
            json!({"start":"24:00","duration_minutes":15}),
            json!({"start":"09:60","duration_minutes":15}),
            json!({"start":"10:00","end":"9:00"}),
            json!({"start":"10:00","end":"09:00"}),
            json!({"start":"10:00","end":"10:14"}),
            json!({"start":"10:00","duration_minutes":1441}),
        ] {
            args["title"] = json!("Review");
            args["date"] = json!("2027-01-08");
            if let Ok(args) = serde_json::from_value::<CreateArgs>(args) {
                assert!(args.interval().is_err());
            }
        }
    }
}
