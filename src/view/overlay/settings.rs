//! Settings dialog and the calendars page.

use super::*;

pub(crate) fn settings(app: &AppState) -> Element<'_, Message> {
    let s = &app.settings;

    // Settings menu option order must match the stored indices.
    let week = {
        let idx = week_start_index(s.first_day_of_week);
        let options: Vec<(String, Message)> = WEEK_START_LABELS
            .iter()
            .enumerate()
            .map(|(i, _label)| {
                (
                    crate::model::weekday_full(enzui_core::civil_date::Weekday::ALL[i]),
                    Message::SetFirstDayOfWeek(i),
                )
            })
            .collect();
        enz_preferences_row(crate::l10n::tr("Week Start"))
            .icon("calendar-range")
            .value_menu(
                crate::model::weekday_full(enzui_core::civil_date::Weekday::ALL[idx]),
                app.settings_menu_open == Some(crate::state::SettingsMenu::WeekStart),
                Message::OpenSettingsMenu(crate::state::SettingsMenu::WeekStart),
                Message::CloseSettingsMenus,
                options,
            )
            .into_element()
    };

    let time_format = {
        let idx = time_format_index(s.time_format);
        let options: Vec<(String, Message)> = TIME_FORMAT_LABELS
            .iter()
            .enumerate()
            .map(|(i, label)| (crate::l10n::tr(label), Message::SetTimeFormat(i)))
            .collect();
        enz_preferences_row(crate::l10n::tr("Time Format"))
            .icon("clock")
            .value_menu(
                crate::l10n::tr(TIME_FORMAT_LABELS[idx]),
                app.settings_menu_open == Some(crate::state::SettingsMenu::TimeFormat),
                Message::OpenSettingsMenu(crate::state::SettingsMenu::TimeFormat),
                Message::CloseSettingsMenus,
                options,
            )
            .into_element()
    };

    let hours = {
        let end = s.work_end_minute;
        let start = s.work_start_minute;
        let fmt = app.time_format();
        let (start_fmt, end_fmt) = (fmt.clone(), fmt.clone());
        enz_row_card([
            (
                0,
                enz_preferences_row(crate::l10n::tr("Working hours start"))
                    .icon("sunrise")
                    .control(
                        enz_stepper(start, move |v| Message::SetWorkHours(v, end))
                            .aria_label(crate::l10n::tr("Working hours start"))
                            .id(iced::advanced::widget::Id::new("calendar-work-start"))
                            .min(0)
                            .max(23 * 60)
                            .step(60)
                            .value_text(crate::time_entry::work_hour_text(start, &fmt))
                            .parse_value_text(move |text| {
                                crate::time_entry::parse_work_hour(text, &start_fmt, false)
                            }),
                    )
                    .into_element(),
            ),
            (
                1,
                enz_preferences_row(crate::l10n::tr("Working hours end"))
                    .icon("sunset")
                    .control(
                        enz_stepper(end, move |v| Message::SetWorkHours(start, v))
                            .aria_label(crate::l10n::tr("Working hours end"))
                            .id(iced::advanced::widget::Id::new("calendar-work-end"))
                            .min(60)
                            .max(24 * 60)
                            .step(60)
                            .value_text(crate::time_entry::work_hour_text(end, &fmt))
                            .parse_value_text(move |text| {
                                crate::time_entry::parse_work_hour(text, &end_fmt, true)
                            }),
                    )
                    .into_element(),
            ),
        ])
    };

    let mut zone_rows = vec![(
        0,
        enz_preferences_row(crate::l10n::tr("Secondary timezone"))
            .icon("globe")
            .subtitle(crate::l10n::tr(
                "Show the hours of another place beside your own.",
            ))
            .switch(s.show_secondary_tz, Message::SetShowSecondaryTz)
            .into_element(),
    )];
    if s.show_secondary_tz {
        static PLACES: std::sync::LazyLock<Vec<(String, String)>> =
            std::sync::LazyLock::new(|| {
                let mut places: Vec<_> = jiff::tz::db()
                    .available()
                    .filter_map(|zone| {
                        let name = zone.to_string();
                        let (region, _) = name.rsplit_once('/')?;
                        if matches!(region, "Etc" | "SystemV") {
                            return None;
                        }
                        let label = format!(
                            "{} · {}",
                            crate::model::place_name(&name),
                            region.replace('_', " ")
                        );
                        Some((name, label))
                    })
                    .collect();
                places.sort_by(|a, b| a.1.cmp(&b.1));
                places
            });
        let mut labels = vec![crate::model::secondary_tz_label(
            s.secondary_tz_offset_minutes,
        )];
        labels.extend(PLACES.iter().map(|(_, label)| label.clone()));
        let selected = PLACES
            .iter()
            .position(|(name, _)| Some(name) == s.secondary_place.as_ref());
        let (offset, label) = s.secondary_ruler(app.focus);
        let description = if selected.is_some() {
            format!(
                "{} h · {}",
                crate::model::secondary_tz_label(offset).trim_start_matches("UTC"),
                crate::l10n::tr("Follows local clock changes.")
            )
        } else {
            crate::l10n::tr("Fixed offset")
        };
        zone_rows.push((
            1,
            enz_preferences_row(crate::l10n::tr("Place"))
                .icon("clock")
                .subtitle(description)
                .control(
                    enz_combo_box("", labels, None, |_| Message::SetSecondaryPlace(None))
                        .aria_label(crate::l10n::tr("Place"))
                        .selected_index(Some(selected.map_or(0, |i| i + 1)))
                        .shown_as(label)
                        .on_select_index(move |i| {
                            Message::SetSecondaryPlace(
                                i.checked_sub(1)
                                    .and_then(|i| PLACES.get(i).map(|(name, _)| name.clone())),
                            )
                        })
                        .searchable(app.place_query.clone(), Message::PlaceQuery)
                        .width(Length::Fixed(165.0))
                        .popup_width(280.0),
                )
                .into_element(),
        ));
    }

    let week_numbers = enz_preferences_row(crate::l10n::tr("Week numbers"))
        .icon("hash")
        .subtitle(crate::l10n::tr(
            "Show ISO week numbers in the Month grid and beside the Week and Day headings.",
        ))
        .switch(s.show_week_numbers, Message::SetShowWeekNumbers)
        .into_element();

    let reminders = section(
        crate::l10n::tr("Reminders"),
        enz_text(crate::l10n::tr(if enzui_core::portal::sandbox::is_sandboxed(
            &enzui_core::portal::sandbox::SandboxEvidence::from_host(),
        ) {
            "After you close Calendar, it keeps running without a window to deliver reminders and starts at login while reminders are scheduled. You can snooze or dismiss reminders in the app or desktop notifications."
        } else {
            "Calendar can schedule the next reminder while closed when your desktop supports it. \
             If background reminders are unavailable, keep Calendar open. \
             You can snooze or dismiss reminders in the app or desktop notifications."
        }))
        .size(TextSize::Caption)
        .tone(TextTone::Muted)
        .into_element(),
    );

    let body = enz_row_page([
        enz_row_card([(0, week), (1, time_format), (2, week_numbers)]),
        section(crate::l10n::tr("Working Hours"), hours),
        enz_row_card(zone_rows),
        reminders,
    ]);

    let builder = enz_settings_dialog::<Message>(true, app.window_size())
        .title(crate::l10n::tr(SETTINGS_TITLE))
        .page_sidebar()
        .page(
            SettingsPage::new(
                SettingsTab::General.id(),
                crate::l10n::tr(SettingsTab::General.title()),
            )
            .icon("settings"),
            body,
        )
        .page(
            SettingsPage::new(
                SettingsTab::Calendars.id(),
                crate::l10n::tr(SettingsTab::Calendars.title()),
            )
            .icon("calendar-days"),
            calendars_page(app),
        )
        .page_lazy(enzui_widgets::about_dialog::about_page(), || {
            crate::about::INFO.page(Message::AboutLink)
        })
        .selected(app.settings_tab.id())
        .on_select(Message::SelectSettingsPage)
        .page_id_prefix(SETTINGS_ID_PREFIX);

    builder.into_presented_surface(Some(Box::new(|| Message::CloseOverlay)))
}

