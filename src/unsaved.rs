//! Asks before an unsaved event is dropped, and returns from follow-up prompts to its form.

use enzui_core::modal::DismissCause;
use enzui_widgets::modal_host::{ModalFocusLifecycle, ModalHostEvent};
use enzui_widgets::save_changes_dialog::{
    EnzSaveChangesDialog, SaveChangesAction, SaveChangesEvent, enz_save_changes_dialog,
    save_changes_action_id,
};
use iced::Task;

use crate::state::{AppState, Overlay};
use crate::{App, Message, dismiss_overlay};

const DIALOG: &str = "calendar-unsaved-event";

pub(crate) fn dialog<'a>() -> EnzSaveChangesDialog<'a, Message> {
    enz_save_changes_dialog(
        crate::l10n::tr("Save this event?"),
        crate::l10n::tr("If you don’t save it, what you typed is lost."),
        Message::UnsavedEvent,
    )
    .cancel_label(crate::l10n::tr("Keep editing"))
    .id_prefix(DIALOG)
}

impl AppState {
    /// Keeps the form while a prompt that it opened takes its place.
    pub(crate) fn park_editor(&mut self) {
        if let Overlay::Editor(event) = &self.overlay {
            self.parked_editor = Some((event.clone(), self.editing_occurrence));
        }
    }

    /// Goes back from such a prompt to the form as it was.
    pub(crate) fn resume_editor(&mut self) -> bool {
        let Some((event, occurrence)) = self.parked_editor.take() else {
            return false;
        };
        self.overlay = Overlay::Editor(event);
        self.editing_occurrence = occurrence;
        self.pending_recurrence_edit = None;
        true
    }

    fn has_unsaved_event(&self) -> bool {
        let draft = match &self.overlay {
            Overlay::Editor(event) => event,
            Overlay::QuickAdd(quick) => &quick.draft,
            _ => return false,
        };
        self.editor_original.as_ref().is_some_and(|(event, times)| {
            event != &**draft
                || times.start != self.time_drafts.start
                || times.end != self.time_drafts.end
        })
    }
}

impl App {
    /// Asks about a changed form; `next` follows once it is saved or dropped.
    pub(crate) fn ask_unsaved_event(&mut self, next: Option<Message>) -> Option<Task<Message>> {
        if next.is_some() {
            self.state.resume_editor();
        }
        if !self.state.has_unsaved_event() {
            return None;
        }
        let (lifecycle, focus) = ModalFocusLifecycle::open_at(
            DIALOG,
            None,
            save_changes_action_id(DIALOG, SaveChangesAction::SaveAll),
        );
        self.state.unsaved = Some((next, lifecycle));
        Some(
            self.sync_overlay_focus()
                .chain(iced::advanced::widget::operate(focus)),
        )
    }

    /// Whether the message would drop the form.
    pub(crate) fn leaves_event(message: &Message) -> bool {
        match message {
            Message::CloseOverlay | Message::PositionedOverlayDismissed(_) => true,
            Message::OverlayEvent(ModalHostEvent::Dismissed(cause)) => {
                *cause != DismissCause::Scrim
            }
            _ => false,
        }
    }

    /// Whether the message shows something else in place of the form.
    pub(crate) fn replaces_event(message: &Message) -> bool {
        #[cfg(feature = "center")]
        if matches!(message, Message::OpenSearchChoice(_)) {
            return true;
        }
        matches!(message, Message::OpenReminder(_))
    }

    pub(crate) fn answer_unsaved_event(&mut self, event: SaveChangesEvent) -> Task<Message> {
        let Some((next, lifecycle)) = self.state.unsaved.take() else {
            return Task::none();
        };
        let step = match event {
            SaveChangesEvent::Action(SaveChangesAction::Cancel) => return Task::none(),
            SaveChangesEvent::Action(SaveChangesAction::Discard) => {
                let task = dismiss_overlay(&mut self.state);
                return match next {
                    Some(next) => Task::batch([task, self.update_inner(next)]),
                    None => task,
                };
            }
            SaveChangesEvent::Action(SaveChangesAction::SaveAll) => {
                self.state.after_save = next;
                return self.update_inner(if matches!(self.state.overlay, Overlay::QuickAdd(_)) {
                    Message::QuickAddSave
                } else {
                    Message::SaveEvent
                });
            }
            SaveChangesEvent::FocusNext => ModalHostEvent::FocusNext,
            SaveChangesEvent::FocusPrevious => ModalHostEvent::FocusPrevious,
        };
        let task = lifecycle.reduce(step).into_task();
        self.state.unsaved = Some((next, lifecycle));
        task
    }

    /// Drops kept form state once it is no longer needed, and goes on with what waited for the
    /// save.
    pub(crate) fn settle_unsaved_event(&mut self) -> Task<Message> {
        let state = &mut self.state;
        match state.overlay {
            Overlay::Editor(_) | Overlay::QuickAdd(_) => {
                state.parked_editor = None;
                state.after_save = None;
            }
            Overlay::RecurrencePrompt(_)
            | Overlay::RetireRecurrenceConfirm(_)
            | Overlay::DeleteConfirm(_) => {}
            _ => {
                state.parked_editor = None;
                state.unsaved = None;
                if let Some(next) = state.after_save.take() {
                    return Task::done(next);
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::window;

    #[test]
    fn phone_back_only_discards_edits_after_confirmation() {
        let mut app = App::test_new().0;
        app.step(Message::NewEvent);
        app.step(Message::PhoneBack);
        assert!(app.state.unsaved.is_none() && app.state.overlay == Overlay::None);
        app.step(Message::NewEvent);
        app.step(Message::EditTitle("Dentist".into()));
        app.step(Message::PhoneBack);
        assert!(app.state.unsaved.is_some());
        app.step(Message::PhoneBack);
        assert!(app.state.unsaved.is_none());
        assert!(matches!(&app.state.overlay, Overlay::Editor(e) if e.title == "Dentist"));
        app.step(Message::PhoneBack);
        app.step(Message::UnsavedEvent(SaveChangesEvent::Action(SaveChangesAction::Discard)));
        assert_eq!(app.state.overlay, Overlay::None);
    }

    #[test]
    fn a_typed_event_survives_escape_window_close_and_another_event() {
        let mut app = App::test_new().0;
        let other = crate::reminders::ReminderKey {
            event_id: app.state.events[0].id,
            on: app.state.events[0].date,
        };
        let escape = || Message::OverlayEvent(ModalHostEvent::Dismissed(DismissCause::Escape));
        let answer = |action| Message::UnsavedEvent(SaveChangesEvent::Action(action));
        app.step(Message::NewEvent);
        app.step(escape());
        assert!(app.state.unsaved.is_none() && app.state.overlay == Overlay::None);

        app.step(Message::NewEvent);
        app.step(Message::EditTitle("Dentist".into()));
        for message in [
            escape(),
            Message::CloseWindow(window::Id::unique()),
            Message::OpenReminder(other),
        ] {
            app.step(message);
            assert!(app.state.unsaved.is_some() && app.state.close_state.is_idle());
            app.step(answer(SaveChangesAction::Cancel));
            assert!(matches!(&app.state.overlay, Overlay::Editor(e) if e.title == "Dentist"));
        }
        app.step(Message::OpenReminder(other));
        app.step(answer(SaveChangesAction::Discard));
        assert!(matches!(&app.state.overlay, Overlay::Editor(e) if e.id == other.event_id));
    }
}
