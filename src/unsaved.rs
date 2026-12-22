//! Asks before an unsaved event is dropped, and returns from follow-up prompts to its form.

use enzui_core::modal::DismissCause;
use enzui_widgets::modal_host::{ModalFocusLifecycle, ModalHostEvent};
use enzui_widgets::save_changes_dialog::{
    EnzSaveChangesDialog, SaveChangesAction, SaveChangesEvent, enz_save_changes_dialog,
    save_changes_action_id,
};
use iced::Task;
use iced::window;

use crate::state::{AppState, Overlay};
use crate::{App, Message, dismiss_overlay};

const DIALOG: &str = "calendar-unsaved-event";

pub(crate) fn dialog<'a>() -> EnzSaveChangesDialog<'a, Message> {
    enz_save_changes_dialog(
        crate::l10n::tr("Save this event?"),
        crate::l10n::tr("If you don’t save it, what you typed is lost."),
        Message::UnsavedEvent,
    )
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
        self.editor_date_text.iter().any(Option::is_some)
            || self.editor_original.as_ref().is_some_and(|(event, times)| {
                event != &**draft
                    || times.start != self.time_drafts.start
                    || times.end != self.time_drafts.end
            })
    }
}

impl App {
    pub(crate) fn ask_unsaved_event(&mut self, close: Option<window::Id>) -> Option<Task<Message>> {
        if close.is_some() {
            self.state.resume_editor();
        }
        if !self.state.has_unsaved_event() {
            return None;
        }
        let action = if self.state.editor_date_text.iter().all(Option::is_none) {
            SaveChangesAction::SaveAll
        } else {
            SaveChangesAction::Cancel
        };
        let (lifecycle, focus) =
            ModalFocusLifecycle::open_at(DIALOG, None, save_changes_action_id(DIALOG, action));
        self.state.unsaved = Some((close, lifecycle));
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

    pub(crate) fn answer_unsaved_event(&mut self, event: SaveChangesEvent) -> Task<Message> {
        let Some((close, lifecycle)) = self.state.unsaved.take() else {
            return Task::none();
        };
        let step = match event {
            SaveChangesEvent::Action(SaveChangesAction::Cancel) => return Task::none(),
            SaveChangesEvent::Action(SaveChangesAction::Discard) => {
                let task = dismiss_overlay(&mut self.state);
                return match close {
                    Some(window) => Task::batch([task, self.begin_close_drain(window)]),
                    None => task,
                };
            }
            SaveChangesEvent::Action(SaveChangesAction::SaveAll) => {
                self.state.close_after_save = close;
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
        self.state.unsaved = Some((close, lifecycle));
        task
    }

    /// Drops kept form state once it is no longer needed, and closes the window after the save
    /// that was asked for on closing.
    pub(crate) fn settle_unsaved_event(&mut self) -> Task<Message> {
        let state = &mut self.state;
        match state.overlay {
            Overlay::Editor(_) | Overlay::QuickAdd(_) => {
                state.parked_editor = None;
                state.close_after_save = None;
            }
            Overlay::RecurrencePrompt(_)
            | Overlay::RetireRecurrenceConfirm(_)
            | Overlay::DeleteConfirm(_) => {}
            _ => {
                state.parked_editor = None;
                state.unsaved = None;
                if let Some(window) = state.close_after_save.take() {
                    return Task::done(Message::CloseWindow(window));
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_event_survives_escape_and_window_close() {
        let mut app = App::test_new().0;
        let window = window::Id::unique();
        let escape = || Message::OverlayEvent(ModalHostEvent::Dismissed(DismissCause::Escape));
        app.step(Message::NewEvent);
        app.step(escape());
        assert!(app.state.unsaved.is_none() && app.state.overlay == Overlay::None);

        app.step(Message::NewEvent);
        app.step(Message::EditTitle("Dentist".into()));
        for (message, close) in [
            (escape(), None),
            (Message::CloseWindow(window), Some(window)),
        ] {
            app.step(message);
            assert_eq!(
                app.state.unsaved.as_ref().map(|(close, _)| *close),
                Some(close)
            );
            assert!(app.state.close_state.is_idle());
            let cancel = SaveChangesEvent::Action(SaveChangesAction::Cancel);
            app.step(Message::UnsavedEvent(cancel));
            assert!(matches!(&app.state.overlay, Overlay::Editor(e) if e.title == "Dentist"));
        }
    }
}
