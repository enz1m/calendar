//! Phone-only message handling: the system Back.

use super::*;

impl App {
    // Phone Back: the top thing closes first (file chooser, menu, dialog or popover,
    // sidebar drawer); with nothing open nothing redraws and the compositor leaves the app
    pub(super) fn phone_back(&mut self) -> Task<Message> {
        if self.state.unsaved.is_some() {
            use enzui_widgets::save_changes_dialog::{SaveChangesAction, SaveChangesEvent};
            return self.update(Message::UnsavedEvent(SaveChangesEvent::Action(
                SaveChangesAction::Cancel,
            )));
        }
        if self.picker.fallback_is_open() {
            let generation = self.picker.generation();
            return self.update(Message::ChooserEvent(
                generation,
                enzui_widgets::file_chooser::FallbackEvent::Cancel,
            ));
        }
        if self.state.menu.is_open() {
            self.state.menu.close();
            return Task::none();
        }
        if self.state.titlebar_overflow_open {
            return self.update(Message::CloseTitlebarOverflow);
        }
        // in Settings: the calendar editor (its removal confirm first) closes,
        // then a settings dropdown
        if self.state.overlay == Overlay::Settings {
            if let Some(draft) = &self.state.calendar_editor {
                use crate::calendars::Action;
                let action = if draft.removing {
                    Action::Back
                } else {
                    Action::Cancel
                };
                return self.update(Message::Calendar(action));
            }
            if self.state.settings_menu_open.is_some() {
                return self.update(Message::CloseSettingsMenus);
            }
        }
        use state::DateField;
        for field in [DateField::Start, DateField::End, DateField::Until] {
            if self.state.editor_pickers.get(field).is_open() {
                return self.update(Message::EditorDatePicker(
                    field,
                    enzui_widgets::date_picker::DatePickerEvent::Dismissed,
                ));
            }
        }
        // Go through the same unsaved-event check as the close button.
        if self.state.overlay != Overlay::None {
            return self.update(Message::CloseOverlay);
        }
        let before = self.nav;
        self.nav.dismiss_overlay();
        if self.nav == before {
            return Task::none();
        }
        Task::none()
    }
}
