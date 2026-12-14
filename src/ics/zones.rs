//! iCalendar TZID resolution: embedded VTIMEZONE rules, IANA names and Windows zone names.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use enzui_core::civil_date::{Date, Weekday};

use super::recurrence::parse_byday_token;
use super::{Prop, eq_prop, find_end, parse_date_prefix, parse_utc_offset};

const MINUTES_PER_DAY: i64 = 1440;
const MAX_ZONE_COMPONENT_BYTES: usize = 16 * 1024;

/// A recurring event keeps its wall clock and recurrence dates in this source zone.
#[derive(Debug, Clone)]
pub(crate) struct SeriesZone {
    pub(crate) zone: Zone,
    pub(crate) id: String,
    pub(crate) component: Option<Arc<str>>,
    pub(crate) duration: Option<i32>,
}

impl PartialEq for SeriesZone {
    fn eq(&self, other: &Self) -> bool {
        (&self.id, &self.component, self.duration) == (&other.id, &other.component, other.duration)
    }
}

impl Hash for SeriesZone {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (&self.id, &self.component, self.duration).hash(state);
    }
}

impl SeriesZone {
    pub(crate) fn restore(
        id: &str,
        component: Option<&str>,
        duration: Option<i32>,
    ) -> Option<Self> {
        let table = component.map(|value| {
            let lines = value.lines().map(str::to_owned).collect::<Vec<_>>();
            ZoneTable::from_lines(&lines)
        });
        let mut series = match table {
            Some(table) => table.series(id)?,
            None => ZoneTable::empty().series(id)?,
        };
        series.duration = duration.filter(|minutes| *minutes >= 0);
        Some(series)
    }

    pub(crate) fn date_at(&self, utc: i64) -> Option<Date> {
        let wall = utc + i64::from(self.zone.offset_at_utc(utc)?);
        Some(Date::from_days(
            i32::try_from(wall.div_euclid(MINUTES_PER_DAY)).ok()?,
        ))
    }
}

/// A source time zone that maps wall-clock minutes to UTC minutes.
#[derive(Debug, Clone)]
pub(crate) enum Zone {
    Utc,
    Rules(Arc<RuleZone>),
    Iana(jiff::tz::TimeZone),
}

impl Zone {
    /// The UTC minute of a wall-clock minute in this zone.
    ///
    /// A repeated wall-clock time resolves to its first occurrence and a skipped one uses the
    /// offset in force before the transition, as RFC 5545 section 3.3.5 requires.
    #[must_use]
    pub(crate) fn local_to_utc(&self, local: i64) -> Option<i64> {
        match self {
            Self::Utc => Some(local),
            Self::Rules(rules) => Some(rules.local_to_utc(local)),
            Self::Iana(zone) => {
                let civil = civil_from_minute(local)?;
                let instant = zone.to_ambiguous_timestamp(civil).compatible().ok()?;
                Some(instant.as_second().div_euclid(60))
            }
        }
    }

    /// Minutes east of UTC at a UTC minute.
    #[must_use]
    pub(crate) fn offset_at_utc(&self, utc: i64) -> Option<i32> {
        match self {
            Self::Utc => Some(0),
            Self::Rules(rules) => Some(rules.offset_at_utc(utc)),
            Self::Iana(zone) => {
                let instant = jiff::Timestamp::from_second(utc.checked_mul(60)?).ok()?;
                Some(zone.to_offset(instant).seconds().div_euclid(60))
            }
        }
    }

    /// An IANA zone by name, from the system database or the bundled copy.
    #[must_use]
    pub(crate) fn iana(name: &str) -> Option<Self> {
        jiff::tz::TimeZone::get(name).ok().map(Self::Iana)
    }
}

fn civil_from_minute(local: i64) -> Option<jiff::civil::DateTime> {
    let date = Date::from_days(i32::try_from(local.div_euclid(MINUTES_PER_DAY)).ok()?);
    let minute = local.rem_euclid(MINUTES_PER_DAY);
    jiff::civil::DateTime::new(
        i16::try_from(date.year()).ok()?,
        i8::try_from(date.month()).ok()?,
        i8::try_from(date.day()).ok()?,
        i8::try_from(minute / 60).ok()?,
        i8::try_from(minute % 60).ok()?,
        0,
        0,
    )
    .ok()
}

/// The zones a file declares, resolved by TZID.
pub(crate) struct ZoneTable {
    declared: Vec<(String, Option<Zone>, Option<Arc<str>>)>,
}

