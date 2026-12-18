//! The phone's calendars (on an enzimOS phone): the calendars synced from servers and Android
//! apps' own, through the phone services (`dev.enzim.Phone1.Calendars`, iCalendar both ways). They
//! show in their own sections beside Calendar's calendars and are edited like them; they are not
//! saved in Calendar's file, and their reminders come from the phone (not from Calendar).
//!
//! After each update, the phone calendars' events are compared with the copy last read: what
//! changed goes to the phone, then the calendars are read again (the phone's copy is the one
//! that counts). Without the phone services nothing here does anything.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use enzui_core::civil_date::Date;
use enzui_widgets::toast::ToastTone;
use iced::Task;

use crate::message::Message;
use crate::model::{Calendar, Event};
use crate::state::AppState;

/// A phone calendar's id here ("phone:<Android id>")
const PREFIX: &str = "phone:";
/// Phone events' ids here: this plus the Android id (far above Calendar's own ids)
const ID_BASE: u64 = 1 << 52;
const DEST: &str = "dev.enzim.Phone1";
const PATH: &str = "/dev/enzim/Phone1";
const IFACE: &str = "dev.enzim.Phone1.Calendars";
/// How often the phone's calendars are read again while Calendar runs
pub(crate) const REFRESH: Duration = Duration::from_secs(120);

#[must_use]
pub(crate) fn is_phone(calendar_id: &str) -> bool {
    calendar_id.starts_with(PREFIX)
}

fn android_calendar(calendar_id: &str) -> Option<i64> {
    calendar_id.strip_prefix(PREFIX)?.parse().ok()
}

fn android_event(id: u64) -> Option<i64> {
    id.checked_sub(ID_BASE).and_then(|v| i64::try_from(v).ok())
}

/// What the phone services gave: calendars (id, name, account, color, writable) and events
/// (id, calendar, iCalendar)
#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    calendars: Vec<(i64, String, String, String, bool)>,
    events: Vec<(i64, i64, String)>,
}

#[derive(Debug, Clone)]
pub(crate) enum PhoneMsg {
    Refresh,
    Loaded(Result<Loaded, String>),
    Pushed(Result<(), String>),
}

#[derive(Debug, Clone)]
enum Op {
    Add(i64, String),
    Update(i64, String),
    Delete(i64),
}

/// The phone calendars as last read
#[derive(Default)]
pub(crate) struct Mirror {
    loaded: bool,
    busy: bool,
    writable: HashMap<String, bool>,
    known: HashMap<u64, Event>,
}

/// Read the phone's calendars and the events of about a year back and two ahead
fn load(today: Date) -> Task<Message> {
    let day_ms = |d: Date| i64::from(d.to_days()) * 86_400_000;
    let (from, to) = (day_ms(today.add_days(-366)), day_ms(today.add_days(731)));
    Task::perform(
        async move {
            let conn = zbus::Connection::session().await.map_err(|e| e.to_string())?;
            let call = |method: &'static str, body: Option<(i64, i64)>| {
                let conn = conn.clone();
                async move {
                    match body {
                        Some(b) => conn.call_method(Some(DEST), PATH, Some(IFACE), method, &b).await,
                        None => conn.call_method(Some(DEST), PATH, Some(IFACE), method, &()).await,
                    }
                    .map_err(|e| e.to_string())
                }
            };
            let calendars = call("List", None)
                .await?
                .body()
                .deserialize::<Vec<(i64, String, String, String, bool)>>()
                .map_err(|e| e.to_string())?;
            let events = call("Events", Some((from, to)))
                .await?
                .body()
                .deserialize::<Vec<(i64, i64, String)>>()
                .map_err(|e| e.to_string())?;
            Ok(Loaded { calendars, events })
        },
        |r| Message::Phone(PhoneMsg::Loaded(r)),
    )
}

