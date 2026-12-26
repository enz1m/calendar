//! Titlebar: controls, actions, and overflow.

use super::*;

pub(super) fn titlebar(app: &AppState) -> Element<'_, Message> {
    let density = app.content_density();
    let switcher_width = enzui_theme::text_scale::ui_px(if density == Density::Phone {
        100.0
    } else {
        110.0
    });

    let control = enzui_widgets::window_controls::default_control_size();
    // Search and both arrows move into the menu when there is no room for them.
    // (A phone keeps search in the bar: its arrows are beside the period label.)
    let phone = density == Density::Phone;
    let tight = !phone && app.window_width < switcher_width + 7.0 * control;

    let switcher: Element<'_, Message> = if density.switcher_is_dropdown() {
        let label = |view: View| {
            crate::l10n::tr(if view == View::Week && density.week_columns() == 3 {
                "3 days"
            } else {
                view.label()
            })
        };
        let options: Vec<String> = View::ALL
            .iter()
            .map(|view| label(*view))
            .collect();
        enz_combo_box("", options, None, |_| Message::SelectView(app.view))
            .selected_index(View::ALL.iter().position(|view| *view == app.view))
            .on_select_index(Message::SelectViewIndex)
            .placeholder(label(app.view))
            .aria_label(crate::l10n::tr("Calendar view"))
            .id(iced::advanced::widget::Id::new("calendar-view-selector"))
            .size(TextFieldSize::Sm)
            // a phone's app bar: a plain "Week ⌄" (text and chevron), not a boxed field
            .variant(if enzui_widgets::phone::is_phone() {
                enzui_widgets::tokens::FieldVariant::Inline
            } else {
                enzui_widgets::tokens::FieldVariant::default()
            })
            .titlebar()
            .radius(enzui_theme::text_defaults::shape_radius(|_| {
                enzui_theme::RadiusStep::Full
            }))
            .width(Length::Fixed(switcher_width))
            .into()
    } else {
        enz_view_switcher(
            View::ALL
                .iter()
                .map(|v| SwitcherPage::new(v.label().to_lowercase(), crate::l10n::tr(v.label())))
                .collect(),
            View::ALL.iter().position(|v| *v == app.view).unwrap_or(1),
            Message::SelectViewIndex,
        )
        .aria_label(crate::l10n::tr("Calendar view"))
        .size(TextFieldSize::Sm)
        .titlebar()
        .into()
    };

    enz_title_bar()
        .leading(switcher)
        .push(
            container((!tight).then(|| titlebar_search(app)))
                .width(Length::Fill)
                .align_x(Alignment::End),
        )
        // The view selector and search stay readable; buttons fold into the menu first.
        .fluid_content(match (density.switcher_is_dropdown(), tight) {
            (true, true) => switcher_width,
            (true, false) => switcher_width + control + enzui_theme::spacing::SpaceToken::Md.px(),
            (false, _) => control,
        })
        .actions(titlebar_actions(tight, phone), Message::ToggleTitlebarOverflow)
        .action_dismiss(Message::CloseTitlebarOverflow)
        .overflow_open(app.titlebar_overflow_open)
        .action_overflow_trigger_id(titlebar_overflow_button_id())
        .action_menu_id_prefix("calendar-titlebar-actions")
        .id("calendar-app-window")
        .into_element()
}

/// On a phone the period navigation (Today, ‹, ›) sits beside the period label under the bar
/// (`period_nav`), leaving the bar room for the view picker, search and New event at touch size.
fn titlebar_actions<'a>(tight: bool, phone: bool) -> Vec<TitlebarActionItem<'a, Message>> {
    use enzui_core::action_overflow::{Descriptor, Presentation, VisibilityPriority};
    const ARROWS: u32 = 2;
    // Today and New event move into the menu before the arrows do.
    let action = |id, icon: &'static str, label: String, message: Message, priority| {
        let descriptor = Descriptor::new(id)
            .with_presentation(Presentation::Compact)
            .with_priority(VisibilityPriority(priority));
        TitlebarActionItem::command(
            if tight && priority == ARROWS {
                descriptor.always_overflow()
            } else {
                descriptor
            },
            enzui_core::Action::new(id, message)
                .with_label(label)
                .with_icon(enzui_core::Icon::named(icon)),
        )
    };
    let search = tight.then(|| {
        TitlebarActionItem::command(
            Descriptor::new("calendar.search").always_overflow(),
            enzui_core::Action::new("calendar.search", Message::OpenSearch)
                .with_label(crate::l10n::tr("Search"))
                .with_icon(enzui_core::Icon::named("search")),
        )
    });
    let mut actions = vec![
        action(
            "calendar.today",
            "calendar-check",
            crate::l10n::tr("Today"),
            Message::JumpToday,
            0,
        ),
        action(
            "calendar.previous-period",
            "chevron-left",
            crate::l10n::tr("Previous period"),
            Message::ShiftPeriod(-1),
            ARROWS,
        ),
        action(
            "calendar.next-period",
            "chevron-right",
            crate::l10n::tr("Next period"),
            Message::ShiftPeriod(1),
            ARROWS,
        ),
        action(
            "calendar.new-event",
            "plus",
            crate::l10n::tr("New event"),
            Message::NewEvent,
            1,
        ),
    ];
    if phone {
        actions.drain(..actions.len() - 1);
    }
    actions.splice(0..0, search);
    actions
}

fn titlebar_search(app: &AppState) -> Element<'_, Message> {
    use enzui_widgets::{
        search_field::enz_titlebar_search,
        suggestion_list::{SuggestionOption, enz_suggestion_list},
    };
    let fmt = app.time_format();
    let options = app
        .search(&app.search_query)
        .iter()
        .take(TITLEBAR_SEARCH_MAX_RESULTS)
        .map(|e| {
            let time = e
                .next_display_occurrence(app.today)
                .unwrap_or_else(|| e.occurrence_on(e.date));
            let subtitle = format!(
                "{}, {}",
                search_result_date_label(e, app.today),
                time.time_label(&fmt)
            );
            SuggestionOption::new(e.id.to_string(), e.title.clone(), e.id).subtitle(subtitle)
        })
        .collect();
    let results = enz_suggestion_list(options, |id: &u64| Message::JumpToEvent(*id))
        .embedded(true)
        .show_empty(true)
        .empty_text(crate::l10n::tr("No matching events"))
        .list_label(crate::l10n::tr("Search results"))
        .id_prefix("calendar-search-result");
    enz_titlebar_search(&app.search_query, Message::SearchChanged)
        .placeholder(crate::l10n::tr("Search events…"))
        .id(iced::advanced::widget::Id::new("calendar-titlebar-search"))
        .on_submit(Message::OpenSearch)
        .results(results)
        .into_element()
}

pub(crate) fn search_result_date_label(
    e: &crate::model::Event,
    today: enzui_core::civil_date::Date,
) -> String {
    if e.recurrence != crate::model::Recurrence::None
        && let Some(next) = e.next_display_occurrence(today)
    {
        crate::l10n::format(
            "Next: {}",
            &[("arg0", (date_label(next.date)).as_str().into())],
        )
    } else {
        date_label(e.occurrence_on(e.date).date)
    }
}
