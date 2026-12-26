use super::*;
use std::collections::BTreeSet;

struct Write {
    name: String,
    tag: String,
    data: Option<String>,
    uid: String,
}

pub(super) fn sync(
    client: &dav::Client<'_>,
    state: &mut AppState,
    index: &mut Index,
    keep: bool,
    deletes: bool,
) -> Result<()> {
    let (mut changes, incremental) = client.changes(index.token.as_deref())?;
    let mut scratch = AppState::empty(state.today, state.now_minute);
    let mut local = BTreeMap::<String, Vec<Event>>::new();
    let mut retained = Vec::new();
    for event in std::mem::take(&mut state.events) {
        if event.calendar_id == ID {
            local
                .entry(event.uid.clone().ok_or(INVALID)?)
                .or_default()
                .push(event);
        } else {
            retained.push(event);
        }
    }
    state.events = retained;
    // A partial collection listing is not proof of deletion. Confirm missing
    // resources individually, even when a server returns a successful report.
    for base in index.items.values() {
        if !incremental && !changes.entries.contains_key(&base.name) {
            changes
                .entries
                .insert(base.name.clone(), client.get(&base.name)?);
        }
    }
    for base in index.items.values() {
        if changes.entries.get(&base.name).is_some_and(|entry| {
            entry
                .as_ref()
                .is_some_and(|r| r.etag == base.etag && r.data.is_empty())
        }) {
            changes.entries.remove(&base.name);
        }
    }
    client.hydrate(&mut changes)?;
    let affected: BTreeSet<_> = changes.entries.keys().cloned().collect();
    let mut remote = BTreeMap::new();
    for (name, item) in changes.entries {
        if let Some(item) = item {
            let (uid, events) = decode(&mut scratch, &item.data)?;
            if remote.insert(uid, (name, item.etag, events)).is_some() {
                return Err(INVALID);
            }
        }
    }
    let keys: BTreeSet<_> = local
        .keys()
        .chain(remote.keys())
        .chain(index.items.keys())
        .cloned()
        .collect();
    let mut writes = Vec::new();
    for uid in keys {
        let mut events = local.remove(&uid).unwrap_or_default();
        events.sort_by_key(|e| e.recurrence_id);
        if events
            .windows(2)
            .any(|p| p[0].recurrence_id == p[1].recurrence_id)
        {
            return Err(INVALID);
        }
        let digest = if events.is_empty() {
            String::new()
        } else {
            hash(&encode(&events)?)
        };
        let old = index.items.get(&uid);
        let dirty = old.is_none_or(|b| b.digest != digest);
        let incoming = remote.remove(&uid);
        let changed = old.is_some_and(|b| affected.contains(&b.name));
        if let Some((name, etag, mut fresh)) = incoming {
            if old.is_some() && !changed {
                return Err("duplicate server UID");
            }
            let server_digest = hash(&encode(&fresh)?);
            if server_digest == digest
                || !dirty
                || old.is_none_or(|b| b.etag != etag || b.name != name)
            {
                if dirty && server_digest != digest && (old.is_some() || !events.is_empty()) {
                    archive(state, &events, keep)?;
                }
                for event in &mut fresh {
                    if let Some(prev) = events
                        .iter()
                        .find(|e| e.recurrence_id == event.recurrence_id)
                    {
                        event.id = prev.id;
                        event.color_category.clone_from(&prev.color_category);
                    } else {
                        event.id = state.try_mint_id().ok_or(INVALID)?;
                    }
                }
                state.events.extend(fresh);
                index.items.insert(
                    uid,
                    Base {
                        name,
                        etag,
                        digest: server_digest,
                    },
                );
                continue;
            }
        } else if changed {
            if dirty && !events.is_empty() {
                archive(state, &events, keep)?;
            }
            index.items.remove(&uid);
            continue;
        }
        if dirty {
            let (name, tag, data) = if let Some(base) = old {
                let body = if events.is_empty() {
                    if !deletes {
                        return Err("local deletion pending, retry with --allow-deletes");
                    }
                    None
                } else {
                    let current = client.get(&base.name)?.ok_or(CONFLICT)?;
                    if current.etag != base.etag {
                        return Err(CONFLICT);
                    }
                    let (_, original) = decode(&mut scratch, &current.data)?;
                    if hash(&encode(&original)?) != base.digest {
                        return Err(CONFLICT);
                    }
                    if events.len() < original.len() && !deletes {
                        return Err("local deletion pending, retry with --allow-deletes");
                    }
                    Some(patch(&current.data, &original, &events)?)
                };
                (base.name.clone(), base.etag.clone(), body)
            } else {
                (
                    format!("{}.ics", hash(&uid)),
                    "*".into(),
                    Some(ics_export::serialize_calendar_checked(&events, state.today).0),
                )
            };
            if let Some(body) = &data {
                let (id, roundtrip) = decode(&mut scratch, body)?;
                if id != uid || hash(&encode(&roundtrip)?) != digest {
                    return Err("edit cannot round trip safely");
                }
                index.items.insert(
                    uid.clone(),
                    Base {
                        name: name.clone(),
                        etag: tag.clone(),
                        digest,
                    },
                );
            } else {
                index.items.remove(&uid);
            }
            writes.push(Write {
                name,
                tag,
                data,
                uid,
            });
        }
        state.events.extend(events);
    }
    let doc = persistence::snapshot(state);
    persistence::validate_bounded(&doc).map_err(|_| "calendar exceeds storage limits")?;
    // The checkpoint precedes writes. If a response is lost, the next report
    // replays the write and matches it by UID and content before retrying.
    for op in writes {
        client.write(&op.name, &op.tag, op.data.as_deref())?;
        if let Some(base) = index.items.get_mut(&op.uid) {
            let saved = client.get(&op.name)?.ok_or(CONFLICT)?;
            let (uid, events) = decode(&mut scratch, &saved.data)?;
            if uid != op.uid || hash(&encode(&events)?) != base.digest {
                return Err(CONFLICT);
            }
            base.etag = saved.etag;
        }
    }
    index.token = changes.token;
    Ok(())
}

