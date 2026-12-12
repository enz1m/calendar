//! Event queries, drafts, and import commit.

use super::overlays::{ImportDedupKey, import_dedup_key};
use super::*;

pub(crate) struct RangeEvents {
    pub(crate) by_day: Vec<DayEvents>,
    pub(crate) spans: Vec<Event>,
}

#[derive(Default)]
pub(crate) struct DayEvents {
    pub(crate) events: Vec<Event>,
    pub(crate) chip_count: usize,
}

impl DayEvents {
    fn add_chip(&mut self, event: &Event, date: Date, limit: usize) {
        self.chip_count += 1;
        let key = event_day_sort_key(event, date);
        let index = self
            .events
            .partition_point(|entry| event_day_sort_key(entry, date) <= key);
        if index < limit {
            if self.events.len() == limit {
                self.events.pop();
            }
            self.events.insert(index, event.clone());
        }
    }
}

fn event_day_sort_key(event: &Event, date: Date) -> (bool, i32, u64, Date) {
    let visible_start = if event.date < date {
        0
    } else {
        event.start_minute.get()
    };
    (
        !event.all_day,
        visible_start,
        event.id,
        event.occurrence_key(),
    )
}

fn is_month_span(event: &Event) -> bool {
    event.all_day && event.end_date > event.date
}

fn event_has_day(event: &Event, date: Date) -> bool {
    if event.series_zone.is_some() {
        !event.occurrence_starts_intersecting(date, date).is_empty()
    } else {
        crate::recurrence::has_occurrence_in_range(event, date.add_days(-event.span_days()), date)
    }
}

fn range_len(start: Date, end: Date) -> usize {
    if end < start {
        0
    } else {
        (i64::from(end.to_days()) - i64::from(start.to_days()) + 1) as usize
    }
}

fn day_indexes(start: Date, end: Date, first: Date, last: Date) -> std::ops::Range<usize> {
    let first = first.max(start);
    let last = last.min(end);
    if first > last {
        return 0..0;
    }
    let from = range_len(start, first) - 1;
    from..range_len(start, last)
}

fn occurrence_days(
    event: &Event,
    occurrence: &Event,
    start: Date,
    end: Date,
) -> std::ops::Range<usize> {
    let (mut first, mut last) = (occurrence.date, occurrence.end_date);
    if event.series_zone.is_some() {
        // Each day's recurrence search must be able to reach the source date.
        let on = occurrence.occurrence_key();
        let padding = event.occurrence_zone_padding();
        first = first.max(on.add_days(-padding));
        last = last.min(on.add_days(event.span_days().saturating_add(padding)));
    }
    day_indexes(start, end, first, last)
}

impl AppState {
    #[must_use]
    pub(crate) fn is_visible(&self, event: &Event) -> bool {
        let cal_visible = self
            .calendars
            .iter()
            .find(|c| c.id == event.calendar_id)
            .is_none_or(|c| c.visible);
        let category_visible = event
            .color_category
            .as_ref()
            .is_none_or(|k| !self.hidden_categories.contains(k));
        cal_visible && category_visible
    }

    #[must_use]
    pub(crate) fn events_on(&self, date: Date) -> Vec<Event> {
        let mut out: Vec<Event> = self
            .events
            .iter()
            .filter(|e| self.is_visible(e))
            .flat_map(|e| e.occurrences_intersecting(date, date))
            .collect();
        out.sort_by_key(|event| event_day_sort_key(event, date));
        out
    }

    #[must_use]
    pub(crate) fn events_intersecting(&self, start: Date, end: Date) -> Vec<Event> {
        let mut out: Vec<Event> = self
            .events
            .iter()
            .filter(|e| self.is_visible(e))
            .flat_map(|e| e.occurrences_intersecting(start, end))
            .collect();
        out.sort_by_key(|e| (e.date, !e.all_day, e.start_minute.get(), e.id));
        out
    }

