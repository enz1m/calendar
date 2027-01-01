//! Reads the stored VEVENT subset of iCalendar, unfolding lines and unescaping TEXT values.

use enzui_core::civil_date::{Date, Weekday};

use crate::model::{Event, MinuteOfDay, Recurrence};

pub(crate) const MAX_IMPORT_WARNINGS: usize = 8;
const MAX_WARNING_FIELD_BYTES: usize = 64;
pub(crate) const MAX_IMPORT_SUMMARY_BYTES: usize = 384;

// Sanitize feedback copies without changing imported event data.
fn safe_feedback_fragment(value: &str, fallback: &str) -> String {
    let mut safe = String::new();
    let mut truncated = false;
    let content_budget = MAX_WARNING_FIELD_BYTES.saturating_sub('…'.len_utf8());

    for ch in value.chars() {
        let bidi_control = matches!(
            ch,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        );
        if ch.is_control() || bidi_control || matches!(ch, '\u{2028}' | '\u{2029}') {
            continue;
        }
        if safe.len() + ch.len_utf8() > content_budget {
            truncated = true;
            break;
        }
        safe.push(ch);
    }

    let trimmed_len = safe.trim_end().len();
    safe.truncate(trimmed_len);
    let leading = safe.len() - safe.trim_start().len();
    if leading > 0 {
        safe.drain(..leading);
    }
    if safe.is_empty() {
        return fallback.to_owned();
    }
    if truncated {
        safe.push('…');
    }
    safe
}

pub(crate) fn bounded_feedback(prefix: &str, details: &str, suffix: &str) -> String {
    let translated_prefix = crate::l10n::tr(prefix);
    let translated_details = crate::l10n::tr(details);
    let translated_suffix = crate::l10n::tr(suffix);
    let (prefix, details, suffix) = (
        translated_prefix.as_str(),
        translated_details.as_str(),
        translated_suffix.as_str(),
    );
    let mut full = String::with_capacity(prefix.len() + details.len() + suffix.len());
    full.push_str(prefix);
    full.push_str(details);
    full.push_str(suffix);
    if full.len() <= MAX_IMPORT_SUMMARY_BYTES {
        return full;
    }

    let fixed = prefix.len() + suffix.len();
    if fixed >= MAX_IMPORT_SUMMARY_BYTES {
        return truncate_with_ellipsis(&full, MAX_IMPORT_SUMMARY_BYTES);
    }
    let detail_budget = MAX_IMPORT_SUMMARY_BYTES - fixed;
    let bounded_details = truncate_with_ellipsis(details, detail_budget);
    let mut bounded = String::with_capacity(MAX_IMPORT_SUMMARY_BYTES);
    bounded.push_str(prefix);
    bounded.push_str(&bounded_details);
    bounded.push_str(suffix);
    bounded
}

fn truncate_with_ellipsis(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    if max_bytes < '…'.len_utf8() {
        return String::new();
    }
    let mut end = max_bytes - '…'.len_utf8();
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let mut bounded = value.get(..end).unwrap_or_default().to_owned();
    bounded.push('…');
    bounded
}

