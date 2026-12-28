//! Event identities, recurrence queries, and UTC endpoint anchors.

use super::*;

#[derive(Debug, Clone, PartialEq, Hash)]
pub(crate) struct Event {
    pub id: u64,
    pub calendar_id: String,
    pub title: String,
    pub location: String,
    pub notes: String,
    pub url: String,
    pub invitees: String,
    pub organizer: String,
    pub all_day: bool,
    pub date: Date,
    pub end_date: Date,
    pub start_minute: MinuteOfDay,
    pub end_minute: MinuteOfDay,
    pub recurrence: Recurrence,
    pub recurrence_until: Option<Date>,
    pub recurrence_count: Option<u32>,
    pub recurrence_interval: u32,
    pub exceptions: Vec<Date>,
    pub alert: Option<i32>,
    pub color_category: Option<String>,
    pub tz_anchor: TzAnchor,
    pub recurrence_weekdays: Vec<Weekday>,
    pub recurrence_week_start: Weekday,
    pub recurrence_raw: Option<String>,
    pub uid: Option<String>,
    pub recurrence_id: Option<Date>,
    pub series_zone: Option<crate::ics::SeriesZone>,
    // Set on a projected occurrence only. Actions keep the source date as their identity.
    pub occurrence_date: Option<Date>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub(crate) enum TzAnchor {
    #[default]
    Floating,
    FixedUtc {
        start_minutes: i32,
        end_minutes: i32,
    },
}

impl TzAnchor {
    #[must_use]
    pub(crate) fn offsets(self) -> Option<(i32, i32)> {
        match self {
            TzAnchor::Floating => None,
            TzAnchor::FixedUtc {
                start_minutes,
                end_minutes,
            } => Some((start_minutes, end_minutes)),
        }
    }

