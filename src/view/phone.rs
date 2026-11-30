//! Phone-only layout pieces of the main view.

use enzui_widgets::toolbar_icon::enz_toolbar_icon;
use iced::widget::{container, row};
use iced::{Alignment, Element, Length};

use crate::message::Message;

/// The titlebar's Today / ‹ / › on a phone, at the period they move
pub(super) fn period_heading(heading: Element<'_, Message>) -> Element<'_, Message> {
    let nav = |icon: &'static str, label: &str, msg: Message| {
        enz_toolbar_icon(icon, msg).tooltip(crate::l10n::tr(label)).into_element()
    };
    row![
        container(heading).width(Length::Fill),
        nav("chevron-left", "Previous period", Message::ShiftPeriod(-1)),
        nav("calendar-check", "Today", Message::JumpToday),
        nav("chevron-right", "Next period", Message::ShiftPeriod(1)),
    ]
    .mirrored(crate::l10n::rtl())
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

/// Phone: a sideways swipe moves to the previous / next day, week or month (as the ‹ › buttons
/// do), like Google Calendar
pub(super) fn period_swipe(pane: Element<'_, Message>) -> Element<'_, Message> {
    let (back, forward) = (Message::ShiftPeriod(-1), Message::ShiftPeriod(1));
    let (prev, next) = if crate::l10n::rtl() { (forward, back) } else { (back, forward) };
    enzui_widgets::phone::enz_swipe_pages(pane, Some(prev), Some(next))
}
