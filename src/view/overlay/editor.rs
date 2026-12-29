//! Event editor dialog and its chrome.

use super::*;
use enzui_core::civil_date::Weekday;
use enzui_widgets::dialog_actions::dialog_action;
use enzui_widgets::form::FormRow;
use enzui_widgets::stepper::enz_stepper_u32;
use enzui_widgets::task_dialog::enz_task_dialog;

/// Wide enough for a 12-hour time and the clock icon.
const TIME_WIDTH: f32 = 112.0;

pub(super) fn editor<'a>(app: &'a AppState, e: &'a Event) -> Element<'a, Message> {
    let original = app.event(e.id);
    let existing = original.is_some();
    let valid_url = e.editor_url(original).is_some();
    let valid_invitees = e.valid_invitees(original);
    let mut rows = vec![
        form_row(
            enz_text_field(
                "",
                crate::l10n::tr("Event title"),
                &e.title,
                Message::EditTitle,
            )
            .aria_label(crate::l10n::tr("Title"))
            .on_submit(Message::SaveEvent),
        ),
        form_row(
            enz_text_field(
                "",
                crate::l10n::tr("Add Location"),
                &e.location,
                Message::EditLocation,
            )
            .aria_label(crate::l10n::tr("Location"))
            .on_submit(Message::SaveEvent),
        ),
        form_break(),
        form_field(
            crate::l10n::tr("All day"),
            enz_toggle(e.all_day, "", Message::EditAllDay).aria_label(crate::l10n::tr("All day")),
        ),
        moment(app, e, "Starts", DateField::Start),
        moment(app, e, "Ends", DateField::End),
        form_break(),
    ];
    let weekdays = e.recurrence == Recurrence::Weekly
        && e.recurrence_interval == 1
        && e.recurrence_weekdays.len() == 5
        && WORK.iter().all(|day| e.recurrence_weekdays.contains(day));
    let mut options: Vec<_> = Recurrence::ALL
        .iter()
        .map(|r| crate::l10n::tr(r.label()))
        .collect();
    options.insert(2, crate::l10n::tr("Every weekday"));
    let selected = Recurrence::ALL
        .iter()
        .position(|r| *r == e.recurrence)
        .map(|i| if weekdays { 2 } else { i + usize::from(i >= 2) });
    rows.push(choice(
        "Repeat",
        "event-edit-repeat",
        options,
        selected,
        |i| {
            if i == 2 {
                Message::RepeatWeekdays
            } else {
                Message::EditRecurrence(Recurrence::ALL[i - usize::from(i > 2)])
            }
        },
    ));
    if e.recurrence == Recurrence::Weekly && !weekdays && e.recurrence_raw.is_none() {
        let n = e.recurrence_interval.max(1);
        rows.push(form_field(
            crate::l10n::tr("Every"),
            enz_stepper_u32(n, Message::EditRecurrenceInterval)
                .min(1)
                .max(52.max(n))
                .step(1)
                .aria_label(crate::l10n::tr("Every"))
                .value_text(format!(
                    "{n} {}",
                    crate::l10n::tr(if n == 1 { "week" } else { "weeks" })
                )),
        ));
        rows.push(form_field(
            crate::l10n::tr("On"),
            day_buttons(e, app.settings.first_day_of_week),
        ));
    }
    if e.recurrence != Recurrence::None {
        rows.push(choice(
            "End repeat",
            "event-edit-end-repeat",
            RECURRENCE_END_LABELS.iter().map(crate::l10n::tr).collect(),
            Some(e.recurrence_end_kind().index()),
            |index| Message::EditRecurrenceEndKind(RecurrenceEndKind::from_index(index)),
        ));
        if let Some(until) = e.recurrence_until {
            rows.push(form_field(
                crate::l10n::tr("Until"),
                date_button(app, "Until", DateField::Until, until),
            ));
        }
        if let Some(count) = e.recurrence_count {
            rows.push(form_field(
                crate::l10n::tr("Times"),
                enz_stepper_u32(count, Message::EditRecurrenceCount)
                    .aria_label(crate::l10n::tr("Times"))
                    .id(editor_recurrence_count_id())
                    .min(1)
                    .max(u32::MAX)
                    .step(1)
                    .value_text(crate::l10n::count(
                        "calendar-recurrence-times",
                        count as usize,
                    )),
            ));
        }
    }

    let calendars = &app.calendars;
    rows.push(choice(
        "Calendar",
        "event-edit-calendar",
        calendars.iter().map(|c| c.name.clone()).collect(),
        calendars.iter().position(|c| c.id == e.calendar_id),
        move |index| Message::EditCalendar(calendars[index].id.clone()),
    ));
    rows.push(choice(
        "Alert",
        "event-edit-alert",
        ALERT_CHOICES.iter().map(|a| alert_label(*a)).collect(),
        ALERT_CHOICES.iter().position(|a| *a == e.alert),
        |index| Message::EditAlert(ALERT_CHOICES[index]),
    ));
    if app.editor_details {
        rows.push(form_break());
        details(e, &mut rows, valid_url, valid_invitees);
    }

    let form = enz_form(rows)
        .id_prefix("event-edit")
        .inset(SpaceToken::None);
    let title = if existing { "Edit event" } else { "New event" };
    let mut dialog = enz_task_dialog(crate::l10n::tr(title))
        .width(editor_dialog_width())
        .content(form);
    if existing {
        dialog = dialog.action(
            dialog_action(crate::l10n::tr("Delete"), Message::RequestDeleteEvent(e.id))
                .kind(ButtonKind::Destructive)
                .id(iced::advanced::widget::Id::new("event-edit-delete"))
                .leading(),
        );
    } else if !app.editor_details {
        dialog = dialog.action(
            dialog_action(crate::l10n::tr("More details"), Message::EditorShowDetails).leading(),
        );
    }
    dialog
        .action(
            dialog_action(crate::l10n::tr("Cancel"), Message::CloseOverlay)
                .id(iced::advanced::widget::Id::new("event-edit-cancel")),
        )
        .action(
            dialog_action(
                crate::l10n::tr(if existing { "Save" } else { "Add event" }),
                Message::SaveEvent,
            )
            .id(iced::advanced::widget::Id::new("event-edit-save"))
            .kind(ButtonKind::Accent)
            .enabled(app.time_drafts.valid_range(e) && valid_url && valid_invitees),
        )
        .into_surface()
}

