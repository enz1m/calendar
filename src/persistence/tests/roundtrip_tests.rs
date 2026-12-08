use super::*;

#[test]
fn event_create_edit_cancel_and_confirmed_removal_survive_relaunch() {
    use enzui_core::modal::DismissCause;
    use enzui_widgets::confirm_dialog::ConfirmDialogEvent;
    let dir = TempDir::new("event-lifecycle");
    let path = dir.state_file();
    let mut app = empty_app_at(&path);
    assert!(app.state.events.is_empty());
    let day = app.state.focus;
    assert!(app.state.agenda(1).is_empty());
    let id = create_event(&mut app, "Design review");
    assert_eq!(
        app.state.range_events(day, day, Some(1)).by_day[0].events[0].title,
        "Design review"
    );
    assert_eq!(app.state.days_with_events_in_range(day, day), [true]);
    app.step(Message::OpenEditor(id));
    app.step(Message::EditTitle("Revised review".into()));
    app.step(Message::SaveEvent);
    assert_eq!(app.state.agenda(1)[0].1[0].title, "Revised review");
    let event = app
        .state
        .events
        .iter_mut()
        .find(|event| event.id == id)
        .unwrap();
    event.notes = "Résumé and comparisons".into();
    event.location = "Room 3".into();
    event.url = "https://example.invalid/agenda".into();
    event.invitees = "team@example.invalid".into();
    event.recurrence = Recurrence::Weekly;
    event.recurrence_count = Some(4);
    event.exceptions = vec![today().add_days(7)];
    event.alert = Some(15);
    app.step(Message::SetFirstDayOfWeek(0));
    let expected = app.state.event(id).unwrap().clone();
    drop(app);
    let mut app = empty_app_at(&path);
    assert_eq!(app.state.event(id), Some(&expected));
    assert_eq!(app.state.settings.first_day_of_week, Weekday::Monday);
    app.step(Message::OpenEditor(id));
    app.step(Message::EditTitle("Discard this edit".into()));
    app.step(Message::CloseOverlay);
    assert_eq!(app.state.event(id), Some(&expected));
    app.step(Message::RequestDeleteEvent(id));
    app.step(Message::DeleteConfirmEvent(ConfirmDialogEvent::Resolved(
        DismissCause::CancelAction,
    )));
    assert_eq!(app.state.event(id), Some(&expected));
    app.step(Message::RequestDeleteEvent(id));
    app.step(Message::DeleteConfirmEvent(ConfirmDialogEvent::Resolved(
        DismissCause::DefaultAction,
    )));
    assert!(app.state.agenda(1).is_empty());
    assert_eq!(app.state.days_with_events_in_range(day, day), [false]);
    drop(app);
    assert!(
        app_at(&path).state.events.is_empty(),
        "an empty saved calendar must not be reseeded"
    );
}

#[test]
fn calendar_management_metadata_and_safe_removal_survive_relaunch() {
    use crate::{calendars::Action, state::SettingsInvoker};
    let dir = TempDir::new("calendar-management");
    let path = dir.state_file();
    let mut app = empty_app_at(&path);
    create_event(&mut app, "Calendar migration fixture");
    app.step(Message::OpenSettings(SettingsInvoker::InlineGear));
    app.step(Message::SelectSettingsPage("calendars".into()));
    let source = app.state.calendars[0].id.clone();
    app.step(Message::Calendar(Action::Edit(source.clone())));
    app.step(Message::Calendar(Action::Name("Discarded name".into())));
    app.step(Message::Calendar(Action::Cancel));
    assert_ne!(app.state.calendars[0].name, "Discarded name");
    app.step(Message::AddCalendar);
    let destination = app.state.calendars.last().unwrap().id.clone();
    let before = app.state.events.clone();
    app.step(Message::Calendar(Action::Edit(destination.clone())));
    app.step(Message::Calendar(Action::Name("Kept events".into())));
    app.step(Message::Calendar(Action::Color("purple".into())));
    app.step(Message::Calendar(Action::Save));
    app.step(Message::Calendar(Action::Edit(source.clone())));
    app.step(Message::Calendar(Action::RequestRemoval));
    app.step(Message::Calendar(Action::ConfirmRemoval));
    assert_eq!(
        app.state.events, before,
        "populated removal needs a destination"
    );
    assert!(
        app.state
            .calendars
            .iter()
            .any(|calendar| calendar.id == source)
    );
    app.step(Message::Calendar(Action::Destination(destination.clone())));
    app.step(Message::Calendar(Action::ConfirmRemoval));
    drop(app);
    let reopened = app_at(&path);
    let retained = reopened
        .state
        .calendars
        .iter()
        .find(|c| c.id == destination)
        .unwrap();
    assert_eq!(
        (&*retained.name, &*retained.color),
        ("Kept events", "purple")
    );
    assert!(!reopened.state.calendars.iter().any(|c| c.id == source));
    let expected: Vec<_> = before
        .into_iter()
        .map(|mut event| {
            if event.calendar_id == source {
                event.calendar_id = destination.clone();
            }
            event
        })
        .collect();
    assert_eq!(reopened.state.events, expected);
    let mut reopened = reopened;
    reopened.step(Message::OpenSettings(SettingsInvoker::InlineGear));
    reopened.step(Message::SelectSettingsPage("calendars".into()));
    reopened.step(Message::Calendar(Action::Edit(destination)));
    reopened.step(Message::Calendar(Action::RequestRemoval));
    reopened.step(Message::Calendar(Action::ConfirmRemoval));
    assert_eq!(
        reopened.state.calendars.len(),
        1,
        "the last calendar cannot be removed"
    );
}