fn archive(state: &mut AppState, events: &[Event], keep: bool) -> Result<()> {
    if !keep {
        return Err(CONFLICT);
    }
    if events.is_empty() {
        return Ok(());
    }
    const ARCHIVE: &str = "cal.caldav.conflicts";
    if !state.calendars.iter().any(|c| c.id == ARCHIVE) {
        let mut cal = calendar(ARCHIVE, "Local conflicts");
        cal.visible = false;
        state.calendars.push(cal);
    }
    let uid = crate::ics_safety::mint_uid().ok_or(INVALID)?;
    for mut event in events.iter().cloned() {
        // Leave the original IDs (and durable fired marks) with the live series.
        event.id = state.try_mint_id().ok_or(INVALID)?;
        ARCHIVE.clone_into(&mut event.calendar_id);
        event.uid = Some(uid.clone());
        state.events.push(event);
    }
    Ok(())
}

// Replace only fields the user actually edited. Preserve opaque properties,
// organizer metadata, parameterized attendees, alarms and timezone definitions.
pub(super) fn patch(raw: &str, old: &[Event], new: &[Event]) -> Result<String> {
    const UNSAFE: &str = "edit requires unsupported changes to the server resource";
    if new.len() > old.len() || new.first().is_none_or(|e| e.recurrence_id.is_some()) {
        return Err(UNSAFE);
    }
    let mut lines = crate::ics::unfold_lines(raw);
    // Import retains the file order of detached instances after the parent.
    // Match them by their source date even when the file is unsorted.
    let mut scratch = AppState::empty(enzui_core::civil_date::Date::from_days(0), 0);
    let (_, ordered) = decode_ordered(&mut scratch, raw)?;
    let mut overrides = ordered.iter().skip(1);
    let mut ranges = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if crate::ics::eq_prop(line, "BEGIN", "VEVENT") {
            let end = crate::ics::find_end(&lines, i + 1, "VEVENT").ok_or(INVALID)?;
            let idx = if lines[i + 1..end].iter().any(|s| {
                crate::ics::Prop::parse(s)
                    .is_some_and(|p| p.name.eq_ignore_ascii_case("RECURRENCE-ID"))
            }) {
                let rid = overrides.next().ok_or(UNSAFE)?.recurrence_id;
                old.iter()
                    .position(|event| event.recurrence_id == rid)
                    .ok_or(UNSAFE)?
            } else {
                0
            };
            ranges.push((i + 1, end, idx));
        }
    }
    if ranges.len() != old.len() {
        return Err(UNSAFE);
    }
    let old_components = component_lines(old)?;
    let new_components = component_lines(new)?;
    for (start, end, idx) in ranges.into_iter().rev() {
        let component = &lines[start..end];
        let before = &old[idx];
        let Some(new_idx) = new
            .iter()
            .position(|event| event.recurrence_id == before.recurrence_id)
        else {
            if !before
                .recurrence_id
                .is_some_and(|date| new[0].exceptions.contains(&date))
            {
                return Err(UNSAFE);
            }
            lines.drain(start - 1..=end);
            continue;
        };
        let after = &new[new_idx];
        let old_lines = &old_components[idx];
        let new_lines = &new_components[new_idx];
        let fields = [
            "SUMMARY",
            "LOCATION",
            "DESCRIPTION",
            "URL",
            "DTSTART",
            "DTEND",
            "RRULE",
            "EXDATE",
        ];
        let mut edited = component.to_vec();
        for field in fields {
            let matches = |line: &String| {
                crate::ics::Prop::parse(line).is_some_and(|p| p.name.eq_ignore_ascii_case(field))
            };
            let select = |lines: &[String]| {
                lines
                    .iter()
                    .take_while(|s| !crate::ics::eq_prop(s, "BEGIN", "VALARM"))
                    .filter(|s| matches(s))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let replacements = select(new_lines);
            if select(old_lines) == replacements {
                continue;
            }
            if field == "DTEND" && component.iter().any(|s| s.starts_with("DURATION:")) {
                return Err(UNSAFE);
            }
            let boundary = edited
                .iter()
                .position(|s| s.starts_with("BEGIN:"))
                .unwrap_or(edited.len());
            let alarms = edited.split_off(boundary);
            edited.retain(|s| !matches(s));
            edited.extend(replacements);
            edited.extend(alarms);
        }
        if before.alert != after.alert {
            patch_alarm(&mut edited, new_lines)?;
        }
        lines.splice(start..end, edited);
    }
    let mut output = String::new();
    for line in lines {
        output.push_str(&ics_export::fold_line(&line));
        output.push_str("\r\n");
    }
    Ok(output)
}

