//! Day and Week schedule columns, blocks, and responsive date paging.

use enzui_core::schedule::{EventId, ScheduleNow};
use enzui_widgets::schedule::{
    ScheduleBlock, ScheduleColumn, ScheduleConfig, ScheduleTokens, enz_schedule,
};
use iced::{Element, Length};

use crate::message::Message;
use crate::model::{View, weekday_abbr};
use crate::state::AppState;

pub(crate) fn schedule<'a>(
    app: &'a AppState,
    theme: &enzui_theme::EnzTheme,
) -> Element<'a, Message> {
    let density = app.content_density();
    let dates = visible_dates(app);

    let columns = schedule_columns(app, &dates);
    let blocks = blocks_for_dates(app, &dates);

    let now = dates
        .iter()
        .position(|d| *d == app.today)
        .map(|col| ScheduleNow::new(app.now_minute, col));

    enz_schedule(columns, blocks, Message::Schedule)
        .id_prefix("calendar-schedule")
        .config(schedule_config(app))
        .tokens(ScheduleTokens {
            block_radius: 0.0,
            ..ScheduleTokens::from_palette(&theme.palette)
        })
        .now(now)
        .compact(density.schedule_compact())
        .all_day_label(crate::l10n::tr("All day"))
        .initial_scroll_minute(Some(initial_scroll_minute(app, &dates)))
        .label(crate::l10n::tr(match app.view {
            View::Day => "Day schedule",
            _ => "Week schedule",
        }))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

// Today's column opens an hour before the current time; other weeks open at working hours.
pub(crate) fn initial_scroll_minute(app: &AppState, dates: &[enzui_core::civil_date::Date]) -> i32 {
    let anchor = if dates.contains(&app.today) {
        app.now_minute
    } else {
        app.settings.work_start_minute
    };
    (anchor - 60).max(0)
}

pub(crate) fn schedule_columns(
    app: &AppState,
    dates: &[enzui_core::civil_date::Date],
) -> Vec<ScheduleColumn> {
    let mark_selected = dates.len() > 1;
    dates
        .iter()
        .map(|d| {
            ScheduleColumn::new(weekday_abbr(d.weekday()), crate::l10n::number(d.day()))
                .today(*d == app.today)
                .selected(mark_selected && *d == app.focus)
        })
        .collect()
}

pub(crate) fn schedule_config(app: &AppState) -> ScheduleConfig {
    let density = app.content_density();
    let secondary = (app.settings.show_secondary_tz && density.allows_secondary_tz())
        .then(|| app.settings.secondary_ruler(app.focus));
    ScheduleConfig {
        work_start_minute: app.settings.work_start_minute,
        work_end_minute: app.settings.work_end_minute,
        secondary_offset_minutes: secondary.as_ref().map(|v| v.0),
        secondary_label: secondary.map(|v| v.1),
        ..ScheduleConfig::default()
    }
}

pub(crate) fn visible_dates(app: &AppState) -> Vec<enzui_core::civil_date::Date> {
    let density = app.content_density();
    let mut dates = app.schedule_dates();
    // Compact Week pages advance by their visible three-day span, including across week boundaries.
    if app.view == View::Week && dates.len() > density.week_columns() {
        let want = density.week_columns();
        dates = (0..want)
            .map(|offset| app.focus.add_days(offset as i32))
            .collect();
    }
    dates
}

pub(crate) fn blocks_for_dates(
    app: &AppState,
    dates: &[enzui_core::civil_date::Date],
) -> Vec<ScheduleBlock> {
    let mut blocks = Vec::new();
    if let (Some(first), Some(last)) = (dates.first().copied(), dates.last().copied()) {
        for mut e in app.events_intersecting(first, last) {
            let Some(key) = app.schedule_block_id(e.id, e.occurrence_key()) else {
                continue;
            };
            let id = EventId(key);
            use enzui_core::schedule::ScheduleProposal;
            match app.schedule_preview {
                Some(ScheduleProposal::Move {
                    id: moving,
                    column_offset,
                    new_start_minute,
                    ..
                }) if id == moving => {
                    crate::translate_move(&mut e, column_offset, new_start_minute);
                }
                Some(ScheduleProposal::Resize {
                    id: resizing,
                    new_end_minute,
                    ..
                }) if id == resizing => {
                    e.end_minute = crate::model::MinuteOfDay::new(new_end_minute);
                }
                _ => {}
            }
            let visible_start = e.date.max(first);
            let visible_end = e.end_date.min(last);
            let start_col =
                usize::try_from(visible_start.to_days() - first.to_days()).unwrap_or_default();
            let end_col =
                usize::try_from(visible_end.to_days() - first.to_days()).unwrap_or(start_col);
            let color = e.color(&app.calendars);
            let selected = app.selected == Some(e.id);
            let spans_days = start_col != end_col || e.date != e.end_date;
            let block = if e.all_day {
                (if spans_days {
                    ScheduleBlock::all_day_span(id, start_col, end_col)
                } else {
                    ScheduleBlock::all_day(id, start_col)
                })
                .title(e.title.clone())
                .color(color)
                .selected(selected)
            } else {
                let start_minute = if e.date < first {
                    0
                } else {
                    e.start_minute.get()
                };
                let end_minute = if e.end_date > last {
                    crate::model::MINUTES_PER_DAY
                } else {
                    e.end_minute.get()
                };
                (if spans_days {
                    ScheduleBlock::timed_span(id, start_col, start_minute, end_col, end_minute)
                } else {
                    ScheduleBlock::timed(id, start_col, start_minute, end_minute)
                })
                .title(e.title.clone())
                .subtitle(if e.location.is_empty() {
                    e.time_label(&app.time_format())
                } else {
                    format!("{} · {}", e.time_label(&app.time_format()), e.location)
                })
                .color(color)
                .selected(selected)
            };
            blocks.push(block);
        }
    }
    app.retain_schedule_blocks(blocks.iter().map(|block| block.id.get()));
    blocks
}