fn push(ops: Vec<Op>) -> Task<Message> {
    Task::perform(
        async move {
            let conn = zbus::Connection::session().await.map_err(|e| e.to_string())?;
            for op in ops {
                let r = match &op {
                    Op::Add(cal, ics) => conn.call_method(Some(DEST), PATH, Some(IFACE), "Add", &(*cal, ics.as_str())).await,
                    Op::Update(id, ics) => conn.call_method(Some(DEST), PATH, Some(IFACE), "Update", &(*id, ics.as_str())).await,
                    Op::Delete(id) => conn.call_method(Some(DEST), PATH, Some(IFACE), "Delete", &(*id,)).await,
                };
                r.map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        |r| Message::Phone(PhoneMsg::Pushed(r)),
    )
}

fn ics(e: &Event, today: Date) -> String {
    let mut e = e.clone();
    e.occurrence_date = None;
    // (one the export can't write leaves the document empty: the phone refuses it, nothing changes)
    crate::ics_export::serialize_calendar_checked(&[e], today).0
}

impl Mirror {
    /// The first read (after Calendar's own state is in place); only on a phone
    pub(crate) fn start(&mut self, today: Date) -> Task<Message> {
        if !enzui_widgets::phone::is_phone() {
            return Task::none();
        }
        self.busy = true;
        load(today)
    }

    pub(crate) fn update(&mut self, s: &mut AppState, m: PhoneMsg) -> Task<Message> {
        match m {
            PhoneMsg::Refresh => {
                // (not while an editor or dialog is open, nor while a change is on its way)
                if !enzui_widgets::phone::is_phone() || self.busy || s.overlay != crate::state::Overlay::None {
                    return Task::none();
                }
                self.busy = true;
                load(s.today)
            }
            PhoneMsg::Loaded(Err(e)) => {
                self.busy = false;
                eprintln!("enzim-calendar: phone calendars: {e}");
                Task::none()
            }
            PhoneMsg::Loaded(Ok(l)) => {
                self.busy = false;
                // a change made while reading goes first; read again after
                let pending = self.after_update(s);
                if !self.busy {
                    self.apply(s, l);
                }
                pending
            }
            PhoneMsg::Pushed(r) => {
                self.busy = false;
                if let Err(e) = r {
                    eprintln!("enzim-calendar: phone calendars: {e}");
                    s.publish_toast("The phone didn't take the change", ToastTone::Warning);
                }
                // changes made meanwhile, else the phone's copy again
                let more = self.after_update(s);
                if self.busy {
                    return more;
                }
                self.busy = true;
                load(s.today)
            }
        }
    }

    fn apply(&mut self, s: &mut AppState, l: Loaded) {
        let shown: HashMap<String, bool> = s.calendars.iter().filter(|c| is_phone(&c.id)).map(|c| (c.id.clone(), c.visible)).collect();
        s.calendars.retain(|c| !is_phone(&c.id));
        self.writable.clear();
        for (id, name, account, color, writable) in l.calendars {
            let cid = format!("{PREFIX}{id}");
            self.writable.insert(cid.clone(), writable);
            s.calendars.push(Calendar {
                id: cid.clone(),
                name,
                section: if account.is_empty() { "On the phone".into() } else { account },
                color,
                visible: shown.get(&cid).copied().unwrap_or(true),
            });
        }
        s.events.retain(|e| !is_phone(&e.calendar_id));
        self.known.clear();
        for (id, cal, text) in l.events {
            let cid = format!("{PREFIX}{cal}");
            let Ok(parsed) = crate::ics::parse_ics(&text, &cid) else { continue };
            let Some(mut e) = parsed.events.into_iter().next() else { continue };
            let Ok(id) = u64::try_from(id) else { continue };
            e.id = ID_BASE + id;
            e.calendar_id = cid;
            self.known.insert(e.id, e.clone());
            s.events.push(e);
        }
        self.loaded = true;
    }

    /// After each update: the phone calendars' changes to the phone
    pub(crate) fn after_update(&mut self, s: &mut AppState) -> Task<Message> {
        if !self.loaded || self.busy {
            return Task::none();
        }
        let mut ops = Vec::new();
        let mut refused = false;
        let mut seen: HashSet<u64> = HashSet::new();
        let writable = |cal: &str, w: &HashMap<String, bool>| w.get(cal).copied().unwrap_or(false);
        for e in &s.events {
            let known = self.known.get(&e.id);
            if known.is_none() && !is_phone(&e.calendar_id) {
                continue;
            }
            seen.insert(e.id);
            match known {
                Some(k) if k == e => {}
                // changed in a read-only calendar: the phone's copy comes back
                Some(k) if !writable(&k.calendar_id, &self.writable) => refused = true,
                Some(k) => {
                    let Some(aid) = android_event(e.id) else { continue };
                    if k.calendar_id != e.calendar_id {
                        // moved: out of its phone calendar (into another one, or into Calendar's own)
                        ops.push(Op::Delete(aid));
                        if let Some(cal) = android_calendar(&e.calendar_id) {
                            if writable(&e.calendar_id, &self.writable) {
                                ops.push(Op::Add(cal, ics(e, s.today)));
                            } else {
                                refused = true;
                            }
                        }
                    } else {
                        ops.push(Op::Update(aid, ics(e, s.today)));
                    }
                }
                None => match android_calendar(&e.calendar_id) {
                    Some(cal) if writable(&e.calendar_id, &self.writable) => ops.push(Op::Add(cal, ics(e, s.today))),
                    _ => refused = true,
                },
            }
        }
        for (id, k) in &self.known {
            if !seen.contains(id) {
                if writable(&k.calendar_id, &self.writable) {
                    if let Some(aid) = android_event(*id) {
                        ops.push(Op::Delete(aid));
                    }
                } else {
                    refused = true;
                }
            }
        }
        if refused {
            s.publish_toast("That calendar can't be changed on this phone", ToastTone::Warning);
        }
        if ops.is_empty() && !refused {
            return Task::none();
        }
        // (as sent: not sent twice)
        self.known = s.events.iter().filter(|e| is_phone(&e.calendar_id)).map(|e| (e.id, e.clone())).collect();
        self.busy = true;
        if ops.is_empty() {
            return load(s.today);
        }
        push(ops)
    }
}