fn component_lines(events: &[Event]) -> Result<Vec<Vec<String>>> {
    let lines = crate::ics::unfold_lines(&encode(events)?);
    let mut components = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if crate::ics::eq_prop(line, "BEGIN", "VEVENT") {
            let end = crate::ics::find_end(&lines, i + 1, "VEVENT").ok_or(INVALID)?;
            components.push(lines[i + 1..end].to_vec());
        }
    }
    if components.len() != events.len() {
        return Err(INVALID);
    }
    Ok(components)
}

fn patch_alarm(lines: &mut Vec<String>, new: &[String]) -> Result<()> {
    let alarms: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, s)| crate::ics::eq_prop(s, "BEGIN", "VALARM").then_some(i))
        .collect();
    let replacement = new
        .iter()
        .position(|s| crate::ics::eq_prop(s, "BEGIN", "VALARM"))
        .map(|i| &new[i..]);
    match alarms.as_slice() {
        [] => {
            if let Some(alarm) = replacement {
                lines.extend_from_slice(alarm);
            }
        }
        [i] => {
            let end = crate::ics::find_end(lines, *i + 1, "VALARM").ok_or(INVALID)?;
            if !lines[*i..end]
                .iter()
                .any(|s| crate::ics::eq_prop(s, "ACTION", "DISPLAY"))
            {
                return Err(INVALID);
            }
            if let Some(alarm) = replacement {
                let trigger = |s: &&String| {
                    crate::ics::Prop::parse(s)
                        .is_some_and(|p| p.name.eq_ignore_ascii_case("TRIGGER"))
                };
                let at = lines[*i..end]
                    .iter()
                    .position(|s| trigger(&s))
                    .ok_or(INVALID)?;
                lines[*i + at].clone_from(alarm.iter().find(trigger).ok_or(INVALID)?);
            } else {
                lines.drain(*i..=end);
            }
        }
        _ => return Err("multiple alarms cannot be edited safely"),
    }
    Ok(())
}
