//! Phone-only message handling: the system Back.

use super::*;

impl App {
    // Phone Back: the top thing closes first (file chooser, menu, dialog or popover,
    // sidebar drawer); with nothing open nothing redraws and the compositor leaves the app
    pub(super) fn phone_back(&mut self) -> Task<Message> {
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
        // in Settings: the calendar editor (its removal confirm, its dropdown) closes
        // first, then a settings dropdown, then a page goes back to the page list
        if self.state.overlay == Overlay::Settings {
            if let Some(draft) = &self.state.calendar_editor {
                use crate::calendars::Action;
                let action = if draft.destination_open {
                    Action::CloseDestination
                } else if draft.removing {
                    Action::Back
                } else {
                    Action::Cancel
                };
                return self.update(Message::Calendar(action));
            }
            if self.state.settings_menu_open.is_some() {
                return self.update(Message::CloseSettingsMenus);
            }
            if self.state.settings_page_open {
                return self.update(Message::SettingsStackedBack);
            }
        }
        if self.state.overlay_focus.is_some() {
            return self.reduce_overlay_host(
                enzui_widgets::modal_host::ModalHostEvent::Dismissed(
                    enzui_core::modal::DismissCause::Escape,
                ),
            );
        }
        if self.state.overlay != Overlay::None {
            self.state.overlay = Overlay::None;
            self.state.selected = None;
            return Task::none();
        }
        let before = self.nav;
        self.nav.dismiss_overlay();
        if self.nav == before {
            return Task::none();
        }
        Task::none()
    }
}