impl ZoneTable {
    pub(crate) fn empty() -> Self {
        Self {
            declared: Vec::new(),
        }
    }

    pub(crate) fn from_lines(lines: &[String]) -> Self {
        let mut declared = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            if eq_prop(&lines[i], "BEGIN", "VTIMEZONE")
                && let Some(end) = find_end(lines, i + 1, "VTIMEZONE")
            {
                if let Some((id, zone)) = parse_vtimezone(&lines[i + 1..end]) {
                    let component = zone
                        .as_ref()
                        .and_then(|_| clean_component(&id, &lines[i + 1..end]));
                    declared.push((
                        id,
                        zone.map(|rules| Zone::Rules(Arc::new(rules))),
                        component,
                    ));
                }
                i = end + 1;
                continue;
            }
            i += 1;
        }
        Self { declared }
    }

    /// Resolves a TZID: the file's own VTIMEZONE first, then IANA and Windows zone names.
    #[must_use]
    pub(crate) fn resolve(&self, tzid: &str) -> Option<Zone> {
        let tzid = tzid.trim();
        if let Some(zone) = self
            .declared
            .iter()
            .find(|(id, ..)| id == tzid)
            .and_then(|(_, zone, _)| zone.clone())
        {
            return Some(zone);
        }
        resolve_name(tzid)
    }

    pub(crate) fn series(&self, id: &str) -> Option<SeriesZone> {
        let id = id.trim();
        if let Some((_, Some(zone), Some(component))) =
            self.declared.iter().find(|(key, ..)| key == id)
        {
            return Some(SeriesZone {
                zone: zone.clone(),
                id: id.to_owned(),
                component: Some(Arc::<str>::clone(component)),
                duration: None,
            });
        }
        let zone = resolve_name(id)?;
        let id = match &zone {
            Zone::Utc => "UTC",
            Zone::Iana(iana) => iana.iana_name()?,
            Zone::Rules(_) => return None,
        }
        .to_owned();
        Some(SeriesZone {
            zone,
            id,
            component: None,
            duration: None,
        })
    }
}

// Retain the rule properties only. Rebuild property names and delimiters so an imported
// component cannot introduce arbitrary properties or content lines when exported again.
fn clean_component(id: &str, lines: &[String]) -> Option<Arc<str>> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
    {
        return None;
    }
    if id
        .bytes()
        .any(|byte| matches!(byte, b':' | b';' | b',' | b'"' | b'\\'))
    {
        return None;
    }
    let mut result = format!("BEGIN:VTIMEZONE\nTZID:{id}\n");
    for line in lines {
        let Some(prop) = Prop::parse(line) else {
            continue;
        };
        let key = prop.name.to_ascii_uppercase();
        let value = prop.value.trim();
        let allowed = match key.as_str() {
            "BEGIN" | "END" => {
                matches!(value.to_ascii_uppercase().as_str(), "STANDARD" | "DAYLIGHT")
            }
            "DTSTART" | "TZOFFSETFROM" | "TZOFFSETTO" | "RRULE" | "RDATE" => true,
            _ => false,
        };
        if !allowed {
            continue;
        }
        if !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-;,= ".contains(&byte))
        {
            return None;
        }
        result.push_str(&key);
        result.push(':');
        result.push_str(value);
        result.push('\n');
        if result.len() + "END:VTIMEZONE".len() > MAX_ZONE_COMPONENT_BYTES {
            return None;
        }
    }
    result.push_str("END:VTIMEZONE");
    Some(Arc::from(result))
}

fn resolve_name(tzid: &str) -> Option<Zone> {
    if tzid.is_empty() || tzid.len() > 128 {
        return None;
    }
    if tzid.eq_ignore_ascii_case("UTC") || tzid.eq_ignore_ascii_case("GMT") || tzid == "Z" {
        return Some(Zone::Utc);
    }
    if let Some(zone) = Zone::iana(tzid) {
        return Some(zone);
    }
    // Generators such as Mozilla prefix IANA names with a vendor path ("/mozilla.org/…/Europe/Paris").
    let segments: Vec<&str> = tzid.split('/').filter(|s| !s.is_empty()).collect();
    for keep in (2..=3).rev() {
        if segments.len() > keep {
            let suffix = segments[segments.len() - keep..].join("/");
            if let Some(zone) = Zone::iana(&suffix) {
                return Some(zone);
            }
        }
    }
    windows_to_iana(tzid).and_then(Zone::iana)
}