    #[must_use]
    pub(crate) fn is_anchored(self) -> bool {
        matches!(self, TzAnchor::FixedUtc { .. })
    }
}

fn valid_host(host: &str) -> bool {
    if host.contains(':') || host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return host.parse::<std::net::IpAddr>().is_ok();
    }
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

impl Event {
    pub(crate) fn editor_url(&self, original: Option<&Self>) -> Option<String> {
        use enzui_core::url_policy::UrlPolicy;

        if original.is_some_and(|event| event.url == self.url) {
            return Some(self.url.clone());
        }
        let input = self.url.trim();
        if input.is_empty() {
            return Some(String::new());
        }
        let explicit = input.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
        });
        let url = if explicit {
            input.to_owned()
        } else {
            format!("https://{input}")
        };
        if url.len() > crate::persistence::MAX_EVENT_TEXT_FIELD_BYTES
            || url.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        let policy = UrlPolicy {
            allow_http: true,
            ..UrlPolicy::DEFAULT
        };
        let parsed = policy.check_url(&url).ok()?;
        let host = parsed.host();
        (valid_host(host) && (explicit || host.contains(['.', ':']) || host == "localhost"))
            .then_some(url)
    }

    pub(crate) fn valid_invitees(&self, original: Option<&Self>) -> bool {
        original.is_some_and(|event| event.invitees == self.invitees)
            || self.invitees.trim().is_empty()
            || self.invitees.split(',').map(str::trim).all(|address| {
                crate::ics_safety::safe_cal_address(address)
                    && address.split_once('@').is_some_and(|(local, domain)| {
                        !local.starts_with('.')
                            && !local.ends_with('.')
                            && !local.contains("..")
                            && !local.contains(['(', ')', '[', ']'])
                            && valid_host(domain)
                    })
            })
    }

    /// Whether the event holds anything the editor shows only under More details.
    #[must_use]
    pub(crate) fn has_details(&self) -> bool {
        self.color_category.is_some()
            || [&self.url, &self.organizer, &self.invitees, &self.notes]
                .iter()
                .any(|text| !text.is_empty())
    }

    #[must_use]
    pub(crate) fn new(id: u64, calendar_id: impl Into<String>, date: Date) -> Self {
        Self {
            id,
            calendar_id: calendar_id.into(),
            title: String::new(),
            location: String::new(),
            notes: String::new(),
            url: String::new(),
            invitees: String::new(),
            organizer: String::new(),
            all_day: false,
            date,
            end_date: date,
            start_minute: MinuteOfDay::hm(9, 0),
            end_minute: MinuteOfDay::hm(10, 0),
            recurrence: Recurrence::None,
            recurrence_until: None,
            recurrence_count: None,
            recurrence_interval: 1,
            exceptions: Vec::new(),
            alert: None,
            color_category: None,
            tz_anchor: TzAnchor::Floating,
            recurrence_weekdays: Vec::new(),
            recurrence_week_start: Weekday::Monday,
            recurrence_raw: None,
            uid: None,
            recurrence_id: None,
            series_zone: None,
            occurrence_date: None,
        }
    }

    #[must_use]
    pub(crate) fn has_valid_range(&self) -> bool {
        self.end_date > self.date
            || self.end_date == self.date
                && (self.all_day || self.end_minute.get() >= self.start_minute.get())
    }

    #[must_use]
    pub(crate) fn duration_minutes(&self) -> i32 {
        let days = i64::from((self.end_date.to_days() - self.date.to_days()).max(0));
        let minutes = days * i64::from(MINUTES_PER_DAY)
            + i64::from(self.end_minute.get() - self.start_minute.get());
        i32::try_from(minutes.max(0)).unwrap_or(i32::MAX)
    }

    pub(crate) fn set_duration_minutes(&mut self, duration: i32) {
        let per_day = i64::from(MINUTES_PER_DAY);
        let start = i64::from(self.start_minute.get());
        let total = start + i64::from(duration.max(0));
        let mut days = total.div_euclid(per_day);
        let mut minute = total.rem_euclid(per_day);
        // A midnight end belongs to the prior day at 24:00 and must not create another day segment.
        if minute == 0 && total > start {
            days -= 1;
            minute = per_day;
        }
        self.end_date = self.date.add_days(i32::try_from(days).unwrap_or(i32::MAX));
        self.end_minute = MinuteOfDay::new(i32::try_from(minute).unwrap_or(MINUTES_PER_DAY));
    }

    #[must_use]
    pub(crate) fn span_days(&self) -> i32 {
        (self.end_date.to_days() - self.date.to_days()).max(0)
    }

    pub(crate) fn shift_wallclock(&mut self, start_delta: i32, end_delta: i32) {
        if start_delta == 0 && end_delta == 0 {
            return;
        }
        let per_day = i64::from(MINUTES_PER_DAY);
        let shift = |date: Date, minute: i32, delta: i32| -> (Date, i32) {
            let total = i64::from(date.to_days()) * per_day + i64::from(minute) + i64::from(delta);
            (
                Date::from_days(i32::try_from(total.div_euclid(per_day)).unwrap_or(i32::MAX)),
                total.rem_euclid(per_day) as i32,
            )
        };
        let (new_date, new_start) = shift(self.date, self.start_minute.get(), start_delta);
        let (new_end_date, new_end) = shift(self.end_date, self.end_minute.get(), end_delta);
        let carry = new_date.to_days() - self.date.to_days();
        self.date = new_date;
        self.start_minute = MinuteOfDay::new(new_start);
        self.end_date = new_end_date;
        self.end_minute = MinuteOfDay::new(new_end);
        if let Some(until) = self.recurrence_until {
            self.recurrence_until = Some(until.add_days(carry));
        }
        for exception in &mut self.exceptions {
            *exception = exception.add_days(carry);
        }
    }

    pub(crate) fn anchor_utc_to_local(&mut self, start_offset: i32, end_offset: i32) {
        self.shift_wallclock(start_offset, end_offset);
        self.tz_anchor = TzAnchor::FixedUtc {
            start_minutes: start_offset,
            end_minutes: end_offset,
        };
    }

    pub(crate) fn reproject_fixed_utc(&mut self, offset_at: impl Fn(Date, i32) -> i32) {
        let TzAnchor::FixedUtc {
            start_minutes,
            end_minutes,
        } = self.tz_anchor
        else {
            return;
        };
        self.shift_wallclock(-start_minutes, -end_minutes);
        let new_start = offset_at(self.date, self.start_minute.get());
        let new_end = offset_at(self.end_date, self.end_minute.get());
        self.anchor_utc_to_local(new_start, new_end);
    }

    #[must_use]
    pub(crate) fn import_signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.title.hash(&mut h);
        self.date.to_days().hash(&mut h);
        self.end_date.to_days().hash(&mut h);
        self.all_day.hash(&mut h);
        self.start_minute.get().hash(&mut h);
        self.end_minute.get().hash(&mut h);
        (self.recurrence as u8).hash(&mut h);
        h.finish()
    }

    pub(crate) fn color(&self, calendars: &[Calendar]) -> Color {
        if let Some(key) = &self.color_category {
            return palette_color(key);
        }
        calendars
            .iter()
            .find(|c| c.id == self.calendar_id)
            .map_or_else(|| palette_color(""), |c| palette_color(&c.color))
    }

    #[must_use]
    pub(crate) fn time_label(&self, fmt: &TimeFormat) -> String {
        if self.all_day {
            crate::l10n::tr("All day")
        } else {
            let half = |minute: MinuteOfDay| minute.get() / (12 * 60);
            // "2:00 – 5:15 PM": the period stands once when both times share it.
            let start = if half(self.start_minute) == half(self.end_minute) {
                let bare = enzui_core::time_of_day::DayPeriodLabels::new("", "");
                &fmt.clone()
                    .with_day_period_labels(bare)
                    .with_period_space(false)
            } else {
                fmt
            };
            format!(
                "{} – {}",
                self.start_minute.format(start),
                self.end_minute.format(fmt)
            )
        }
    }

    #[must_use]
    pub(crate) fn occurs_on(&self, date: Date) -> bool {
        crate::recurrence::occurs_on(self, date)
    }

    #[must_use]
    pub(crate) fn recurrence_end_kind(&self) -> RecurrenceEndKind {
        if self.recurrence_until.is_some() {
            RecurrenceEndKind::OnDate
        } else if self.recurrence_count.is_some() {
            RecurrenceEndKind::AfterCount
        } else {
            RecurrenceEndKind::Never
        }
    }

    #[must_use]
    pub(crate) fn next_occurrence(&self, from: Date) -> Option<Date> {
        crate::recurrence::next_on_or_after(self, from)
    }

    #[must_use]
    pub(crate) fn occurrence_on(&self, date: Date) -> Self {
        self.project_occurrence(date, &crate::ics::SystemZone)
    }

    pub(crate) fn occurrence_key(&self) -> Date {
        self.occurrence_date.unwrap_or(self.date)
    }

    pub(crate) fn source_start_utc(&self, date: Date) -> Option<i64> {
        self.series_zone
            .as_ref()?
            .zone
            .local_to_utc(crate::reminders::abs_minute(date, self.start_minute.get()))
    }

    pub(crate) fn project_occurrence(&self, date: Date, local: &dyn crate::ics::LocalZone) -> Self {
        let end_date = date.add_days(self.span_days());
        let mut event = Self {
            date,
            end_date,
            ..self.clone()
        };
        if let Some(series) = &self.series_zone
            && let Some(start) = self.source_start_utc(date)
        {
            let end = series
                .duration
                .map(|minutes| start + i64::from(minutes))
                .or_else(|| {
                    series.zone.local_to_utc(crate::reminders::abs_minute(
                        end_date,
                        self.end_minute.get(),
                    ))
                });
            let end = end.unwrap_or(start).max(start);
            let (start_date, start_minute) = crate::ics::split_wall_minute(start);
            let (end_date, end_minute) = crate::ics::split_wall_minute(end);
            event.date = start_date;
            event.end_date = end_date;
            event.start_minute = MinuteOfDay::new(start_minute);
            event.end_minute = MinuteOfDay::new(end_minute);
            event.anchor_utc_to_local(local.offset_at_utc(start), local.offset_at_utc(end));
            // An end at midnight remains part of the start day's span.
            if event.end_minute.get() == 0 && event.end_date > event.date {
                event.end_date = event.end_date.add_days(-1);
                event.end_minute = MinuteOfDay::new(MINUTES_PER_DAY);
            }
            event.recurrence_until = self.recurrence_until;
            event.exceptions.clone_from(&self.exceptions);
            event.occurrence_date = Some(date);
        }
        event
    }

    pub(crate) fn next_display_occurrence(&self, date: Date) -> Option<Self> {
        let lookback = if self.series_zone.is_some() { 2 } else { 0 };
        let mut on = self.next_occurrence(date.add_days(-lookback))?;
        loop {
            let projected = self.occurrence_on(on);
            if projected.date >= date {
                return Some(projected);
            }
            let next = self.next_occurrence(on.add_days(1))?;
            if next <= on {
                return None;
            }
            on = next;
        }
    }

    pub(crate) fn outside_range(&self, start: Date, end: Date) -> bool {
        self.recurrence == Recurrence::None
            && self.series_zone.is_none()
            && (self.end_date < start || self.date > end)
    }

    pub(crate) fn occurrence_zone_padding(&self) -> i32 {
        if self.series_zone.is_some() { 2 } else { 0 }
    }

    #[must_use]
    pub(crate) fn occurrence_starts_intersecting(&self, start: Date, end: Date) -> Vec<Date> {
        if end < start || self.outside_range(start, end) {
            return Vec::new();
        }
        let zone_range = self.occurrence_zone_padding();
        let first_start = start.add_days(-self.span_days().saturating_add(zone_range));
        crate::recurrence::occurrences_in_range(self, first_start, end.add_days(zone_range))
            .into_iter()
            .filter(|&date| {
                if self.series_zone.is_none() {
                    return date.add_days(self.span_days()) >= start;
                }
                let projected = self.occurrence_on(date);
                projected.date <= end && projected.end_date >= start
            })
            .collect()
    }

    #[must_use]
    pub(crate) fn occurrences_intersecting(&self, start: Date, end: Date) -> Vec<Self> {
        self.occurrence_starts_intersecting(start, end)
            .into_iter()
            .map(|date| self.occurrence_on(date))
            .collect()
    }
}