    #[must_use]
    pub(crate) fn days_with_events_in_range(&self, start: Date, end: Date) -> Vec<bool> {
        let days = range_len(start, end);
        let mut occupied = vec![false; days];
        let mut remaining = days;
        for event in self.events.iter().filter(|event| self.is_visible(event)) {
            if remaining == 0 {
                break;
            }
            let mut mark = |range: std::ops::Range<usize>| {
                for slot in &mut occupied[range] {
                    if !*slot {
                        *slot = true;
                        remaining -= 1;
                    }
                }
            };
            if crate::recurrence::needs_daily_queries(event, start, end) {
                for offset in 0..days {
                    if event_has_day(event, start.add_days(offset as i32)) {
                        mark(offset..offset + 1);
                    }
                }
            } else if event.series_zone.is_some() {
                for occurrence in event.occurrences_intersecting(start, end) {
                    mark(occurrence_days(event, &occurrence, start, end));
                }
            } else {
                let span = event.span_days();
                for on in crate::recurrence::occurrences_in_range(event, start.add_days(-span), end)
                {
                    mark(day_indexes(start, end, on, on.add_days(span)));
                }
            }
        }
        occupied
    }

    #[must_use]
    pub(crate) fn range_events(
        &self,
        start: Date,
        end: Date,
        month_chip_limit: Option<usize>,
    ) -> RangeEvents {
        let days = range_len(start, end);
        let mut by_day: Vec<DayEvents> = (0..days).map(|_| DayEvents::default()).collect();
        let mut spans = Vec::new();
        for event in self.events.iter().filter(|event| self.is_visible(event)) {
            if event.outside_range(start, end) {
                continue;
            }
            let daily = crate::recurrence::needs_daily_queries(event, start, end);
            if !daily || month_chip_limit.is_some() {
                for occurrence in event.occurrences_intersecting(start, end) {
                    if month_chip_limit.is_some() && is_month_span(&occurrence) {
                        spans.push(occurrence);
                    } else if !daily {
                        let range = occurrence_days(event, &occurrence, start, end);
                        if let Some(limit) = month_chip_limit {
                            for index in range {
                                by_day[index].add_chip(
                                    &occurrence,
                                    start.add_days(index as i32),
                                    limit,
                                );
                            }
                        } else if let Some((last, earlier)) = by_day[range].split_last_mut() {
                            for slot in earlier {
                                slot.events.push(occurrence.clone());
                            }
                            last.events.push(occurrence);
                        }
                    }
                }
            }
            if daily {
                for (offset, day) in by_day.iter_mut().enumerate() {
                    let date = start.add_days(offset as i32);
                    let occurrences = event.occurrences_intersecting(date, date);
                    if let Some(limit) = month_chip_limit {
                        for occurrence in occurrences.iter().filter(|occ| !is_month_span(occ)) {
                            day.add_chip(occurrence, date, limit);
                        }
                    } else {
                        day.events.extend(occurrences);
                    }
                }
            }
        }
        if month_chip_limit.is_none() {
            for (offset, day) in by_day.iter_mut().enumerate() {
                let date = start.add_days(offset as i32);
                day.events
                    .sort_by_key(|event| event_day_sort_key(event, date));
            }
        }
        spans.sort_by_key(|event| {
            (
                event.date,
                !event.all_day,
                event.start_minute.get(),
                event.id,
            )
        });
        RangeEvents { by_day, spans }
    }

    #[must_use]
    pub(crate) fn has_events_on(&self, date: Date) -> bool {
        self.events
            .iter()
            .any(|event| self.is_visible(event) && event_has_day(event, date))
    }

    #[must_use]
    pub(crate) fn focused_week(&self) -> Vec<Date> {
        week_days(self.focus, self.settings.first_day_of_week)
    }

    #[must_use]
    pub(crate) fn schedule_dates(&self) -> Vec<Date> {
        match self.view {
            View::Day => vec![self.focus],
            _ => self.focused_week(),
        }
    }

    #[must_use]
    pub(crate) fn month_grid(&self) -> MonthGrid {
        MonthGrid::build(
            YearMonth::of(self.focus),
            self.settings.first_day_of_week,
            Default::default(),
        )
    }