#[test]
fn deleted_events_and_recurrence_deletions_can_be_undone_and_persisted() {
    use crate::shortcuts::ShortcutCommand;
    use enzui_widgets::toast_host::ToastEvent;

    let dir = TempDir::new("delete-undo");
    let path = dir.state_file();
    let mut app = empty_app_at(&path);
    let id = create_event(&mut app, "Standup");
    {
        let event = app
            .state
            .events
            .iter_mut()
            .find(|e| e.id == id)
            .expect("created event");
        event.recurrence = Recurrence::Daily;
    }
    let original = app.state.event(id).expect("event present").clone();

    app.step(Message::DeleteEvent(id));
    assert!(app.state.event(id).is_none(), "event removed after delete");
    let toast_id = app
        .state
        .delete_undo
        .back()
        .and_then(|u| u.toast_id)
        .expect("undo toast recorded");
    app.step(Message::Toast(ToastEvent::Action(
        toast_id,
        crate::l10n::tr("Undo"),
    )));
    assert_eq!(
        app.state.event(id),
        Some(&original),
        "toast Undo must restore the exact event"
    );

    let second_day = original.date.add_days(1);
    app.step(Message::DeleteOccurrence { id, on: second_day });
    app.step(Message::RecurrenceChoiceThis);
    assert_eq!(
        app.state.event(id).expect("series kept").exceptions,
        vec![second_day],
        "occurrence exception recorded"
    );
    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    assert!(
        app.state
            .event(id)
            .expect("series kept")
            .exceptions
            .is_empty(),
        "Undo must clear deleted occurrence exception"
    );

    let third_day = original.date.add_days(2);
    app.step(Message::DeleteOccurrence { id, on: third_day });
    app.step(Message::RecurrenceChoiceFollowing);
    assert_eq!(
        app.state
            .event(id)
            .expect("series truncated")
            .recurrence_until,
        Some(third_day.add_days(-1)),
        "following occurrences truncated"
    );
    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    assert_eq!(
        app.state
            .event(id)
            .expect("series restored")
            .recurrence_until,
        None,
        "Undo must restore recurrence_until"
    );

    app.step(Message::DeleteOccurrence { id, on: third_day });
    app.step(Message::RecurrenceChoiceAll);
    assert!(app.state.event(id).is_none(), "entire series removed");
    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    assert_eq!(
        app.state.event(id),
        Some(&original),
        "Undo must restore the full recurring series"
    );

    drop(app);
    let reopened = app_at(&path);
    assert_eq!(
        reopened.state.event(id),
        Some(&original),
        "undone deletion must survive relaunch"
    );
}

#[test]
fn undo_after_later_series_edit_preserves_edit_and_restores_occurrence() {
    use crate::model::Recurrence;
    use crate::shortcuts::ShortcutCommand;

    let dir = TempDir::new("delete-undo-edit-preserve");
    let path = dir.state_file();
    let mut app = empty_app_at(&path);
    let id = create_event(&mut app, "Original title");
    {
        let event = app
            .state
            .events
            .iter_mut()
            .find(|e| e.id == id)
            .expect("created event");
        event.recurrence = Recurrence::Daily;
    }
    let start_date = app.state.event(id).expect("event present").date;
    let second_day = start_date.add_days(1);

    app.step(Message::DeleteOccurrence { id, on: second_day });
    app.step(Message::RecurrenceChoiceThis);
    app.step(Message::OpenEditor(id));
    app.step(Message::EditTitle("Edited after deletion".to_owned()));
    app.step(Message::SaveEvent);

    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    let series = app.state.event(id).expect("series present");
    assert_eq!(
        series.title, "Edited after deletion",
        "Undo must preserve later edits to the series"
    );
    assert!(
        series.exceptions.is_empty(),
        "Undo must restore the deleted occurrence"
    );

    let third_day = start_date.add_days(2);
    app.step(Message::DeleteOccurrence { id, on: third_day });
    app.step(Message::RecurrenceChoiceFollowing);
    app.step(Message::OpenEditor(id));
    app.step(Message::EditTitle("Edited after truncation".to_owned()));
    app.step(Message::SaveEvent);

    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    let series = app.state.event(id).expect("series present");
    assert_eq!(
        series.title, "Edited after truncation",
        "Undo must preserve later edits after following truncation"
    );
    assert_eq!(
        series.recurrence_until, None,
        "Undo must restore previous recurrence_until"
    );

    drop(app);
    let reopened = app_at(&path);
    let persisted = reopened.state.event(id).expect("persisted series");
    assert_eq!(
        persisted.title, "Edited after truncation",
        "persisted series must retain later edit"
    );
    assert!(
        persisted.exceptions.is_empty(),
        "persisted series must retain restored occurrence"
    );
    assert_eq!(
        persisted.recurrence_until, None,
        "persisted series must retain restored recurrence_until"
    );
}