pub(crate) fn bounded_warning_feedback(
    prefix: &str,
    warnings: &[String],
    omitted_warnings: usize,
) -> String {
    let translated_prefix = crate::l10n::tr(prefix);
    let prefix = translated_prefix.as_str();
    let total = warnings.len().saturating_add(omitted_warnings);
    for displayed in (1..=warnings.len()).rev() {
        let omitted = total.saturating_sub(displayed);
        let suffix = if omitted == 0 {
            String::new()
        } else {
            format!(
                " · {}",
                crate::l10n::count("calendar-omitted-warnings", omitted)
            )
        };
        let details = warnings[..displayed].join(" ");
        let mut summary = String::with_capacity(prefix.len() + details.len() + suffix.len());
        summary.push_str(prefix);
        summary.push_str(&details);
        summary.push_str(&suffix);
        if summary.len() <= MAX_IMPORT_SUMMARY_BYTES {
            return summary;
        }
    }

    let suffix = crate::l10n::count("calendar-omitted-warnings", total);
    bounded_feedback(prefix, "", &suffix)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParsedIcs {
    pub events: Vec<Event>,
    pub cancelled_occurrences: Vec<(String, Date)>,
    pub cancelled_events: usize,
    // Of the cancelled events, those that are named and whole.
    pub cancelled_uids: Vec<String>,
    pub recurrence_instants: std::collections::BTreeMap<(String, Date), i64>,
    pub warnings: Vec<String>,
    pub omitted_warnings: usize,
}

impl ParsedIcs {
    fn push_warning(&mut self, warning: String) {
        if self.warnings.len() < MAX_IMPORT_WARNINGS {
            self.warnings.push(warning);
        } else {
            self.omitted_warnings = self.omitted_warnings.saturating_add(1);
        }
    }
}

// Projects UTC instants into the desktop time zone for display.
pub(crate) trait LocalZone {
    fn offset_at_utc(&self, utc_minute: i64) -> i32;
}

pub(crate) struct SystemZone;

impl LocalZone for SystemZone {
    fn offset_at_utc(&self, utc_minute: i64) -> i32 {
        let day = i32::try_from(utc_minute.div_euclid(MINUTES_PER_DAY)).unwrap_or(i32::MAX);
        let minute = i32::try_from(utc_minute.rem_euclid(MINUTES_PER_DAY)).unwrap_or(0);
        crate::sysclock::local_offset_at_utc(Date::from_days(day), minute)
    }
}

impl LocalZone for Zone {
    fn offset_at_utc(&self, utc_minute: i64) -> i32 {
        Zone::offset_at_utc(self, utc_minute).unwrap_or(0)
    }
}

const MINUTES_PER_DAY: i64 = crate::model::MINUTES_PER_DAY as i64;

pub(crate) fn parse_ics(text: &str, default_calendar_id: &str) -> Result<ParsedIcs, String> {
    parse_ics_in(text, default_calendar_id, &SystemZone)
}

pub(crate) fn parse_ics_in(
    text: &str,
    default_calendar_id: &str,
    local: &dyn LocalZone,
) -> Result<ParsedIcs, String> {
    let unfolded = unfold_lines(text);

    if !unfolded.iter().any(|l| eq_prop(l, "BEGIN", "VCALENDAR")) {
        return Err("Not an iCalendar file (no BEGIN:VCALENDAR).".to_owned());
    }

    let tzdb = ZoneTable::from_lines(&unfolded);
    let mut out = ParsedIcs::default();

    let mut i = 0;
    while i < unfolded.len() {
        if eq_prop(&unfolded[i], "BEGIN", "VEVENT") {
            match find_end(&unfolded, i + 1, "VEVENT") {
                Some(end) => {
                    match parse_vevent(&unfolded[i + 1..end], default_calendar_id, &tzdb, local) {
                        Ok((ev, warnings, cancelled, recurrence_instant)) => {
                            if let (Some(uid), Some(date), Some(instant)) =
                                (&ev.uid, ev.recurrence_id, recurrence_instant)
                            {
                                out.recurrence_instants.insert((uid.clone(), date), instant);
                            }
                            match (cancelled, &ev.uid, ev.recurrence_id) {
                                (false, ..) => out.events.push(ev),
                                (true, Some(uid), Some(date)) => {
                                    out.cancelled_occurrences.push((uid.clone(), date));
                                }
                                (true, uid, _) => {
                                    out.cancelled_events += 1;
                                    let whole = !unfolded[i + 1..end].iter().any(|line| {
                                        Prop::parse(line).is_some_and(|p| {
                                            p.name.eq_ignore_ascii_case("RECURRENCE-ID")
                                        })
                                    });
                                    out.cancelled_uids.extend(uid.clone().filter(|_| whole));
                                }
                            }
                            for warning in warnings {
                                out.push_warning(warning);
                            }
                        }
                        Err(w) => out.push_warning(w),
                    }
                    i = end + 1;
                    continue;
                }
                None => {
                    out.push_warning("Unterminated VEVENT block.".to_owned());
                    break;
                }
            }
        }
        i += 1;
    }

    if out.events.is_empty() && out.cancelled_occurrences.is_empty() && out.cancelled_events == 0 {
        let Some(details) = out.warnings.first() else {
            return Err("No events found in this file.".to_owned());
        };
        let omitted_from_copy = out
            .warnings
            .len()
            .saturating_sub(1)
            .saturating_add(out.omitted_warnings);
        let suffix = if omitted_from_copy == 0 {
            String::new()
        } else {
            format!(
                " · {}",
                crate::l10n::count("calendar-omitted-warnings", omitted_from_copy)
            )
        };
        return Err(bounded_feedback(
            "No events found in this file. ",
            details,
            &suffix,
        ));
    }

    Ok(out)
}

pub(crate) fn unfold_lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        match line.chars().next() {
            Some(' ' | '\t') if !out.is_empty() => {
                if let Some(previous) = out.last_mut() {
                    previous.push_str(
                        line.strip_prefix(' ')
                            .or_else(|| line.strip_prefix('\t'))
                            .unwrap_or(line),
                    );
                }
            }
            Some(_) => out.push(line.to_owned()),
            None => {}
        }
    }
    out
}