    #[must_use]
    pub(crate) fn agenda(&self, days: i32) -> Vec<(Date, Vec<Event>)> {
        let count = days.max(0);
        if count == 0 {
            return Vec::new();
        }
        let end = self.focus.add_days(count - 1);
        let mut result: Vec<_> = self
            .range_events(self.focus, end, None)
            .by_day
            .into_iter()
            .enumerate()
            .filter_map(|(offset, day)| {
                (!day.events.is_empty()).then_some((self.focus.add_days(offset as i32), day.events))
            })
            .collect();
        let extra = (count as usize).saturating_sub(range_len(self.focus, end));
        if extra != 0
            && let Some(last) = result.last().filter(|(date, _)| *date == end).cloned()
        {
            result.extend(std::iter::repeat_n(last, extra));
        }
        result
    }

    #[must_use]
    pub(crate) fn search(&self, query: &str) -> Vec<&Event> {
        let q = enzui_core::text_fold::fold(query.trim());
        if q.is_empty() {
            return Vec::new();
        }
        self.events
            .iter()
            .filter(|e| self.is_visible(e))
            .filter(|e| {
                enzui_core::text_fold::fold(&e.title).contains(&q)
                    || enzui_core::text_fold::fold(&e.location).contains(&q)
                    || enzui_core::text_fold::fold(&e.notes).contains(&q)
            })
            .collect()
    }

    #[must_use]
    pub(crate) fn event(&self, id: u64) -> Option<&Event> {
        self.events.iter().find(|e| e.id == id)
    }

    pub(crate) fn event_mut(&mut self, id: u64) -> Option<&mut Event> {
        self.events.iter_mut().find(|e| e.id == id)
    }

    pub(crate) fn refuse_id_exhaustion(&mut self) {
        self.publish_toast(
            "This calendar has no room for another event.",
            ToastTone::Error,
        );
    }

    #[must_use]
    pub(crate) fn try_mint_id(&mut self) -> Option<u64> {
        let id = self.next_id;
        if id == 0 {
            return None;
        }
        self.next_id = id.checked_add(1).unwrap_or(0);
        Some(id)
    }

    pub(crate) fn backfill_event_uids(&mut self) -> bool {
        let mut changed = false;
        for event in &mut self.events {
            if event
                .uid
                .as_deref()
                .is_some_and(crate::ics_safety::safe_uid)
            {
                continue;
            }
            let replacement = crate::ics_safety::mint_uid();
            if event.uid != replacement {
                event.uid = replacement;
                changed = true;
            }
        }
        changed
    }

    /// Where a new event without a pointer position starts: the next full hour today while
    /// today is on screen, otherwise the start of working hours on the focused day.
    #[must_use]
    pub(crate) fn new_event_slot(&self) -> (Date, i32) {
        let today_shown = match self.view {
            View::Day | View::Week => self.schedule_dates().contains(&self.today),
            _ => self.focus == self.today,
        };
        if !today_shown {
            return (self.focus, self.settings.work_start_minute);
        }
        let next_hour = (self.now_minute.div_euclid(60) + 1) * 60;
        (
            self.today,
            next_hour.min(crate::model::MINUTES_PER_DAY - 60),
        )
    }

    pub(crate) fn try_draft_at(&mut self, date: Date, minute: i32) -> Option<Event> {
        let id = self.try_mint_id()?;
        let cal = self
            .calendars
            .iter()
            .find(|c| c.visible)
            .map_or("cal.home", |c| c.id.as_str())
            .to_owned();
        let start = MinuteOfDay::new(minute);
        Some(Event {
            start_minute: start,
            end_minute: MinuteOfDay::new(start.get() + 60),
            // Locally created UIDs use OS entropy and remain stable across export and re-import.
            uid: crate::ics_safety::mint_uid(),
            ..Event::new(id, cal, date)
        })
    }