/// Rules from a VTIMEZONE component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleZone {
    observances: Vec<Observance>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Observance {
    // Wall-clock onset in the offset in force before it.
    onset: i64,
    from: i32,
    to: i32,
    yearly: Option<YearlyRule>,
    rdates: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct YearlyRule {
    month: u32,
    days: DaySelector,
    until_utc: Option<i64>,
    count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DaySelector {
    // BYDAY=2SU, -1SU.
    NthWeekday(i32, Weekday),
    // BYMONTHDAY=8,9,…,14 with an optional BYDAY=SU filter.
    MonthDays(Vec<i32>, Option<Weekday>),
}

const MAX_OBSERVANCES: usize = 64;
const MAX_RDATES: usize = 256;

fn parse_vtimezone(lines: &[String]) -> Option<(String, Option<RuleZone>)> {
    let mut tzid = None;
    let mut observances = Vec::new();
    let mut valid = true;
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        if eq_prop(line, "BEGIN", "STANDARD") || eq_prop(line, "BEGIN", "DAYLIGHT") {
            let kind = if eq_prop(line, "BEGIN", "STANDARD") {
                "STANDARD"
            } else {
                "DAYLIGHT"
            };
            let Some(end) = find_end(lines, i + 1, kind) else {
                valid = false;
                break;
            };
            match parse_observance(&lines[i + 1..end]) {
                Some(observance) if observances.len() < MAX_OBSERVANCES => {
                    observances.push(observance);
                }
                _ => valid = false,
            }
            i = end + 1;
            continue;
        }
        if let Some(p) = Prop::parse(line)
            && p.name.eq_ignore_ascii_case("TZID")
        {
            tzid = Some(p.value.trim().to_owned());
        }
        i += 1;
    }
    let tzid = tzid?;
    let zone = (valid && !observances.is_empty()).then_some(RuleZone { observances });
    Some((tzid, zone))
}

fn parse_observance(lines: &[String]) -> Option<Observance> {
    let mut onset = None;
    let mut from = None;
    let mut to = None;
    let mut rrule = None;
    let mut rdates = Vec::new();
    for line in lines {
        let Some(p) = Prop::parse(line) else { continue };
        match p.name.to_ascii_uppercase().as_str() {
            "DTSTART" => onset = parse_local_minute(p.value.trim()),
            "TZOFFSETFROM" => from = parse_utc_offset(p.value.trim()),
            "TZOFFSETTO" => to = parse_utc_offset(p.value.trim()),
            "RRULE" => rrule = Some(p.value.trim().to_owned()),
            "RDATE" => {
                for value in p.value.split(',') {
                    if rdates.len() >= MAX_RDATES {
                        return None;
                    }
                    rdates.push(parse_local_minute(value.trim())?);
                }
            }
            _ => {}
        }
    }
    let (onset, from, to) = (onset?, from?, to?);
    let yearly = match rrule {
        Some(rule) => Some(parse_yearly(&rule, from)?),
        None => None,
    };
    let rdates = rdates
        .into_iter()
        .map(|local| local - i64::from(from))
        .collect();
    Some(Observance {
        onset,
        from,
        to,
        yearly,
        rdates,
    })
}

// VTIMEZONE onsets are local date-times; a trailing Z or a DATE value is accepted defensively.
fn parse_local_minute(value: &str) -> Option<i64> {
    let date = parse_date_prefix(value)?;
    let clock = value.get(9..15).unwrap_or("000000");
    if value.len() > 8 && value.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let hh: i64 = clock.get(..2)?.parse().ok()?;
    let mm: i64 = clock.get(2..4)?.parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    Some(i64::from(date.to_days()) * MINUTES_PER_DAY + hh * 60 + mm)
}

fn parse_yearly(rule: &str, from: i32) -> Option<YearlyRule> {
    let mut freq_yearly = false;
    let mut month = None;
    let mut byday = None;
    let mut bymonthday: Option<Vec<i32>> = None;
    let mut until_utc = None;
    let mut count = None;
    for part in rule.split(';') {
        let (key, value) = part.split_once('=')?;
        let value = value.trim();
        match key.trim().to_ascii_uppercase().as_str() {
            "FREQ" => freq_yearly = value.eq_ignore_ascii_case("YEARLY"),
            "BYMONTH" => month = value.parse::<u32>().ok().filter(|m| (1..=12).contains(m)),
            "BYDAY" => byday = Some(parse_byday_token(value)?),
            "BYMONTHDAY" => {
                bymonthday = Some(
                    value
                        .split(',')
                        .map(|day| day.trim().parse::<i32>().ok())
                        .collect::<Option<Vec<_>>>()?,
                );
            }
            "UNTIL" => {
                let local = parse_local_minute(value)?;
                until_utc = Some(if value.ends_with('Z') {
                    local
                } else {
                    local - i64::from(from)
                });
            }
            "COUNT" => count = value.parse().ok(),
            "INTERVAL" => {
                if value != "1" {
                    return None;
                }
            }
            "WKST" => {}
            _ => return None,
        }
    }
    if !freq_yearly {
        return None;
    }
    let days = match (byday, bymonthday) {
        (Some((Some(nth), weekday)), None) if nth != 0 && (-5..=5).contains(&nth) => {
            DaySelector::NthWeekday(nth, weekday)
        }
        (filter, Some(days)) if filter.is_none_or(|(nth, _)| nth.is_none()) => {
            DaySelector::MonthDays(days, filter.map(|(_, weekday)| weekday))
        }
        _ => return None,
    };
    Some(YearlyRule {
        month: month?,
        days,
        until_utc,
        count,
    })
}

impl YearlyRule {
    fn date_in(&self, year: i32) -> Option<Date> {
        let first = Date::new(year, self.month, 1)?;
        let last = enzui_core::civil_date::YearMonth::new(year, self.month)?.last_day();
        match &self.days {
            DaySelector::NthWeekday(nth, weekday) if *nth > 0 => {
                let lead = (weekday.index() + 7 - first.weekday().index()) % 7;
                let day = first.add_days(i32::try_from(lead).ok()? + (nth - 1) * 7);
                (day <= last).then_some(day)
            }
            DaySelector::NthWeekday(nth, weekday) => {
                let back = (last.weekday().index() + 7 - weekday.index()) % 7;
                let day = last.add_days(-(i32::try_from(back).ok()?) + (nth + 1) * 7);
                (day >= first).then_some(day)
            }
            DaySelector::MonthDays(days, filter) => days
                .iter()
                .filter_map(|day| {
                    if *day > 0 {
                        Date::new(year, self.month, u32::try_from(*day).ok()?)
                    } else {
                        Some(last.add_days(day + 1)).filter(|date| *date >= first)
                    }
                })
                .find(|date| filter.is_none_or(|weekday| date.weekday() == weekday)),
        }
    }
}

impl RuleZone {
    // Transitions (UTC minute, offset before, offset after) relevant to the year of `utc`.
    fn transitions_near(&self, utc: i64) -> Vec<(i64, i32, i32)> {
        let year =
            Date::from_days(i32::try_from(utc.div_euclid(MINUTES_PER_DAY)).unwrap_or(i32::MAX))
                .year();
        let mut transitions = Vec::new();
        for observance in &self.observances {
            let onset_utc = observance.onset - i64::from(observance.from);
            transitions.push((onset_utc, observance.from, observance.to));
            for rdate in &observance.rdates {
                transitions.push((*rdate, observance.from, observance.to));
            }
            let Some(rule) = &observance.yearly else {
                continue;
            };
            let onset_year = Date::from_days(
                i32::try_from(observance.onset.div_euclid(MINUTES_PER_DAY)).unwrap_or(0),
            )
            .year();
            let minute_of_day = observance.onset.rem_euclid(MINUTES_PER_DAY);
            let mut last_year = year + 1;
            if let Some(until) = rule.until_utc {
                let until_year = Date::from_days(
                    i32::try_from(until.div_euclid(MINUTES_PER_DAY)).unwrap_or(i32::MAX),
                )
                .year();
                last_year = last_year.min(until_year);
            }
            if let Some(count) = rule.count {
                let count = i32::try_from(count).unwrap_or(i32::MAX);
                last_year = last_year.min(onset_year.saturating_add(count.saturating_sub(1)));
            }
            let first_year = onset_year.max(last_year.min(year) - 1);
            for candidate in first_year..=last_year {
                let Some(date) = rule.date_in(candidate) else {
                    continue;
                };
                let at = i64::from(date.to_days()) * MINUTES_PER_DAY + minute_of_day
                    - i64::from(observance.from);
                if at < onset_utc || rule.until_utc.is_some_and(|until| at > until) {
                    continue;
                }
                transitions.push((at, observance.from, observance.to));
            }
        }
        transitions.sort_unstable();
        transitions
    }

    fn offset_at_utc(&self, utc: i64) -> i32 {
        let transitions = self.transitions_near(utc);
        transitions
            .iter()
            .rev()
            .find(|(at, _, _)| *at <= utc)
            .map(|(_, _, to)| *to)
            .or_else(|| transitions.first().map(|(_, from, _)| *from))
            .unwrap_or(0)
    }

    fn local_to_utc(&self, local: i64) -> i64 {
        let mut candidates: Vec<i32> = self
            .observances
            .iter()
            .flat_map(|o| [o.from, o.to])
            .collect();
        candidates.sort_unstable_by(|a, b| b.cmp(a));
        candidates.dedup();
        // The largest consistent offset gives the earliest instant of a repeated time.
        if let Some(offset) = candidates
            .iter()
            .find(|offset| self.offset_at_utc(local - i64::from(**offset)) == **offset)
        {
            return local - i64::from(*offset);
        }
        let before = self.offset_at_utc(
            local - i64::from(candidates.first().copied().unwrap_or(0)) - MINUTES_PER_DAY,
        );
        local - i64::from(before)
    }
}

/// The CLDR territory-001 IANA zone for a Windows time-zone name.
#[must_use]
pub(crate) fn windows_to_iana(name: &str) -> Option<&'static str> {
    WINDOWS_ZONES
        .iter()
        .find(|(windows, _)| windows.eq_ignore_ascii_case(name))
        .map(|(_, iana)| *iana)
}