pub(super) fn find_end(lines: &[String], from: usize, block: &str) -> Option<usize> {
    (from..lines.len()).find(|&j| eq_prop(&lines[j], "END", block))
}

pub(super) struct Prop<'a> {
    pub(super) name: &'a str,
    pub(super) params: Vec<(&'a str, &'a str)>,
    pub(super) value: &'a str,
}

impl<'a> Prop<'a> {
    pub(super) fn parse(line: &'a str) -> Option<Prop<'a>> {
        // Quoted RFC 5545 parameter values can contain colons.
        let colon = first_unquoted_colon(line)?;
        let (head, rest) = line.split_at(colon);
        let value = rest.strip_prefix(':')?;
        let mut parts = head.split(';');
        let name = parts.next()?.trim();
        let params = parts
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.trim(), v.trim().trim_matches('"')))
            .collect();
        Some(Prop {
            name,
            params,
            value,
        })
    }

    pub(super) fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
    }
}

fn first_unquoted_colon(line: &str) -> Option<usize> {
    let mut in_quote = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_quote = !in_quote,
            ':' if !in_quote => return Some(i),
            _ => {}
        }
    }
    None
}

pub(super) fn eq_prop(line: &str, key: &str, value: &str) -> bool {
    Prop::parse(line).is_some_and(|p| {
        p.name.eq_ignore_ascii_case(key) && p.value.trim().eq_ignore_ascii_case(value)
    })
}