    pub(crate) fn commit_import(
        &mut self,
        parsed: crate::ics::ParsedIcs,
        calendar_id: &str,
    ) -> ImportReport {
        let existing: std::collections::HashSet<ImportDedupKey> = self
            .events
            .iter()
            .filter(|e| e.calendar_id.as_str() == calendar_id)
            .flat_map(|event| {
                // Keep content keys alongside minted UIDs so repeated UID-less imports still
                // deduplicate.
                let content = ImportDedupKey::Content(event.import_signature());
                match import_dedup_key(event) {
                    uid @ ImportDedupKey::Uid(..) => vec![uid, content],
                    ImportDedupKey::Content(..) => vec![content],
                }
            })
            .collect();
        // UID-less duplicates in one file stay distinct; repeated UID keys identify the same
        // occurrence.
        let mut admitted_uids: std::collections::HashSet<ImportDedupKey> =
            std::collections::HashSet::new();

        let mut report = ImportReport {
            warnings: parsed.warnings,
            omitted_warnings: parsed.omitted_warnings,
            ..ImportReport::default()
        };

        let events_len = parsed.events.len() as u64;
        if self.next_id == 0 || self.next_id.checked_add(events_len).is_none() {
            report.refused_id_exhaustion = true;
            return report;
        }

        // Overrides follow every parent so each finds its series regardless of file order.
        let (overrides, parents): (Vec<Event>, Vec<Event>) = parsed
            .events
            .into_iter()
            .partition(|ev| ev.recurrence_id.is_some());

        // Resolve anchored endpoints independently into local time to preserve a DST-straddling
        // span.
        for mut ev in parents.into_iter().chain(overrides) {
            calendar_id.clone_into(&mut ev.calendar_id);
            if let (Some(uid), Some(date)) = (&ev.uid, ev.recurrence_id) {
                ev.recurrence_id = Some(self.imported_recurrence_date(
                    calendar_id,
                    uid,
                    date,
                    &parsed.recurrence_instants,
                ));
            }
            if ev.tz_anchor.is_anchored() {
                let start_offset =
                    crate::sysclock::local_offset_at_utc(ev.date, ev.start_minute.get());
                let end_offset =
                    crate::sysclock::local_offset_at_utc(ev.end_date, ev.end_minute.get());
                ev.anchor_utc_to_local(start_offset, end_offset);
            }
            let key = import_dedup_key(&ev);
            let duplicate = existing.contains(&key)
                || (matches!(key, ImportDedupKey::Uid(..)) && !admitted_uids.insert(key.clone()));
            if duplicate {
                report.skipped_duplicates += 1;
                continue;
            }
            // Monthly BYDAY rules expand correctly, so only rules that lose dates count here.
            if ev.recurrence_raw.is_some()
                && !matches!(
                    crate::recurrence::monthly_shape(&ev),
                    crate::recurrence::Shape::MonthlyByDay(_)
                )
            {
                report.unsupported += 1;
            }
            let Some(id) = self.try_mint_id() else {
                report.refused_id_exhaustion = true;
                report.added = 0;
                return report;
            };
            if let (Some(uid), Some(date)) = (&ev.uid, ev.recurrence_id) {
                self.except_series_occurrence(calendar_id, uid, date);
            }
            ev.id = id;
            if ev.uid.is_none() {
                ev.uid = crate::ics_safety::mint_uid();
            }
            self.events.push(ev);
            report.added += 1;
        }
        for (uid, date) in &parsed.cancelled_occurrences {
            let date =
                self.imported_recurrence_date(calendar_id, uid, *date, &parsed.recurrence_instants);
            self.except_series_occurrence(calendar_id, uid, date);
        }

        report
    }

    fn imported_recurrence_date(
        &self,
        calendar_id: &str,
        uid: &str,
        date: Date,
        instants: &std::collections::BTreeMap<(String, Date), i64>,
    ) -> Date {
        let Some(&instant) = instants.get(&(uid.to_owned(), date)) else {
            return date;
        };
        self.events
            .iter()
            .find(|event| {
                event.calendar_id == calendar_id
                    && event.recurrence_id.is_none()
                    && event.uid.as_deref() == Some(uid)
                    && event.series_zone.is_some()
            })
            .and_then(|event| event.series_zone.as_ref()?.date_at(instant))
            .unwrap_or(date)
    }

    fn except_series_occurrence(&mut self, calendar_id: &str, uid: &str, date: Date) {
        let series = self.events.iter_mut().find(|event| {
            event.calendar_id == calendar_id
                && event.recurrence_id.is_none()
                && event.recurrence != crate::model::Recurrence::None
                && event.uid.as_deref() == Some(uid)
        });
        if let Some(series) = series
            && !series.exceptions.contains(&date)
        {
            series.exceptions.push(date);
        }
    }
}