fn section<'a>(title: String, content: Element<'a, Message>) -> Element<'a, Message> {
    enz_row_section(content).title(title).into_element()
}

fn calendars_page(app: &AppState) -> Element<'_, Message> {
    let rows = app.calendars.iter().enumerate().map(|(index, c)| {
        let id = c.id.clone();
        let row = enz_preferences_row(c.name.as_str())
            .subtitle(c.section.as_str())
            .icon("calendar")
            .switch(c.visible, move |_| Message::ToggleCalendar(id.clone()))
            .suffix(
                enz_button(
                    crate::l10n::tr("Edit"),
                    Message::Calendar(crate::calendars::Action::Edit(c.id.clone())),
                )
                .kind(ButtonKind::Quiet)
                .id(iced::advanced::widget::Id::from(format!(
                    "calendar-edit-{}",
                    c.id
                )))
                .size(ButtonSize::Sm),
            )
            .into_element();
        (index, row)
    });
    let calendars = enz_row_section(enz_row_card(rows))
        .note(crate::l10n::tr(
            "Turn a calendar off to hide its events everywhere.",
        ))
        .into_element();

    let actions = enz_row_card([
        (
            0,
            enz_preferences_row(crate::l10n::tr("Add calendar"))
                .icon("calendar-plus")
                .subtitle(crate::l10n::tr(
                    "Create an empty calendar to file events under.",
                ))
                .action(crate::l10n::tr("Add"), Message::AddCalendar)
                .into_element(),
        ),
        (
            1,
            enz_preferences_row(crate::l10n::tr("Import events"))
                .icon("download")
                .subtitle(crate::l10n::tr(
                    "Read events from an .ics file into your calendars.",
                ))
                .action(crate::l10n::tr("Import\u{2026}"), Message::ImportEvents)
                .into_element(),
        ),
        (
            2,
            enz_preferences_row(crate::l10n::tr("Export events"))
                .icon("upload")
                .subtitle(crate::l10n::tr(
                    "Save your visible calendars' events to an .ics file.",
                ))
                .action(crate::l10n::tr("Export\u{2026}"), Message::ExportEvents)
                .into_element(),
        ),
    ]);

    enz_row_page([
        calendars,
        section(crate::l10n::tr("Add, import and export"), actions),
    ])
}