pub(super) fn parse_utc_offset(s: &str) -> Option<i32> {
    let bytes = s.as_bytes();
    if !matches!(bytes.len(), 5 | 7) || !bytes[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hh: i32 = s.get(1..3)?.parse().ok()?;
    let mm: i32 = s.get(3..5)?.parse().ok()?;
    // Minute-resolution offsets cannot represent a nonzero seconds component.
    let ss: i32 = if bytes.len() == 7 {
        s.get(5..7)?.parse().ok()?
    } else {
        0
    };
    if hh > 23 || mm > 59 || ss != 0 || (sign < 0 && hh == 0 && mm == 0) {
        return None;
    }
    Some(sign * (hh * 60 + mm))
}

#[derive(Clone)]
struct IcsDateTime {
    date: Date,
    // Minutes after midnight; None denotes an all-day date.
    minute: Option<i32>,
    // Minutes east of UTC; None denotes floating local time.
    utc_offset: Option<i32>,
    zone: Option<Zone>,
}

impl IcsDateTime {
    fn all_day(date: Date) -> Self {
        Self {
            date,
            minute: None,
            utc_offset: None,
            zone: None,
        }
    }

    fn floating(date: Date) -> Self {
        Self::all_day(date)
    }

    fn wall_minute(&self) -> i64 {
        i64::from(self.date.to_days()) * MINUTES_PER_DAY + i64::from(self.minute.unwrap_or(0))
    }

    fn utc_minute(&self) -> Option<i64> {
        self.minute?;
        Some(self.wall_minute() - i64::from(self.utc_offset?))
    }

    // The date this value falls on in local time; floating values and dates keep their own date.
    fn local_date(&self, local: &dyn LocalZone) -> Date {
        let Some(utc) = self.utc_minute() else {
            return self.date;
        };
        let local_minute = utc + i64::from(local.offset_at_utc(utc));
        Date::from_days(i32::try_from(local_minute.div_euclid(MINUTES_PER_DAY)).unwrap_or(i32::MAX))
    }
}

fn parse_vevent(
    lines: &[String],
    calendar_id: &str,
    tz: &ZoneTable,
    local: &dyn LocalZone,
) -> Result<(Event, Vec<String>, bool, Option<i64>), String> {
    let mut title = String::new();
    let mut location = String::new();
    let mut notes = String::new();
    let mut url = String::new();
    let mut organizer = String::new();
    let mut invitees: Vec<String> = Vec::new();
    let mut start: Option<IcsDateTime> = None;
    let mut end: Option<IcsDateTime> = None;
    let mut end_supplied = false;
    let mut duration_minutes: Option<i32> = None;
    let mut all_day = false;
    let mut recurrence = Recurrence::None;
    let mut recurrence_until: Option<Date> = None;
    let mut recurrence_until_raw: Option<String> = None;
    let mut start_tzid: Option<String> = None;
    let mut recurrence_count: Option<u32> = None;
    let mut recurrence_interval: u32 = 1;
    let mut unsupported_rrule: Vec<String> = Vec::new();
    let mut recurrence_weekdays: Vec<Weekday> = Vec::new();
    let mut recurrence_week_start = Weekday::Monday;
    let mut recurrence_raw: Option<String> = None;
    let mut uid: Option<String> = None;
    let mut recurrence_id: Option<IcsDateTime> = None;
    let mut exceptions: Vec<IcsDateTime> = Vec::new();
    let mut cancelled = false;
    let mut alert: Option<i32> = None;
    // An unresolved TZID must refuse the event instead of silently changing it to floating time.
    let mut unresolved_zone: Option<String> = None;
    let (mut url_rejected, mut attendee_rejected, mut uid_rejected) = (false, false, false);

    let mut i = 0;
    while i < lines.len() {
        if eq_prop(&lines[i], "BEGIN", "VALARM") {
            if let Some(end_i) = find_end(lines, i + 1, "VALARM") {
                if let Some(m) = parse_valarm(&lines[i + 1..end_i]) {
                    alert = Some(m);
                }
                i = end_i + 1;
                continue;
            }
            break;
        }
        let Some(p) = Prop::parse(&lines[i]) else {
            i += 1;
            continue;
        };
        match p.name.to_ascii_uppercase().as_str() {
            "SUMMARY" => title = unescape_text(p.value),
            "LOCATION" => location = unescape_text(p.value),
            "DESCRIPTION" => notes = unescape_text(p.value),
            // URI properties are not TEXT and cannot be unescaped or escaped without changing their
            // meaning.
            "URL" => {
                let value = p.value.trim();
                if crate::ics_safety::safe_uri(value) {
                    value.clone_into(&mut url);
                } else if !value.is_empty() {
                    url_rejected = true;
                }
            }
            "ATTENDEE" | "ORGANIZER" => {
                let raw = p.value.trim();
                let who = raw
                    .split_once(':')
                    .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("mailto"))
                    .map_or(raw, |(_, who)| who);
                if crate::ics_safety::safe_cal_address(who) {
                    if p.name.eq_ignore_ascii_case("ORGANIZER") {
                        who.clone_into(&mut organizer);
                    } else {
                        invitees.push(who.to_owned());
                    }
                } else if !who.is_empty() {
                    attendee_rejected = true;
                }
            }
            "DTSTART" => {
                start_tzid = p.param("TZID").map(str::to_owned);
                if unresolved_zone.is_none() {
                    unresolved_zone = unresolved_tzid(&p, tz).map(str::to_owned);
                }
                start = parse_datetime(&p, tz);
                if let Some(dt) = &start {
                    all_day = dt.minute.is_none();
                }
            }
            "DTEND" => {
                end_supplied = true;
                if unresolved_zone.is_none() {
                    unresolved_zone = unresolved_tzid(&p, tz).map(str::to_owned);
                }
                end = parse_datetime(&p, tz);
            }
            "DURATION" => duration_minutes = parse_duration(p.value).map(|m| m.max(0)),
            "RRULE" => {
                let parsed = parse_rrule(p.value);
                recurrence = parsed.freq;
                recurrence_until = parsed.until;
                recurrence_until_raw = parsed.until_raw;
                recurrence_count = parsed.count;
                recurrence_interval = parsed.interval;
                recurrence_weekdays = parsed.weekdays;
                if parsed.freq == Recurrence::Weekly {
                    recurrence_week_start = parsed.week_start;
                }
                unsupported_rrule = parsed.unsupported;
                // Unsupported recurrence text round-trips unchanged until a confirmed rule edit.
                if !unsupported_rrule.is_empty() {
                    recurrence_raw = Some(p.value.trim().to_owned());
                }
            }
            "UID" => {
                let value = p.value.trim();
                if crate::ics_safety::safe_uid(value) {
                    uid = Some(value.to_owned());
                } else if !value.is_empty() {
                    uid_rejected = true;
                }
            }
            "RECURRENCE-ID" => {
                if unresolved_zone.is_none() {
                    unresolved_zone = unresolved_tzid(&p, tz).map(str::to_owned);
                }
                recurrence_id = parse_datetime(&p, tz)
                    .or_else(|| parse_date_prefix(p.value.trim()).map(IcsDateTime::floating));
            }
            "STATUS" => cancelled = p.value.trim().eq_ignore_ascii_case("CANCELLED"),
            "EXDATE" => {
                if unresolved_zone.is_none() {
                    unresolved_zone = unresolved_tzid(&p, tz).map(str::to_owned);
                }
                for part in p.value.split(',') {
                    let part = part.trim();
                    if let Some(dt) =
                        parse_datetime_value(part, p.param("VALUE"), p.param("TZID"), tz)
                            .or_else(|| parse_date_prefix(part).map(IcsDateTime::floating))
                    {
                        exceptions.push(dt);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }

    // A cancelled exception can consist of just UID, RECURRENCE-ID and STATUS.
    // Its identity is the original occurrence, even without a replacement start.
    if cancelled && start.is_none() {
        start.clone_from(&recurrence_id);
    }
    let Some(start) = start else {
        let safe_title = safe_feedback_fragment(&title, "untitled event");
        return Err(crate::l10n::format(
            "Skipped an event with a missing or invalid start date/time (\"{safe_title}\").",
            &[("safe_title", (safe_title).as_str().into())],
        ));
    };

    if end_supplied && end.is_none() {
        let safe_title = safe_feedback_fragment(&title, "untitled event");
        return Err(crate::l10n::format(
            "Skipped \"{safe_title}\": its end date/time is invalid.",
            &[("safe_title", (safe_title).as_str().into())],
        ));
    }

    if let Some(zone) = &unresolved_zone {
        let safe_title = safe_feedback_fragment(&title, "untitled event");
        let safe_zone = safe_feedback_fragment(zone, "an undeclared zone");
        return Err(crate::l10n::format(
            "Skipped \"{safe_title}\": its time zone \"{safe_zone}\" is not recognized, so its exact time could not be resolved.",
            &[
                ("safe_title", (safe_title).as_str().into()),
                ("safe_zone", (safe_zone).as_str().into()),
            ],
        ));
    }

    // A zoned series repeats at its source wall clock and is projected when displayed.
    let mut series_zone = if recurrence != Recurrence::None && start.zone.is_some() {
        let Some(series) = tz.series(start_tzid.as_deref().unwrap_or("UTC")) else {
            let safe_title = safe_feedback_fragment(&title, "untitled event");
            let safe_zone = safe_feedback_fragment(start_tzid.as_deref().unwrap_or("UTC"), "UTC");
            return Err(crate::l10n::format(
                "Skipped \"{safe_title}\": its time zone \"{safe_zone}\" is not recognized, so its exact time could not be resolved.",
                &[
                    ("safe_title", safe_title.as_str().into()),
                    ("safe_zone", safe_zone.as_str().into()),
                ],
            ));
        };
        Some(series)
    } else {
        None
    };
    let (start_date, start_min, tz_offset) = if series_zone.is_some() {
        (start.date, start.minute, None)
    } else {
        place(&start)
    };

    // RFC 5545 DATE ends are exclusive; the domain stores inclusive end dates.
    let has_all_day_extent = all_day && (end.is_some() || duration_minutes.is_some());
    let (raw_end_date, end_min) = if let Some(e) = &end {
        let (d, m, _) = if let Some(start_zone) = &series_zone {
            let placed = e.utc_minute().and_then(|utc| {
                let wall = utc + i64::from(start_zone.zone.offset_at_utc(utc)?);
                Some(split_wall_minute(wall))
            });
            placed.map_or((e.date, e.minute, None), |(d, m)| (d, Some(m), None))
        } else {
            place(e)
        };
        (d, m)
    } else if let Some(dur) = duration_minutes {
        add_minutes(start_date, start_min.unwrap_or(0), dur, all_day)
    } else if all_day {
        (start_date, None)
    } else {
        add_minutes(start_date, start_min.unwrap_or(0), 60, false)
    };
    let end_date = if has_all_day_extent && raw_end_date > start_date {
        raw_end_date.add_days(-1)
    } else {
        raw_end_date.max(start_date)
    };

    if Date::new(start_date.year(), start_date.month(), start_date.day()).is_none()
        || Date::new(end_date.year(), end_date.month(), end_date.day()).is_none()
    {
        let safe_title = safe_feedback_fragment(&title, "untitled event");
        return Err(crate::l10n::format(
            "Skipped \"{safe_title}\": its normalized dates exceed the supported calendar.",
            &[("safe_title", (safe_title).as_str().into())],
        ));
    }

    let (start_minute, end_minute) = if all_day {
        (
            MinuteOfDay::hm(0, 0),
            MinuteOfDay::new(crate::model::MINUTES_PER_DAY),
        )
    } else {
        let s = start_min.unwrap_or(0);
        let e = end_min.unwrap_or(s + 60);
        let e = if end_date == start_date { e.max(s) } else { e };
        (MinuteOfDay::new(s), MinuteOfDay::new(e))
    };

    let safe_title = safe_feedback_fragment(&title, "untitled event");
    let mut warnings: Vec<String> = Vec::new();
    let rule_shape = match (&recurrence_raw, recurrence) {
        (Some(raw), freq) if freq != Recurrence::None => {
            crate::recurrence::classify(raw, start_date)
        }
        _ => crate::recurrence::Shape::Standard,
    };
    match rule_shape {
        crate::recurrence::Shape::FirstDateOnly => {
            warnings.push(crate::l10n::format("Imported only the first date of \"{safe_title}\": its repeat rule ({arg0}) is not supported.", &[("safe_title", (safe_title).as_str().into()),("arg0", (safe_feedback_fragment(&unsupported_rrule.join(", "), "unrecognized parts")).as_str().into())]));
        }
        crate::recurrence::Shape::MonthlyByDay(_) => {
            warnings.push(crate::l10n::format("Imported \"{safe_title}\" with a repeat rule that can't be edited here; changing how it repeats will replace the rule.", &[("safe_title", (safe_title).as_str().into())]));
        }
        crate::recurrence::Shape::Standard if !unsupported_rrule.is_empty() => {
            warnings.push(crate::l10n::format("Imported \"{safe_title}\" but ignored an unsupported repeat rule ({}); editing it may change how it repeats.", &[("safe_title", (safe_title).as_str().into()),("arg0", (safe_feedback_fragment(&unsupported_rrule.join(", "), "unrecognized parts")).as_str().into())]));
        }
        crate::recurrence::Shape::Standard => {}
    }
    warnings.extend(crate::ics_safety::import_omission_warnings(
        &safe_title,
        url_rejected,
        attendee_rejected,
        uid_rejected,
    ));

    if let Some(series) = &mut series_zone {
        series.duration = end
            .as_ref()
            .and_then(|end| Some(end.utc_minute()? - start.utc_minute()?))
            .and_then(|duration| i32::try_from(duration).ok())
            .filter(|&duration| duration >= 0);
        if let Some(until) = recurrence_until_raw
            .as_deref()
            .and_then(|raw| zoned_until(raw, series, start_minute.get()))
        {
            recurrence_until = Some(until);
        }
    }
    let exceptions = exceptions
        .iter()
        .map(|dt| match &series_zone {
            Some(series) => dt
                .utc_minute()
                .and_then(|utc| series.date_at(utc))
                .unwrap_or(dt.date),
            None => dt.local_date(local),
        })
        .collect();
    let event = Event {
        id: 0,
        calendar_id: calendar_id.to_owned(),
        title,
        location,
        notes,
        url,
        organizer,
        invitees: invitees.join(", "),
        all_day,
        date: start_date,
        end_date,
        start_minute,
        end_minute,
        recurrence,
        recurrence_until,
        recurrence_count,
        recurrence_interval,
        exceptions,
        alert,
        color_category: None,
        // Resolve each anchored endpoint independently when importing to the system timezone.
        tz_anchor: if tz_offset.is_some() {
            crate::model::TzAnchor::FixedUtc {
                start_minutes: 0,
                end_minutes: 0,
            }
        } else {
            crate::model::TzAnchor::Floating
        },
        recurrence_weekdays,
        recurrence_week_start,
        recurrence_raw,
        uid,
        recurrence_id: recurrence_id.as_ref().map(|dt| dt.local_date(local)),
        series_zone,
        occurrence_date: None,
    };
    Ok((
        event,
        warnings,
        cancelled,
        recurrence_id.and_then(|dt| dt.utc_minute()),
    ))
}

pub(crate) fn split_wall_minute(minute: i64) -> (Date, i32) {
    (
        Date::from_days(i32::try_from(minute.div_euclid(MINUTES_PER_DAY)).unwrap_or(i32::MAX)),
        i32::try_from(minute.rem_euclid(MINUTES_PER_DAY)).unwrap_or_default(),
    )
}

// Recurrence uses the source calendar date. UTC UNTIL can exclude that day's occurrence.
fn zoned_until(raw: &str, series: &SeriesZone, start_minute: i32) -> Option<Date> {
    let value = raw.trim();
    if value.len() <= 8 {
        return None;
    }
    let dt = parse_datetime_value(value, None, None, &ZoneTable::empty())?;
    let utc = if value.ends_with('Z') {
        dt.utc_minute()?
    } else {
        series.zone.local_to_utc(dt.wall_minute())?
    };
    let date = series.date_at(utc)?;
    let start_wall = crate::reminders::abs_minute(date, start_minute);
    let start = series.zone.local_to_utc(start_wall)?;
    Some(if start > utc { date.add_days(-1) } else { date })
}

fn place(dt: &IcsDateTime) -> (Date, Option<i32>, Option<i32>) {
    let Some(min) = dt.minute else {
        return (dt.date, None, None);
    };
    let Some(off) = dt.utc_offset else {
        return (dt.date, Some(min), None);
    };
    let total = i64::from(dt.date.to_days()) * i64::from(crate::model::MINUTES_PER_DAY)
        + i64::from(min)
        - i64::from(off);
    let day = total.div_euclid(i64::from(crate::model::MINUTES_PER_DAY));
    let minute = total.rem_euclid(i64::from(crate::model::MINUTES_PER_DAY)) as i32;
    (Date::from_days(day as i32), Some(minute), Some(0))
}

fn add_minutes(date: Date, minute: i32, delta: i32, all_day: bool) -> (Date, Option<i32>) {
    if all_day {
        let days = (delta / crate::model::MINUTES_PER_DAY).max(0);
        return (date.add_days(days), None);
    }
    let total = i64::from(date.to_days()) * i64::from(crate::model::MINUTES_PER_DAY)
        + i64::from(minute)
        + i64::from(delta);
    let day = total.div_euclid(i64::from(crate::model::MINUTES_PER_DAY)) as i32;
    let m = total.rem_euclid(i64::from(crate::model::MINUTES_PER_DAY)) as i32;
    (Date::from_days(day), Some(m))
}

fn parse_datetime(p: &Prop<'_>, tz: &ZoneTable) -> Option<IcsDateTime> {
    parse_datetime_value(p.value.trim(), p.param("VALUE"), p.param("TZID"), tz)
}

fn parse_datetime_value(
    v: &str,
    value_type: Option<&str>,
    tzid: Option<&str>,
    tz: &ZoneTable,
) -> Option<IcsDateTime> {
    let is_date = value_type.is_some_and(|x| x.eq_ignore_ascii_case("DATE"))
        || (v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()));

    if is_date {
        if v.len() != 8 {
            return None;
        }
        return parse_date_prefix(v).map(IcsDateTime::all_day);
    }

    let (body, is_utc) = match v.strip_suffix('Z') {
        Some(rest) => (rest, true),
        None => (v, false),
    };
    if body.len() != 15 || body.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let date = parse_date_prefix(body.get(..8)?)?;
    let clock = body.get(9..)?;
    if !clock.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let hh: i32 = clock.get(..2)?.parse().ok()?;
    let mm: i32 = clock.get(2..4)?.parse().ok()?;
    let ss: i32 = clock.get(4..6)?.parse().ok()?;
    if !(0..=23).contains(&hh) || !(0..=59).contains(&mm) || !(0..=60).contains(&ss) {
        return None;
    }
    let mut dt = IcsDateTime {
        date,
        minute: Some(hh * 60 + mm),
        utc_offset: None,
        zone: None,
    };
    let zone = if is_utc {
        Some(Zone::Utc)
    } else {
        tzid.and_then(|id| tz.resolve(id))
    };
    if let Some(zone) = zone {
        let wall = dt.wall_minute();
        let utc = zone.local_to_utc(wall)?;
        dt.utc_offset = Some(i32::try_from(wall - utc).ok()?);
        dt.zone = Some(zone);
    }
    Some(dt)
}

fn unresolved_tzid<'p>(p: &'p Prop<'_>, tz: &ZoneTable) -> Option<&'p str> {
    let v = p.value.trim();
    let is_date = p
        .param("VALUE")
        .is_some_and(|x| x.eq_ignore_ascii_case("DATE"))
        || (v.len() == 8 && v.bytes().all(|b| b.is_ascii_digit()));
    if is_date || v.ends_with('Z') {
        return None;
    }
    let id = p.param("TZID")?;
    if tz.resolve(id).is_some() {
        return None;
    }
    Some(id)
}

pub(super) fn parse_date_prefix(s: &str) -> Option<Date> {
    if !s.get(..8)?.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let y: i32 = s.get(0..4)?.parse().ok()?;
    let m: u32 = s.get(4..6)?.parse().ok()?;
    let d: u32 = s.get(6..8)?.parse().ok()?;
    Date::new(y, m, d)
}

#[path = "ics/recurrence.rs"]
mod recurrence;
#[path = "ics/zones.rs"]
mod zones;

pub(crate) use zones::SeriesZone;
pub(crate) use zones::Zone;
use zones::ZoneTable;

use recurrence::{parse_duration, parse_rrule, parse_valarm, unescape_text};

pub(crate) fn supported_weekly_rule(raw: &str) -> Option<(Weekday, Vec<Weekday>)> {
    let rule = parse_rrule(raw);
    (rule.freq == Recurrence::Weekly && rule.unsupported.is_empty())
        .then_some((rule.week_start, rule.weekdays))
}

#[cfg(test)]
mod tests;
