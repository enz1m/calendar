use super::*;
use crate::model::{Event, MinuteOfDay};
use crate::state::AppState;

fn many_events(state: &mut AppState, count: usize) {
    for index in 0..count {
        let month = u32::try_from(index / 28 % 12 + 1).expect("month");
        let day = u32::try_from(index % 28 + 1).expect("day");
        let hour = i32::try_from(index % 12 + 8).expect("hour");
        let mut event = Event::new(
            index as u64 + 1,
            "cal.home",
            Date::new(2026, month, day).unwrap(),
        );
        event.title = format!("E{}", index + 1);
        event.notes = "Bring the agenda and the quarterly figures".into();
        event.start_minute = MinuteOfDay::hm(hour, 0);
        event.end_minute = MinuteOfDay::hm(hour + 1, 0);
        state.events.push(event);
    }
    state.next_id = count as u64 + 1;
}

fn state_dir(dir: &TempDir) -> std::path::PathBuf {
    let path = dir.state_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

#[test]
fn ten_thousand_event_state_saves_compactly_and_keeps_new_edits() {
    let dir = TempDir::new("capacity-save");
    let path = state_dir(&dir);
    let mut fixture = AppState::empty(today(), NOW);
    many_events(&mut fixture, 10_000);
    let pretty = serde_json::to_vec_pretty(&snapshot(&fixture)).unwrap();
    assert!(
        pretty.len() > 4 * 1024 * 1024,
        "fixture must exceed the former ceiling"
    );
    std::fs::write(&path, &pretty).unwrap();
    owner_only_file(&path);

    let (mut state, mut persist, _) = boot_at(&path, today(), NOW, FirstRun::Empty);
    assert_eq!(
        state.events.len(),
        10_000,
        "an existing pretty-printed state loads"
    );
    state.events[0].title = "Edited after load".into();
    let mut added = Event::new(state.next_id, "cal.home", today());
    added.title = "Added after load".into();
    state.next_id += 1;
    state.events.push(added);

    let queue = PersistenceQueue::default();
    let pending = persist.prepare(&state, &queue).expect("save is prepared");
    assert_eq!(pending.complete(&queue), PersistenceCompletion::Saved);
    let written = std::fs::read(&path).unwrap();
    assert!(
        written.len() < pretty.len(),
        "saves use compact serialization"
    );

    let (reloaded, _, _) = boot_at(&path, today(), NOW, FirstRun::Empty);
    assert_eq!(reloaded.events.len(), 10_001);
    assert_eq!(reloaded.events[0].title, "Edited after load");
    assert!(
        reloaded
            .events
            .iter()
            .any(|event| event.title == "Added after load")
    );
}

#[test]
fn oversized_save_fails_visibly_and_leaves_the_published_state() {
    let dir = TempDir::new("capacity-oversize");
    let path = state_dir(&dir);
    let mut fixture = AppState::empty(today(), NOW);
    many_events(&mut fixture, 10);
    std::fs::write(&path, serde_json::to_vec(&snapshot(&fixture)).unwrap()).unwrap();
    owner_only_file(&path);
    let before = std::fs::read(&path).unwrap();

    let (mut state, mut persist, _) = boot_at(&path, today(), NOW, FirstRun::Empty);
    let note = "x".repeat(MAX_EVENT_TEXT_FIELD_BYTES);
    let needed = MAX_STATE_FILE_BYTES / note.len() + 1;
    for index in 0..needed {
        let mut event = Event::new(state.next_id, "cal.home", today());
        event.title = format!("Large {index}");
        event.notes.clone_from(&note);
        state.next_id += 1;
        state.events.push(event);
    }
    let queue = PersistenceQueue::default();
    let pending = persist.prepare(&state, &queue).expect("save is prepared");
    assert!(matches!(
        pending.complete(&queue),
        PersistenceCompletion::Error(error) if error.kind() == enzui_core::persist::PersistErrorKind::Serialization
    ));
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "a refused save is never published partially"
    );
}
