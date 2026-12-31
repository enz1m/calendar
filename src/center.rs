//! Calendar's enzui-center functions, behind the `center` feature.

use enzui_agent::center::{
    AppFunction, AppFunctionRegistry, AppMetadata, CenterFailure, CenterHost, CenterOutcome,
    CenterProvision, CenterTurn, ConnectorEvent, ConsentScope, FunctionRisk, FunctionSpec, LOADING,
    Subject, SubjectLabel,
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
    UpdateEvent(UpdateArgs),
    DeleteEvent(DeleteArgs),
    GoToDate { date: String },
    Describe(Box<CenterCall>),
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

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateArgs {
    event_id: Option<u64>,
    match_title: Option<String>,
    match_date: Option<String>,
    title: Option<String>,
    date: Option<String>,
    start: Option<String>,
    end: Option<String>,
    duration_minutes: Option<i32>,
    location: Option<String>,
    which: Option<Which>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeleteArgs {
    event_id: Option<u64>,
    match_title: Option<String>,
    match_date: Option<String>,
    which: Option<Which>,
}

/// Has to be said for a recurring event. The person reads these words in the question.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
enum Which {
    #[serde(rename = "all repeats")]
    AllRepeats,
}

const ALL_REPEATS: &str = "all repeats";
const CHANGE_REPEATS: &str = "Send which=\"all repeats\" to change the whole series. One day can only be changed in Calendar.";
const DELETE_REPEATS: &str = "Send either match_date with a day it takes place, to remove only that day, or which=\"all repeats\" to remove the whole series.";

/// Says that an event repeats, short enough to be passed on whole.
fn repeats(title: &str, ways: &str) -> CenterFailure {
    let title: String = title.chars().take(60).collect();
    CenterFailure::new("ambiguous", format!("\"{title}\" repeats. {ways}"))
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
                "Use local HH:MM for start and optionally either a later same-day end or duration_minutes (15–1440; defaults to 60).",
            )
        };
        let start = local_minute(&self.start).ok_or_else(invalid)?;
        let duration = match (&self.end, self.duration_minutes) {
            (Some(end), None) => local_minute(end).ok_or_else(invalid)? - start,
            (None, Some(minutes)) => minutes,
            (None, None) => 60,
            (Some(_), Some(_)) => return Err(invalid()),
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
                    "end_date": date_schema(),
                    "repeats": {"type": "boolean"},
                    "all_day": {"type": "boolean"},
                    "start_minute": {"type": "integer"},
                    "end_minute": {"type": "integer"}
                }), &["event_id", "title", "calendar", "date", "end_date", "all_day", "start_minute", "end_minute"])},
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
    let create_input = object(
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
    let create = FunctionSpec::new(
        "create_event",
        "Create an event",
        "Create an event on the default calendar. Use local 24-hour HH:MM for start. Optional end (same-day HH:MM) or duration_minutes (15–1440; defaults to 60 if omitted).",
        create_input,
        object(json!({"event_id": {"type": "integer"}}), &["event_id"]),
        FunctionRisk::Mutating,
        scopes.clone(),
    );
    let update = FunctionSpec::new(
        "update_event",
        "Update an event",
        "Update a calendar event by event_id or match_title+match_date (rename, move, time, location). A repeating event needs which=\"all repeats\".",
        object(
            json!({
                "event_id": {"type": "integer", "minimum": 1},
                "match_title": {"type": "string", "minLength": 1, "maxLength": 200},
                "match_date": date_schema(),
                "title": {"type": "string", "minLength": 1, "maxLength": 200},
                "date": date_schema(),
                "start": time,
                "end": time,
                "duration_minutes": {"type": "integer", "minimum": 15, "maximum": 1440},
                "location": {"type": "string", "maxLength": 500},
                "which": {"type": "string", "enum": [ALL_REPEATS]}
            }),
            &[],
        ),
        object(
            json!({
                "event_id": {"type": "integer"},
                "title": {"type": "string"},
                "date": {"type": "string"},
                "start_minute": {"type": "integer"},
                "end_minute": {"type": "integer"},
                "location": {"type": "string"}
            }),
            &[
                "event_id",
                "title",
                "date",
                "start_minute",
                "end_minute",
                "location",
            ],
        ),
        FunctionRisk::Mutating,
        scopes.clone(),
    );
    let delete = FunctionSpec::new(
        "delete_event",
        "Delete an event",
        "Delete a calendar event by event_id or match_title+match_date. For a repeating event, match_date removes that day.",
        object(
            json!({
                "event_id": {"type": "integer", "minimum": 1},
                "match_title": {"type": "string", "minLength": 1, "maxLength": 200},
                "match_date": date_schema(),
                "which": {"type": "string", "enum": [ALL_REPEATS]}
            }),
            &[],
        ),
        object(
            json!({
                "deleted_event_id": {"type": "integer"},
                "title": {"type": "string"},
                "date": {"type": "string"},
                "which": {"type": "string"}
            }),
            &["deleted_event_id", "title", "date"],
        ),
        FunctionRisk::Destructive,
        vec![ConsentScope::Once],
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
    let mut registry = AppFunctionRegistry::from_functions(vec![
        AppFunction::typed(list, |args: RangeArgs| CenterCall::ListEvents {
            from: args.from,
            to: args.to,
        })
        .expect("list_events spec"),
        AppFunction::typed(create, CenterCall::CreateEvent).expect("create_event spec"),
        AppFunction::typed(update, CenterCall::UpdateEvent).expect("update_event spec"),
        AppFunction::typed(delete, CenterCall::DeleteEvent).expect("delete_event spec"),
        AppFunction::typed(go_to, |args: DateArgs| CenterCall::GoToDate {
            date: args.date,
        })
        .expect("go_to_date spec"),
    ])
    .expect("the calendar registry is valid");
    registry
        .describe_subjects(&["update_event", "delete_event"], CenterCall::Describe)
        .expect("approval subjects");
    registry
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

/// What an update sets apart from the title and location.
struct Change {
    date: Date,
    time: Option<(i32, i32)>,
}

impl Change {
    fn apply(&self, args: &UpdateArgs, existing: &Event, draft: &mut Event) {
        if let Some(title) = &args.title {
            draft.title.clone_from(title);
        }
        if let Some(location) = &args.location {
            draft.location.clone_from(location);
        }
        draft.date = self.date;
        if let Some((start, duration)) = self.time {
            draft.all_day = false;
            draft.start_minute = MinuteOfDay::new(start);
            draft.set_duration_minutes(duration);
        } else {
            draft.end_date = self.date.add_days(existing.span_days());
        }
    }
}

/// The first day of a series kept in another time zone, whose stored times are
/// not the ones the person sees.
fn first_day(event: &Event) -> Option<Date> {
    event.series_zone.as_ref()?;
    event.next_occurrence(event.date)
}

fn when(event: &Event, format: &enzui_core::time_of_day::TimeFormat) -> String {
    let day = model::full_date_label(event.date);
    let time = event.time_label(format);
    if event.end_date == event.date {
        format!("{day} · {time}")
    } else {
        format!(
            "{day} · {time} · until {}",
            model::full_date_label(event.end_date)
        )
    }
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
            host.fail(call, LOADING, "the calendar is still starting; try again");
            return Task::none();
        }
        let (task, outcome) = match call.confirm(|| self.subject(&request)) {
            Ok(()) => self.apply_center_call(request),
            Err(failure) => (Task::none(), Err(failure)),
        };
        if let Some(host) = self.center.as_mut() {
            host.answer(call, outcome);
        }
        task
    }

    fn subject(&self, request: &CenterCall) -> Result<Subject, CenterFailure> {
        let format = self.state.time_format();
        let named = |event: &Event| {
            let subject = Subject::new(format!("{event:?}")).title(
                SubjectLabel::Event,
                &event.title,
                "No title",
            );
            let calendars = &self.state.calendars;
            match calendars.iter().find(|c| c.id == event.calendar_id) {
                Some(calendar) => subject.quote(SubjectLabel::Calendar, &calendar.name),
                None => subject,
            }
        };
        let series = "All repeats, the whole series";
        match request {
            CenterCall::DeleteEvent(args) => {
                let (event, day) = self.delete_target(args)?;
                let shown = match day.or_else(|| first_day(&event)) {
                    Some(day) => event.occurrence_on(day),
                    None => event.clone(),
                };
                let subject = named(&event).row(SubjectLabel::When, when(&shown, &format));
                Ok(match (day, event.recurrence) {
                    (Some(_), _) => {
                        subject.row(SubjectLabel::Scope, "This day only. The other repeats stay")
                    }
                    (None, model::Recurrence::None) => subject,
                    (None, _) => subject.row(SubjectLabel::Scope, series),
                })
            }
            CenterCall::UpdateEvent(args) => {
                let (event, shown, change) = self.update_target(args)?;
                let mut after = shown.clone();
                change.apply(args, &shown, &mut after);
                let mut subject = named(&event);
                let times = (when(&shown, &format), when(&after, &format));
                if times.0 == times.1 {
                    subject = subject.row(SubjectLabel::When, times.0.clone());
                }
                if event.recurrence != model::Recurrence::None {
                    subject = subject.row(SubjectLabel::Scope, series);
                }
                if after.title != event.title {
                    subject = subject.quote(SubjectLabel::NewTitle, after.title);
                }
                if times.0 != times.1 {
                    subject = subject
                        .row(SubjectLabel::TimeNow, times.0)
                        .row(SubjectLabel::TimeAfter, times.1);
                }
                if after.location != event.location {
                    subject = subject
                        .title(SubjectLabel::PlaceNow, &event.location, "No place")
                        .title(SubjectLabel::PlaceAfter, &after.location, "No place");
                }
                Ok(subject)
            }
            _ => Err(CenterFailure::new("not_found", "no such item")),
        }
    }

    fn apply_center_call(&mut self, request: CenterCall) -> (Task<Message>, CenterOutcome) {
        // These changes go through the same form and dialogs that the person has open.
        if matches!(
            request,
            CenterCall::CreateEvent(_) | CenterCall::UpdateEvent(_) | CenterCall::DeleteEvent(_)
        ) && matches!(
            self.state.overlay,
            Overlay::Editor(_)
                | Overlay::QuickAdd(_)
                | Overlay::RetireRecurrenceConfirm(_)
                | Overlay::RecurrencePrompt(_)
        ) {
            return (
                Task::none(),
                Err(CenterFailure::new(
                    "busy",
                    "an event editor or confirmation dialog is currently open in Calendar",
                )),
            );
        }
        match request {
            CenterCall::Describe(call) => (
                Task::none(),
                self.subject(&call).map(|subject| subject.answer()),
            ),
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
            CenterCall::UpdateEvent(args) => self.update_center_event(args),
            CenterCall::DeleteEvent(args) => self.delete_center_event(args),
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
                let mut row = json!({
                    "event_id": event.id,
                    "title": event.title,
                    "calendar": calendar,
                    "location": event.location,
                    "date": event.date.to_string(),
                    "end_date": event.end_date.to_string(),
                    "all_day": event.all_day,
                    "start_minute": event.start_minute.get(),
                    "end_minute": event.end_minute.get(),
                });
                if event.recurrence != model::Recurrence::None {
                    row["repeats"] = json!(true);
                }
                row
            })
            .collect();
        Ok(json!({ "events": events, "truncated": truncated }))
    }

    fn resolve_event_id(
        &self,
        event_id: Option<u64>,
        match_title: Option<&str>,
        match_date: Option<&str>,
    ) -> Result<(u64, Option<Date>), CenterFailure> {
        let is_visible = |calendar_id: &str| {
            self.state
                .calendars
                .iter()
                .any(|c| c.id == calendar_id && c.visible)
        };
        if let Some(id) = event_id {
            let filter_date = match_date.map(parse_date).transpose()?;
            return self
                .state
                .events
                .iter()
                .find(|e| e.id == id && is_visible(&e.calendar_id))
                .map(|_| (id, filter_date))
                .ok_or_else(|| {
                    CenterFailure::new("not_found", format!("no visible event with event_id {id}"))
                });
        }
        let title_query = match_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CenterFailure::new(
                    "invalid_arguments",
                    "provide event_id or match_title to identify the event",
                )
            })?;
        let filter_date = match_date.map(parse_date).transpose()?;
        let matches: Vec<u64> = self
            .state
            .events
            .iter()
            .filter(|event| is_visible(&event.calendar_id))
            .filter(|event| event.title.trim().eq_ignore_ascii_case(title_query))
            .filter(|event| filter_date.is_none_or(|d| event.date == d || event.occurs_on(d)))
            .map(|event| event.id)
            .collect();
        match matches.as_slice() {
            [id] => Ok((*id, filter_date)),
            [] => Err(CenterFailure::new(
                "not_found",
                "no matching event found; call list_events to inspect available events",
            )),
            _ => Err(CenterFailure::new(
                "ambiguous",
                "multiple events match; pass event_id from list_events or specify match_date",
            )),
        }
    }

    /// The event a call changes, the times the person sees for it, and the change.
    fn update_target(&self, args: &UpdateArgs) -> Result<(Event, Event, Change), CenterFailure> {
        if args.title.is_none()
            && args.date.is_none()
            && args.start.is_none()
            && args.end.is_none()
            && args.duration_minutes.is_none()
            && args.location.is_none()
        {
            return Err(CenterFailure::new(
                "invalid_arguments",
                "provide at least one field to update (title, date, start, end, duration_minutes, or location)",
            ));
        }
        if args.end.is_some() && args.duration_minutes.is_some() {
            return Err(CenterFailure::new(
                "invalid_arguments",
                "provide at most one of end or duration_minutes",
            ));
        }
        if let Some(ref title) = args.title
            && title.trim().is_empty()
        {
            return Err(CenterFailure::new(
                "invalid_arguments",
                "event title cannot be empty",
            ));
        }
        let (id, _) = self.resolve_event_id(
            args.event_id,
            args.match_title.as_deref(),
            args.match_date.as_deref(),
        )?;
        let Some(existing) = self.state.event(id).cloned() else {
            return Err(CenterFailure::new("not_found", "event not found"));
        };
        if args.event_id.is_none() && existing.recurrence != model::Recurrence::None {
            return Err(CenterFailure::new(
                "ambiguous",
                "recurring series cannot be edited by title match; pass event_id or edit in Calendar",
            ));
        }
        if existing.recurrence != model::Recurrence::None && args.which.is_none() {
            return Err(repeats(&existing.title, CHANGE_REPEATS));
        }
        let shown = first_day(&existing)
            .map_or_else(|| existing.clone(), |day| existing.occurrence_on(day));
        let date = args.date.as_deref().map(parse_date).transpose()?;
        let date = date.unwrap_or(shown.date);
        let time_changed =
            args.start.is_some() || args.end.is_some() || args.duration_minutes.is_some();
        let time = if time_changed {
            let time_invalid = || {
                CenterFailure::new(
                    "invalid_arguments",
                    "Use local HH:MM for start/end and duration_minutes between 15 and 1440.",
                )
            };
            let new_start = match args.start.as_deref() {
                Some(s) => match local_minute(s) {
                    Some(m) => m,
                    None => return Err(time_invalid()),
                },
                None => shown.start_minute.get(),
            };
            let fallback_duration = if shown.all_day {
                60
            } else {
                shown.duration_minutes().clamp(15, 1440)
            };
            let new_duration = match (&args.end, args.duration_minutes) {
                (Some(end_str), None) => match local_minute(end_str) {
                    Some(end_min) => end_min - new_start,
                    None => return Err(time_invalid()),
                },
                (None, Some(mins)) => mins,
                (None, None) => fallback_duration,
                (Some(_), Some(_)) => return Err(time_invalid()),
            };
            if !(15..=1440).contains(&new_duration) {
                return Err(time_invalid());
            }
            Some((new_start, new_duration))
        } else {
            None
        };
        Ok((existing, shown, Change { date, time }))
    }

    fn update_center_event(&mut self, args: UpdateArgs) -> (Task<Message>, CenterOutcome) {
        let (existing, shown, change) = match self.update_target(&args) {
            Ok(target) => target,
            Err(failure) => return (Task::none(), Err(failure)),
        };
        let id = existing.id;
        let mut tasks = vec![self.update(Message::OpenEditor(id))];
        self.state.editing_occurrence = first_day(&existing);
        let Overlay::Editor(draft) = &mut self.state.overlay else {
            return (
                Task::batch(tasks),
                Err(CenterFailure::new(
                    "unavailable",
                    "the event cannot be edited right now",
                )),
            );
        };
        **draft = shown.clone();
        change.apply(&args, &shown, draft);
        tasks.push(self.update(Message::SaveEvent));
        // A series in another time zone is only converted back to it by this choice.
        if matches!(self.state.overlay, Overlay::RecurrencePrompt(_)) {
            tasks.push(self.update(Message::RecurrenceChoiceAll));
        }
        if !matches!(self.state.overlay, Overlay::None) {
            self.state.overlay = Overlay::None;
            self.state.pending_recurrence_edit = None;
            return (
                Task::batch(tasks),
                Err(CenterFailure::new(
                    "unavailable",
                    "the event requires interactive confirmation in Calendar",
                )),
            );
        }
        let outcome = self
            .state
            .event(id)
            .map(|event| {
                json!({
                    "event_id": event.id,
                    "title": event.title,
                    "date": event.date.to_string(),
                    "start_minute": event.start_minute.get(),
                    "end_minute": event.end_minute.get(),
                    "location": event.location,
                })
            })
            .ok_or_else(|| CenterFailure::new("unavailable", "the event was not updated"));
        (Task::batch(tasks), outcome)
    }

    /// The event a call deletes, and the one day of it when only that day goes.
    fn delete_target(&self, args: &DeleteArgs) -> Result<(Event, Option<Date>), CenterFailure> {
        let (id, matched_date) = self.resolve_event_id(
            args.event_id,
            args.match_title.as_deref(),
            args.match_date.as_deref(),
        )?;
        let existing = self
            .state
            .event(id)
            .cloned()
            .ok_or_else(|| CenterFailure::new("not_found", "event not found"))?;
        if existing.recurrence == model::Recurrence::None
            || (args.which.is_some() && matched_date.is_none())
        {
            return Ok((existing, None));
        }
        let day = matched_date.filter(|day| args.which.is_none() && existing.occurs_on(*day));
        match day {
            Some(_) => Ok((existing, day)),
            None => Err(repeats(&existing.title, DELETE_REPEATS)),
        }
    }

    fn delete_center_event(&mut self, args: DeleteArgs) -> (Task<Message>, CenterOutcome) {
        let (existing, day) = match self.delete_target(&args) {
            Ok(target) => target,
            Err(failure) => return (Task::none(), Err(failure)),
        };
        let id = existing.id;
        let title = existing.title.clone();
        let recurring = existing.recurrence != model::Recurrence::None;
        if let Some(occurrence) = day {
            let t1 = self.update(Message::DeleteOccurrence { id, on: occurrence });
            let t2 = self.update(Message::RecurrenceChoiceThis);
            let removed = self
                .state
                .event(id)
                .is_some_and(|e| e.exceptions.contains(&occurrence));
            let outcome = if removed {
                Ok(json!({
                    "deleted_event_id": id,
                    "title": title,
                    "date": occurrence.to_string(),
                    "which": "this day only",
                }))
            } else {
                Err(CenterFailure::new(
                    "unavailable",
                    "the occurrence was not deleted",
                ))
            };
            return (Task::batch([t1, t2]), outcome);
        }
        let date = existing.date.to_string();
        let task = self.update(Message::DeleteEvent(id));
        let outcome = if self.state.event(id).is_none() {
            let mut deleted = json!({"deleted_event_id": id, "title": title, "date": date});
            if recurring {
                deleted["which"] = json!(ALL_REPEATS);
            }
            Ok(deleted)
        } else {
            Err(CenterFailure::new(
                "unavailable",
                "the event was not deleted",
            ))
        };
        (task, outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{FirstRun, boot_at};

    #[test]
    fn rejects_ambiguous_or_invalid_intervals() {
        for mut args in [
            json!({"start_minute":10,"duration_minutes":15}),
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

    #[test]
    fn list_includes_the_end_date_of_an_overnight_event() {
        let dir = crate::support::TempDir::new("calendar-center-overnight");
        let day = Date::new(2027, 1, 8).expect("valid date");
        let mut app = App::start(boot_at(&dir.state_file(), day, 0, FirstRun::Empty)).0;
        let args = serde_json::from_value(json!({
            "title": "Night train",
            "date": day.to_string(),
            "start": "23:30",
            "duration_minutes": 90
        }))
        .expect("valid event");
        app.apply_center_call(CenterCall::CreateEvent(args))
            .1
            .expect("created");
        let list = app
            .list_center_events(&day.to_string(), &day.to_string())
            .expect("listed");
        let event = &list["events"][0];
        assert_eq!(event["date"], day.to_string());
        assert_eq!(event["start_minute"], 1410);
        assert_eq!(event["end_minute"], 60);
        assert_eq!(event["end_date"], day.add_days(1).to_string());
    }

    #[test]
    fn update_and_delete_events_by_id_and_title() {
        let dir = crate::support::TempDir::new("calendar-center-crud");
        let day = Date::new(2027, 1, 8).expect("valid date");
        let next_day = day.add_days(1);
        let mut app = App::start(boot_at(&dir.state_file(), day, 0, FirstRun::Empty)).0;

        let functions = registry();
        let delete_spec = functions.descriptor("delete_event").expect("delete_event");
        assert_eq!(delete_spec.risk, FunctionRisk::Destructive);
        assert_eq!(delete_spec.allowed_consent, vec![ConsentScope::Once]);
        assert!(delete_spec.input_schema.get("oneOf").is_none());
        let update_spec = functions.descriptor("update_event").expect("update_event");
        assert_eq!(update_spec.risk, FunctionRisk::Mutating);
        assert!(update_spec.input_schema.get("oneOf").is_none());

        // Create two events with the same title on different dates
        let c1 = app
            .apply_center_call(CenterCall::CreateEvent(
                serde_json::from_value(json!({
                    "title": "Dinner",
                    "date": day.to_string(),
                    "start": "13:00",
                    "duration_minutes": 120
                }))
                .expect("create1"),
            ))
            .1
            .expect("created1");
        let id1 = c1["event_id"].as_u64().expect("id1");
        let c2 = app
            .apply_center_call(CenterCall::CreateEvent(
                serde_json::from_value(json!({
                    "title": "Dinner",
                    "date": next_day.to_string(),
                    "start": "19:00"
                }))
                .expect("create2"),
            ))
            .1
            .expect("created2");
        let id2 = c2["event_id"].as_u64().expect("id2");

        // Ambiguous match without date must fail
        let ambig = app
            .apply_center_call(CenterCall::UpdateEvent(
                serde_json::from_value(json!({
                    "match_title": "Dinner",
                    "duration_minutes": 60
                }))
                .expect("ambig"),
            ))
            .1;
        assert!(ambig.is_err());

        // Update by match_title + match_date (resize 13:00-15:00 to 13:00-14:00)
        let resized = app
            .apply_center_call(CenterCall::UpdateEvent(
                serde_json::from_value(json!({
                    "match_title": "dinner",
                    "match_date": day.to_string(),
                    "end": "14:00"
                }))
                .expect("resize"),
            ))
            .1
            .expect("resized");
        assert_eq!(resized["event_id"], id1);
        assert_eq!(resized["start_minute"], 780);
        assert_eq!(resized["end_minute"], 840);

        // Rename and move by event_id (preserving 60m duration)
        let moved = app
            .apply_center_call(CenterCall::UpdateEvent(
                serde_json::from_value(json!({
                    "event_id": id1,
                    "title": "Family Lunch",
                    "date": next_day.to_string(),
                    "start": "12:30",
                    "location": "Home"
                }))
                .expect("move"),
            ))
            .1
            .expect("moved");
        assert_eq!(moved["title"], "Family Lunch");
        assert_eq!(moved["date"], next_day.to_string());
        assert_eq!(moved["start_minute"], 750);
        assert_eq!(moved["end_minute"], 810);
        assert_eq!(moved["location"], "Home");

        // Delete by event_id
        let del1 = app
            .apply_center_call(CenterCall::DeleteEvent(
                serde_json::from_value(json!({ "event_id": id1 })).expect("del1"),
            ))
            .1
            .expect("deleted1");
        assert_eq!(del1["deleted_event_id"], id1);
        assert!(app.state.event(id1).is_none());

        // Delete remaining by match_title
        let del2 = app
            .apply_center_call(CenterCall::DeleteEvent(
                serde_json::from_value(json!({ "match_title": "Dinner" })).expect("del2"),
            ))
            .1
            .expect("deleted2");
        assert_eq!(del2["deleted_event_id"], id2);
        assert!(app.state.event(id2).is_none());
    }

    #[test]
    fn a_repeating_event_needs_a_day_or_all_repeats() {
        let dir = crate::support::TempDir::new("calendar-center-series");
        let day = Date::new(2027, 1, 8).expect("valid date");
        let mut app = App::start(boot_at(&dir.state_file(), day, 0, FirstRun::Empty)).0;
        let create = json!({"title": "Yoga", "date": day.to_string(), "start": "18:00"});
        let created = app
            .apply_center_call(CenterCall::CreateEvent(
                serde_json::from_value(create).expect("create"),
            ))
            .1
            .expect("created");
        let id = created["event_id"].as_u64().expect("id");
        let event = app.state.events.iter_mut().find(|e| e.id == id);
        event.expect("event").recurrence = model::Recurrence::Weekly;
        let listed = app
            .apply_center_call(CenterCall::ListEvents {
                from: day.to_string(),
                to: day.to_string(),
            })
            .1
            .expect("listed");
        assert_eq!(listed["events"][0]["repeats"], true);

        let mut delete = |args: Value| {
            let args = serde_json::from_value(args).expect("arguments");
            let outcome = app.apply_center_call(CenterCall::DeleteEvent(args)).1;
            (outcome, app.state.event(id).map(|e| e.exceptions.len()))
        };
        let (other, week) = (day.add_days(1).to_string(), day.add_days(7).to_string());
        for args in [
            json!({"event_id": id}),
            json!({"match_title": "Yoga"}),
            json!({"event_id": id, "match_date": other}),
            json!({"event_id": id, "match_date": week, "which": "all repeats"}),
        ] {
            let (outcome, kept) = delete(args);
            let message = outcome.expect_err("refused").message;
            assert!(message.contains("\"Yoga\" repeats") && message.len() <= 240);
            assert_eq!(kept, Some(0));
        }
        let (one, kept) = delete(json!({"event_id": id, "match_date": week}));
        let one = one.expect("one day");
        assert_eq!((&one["date"], kept), (&json!(week), Some(1)));
        assert_eq!(one["which"], "this day only");
        let (all, kept) = delete(json!({"event_id": id, "which": "all repeats"}));
        assert_eq!(
            (&all.expect("all")["which"], kept),
            (&json!("all repeats"), None)
        );
    }

    #[test]
    fn a_delete_is_described_as_one_day_or_all_repeats_and_goes_stale() {
        let dir = crate::support::TempDir::new("calendar-center-subject");
        let day = Date::new(2027, 1, 8).expect("valid date");
        let mut app = App::start(boot_at(&dir.state_file(), day, 0, FirstRun::Empty)).0;
        let create = json!({"title": "Yoga", "date": day.to_string(), "start": "18:00"});
        let created = app
            .apply_center_call(CenterCall::CreateEvent(
                serde_json::from_value(create).expect("create"),
            ))
            .1
            .expect("created");
        let id = created["event_id"].as_u64().expect("id");
        app.state.event_mut(id).expect("event").recurrence = model::Recurrence::Weekly;
        let ask = |app: &App, args: Value| {
            let args = serde_json::from_value(args).expect("arguments");
            app.subject(&CenterCall::DeleteEvent(args))
        };
        let week = day.add_days(7);
        let one = json!({"event_id": id, "match_date": week.to_string()});
        let all = json!({"event_id": id, "which": "all repeats"});
        let one_day = ask(&app, one).expect("one day");
        let rows = one_day.answer()["rows"].to_string();
        for part in ["Yoga", &model::full_date_label(week), "This day only"] {
            assert!(rows.contains(part), "{rows}");
        }
        let series = ask(&app, all.clone()).expect("series");
        assert!(series.answer()["rows"].to_string().contains("All repeats"));
        assert_ne!(one_day.version(), series.version());

        app.state.event_mut(id).expect("event").notes = "Bring a mat".into();
        let now = ask(&app, all).expect("series");
        assert!(now.confirm(Some(&series.version())).is_err());
    }

    #[test]
    fn renaming_a_series_from_another_time_zone_keeps_its_zone_and_times() {
        let dir = crate::support::TempDir::new("calendar-center-zone");
        let day = Date::new(2026, 10, 20).expect("valid date");
        let mut app = App::start(boot_at(&dir.state_file(), day, 0, FirstRun::Empty)).0;
        let mut series = crate::ics::parse_ics_in(
            include_str!("../tests/fixtures/ics/google-budapest-weekly.ics"),
            &app.state.calendars[0].id,
            &crate::ics::Zone::Utc,
        )
        .expect("fixture")
        .events
        .remove(0);
        series.id = 70;
        assert!(series.series_zone.is_some());
        app.state.events.push(series.clone());
        app.state.next_id = 71;
        let rename = |title: &str| {
            let args = json!({"event_id": 70, "title": title, "which": "all repeats"});
            CenterCall::UpdateEvent(serde_json::from_value(args).expect("arguments"))
        };
        let asked = app.subject(&rename("Standup")).expect("described").answer();
        assert!(!asked["rows"].to_string().contains("time_"), "{asked}");
        app.apply_center_call(rename("Standup")).1.expect("renamed");
        let expected = Event {
            title: "Standup".into(),
            ..series
        };
        assert_eq!(app.state.event(70), Some(&expected));
    }
}
