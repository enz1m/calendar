use super::editor::choice;
use super::*;
use crate::calendars::{Action, Editor};
use enzui_widgets::dialog_actions::dialog_action;
use enzui_widgets::task_dialog::enz_task_dialog;
use iced::advanced::widget::Id;

const WIDTH: f32 = 420.0;

fn error_row(draft: &Editor) -> Option<enzui_widgets::form::FormRow<'_, Message>> {
    let error = enz_text(crate::l10n::tr(draft.error?)).tone(TextTone::Danger);
    Some(form_row(error))
}

pub(super) fn editor<'a>(app: &'a AppState, draft: &'a Editor) -> Element<'a, Message> {
    let colors = &crate::model::CALENDAR_COLOR_KEYS;
    let new = draft.creating;
    let removable = app.calendars.len() > 1 || new;
    let mut rows = vec![
        form_field(
            crate::l10n::tr("Name"),
            enz_text_field(
                "",
                crate::l10n::tr(if new { "For example, Family" } else { "" }),
                &draft.name,
                |name| Message::Calendar(Action::Name(name)),
            )
            .aria_label(crate::l10n::tr("Calendar name"))
            .id(Id::new("calendar-name"))
            .on_submit(Message::Calendar(Action::Save)),
        ),
        choice(
            "Color",
            "calendar-color",
            colors.iter().map(crate::l10n::tr).collect(),
            colors.iter().position(|key| *key == draft.color),
            |index| {
                Message::Calendar(Action::Color(
                    crate::model::CALENDAR_COLOR_KEYS[index].into(),
                ))
            },
        ),
    ];
    if let Some(error) = error_row(draft) {
        rows.insert(1, error);
    }
    if !removable {
        rows.push(form_row(
            enz_text(crate::l10n::tr(
                "Keep at least one calendar for your events.",
            ))
            .size(TextSize::Footnote)
            .tone(TextTone::Muted),
        ));
    }
    let mut dialog = enz_task_dialog(crate::l10n::tr(if new {
        "New calendar"
    } else {
        "Edit calendar"
    }))
    .width(WIDTH)
    .content(enz_form(rows).inset(SpaceToken::None));
    if !new {
        dialog = dialog.action(
            dialog_action(
                crate::l10n::tr("Remove…"),
                Message::Calendar(Action::RequestRemoval),
            )
            .enabled(removable)
            .id(Id::new("calendar-remove"))
            .leading(),
        );
    }
    dialog
        .action(
            dialog_action(crate::l10n::tr("Cancel"), Message::Calendar(Action::Cancel))
                .id(Id::new("calendar-edit-cancel")),
        )
        .action(
            dialog_action(
                crate::l10n::tr(if new { "Add" } else { "Save" }),
                Message::Calendar(Action::Save),
            )
            .kind(ButtonKind::Accent)
            .id(Id::new("calendar-edit-save")),
        )
        .into_surface()
}

/// Confirms the removal, over the editor, and asks where the events go.
pub(super) fn removal<'a>(app: &'a AppState, draft: &'a Editor) -> Element<'a, Message> {
    let count = app
        .events
        .iter()
        .filter(|event| event.calendar_id == draft.id)
        .count();
    let mut rows = Vec::new();
    if count > 0 {
        let others: Vec<_> = app
            .calendars
            .iter()
            .filter(|calendar| calendar.id != draft.id)
            .collect();
        let selected = draft
            .destination
            .as_ref()
            .and_then(|id| others.iter().position(|calendar| calendar.id == *id));
        let names = others
            .iter()
            .map(|calendar| calendar.name.clone())
            .collect();
        let ids: Vec<_> = others.iter().map(|calendar| calendar.id.clone()).collect();
        let select = move |index: usize| Message::Calendar(Action::Destination(ids[index].clone()));
        rows.push(form_field(
            crate::l10n::tr("Move events to"),
            enz_combo_box("", names, None, {
                let select = select.clone();
                move |_| select(0)
            })
            .aria_label(crate::l10n::tr("Move events to"))
            .placeholder(crate::l10n::tr("Choose a calendar"))
            .id_prefix("calendar-destination")
            .selected_index(selected)
            .on_select_index(select),
        ));
    }
    rows.extend(error_row(draft));
    let mut dialog = enz_task_dialog(crate::l10n::format(
        "Remove “{}”?",
        &[("arg0", draft.name.as_str().into())],
    ))
    .subtitle(if count > 0 {
        crate::l10n::count("calendar-keep-count", count)
    } else {
        crate::l10n::tr("This calendar has no events.")
    })
    .width(WIDTH);
    if !rows.is_empty() {
        dialog = dialog.content(enz_form(rows).inset(SpaceToken::None));
    }
    dialog
        .action(
            dialog_action(crate::l10n::tr("Cancel"), Message::Calendar(Action::Back))
                .id(Id::new("calendar-removal-cancel")),
        )
        .action(
            dialog_action(
                crate::l10n::tr(if count > 0 {
                    "Move events and remove"
                } else {
                    "Remove calendar"
                }),
                Message::Calendar(Action::ConfirmRemoval),
            )
            .kind(ButtonKind::Destructive)
            .enabled(app.calendars.len() > 1 && (count == 0 || draft.destination.is_some()))
            .id(Id::new("calendar-remove-confirm")),
        )
        .into_surface()
}