/// The date of one end of the event, with its time unless the event is all day.
fn moment<'a>(
    app: &'a AppState,
    e: &'a Event,
    label: &'static str,
    field: DateField,
) -> FormRow<'a, Message> {
    let end = field == DateField::End;
    let date = date_button(app, label, field, if end { e.end_date } else { e.date });
    if e.all_day {
        return form_field(crate::l10n::tr(label), date);
    }
    let drafts = &app.time_drafts;
    let (draft, minute, error, on_change, name, id): (_, _, _, fn(_) -> _, _, _) = if end {
        (
            &drafts.end,
            e.end_minute,
            &drafts.end_error,
            Message::EditEndTime,
            "End time",
            editor_end_time_id(),
        )
    } else {
        (
            &drafts.start,
            e.start_minute,
            &drafts.start_error,
            Message::EditStartTime,
            "Start time",
            editor_start_time_id(),
        )
    };
    let mut time = enz_time_field(draft, minute.to_time_of_day(), on_change)
        .format(app.entry_time_format())
        .aria_label(crate::l10n::tr(name))
        .id(id);
    if let Some(error) = error {
        time = time.error(error.clone());
    } else if end && !e.has_valid_range() {
        time = time.error(crate::l10n::tr("End cannot be before start"));
    }
    let time = container(time).width(enzui_theme::text_scale::ui_px(TIME_WIDTH));
    form_multi_field(crate::l10n::tr(label), vec![date, time.into()])
}

fn date_button<'a>(
    app: &'a AppState,
    label: &'static str,
    field: DateField,
    value: Date,
) -> Element<'a, Message> {
    let state = app.editor_pickers.get(field);
    enz_date_picker(Some(value), state, move |event| {
        Message::EditorDatePicker(field, event)
    })
    .label(crate::l10n::tr(label))
    .label_visible(false)
    .value_text(crate::l10n::date(
        value,
        if app.window_width < 480.0 {
            enzui_core::localization::DateStyle::Short
        } else {
            enzui_core::localization::DateStyle::MediumWeekday
        },
    ))
    .today(Some(app.today))
    .id(state.trigger_id())
    .width(Length::Fill)
    .into()
}

pub(super) fn choice<'a>(
    label: &'static str,
    id: &'static str,
    options: Vec<String>,
    selected: Option<usize>,
    on_select: impl Fn(usize) -> Message + Clone + 'a,
) -> FormRow<'a, Message> {
    form_field(
        crate::l10n::tr(label),
        enz_combo_box("", options, None, {
            let on_select = on_select.clone();
            move |_| on_select(0)
        })
        .aria_label(crate::l10n::tr(label))
        .id_prefix(id)
        .selected_index(selected)
        .on_select_index(on_select),
    )
}

