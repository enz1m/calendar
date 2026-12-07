//! Retained RRULE shapes beyond the editable model: monthly BYDAY/BYSETPOS expansion and rules
//! that can only show their first date.

use enzui_core::civil_date::{Date, Weekday, YearMonth};

use crate::model::{Event, Recurrence};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonthlyRule {
    // Ordinal 0 selects every matching weekday of the month.
    days: Vec<(i32, Weekday)>,
    setpos: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shape {
    Standard,
    MonthlyByDay(MonthlyRule),
    FirstDateOnly,
}

fn weekday(code: &str) -> Option<Weekday> {
    Some(match code.to_ascii_uppercase().as_str() {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

fn byday_token(token: &str) -> Option<(i32, Weekday)> {
    let token = token.trim();
    let (number, code) = token.split_at_checked(token.len().checked_sub(2)?)?;
    let ordinal = if number.is_empty() {
        0
    } else {
        let value = number.parse::<i32>().ok()?;
        if value == 0 || value.abs() > 5 {
            return None;
        }
        value
    };
    Some((ordinal, weekday(code)?))
}

fn single_number(value: &str) -> Option<i64> {
    let value = value.trim();
    (!value.contains(',')).then(|| value.parse().ok()).flatten()
}

/// Classifies a retained RRULE: rules the model cannot expand show only their first date.
#[must_use]
pub(crate) fn classify(raw: &str, start: Date) -> Shape {
    let mut freq = None;
    let mut byday = None;
    let mut setpos = None;
    let mut altering = false;
    let mut redundant_monthday = false;
    let mut redundant_month = false;
    for part in raw.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_uppercase();
        let value = value.trim();
        match key.as_str() {
            "FREQ" => freq = Some(value.to_ascii_uppercase()),
            "UNTIL" | "COUNT" | "INTERVAL" => {}
            "WKST" => altering |= !value.eq_ignore_ascii_case("MO"),
            "BYDAY" => byday = Some(value.to_owned()),
            "BYSETPOS" => setpos = Some(value.to_owned()),
            "BYMONTHDAY" => {
                redundant_monthday = single_number(value) == Some(i64::from(start.day()));
                altering |= !redundant_monthday;
            }
            "BYMONTH" => {
                redundant_month = single_number(value) == Some(i64::from(start.month()));
                altering |= !redundant_month;
            }
            _ if key.starts_with("X-") || key.is_empty() => {}
            _ => altering = true,
        }
    }
    let freq = freq.unwrap_or_default();
    // A BYMONTH or BYMONTHDAY that repeats DTSTART only restates the plain rule.
    if (redundant_month && freq != "YEARLY")
        || (redundant_monthday && !matches!(freq.as_str(), "MONTHLY" | "YEARLY"))
        || (redundant_monthday && byday.is_some())
    {
        altering = true;
    }
    if freq == "MONTHLY"
        && !altering
        && !redundant_monthday
        && let Some(byday) = byday.as_deref()
    {
        let days: Option<Vec<(i32, Weekday)>> = byday.split(',').map(byday_token).collect();
        let setpos: Option<Vec<i32>> = setpos.as_deref().map_or(Some(Vec::new()), |list| {
            list.split(',')
                .map(|item| {
                    item.trim()
                        .parse::<i32>()
                        .ok()
                        .filter(|value| *value != 0 && value.abs() <= 31)
                })
                .collect()
        });
        return match (days, setpos) {
            (Some(days), Some(setpos)) if !days.is_empty() => {
                Shape::MonthlyByDay(MonthlyRule { days, setpos })
            }
            _ => Shape::FirstDateOnly,
        };
    }
    if altering || setpos.is_some() {
        return Shape::FirstDateOnly;
    }
    match byday {
        // Plain weekly weekdays are part of the editable model.
        Some(list)
            if freq == "WEEKLY"
                && list
                    .split(',')
                    .all(|t| byday_token(t).is_some_and(|(n, _)| n == 0)) =>
        {
            Shape::Standard
        }
        Some(_) => Shape::FirstDateOnly,
        None => Shape::Standard,
    }
}

/// Rewrites a rule's BYDAY weekdays `days` later, keeping their ordinals and every other part.
#[must_use]
pub(crate) fn shift_byday_rule(raw: &str, days: i32) -> String {
    const CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let shift = usize::try_from(days.rem_euclid(7)).unwrap_or(0);
    raw.split(';')
        .map(|part| match part.split_once('=') {
            Some((key, value)) if key.trim().eq_ignore_ascii_case("BYDAY") => {
                let tokens: Vec<String> = value
                    .split(',')
                    .map(|token| match byday_token(token) {
                        Some((0, day)) => CODES[(day.index() + shift) % 7].to_owned(),
                        Some((ordinal, day)) => {
                            format!("{ordinal}{}", CODES[(day.index() + shift) % 7])
                        }
                        None => token.trim().to_owned(),
                    })
                    .collect();
                format!("{key}={}", tokens.join(","))
            }
            _ => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

#[must_use]
pub(crate) fn shape(event: &Event) -> Shape {
    match (&event.recurrence_raw, event.recurrence) {
        (_, Recurrence::None) | (None, _) => Shape::Standard,
        (Some(raw), _) => classify(raw, event.date),
    }
}

impl MonthlyRule {
    /// The rule's dates in one month, ascending.
    #[must_use]
    pub(crate) fn dates_in(&self, month: YearMonth) -> Vec<Date> {
        let first = month.first_day();
        let len = month.days();
        let mut out = Vec::new();
        for &(ordinal, weekday) in &self.days {
            let offset = (weekday.index() + 7 - first.weekday().index()) % 7;
            let matches: Vec<u32> = (0..)
                .map(|week| 1 + offset as u32 + week * 7)
                .take_while(|day| *day <= len)
                .collect();
            let picked: Vec<u32> = match ordinal {
                0 => matches,
                n if n > 0 => matches.get(n as usize - 1).copied().into_iter().collect(),
                n => matches
                    .len()
                    .checked_sub(n.unsigned_abs() as usize)
                    .and_then(|i| matches.get(i).copied())
                    .into_iter()
                    .collect(),
            };
            out.extend(
                picked
                    .into_iter()
                    .filter_map(|day| Date::new(month.year(), month.month(), day)),
            );
        }
        out.sort_unstable_by_key(|date| date.to_days());
        out.dedup();
        if self.setpos.is_empty() {
            return out;
        }
        let mut selected: Vec<Date> = self
            .setpos
            .iter()
            .filter_map(|&pos| {
                let index = if pos > 0 {
                    usize::try_from(pos - 1).ok()?
                } else {
                    out.len().checked_sub(pos.unsigned_abs() as usize)?
                };
                out.get(index).copied()
            })
            .collect();
        selected.sort_unstable_by_key(|date| date.to_days());
        selected.dedup();
        selected
    }
}

fn interval(event: &Event) -> i64 {
    i64::from(event.recurrence_interval.max(1))
}

fn month_at(start: Date, months: i64) -> Option<YearMonth> {
    let total = i64::from(start.year()) * 12 + i64::from(start.month()) - 1 + months;
    let year = i32::try_from(total.div_euclid(12)).ok()?;
    YearMonth::new(year, u32::try_from(total.rem_euclid(12)).ok()? + 1)
}

/// Schedule dates on or after `from`, in order, ignoring exceptions and end bounds. DTSTART is
/// always the first date.
pub(crate) fn schedule_from<'a>(
    event: &'a Event,
    rule: &'a MonthlyRule,
    from: Date,
    guard: u32,
) -> impl Iterator<Item = Date> + 'a {
    let step = interval(event);
    let start = event.date;
    let elapsed = (i64::from(from.year()) - i64::from(start.year())) * 12 + i64::from(from.month())
        - i64::from(start.month());
    let first_k = (elapsed.max(0) / step) * step;
    let head = (from <= start).then_some(start);
    let tail = (0..i64::from(guard))
        .map_while(move |i| month_at(start, first_k.checked_add(i.checked_mul(step)?)?))
        .flat_map(move |month| rule.dates_in(month))
        .filter(move |date| *date > start && *date >= from);
    head.into_iter().chain(tail)
}

/// The `n`th schedule date (1-based), counting excepted dates as COUNT does.
pub(crate) fn nth(event: &Event, rule: &MonthlyRule, n: u32, guard: u32) -> Option<Date> {
    schedule_from(event, rule, event.date, guard).nth(usize::try_from(n.checked_sub(1)?).ok()?)
}

/// Whether `date` falls on the schedule grid, ignoring exceptions and end bounds.
pub(crate) fn on_grid(event: &Event, rule: &MonthlyRule, date: Date) -> bool {
    let months = (i64::from(date.year()) - i64::from(event.date.year())) * 12
        + i64::from(date.month())
        - i64::from(event.date.month());
    months >= 0 && months % interval(event) == 0 && rule.dates_in(date.year_month()).contains(&date)
}