#[test]
fn undo_refuses_conflicting_recurrence_change_without_overwriting() {
    use crate::model::Recurrence;
    use crate::shortcuts::ShortcutCommand;

    let dir = TempDir::new("delete-undo-conflict");
    let path = dir.state_file();
    let mut app = empty_app_at(&path);
    let id = create_event(&mut app, "Daily sync");
    {
        let event = app
            .state
            .events
            .iter_mut()
            .find(|e| e.id == id)
            .expect("created event");
        event.recurrence = Recurrence::Daily;
    }
    let start_date = app.state.event(id).expect("event present").date;
    let second_day = start_date.add_days(1);

    app.step(Message::DeleteOccurrence { id, on: second_day });
    app.step(Message::RecurrenceChoiceThis);
    app.step(Message::OpenEditor(id));
    app.step(Message::EditTitle("Single meeting".to_owned()));
    app.step(Message::EditRecurrence(Recurrence::None));
    app.step(Message::SaveEvent);

    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    let event = app.state.event(id).expect("event present");
    assert_eq!(
        event.title, "Single meeting",
        "conflicting Undo must not overwrite edited title"
    );
    assert_eq!(
        event.recurrence,
        Recurrence::None,
        "conflicting Undo must not overwrite recurrence change"
    );

    let id2 = create_event(&mut app, "Weekly review");
    {
        let event = app
            .state
            .events
            .iter_mut()
            .find(|e| e.id == id2)
            .expect("second event");
        event.recurrence = Recurrence::Daily;
    }
    let third_day = start_date.add_days(2);
    let custom_until = start_date.add_days(10);
    app.step(Message::DeleteOccurrence {
        id: id2,
        on: third_day,
    });
    app.step(Message::RecurrenceChoiceFollowing);
    app.step(Message::OpenEditor(id2));
    app.step(Message::EditRecurrenceUntil(custom_until));
    app.step(Message::SaveEvent);

    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    let event2 = app.state.event(id2).expect("second event present");
    assert_eq!(
        event2.recurrence_until,
        Some(custom_until),
        "conflicting Undo must not overwrite a later recurrence_until edit"
    );
}

#[test]
fn ctrl_z_captured_by_text_input_or_open_overlay_does_not_undo_delete() {
    use crate::shortcuts::ShortcutCommand;
    use iced::keyboard::{self, Key, Modifiers};

    let dir = TempDir::new("delete-undo-input-guard");
    let path = dir.state_file();
    let mut app = empty_app_at(&path);
    let id = create_event(&mut app, "Keep deleted");
    app.step(Message::DeleteEvent(id));
    assert!(app.state.event(id).is_none(), "event removed");

    let ctrl_z = iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character("z".into()),
        modified_key: Key::Character("z".into()),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyZ),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::CTRL,
        text: None,
        repeat: false,
    });
    assert!(
        crate::classify_event(&ctrl_z, iced::event::Status::Captured).is_none(),
        "Ctrl+Z captured by a focused text input must not dispatch UndoDelete"
    );

    app.step(Message::OpenSearch);
    app.step(Message::Shortcut(ShortcutCommand::UndoDelete));
    assert!(
        app.state.event(id).is_none(),
        "Ctrl+Z while Search overlay is open must not undo a deletion"
    );
}

#[test]
fn a_preexisting_raw_week_start_is_restored_and_persists_as_a_supported_rule() {
    let path = TempDir::new("weekly-week-start");
    let mut app = empty_app_at(&path.state_file());
    let id = create_event(&mut app, "Weekly series");
    let mut stored = crate::persistence::records::snapshot(&app.state);
    let event = stored
        .events
        .iter_mut()
        .find(|event| event.id == id)
        .expect("stored weekly series");
    event.recurrence = "weekly".into();
    event.recurrence_interval = Some(2);
    event.recurrence_raw = Some("FREQ=WEEKLY;BYDAY=MO,SU;INTERVAL=2;WKST=SU".into());
    let migrated = crate::persistence::records::restore(app.state.focus, 0, &stored);
    let event = migrated.event(id).expect("migrated weekly series");
    assert_eq!(event.recurrence_week_start, Weekday::Sunday);
    assert_eq!(
        event.recurrence_weekdays,
        [Weekday::Monday, Weekday::Sunday]
    );
    assert!(event.recurrence_raw.is_none());
    let stored = crate::persistence::records::snapshot(&migrated);
    assert_eq!(
        stored.events[0].recurrence_week_start.as_deref(),
        Some("SU")
    );
    let restored = crate::persistence::records::restore(app.state.focus, 0, &stored);
    assert_eq!(restored.event(id), Some(event));
}
