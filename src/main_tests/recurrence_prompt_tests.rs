use super::*;
use crate::model::{Event, Recurrence};

fn weekly() -> (App, Date) {
    let date = Date::new(2026, 5, 13).unwrap();
    let mut app = App::test_new().0;
    app.state = AppState::empty(date, 680);
    app.state.events.push(Event {
        title: "Standup".into(),
        recurrence: Recurrence::Weekly,
        ..Event::new(1, "cal.home", date)
    });
    app.state.next_id = 2;
    (app, date)
}

#[test]
fn recurring_deletion_respects_the_chosen_scope() {
    for (choice, expected) in [
        (Message::RecurrenceChoiceThis, [true, false, true]),
        (Message::RecurrenceChoiceFollowing, [true, false, false]),
        (Message::RecurrenceChoiceAll, [false, false, false]),
    ] {
        let (mut app, date) = weekly();
        app.step(Message::DeleteOccurrence {
            id: 1,
            on: date.add_days(7),
        });
        assert!(matches!(app.state.overlay, Overlay::RecurrencePrompt(_)));
        assert!(app.state.event(1).is_some());
        app.step(choice);
        assert_eq!(
            [0, 7, 14].map(|days| app
                .state
                .events
                .iter()
                .any(|event| event.occurs_on(date.add_days(days)))),
            expected
        );
    }
}

#[test]
fn recurring_edits_preserve_earlier_occurrences() {
    for (choice, repeats) in [
        (Message::RecurrenceChoiceThis, false),
        (Message::RecurrenceChoiceFollowing, true),
    ] {
        let (mut app, date) = weekly();
        let on = date.add_days(7);
        app.step(Message::OpenOccurrenceEditor { id: 1, on });
        app.step(Message::EditTitle("Revised standup".into()));
        app.step(Message::SaveEvent);
        assert_eq!(app.state.event(1).unwrap().title, "Standup");
        app.step(Message::CloseOverlay);
        assert!(matches!(&app.state.overlay, Overlay::Editor(e) if e.title == "Revised standup"));
        app.step(Message::SaveEvent);
        app.step(choice);
        let original = app.state.event(1).unwrap();
        assert!(original.occurs_on(date));
        assert!(!original.occurs_on(on));
        let edited = app.state.events.iter().find(|event| event.id != 1).unwrap();
        assert_eq!(edited.title, "Revised standup");
        assert!(edited.occurs_on(on));
        assert_eq!(edited.occurs_on(on.add_days(7)), repeats);
    }
}

#[test]
fn following_edit_of_a_counted_series_keeps_its_end_after_deletions() {
    let (mut app, date) = weekly();
    app.state.events[0].recurrence_count = Some(6);
    app.state.events[0].exceptions = vec![date.add_days(7), date.add_days(14)];
    let last = date.add_days(35);
    let on = date.add_days(21);
    app.step(Message::OpenOccurrenceEditor { id: 1, on });
    app.step(Message::EditTitle("Revised standup".into()));
    app.step(Message::SaveEvent);
    app.step(Message::RecurrenceChoiceFollowing);
    let edited = app.state.events.iter().find(|event| event.id != 1).unwrap();
    assert_eq!(edited.recurrence_count, Some(3));
    assert!(edited.occurs_on(last));
    assert!(
        !app.state
            .events
            .iter()
            .any(|event| event.occurs_on(last.add_days(7)))
    );
}

#[test]
fn renaming_a_series_preserves_the_imported_rule() {
    let (mut app, date) = weekly();
    let rule = "FREQ=MONTHLY;BYDAY=2WE,-1FR;INTERVAL=2";
    let event = &mut app.state.events[0];
    event.recurrence = Recurrence::Monthly;
    event.recurrence_interval = 2;
    event.recurrence_raw = Some(rule.into());
    app.step(Message::OpenOccurrenceEditor { id: 1, on: date });
    app.step(Message::EditTitle("Planning".into()));
    app.step(Message::SaveEvent);
    app.step(Message::RecurrenceChoiceAll);
    let saved = app.state.event(1).unwrap();
    assert_eq!(saved.title, "Planning");
    assert_eq!(saved.recurrence_raw.as_deref(), Some(rule));
    assert_eq!(saved.recurrence_interval, 2);
}

#[test]
fn moving_every_occurrence_never_drops_the_date_just_chosen() {
    let (mut app, _) = weekly();
    let first = Date::new(2027, 1, 28).unwrap();
    let chosen = Date::new(2027, 3, 1).unwrap();
    let event = &mut app.state.events[0];
    (event.date, event.end_date) = (first, first);
    event.recurrence = Recurrence::Monthly;
    let before = event.clone();
    app.step(Message::OpenOccurrenceEditor {
        id: 1,
        on: Date::new(2027, 2, 28).unwrap(),
    });
    let Overlay::Editor(draft) = &mut app.state.overlay else {
        panic!("the form is open");
    };
    (draft.date, draft.end_date) = (chosen, chosen);
    app.step(Message::SaveEvent);
    app.step(Message::RecurrenceChoiceAll);
    assert_eq!(app.state.event(1), Some(&before));
    assert!(matches!(&app.state.overlay, Overlay::RecurrencePrompt(p) if p.date_left_out));
    app.step(Message::RecurrenceChoiceThis);
    assert!(app.state.events.iter().any(|event| event.occurs_on(chosen)));
}

#[test]
fn changing_the_rule_cannot_skip_the_edited_occurrence() {
    let (mut app, first) = weekly();
    app.step(Message::OpenOccurrenceEditor {
        id: 1,
        on: first.add_days(7),
    });
    app.step(Message::EditRecurrence(Recurrence::Monthly));
    app.step(Message::SaveEvent);
    app.step(Message::RecurrenceChoiceAll);
    assert_eq!(app.state.event(1).unwrap().recurrence, Recurrence::Weekly);
    assert!(matches!(&app.state.overlay, Overlay::RecurrencePrompt(p) if p.date_left_out));
}