/// What few events need: hidden in a new event until asked for.
fn details<'a>(
    e: &'a Event,
    rows: &mut Vec<FormRow<'a, Message>>,
    valid_url: bool,
    valid_invitees: bool,
) {
    rows.push(form_field(
        crate::l10n::tr("URL"),
        enz_text_field("", crate::l10n::tr("Add URL"), &e.url, Message::EditUrl)
            .aria_label(crate::l10n::tr("URL"))
            .id(editor_url_id())
            .error(if valid_url {
                String::new()
            } else {
                crate::l10n::localizer().text("calendar-invalid-url")
            })
            .input_purpose(iced::advanced::input_method::Purpose::Url)
            .on_submit(Message::SaveEvent),
    ));
    if !e.organizer.is_empty() {
        rows.push(form_field(
            crate::l10n::tr("Organizer"),
            enz_text(e.organizer.clone()),
        ));
    }
    rows.push(form_field(
        crate::l10n::tr("Invitees"),
        enz_text_field(
            "",
            crate::l10n::tr("Add Invitees (comma-separated)"),
            &e.invitees,
            Message::EditInvitees,
        )
        .aria_label(crate::l10n::tr("Invitees"))
        .error(if valid_invitees {
            String::new()
        } else {
            crate::l10n::localizer().text("calendar-invalid-invitees")
        })
        .input_purpose(iced::advanced::input_method::Purpose::Email)
        .on_submit(Message::SaveEvent),
    ));
    rows.push(form_field(
        crate::l10n::tr("Notes"),
        enz_text_field(
            "",
            crate::l10n::tr("Add Notes…"),
            &e.notes,
            Message::EditNotes,
        )
        .aria_label(crate::l10n::tr("Notes")),
    ));

    let mut swatches = row![enz_tooltip(
        enz_color_swatch_none(Message::EditColor(None))
            .aria_label(crate::l10n::tr(SWATCH_NONE_LABEL))
            .size(swatch_hit_px())
            .radius(swatch_hit_px() / 2.0)
            .selected(e.color_category.is_none())
            .into_element(),
        crate::l10n::tr("Calendar Default"),
        iced::widget::tooltip::Position::Bottom,
    )]
    .mirrored(crate::l10n::rtl())
    .spacing(SpaceToken::Xxs.px())
    .align_y(Alignment::Center);
    for key in COLOR_KEYS {
        swatches = swatches.push(
            enz_color_swatch(palette_color(key), Message::EditColor(Some(key.to_owned())))
                .aria_label(color_key_label(key))
                .size(swatch_hit_px())
                .radius(swatch_hit_px() / 2.0)
                .selected(e.color_category.as_deref() == Some(key))
                .into_element(),
        );
    }
    rows.push(form_field(
        crate::l10n::tr("Color"),
        swatches.wrap().vertical_spacing(SpaceToken::Xxs.px()),
    ));
}

#[must_use]
pub(super) fn editor_dialog_width() -> f32 {
    460.0
}

#[must_use]
pub(super) fn swatch_hit_px() -> f32 {
    SizingTokens::default().min_hit_target
}

pub(super) const SWATCH_NONE_LABEL: &str = "Calendar default colour";

#[must_use]
pub(super) fn color_key_label(key: &str) -> String {
    let mut c = key.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

const WORK: [Weekday; 5] = [
    Weekday::Monday,
    Weekday::Tuesday,
    Weekday::Wednesday,
    Weekday::Thursday,
    Weekday::Friday,
];

fn chosen_days(e: &Event) -> Vec<Weekday> {
    if e.recurrence_weekdays.is_empty() {
        vec![e.date.weekday()]
    } else {
        e.recurrence_weekdays.clone()
    }
}

fn day_buttons<'a>(e: &Event, first: Weekday) -> Element<'a, Message> {
    let chosen = chosen_days(e);
    row((0..7)
        .map(|i| Weekday::from_index((first.index() + i) % 7))
        .map(|day| {
            let on = chosen.contains(&day);
            let name = crate::model::weekday_full(day);
            enz_button(
                name.chars().take(1).collect::<String>(),
                Message::ToggleRepeatDay(day),
            )
            .kind(if on {
                ButtonKind::Accent
            } else {
                ButtonKind::Secondary
            })
            .size(ButtonSize::Xs)
            .selected(on)
            .min_width(22.0)
            .fill_width(true)
            .aria_label(name)
            .id(iced::advanced::widget::Id::from(format!(
                "event-day-{}",
                day.index()
            )))
            .into_element()
        }))
    .spacing(SpaceToken::Xs.px())
    .width(Length::Fill)
    .into()
}