// Unicode CLDR windowsZones.xml, territory 001.
const WINDOWS_ZONES: &[(&str, &str)] = &[
    ("Dateline Standard Time", "Etc/GMT+12"),
    ("UTC-11", "Etc/GMT+11"),
    ("Aleutian Standard Time", "America/Adak"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Marquesas Standard Time", "Pacific/Marquesas"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("UTC-09", "Etc/GMT+9"),
    ("Pacific Standard Time (Mexico)", "America/Tijuana"),
    ("UTC-08", "Etc/GMT+8"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Mountain Standard Time (Mexico)", "America/Mazatlan"),
    ("Mountain Standard Time", "America/Denver"),
    ("Yukon Standard Time", "America/Whitehorse"),
    ("Central America Standard Time", "America/Guatemala"),
    ("Central Standard Time", "America/Chicago"),
    ("Easter Island Standard Time", "Pacific/Easter"),
    ("Central Standard Time (Mexico)", "America/Mexico_City"),
    ("Canada Central Standard Time", "America/Regina"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("Eastern Standard Time (Mexico)", "America/Cancun"),
    ("Eastern Standard Time", "America/New_York"),
    ("Haiti Standard Time", "America/Port-au-Prince"),
    ("Cuba Standard Time", "America/Havana"),
    ("US Eastern Standard Time", "America/Indianapolis"),
    ("Turks And Caicos Standard Time", "America/Grand_Turk"),
    ("Paraguay Standard Time", "America/Asuncion"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Venezuela Standard Time", "America/Caracas"),
    ("Central Brazilian Standard Time", "America/Cuiaba"),
    ("SA Western Standard Time", "America/La_Paz"),
    ("Pacific SA Standard Time", "America/Santiago"),
    ("Newfoundland Standard Time", "America/St_Johns"),
    ("Tocantins Standard Time", "America/Araguaina"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("SA Eastern Standard Time", "America/Cayenne"),
    ("Argentina Standard Time", "America/Buenos_Aires"),
    ("Greenland Standard Time", "America/Godthab"),
    ("Montevideo Standard Time", "America/Montevideo"),
    ("Magallanes Standard Time", "America/Punta_Arenas"),
    ("Saint Pierre Standard Time", "America/Miquelon"),
    ("Bahia Standard Time", "America/Bahia"),
    ("UTC-02", "Etc/GMT+2"),
    ("Mid-Atlantic Standard Time", "Etc/GMT+2"),
    ("Azores Standard Time", "Atlantic/Azores"),
    ("Cape Verde Standard Time", "Atlantic/Cape_Verde"),
    ("UTC", "Etc/UTC"),
    ("Coordinated Universal Time", "Etc/UTC"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("Sao Tome Standard Time", "Africa/Sao_Tome"),
    ("Morocco Standard Time", "Africa/Casablanca"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("Jordan Standard Time", "Asia/Amman"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Middle East Standard Time", "Asia/Beirut"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("Syria Standard Time", "Asia/Damascus"),
    ("West Bank Standard Time", "Asia/Hebron"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("South Sudan Standard Time", "Africa/Juba"),
    ("Kaliningrad Standard Time", "Europe/Kaliningrad"),
    ("Sudan Standard Time", "Africa/Khartoum"),
    ("Libya Standard Time", "Africa/Tripoli"),
    ("Namibia Standard Time", "Africa/Windhoek"),
    ("Arabic Standard Time", "Asia/Baghdad"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Belarus Standard Time", "Europe/Minsk"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("E. Africa Standard Time", "Africa/Nairobi"),
    ("Volgograd Standard Time", "Europe/Volgograd"),
    ("Iran Standard Time", "Asia/Tehran"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Astrakhan Standard Time", "Europe/Astrakhan"),
    ("Azerbaijan Standard Time", "Asia/Baku"),
    ("Russia Time Zone 3", "Europe/Samara"),
    ("Mauritius Standard Time", "Indian/Mauritius"),
    ("Saratov Standard Time", "Europe/Saratov"),
    ("Georgian Standard Time", "Asia/Tbilisi"),
    ("Caucasus Standard Time", "Asia/Yerevan"),
    ("Afghanistan Standard Time", "Asia/Kabul"),
    ("West Asia Standard Time", "Asia/Tashkent"),
    ("Qyzylorda Standard Time", "Asia/Qyzylorda"),
    ("Ekaterinburg Standard Time", "Asia/Yekaterinburg"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("India Standard Time", "Asia/Calcutta"),
    ("Sri Lanka Standard Time", "Asia/Colombo"),
    ("Nepal Standard Time", "Asia/Katmandu"),
    ("Central Asia Standard Time", "Asia/Bishkek"),
    ("Bangladesh Standard Time", "Asia/Dhaka"),
    ("Omsk Standard Time", "Asia/Omsk"),
    ("Myanmar Standard Time", "Asia/Rangoon"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("Altai Standard Time", "Asia/Barnaul"),
    ("W. Mongolia Standard Time", "Asia/Hovd"),
    ("North Asia Standard Time", "Asia/Krasnoyarsk"),
    ("N. Central Asia Standard Time", "Asia/Novosibirsk"),
    ("Tomsk Standard Time", "Asia/Tomsk"),
    ("China Standard Time", "Asia/Shanghai"),
    ("North Asia East Standard Time", "Asia/Irkutsk"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("Taipei Standard Time", "Asia/Taipei"),
    ("Ulaanbaatar Standard Time", "Asia/Ulaanbaatar"),
    ("Aus Central W. Standard Time", "Australia/Eucla"),
    ("Transbaikal Standard Time", "Asia/Chita"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("North Korea Standard Time", "Asia/Pyongyang"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Yakutsk Standard Time", "Asia/Yakutsk"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("AUS Central Standard Time", "Australia/Darwin"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("West Pacific Standard Time", "Pacific/Port_Moresby"),
    ("Tasmania Standard Time", "Australia/Hobart"),
    ("Vladivostok Standard Time", "Asia/Vladivostok"),
    ("Lord Howe Standard Time", "Australia/Lord_Howe"),
    ("Bougainville Standard Time", "Pacific/Bougainville"),
    ("Russia Time Zone 10", "Asia/Srednekolymsk"),
    ("Magadan Standard Time", "Asia/Magadan"),
    ("Norfolk Standard Time", "Pacific/Norfolk"),
    ("Sakhalin Standard Time", "Asia/Sakhalin"),
    ("Central Pacific Standard Time", "Pacific/Guadalcanal"),
    ("Russia Time Zone 11", "Asia/Kamchatka"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("UTC+12", "Etc/GMT-12"),
    ("Fiji Standard Time", "Pacific/Fiji"),
    ("Chatham Islands Standard Time", "Pacific/Chatham"),
    ("UTC+13", "Etc/GMT-13"),
    ("Tonga Standard Time", "Pacific/Tongatapu"),
    ("Samoa Standard Time", "Pacific/Apia"),
    ("Line Islands Standard Time", "Pacific/Kiritimati"),
];
