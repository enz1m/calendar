//! Failed-save recovery and vetoable close.

use crate::support::TempDir;
use std::path::Path;

use enzui_core::civil_date::Date;

use crate::message::Message;
use crate::persistence::{self, PersistenceQueue};
use crate::state::PersistNotice;

fn today() -> Date {
    Date::new(2026, 8, 19).expect("valid fixture date")
}

fn app_at(path: &Path, queue: PersistenceQueue) -> crate::App {
    let doc = crate::close_tests::document(2);
    persistence::save_to(path, &doc).expect("seed state file");
    crate::App::start_with_queue(
        persistence::boot_at(path, today(), 10 * 60, persistence::FirstRun::Empty),
        queue,
    )
    .0
}

#[test]
fn failed_event_save_vetoes_close_until_retry_publishes_the_event() {
    let dir = TempDir::new("event-retry");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue.clone());
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);
    let old_bytes = std::fs::read(&path).expect("seed bytes");
    let old_saved = app.persist.last_saved().clone();
    queue.inject_write_error(std::io::ErrorKind::PermissionDenied, "permission denied");

    app.step(Message::NewEvent);
    app.step(Message::EditTitle("Newest unsaved event".into()));
    app.step(Message::SaveEvent);

    assert_eq!(std::fs::read(&path).expect("old state survives"), old_bytes);
    assert_eq!(
        app.persist.last_saved(),
        &old_saved,
        "failed I/O cannot advance the durable baseline"
    );
    let pending = app
        .pending_save
        .as_ref()
        .expect("newest snapshot remains debt");
    assert!(
        pending
            .document()
            .events
            .iter()
            .any(|event| event.title == "Newest unsaved event")
    );
    let failed_close = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    assert_eq!(
        crate::close_tests::CloseDriver::new(failed_close)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        0,
        "failed final save must emit no window close"
    );
    assert!(app.state.close_state.is_vetoed());
    assert_eq!(app.state.close_state.window(), Some(requested));
    assert!(app.pending_save.is_some());
    assert!(matches!(
        app.state.persist_notice.as_ref(),
        Some(PersistNotice::PersistenceFailed(_))
    ));

    queue.clear_injected_write_error();
    let retry = app.update(Message::RetryPersistence);
    assert_eq!(
        crate::close_tests::CloseDriver::new(retry)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "successful Retry must emit one Close for the bound window"
    );
    assert!(app.state.close_state.is_idle());
    assert!(app.pending_save.is_none());
    assert!(
        persistence::load_from(&path)
            .unwrap()
            .events
            .iter()
            .any(|event| event.title == "Newest unsaved event")
    );
}

#[test]
fn closing_the_failed_save_notice_hides_it_until_the_failure_changes() {
    let dir = TempDir::new("notice-hide");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue.clone());
    queue.inject_write_error(std::io::ErrorKind::PermissionDenied, "permission denied");

    app.step(Message::NewEvent);
    app.step(Message::EditTitle("Unsaved event".into()));
    app.step(Message::SaveEvent);
    assert!(matches!(
        app.state.persist_notice.as_ref(),
        Some(PersistNotice::PersistenceFailed(_))
    ));

    // Closing the notice only hides it: the failure and its retained debt stay.
    app.step(Message::DismissPersistNotice);
    assert!(app.state.persist_notice_hidden);
    assert!(matches!(
        app.state.persist_notice.as_ref(),
        Some(PersistNotice::PersistenceFailed(_))
    ));
    assert!(app.pending_save.is_some());

    queue.clear_injected_write_error();
    app.step(Message::RetryPersistence);
    assert!(app.state.persist_notice.is_none());
    assert!(
        !app.state.persist_notice_hidden,
        "a settled failure forgets that its notice was closed"
    );
}

#[test]
fn replaced_state_file_reports_custody_lost_and_second_close_exits() {
    let dir = TempDir::new("custody-lost-close");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue);
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);

    // Replace the state file externally with a new inode while the app is open.
    let replacement = path.with_file_name("replacement.json");
    std::fs::write(&replacement, std::fs::read(&path).expect("seed bytes"))
        .expect("write replacement");
    std::fs::rename(&replacement, &path).expect("replace state file");

    app.step(Message::NewEvent);
    app.step(Message::EditTitle("Unsaved after external replace".into()));
    app.step(Message::SaveEvent);

    assert!(
        matches!(
            app.state.persist_notice.as_ref(),
            Some(PersistNotice::CustodyLost)
        ),
        "external replacement must report CustodyLost, got {:?}",
        app.state.persist_notice,
    );
    assert!(!app.persist.is_enabled());
    assert!(app.pending_save.is_none());

    // Once custody is lost, closing the window must succeed without vetoing.
    let close = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    assert_eq!(
        crate::close_tests::CloseDriver::new(close)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "close after CustodyLost must emit one window close"
    );
    assert!(app.state.close_state.is_idle());
}

#[test]
fn vetoed_write_failure_stays_open_on_second_close_until_discard_and_close() {
    let dir = TempDir::new("veto-requires-explicit-discard");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue.clone());
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);
    queue.inject_write_error(std::io::ErrorKind::PermissionDenied, "permission denied");

    app.step(Message::NewEvent);
    app.step(Message::EditTitle("Unsaved event".into()));
    app.step(Message::SaveEvent);

    let first = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    assert_eq!(
        crate::close_tests::CloseDriver::new(first)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        0,
        "first close must veto and surface the save failure"
    );
    assert!(app.state.close_state.is_vetoed());

    // A second close request must not silently discard unsaved edits.
    let second = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    assert_eq!(
        crate::close_tests::CloseDriver::new(second)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        0,
        "second close after a retryable veto must keep the window open"
    );
    assert!(app.state.close_state.is_vetoed());
    assert!(app.pending_save.is_some());

    // Explicitly choosing Discard and close abandons the failed save debt and closes.
    let discard = app.update(Message::DiscardUnsavedAndClose);
    assert_eq!(
        crate::close_tests::CloseDriver::new(discard)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "explicit Discard and close must emit one window close"
    );
    assert!(app.state.close_state.is_idle());
    assert!(app.pending_save.is_none());
}

#[test]
fn custody_lost_classification_covers_inspect_revalidate_and_create_publish() {
    use enzui_core::user_file::SaveOperation;

    assert!(persistence::is_replaced_custody_loss(
        SaveOperation::InspectDestination,
        true,
        true,
    ));
    assert!(persistence::is_replaced_custody_loss(
        SaveOperation::Revalidate,
        true,
        true,
    ));
    assert!(persistence::is_replaced_custody_loss(
        SaveOperation::Publish,
        false,
        true,
    ));
    assert!(!persistence::is_replaced_custody_loss(
        SaveOperation::Publish,
        true,
        true,
    ));
    assert!(!persistence::is_replaced_custody_loss(
        SaveOperation::Write,
        true,
        true,
    ));
    assert!(!persistence::is_replaced_custody_loss(
        SaveOperation::InspectDestination,
        true,
        false,
    ));
}

#[test]
fn replaced_state_file_during_close_vetoes_once_then_closes() {
    let dir = TempDir::new("custody-lost-during-close");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue);
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);

    // Mutate state without driving the save worker yet, then replace the file on disk.
    let _ = app.update(Message::SetShowWeekNumbers(true));
    let replacement = path.with_file_name("replacement.json");
    std::fs::write(&replacement, std::fs::read(&path).expect("seed bytes"))
        .expect("write replacement");
    std::fs::rename(&replacement, &path).expect("replace state file");

    let first = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    assert_eq!(
        crate::close_tests::CloseDriver::new(first)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        0,
        "first close must veto once to surface CustodyLost"
    );
    assert!(matches!(
        app.state.persist_notice.as_ref(),
        Some(PersistNotice::CustodyLost)
    ));
    assert!(app.state.close_state.is_vetoed());
    assert!(!app.persist.is_enabled());

    let boot_owner = std::sync::Arc::new(
        enzui_core::blocking_task::BlockingTaskOwner::new(
            "calendar-custody-close-boot-test",
            std::num::NonZeroUsize::new(1).unwrap(),
            enzui_core::blocking_task::DEFAULT_QUEUE_CAPACITY,
        )
        .expect("start boot owner"),
    );
    app.boot_worker = std::sync::Arc::clone(&boot_owner);
    let boot_hold = crate::close_tests::hold_owner(&boot_owner);

    let second = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    let mut driver = crate::close_tests::CloseDriver::new(second);
    assert_eq!(
        driver.pump(&mut app, std::time::Duration::from_millis(80)),
        0,
        "second close after CustodyLost must still wait for live workers"
    );
    assert!(app.state.close_state.is_draining());
    boot_hold.release();
    assert_eq!(
        driver.pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "second close after CustodyLost must close once workers finish"
    );
    assert!(app.state.close_state.is_idle());
}

#[test]
fn deadline_veto_with_held_worker_replaces_existing_notice_and_discard_closes() {
    let dir = TempDir::new("deadline-discard");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue);
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);

    // Seed a non-PersistenceFailed notice to confirm Deadline replaces it.
    app.state.persist_notice = Some(PersistNotice::StartedFresh(
        path.with_file_name("kept.json"),
    ));

    let boot_owner = std::sync::Arc::new(
        enzui_core::blocking_task::BlockingTaskOwner::new(
            "calendar-deadline-discard-boot-test",
            std::num::NonZeroUsize::new(1).unwrap(),
            enzui_core::blocking_task::DEFAULT_QUEUE_CAPACITY,
        )
        .expect("start boot owner"),
    );
    app.boot_worker = std::sync::Arc::clone(&boot_owner);
    let _boot_hold = crate::close_tests::hold_owner(&boot_owner);

    let close = app.update(Message::CloseWindow(requested));
    let mut driver = crate::close_tests::CloseDriver::new(close);
    assert_eq!(
        driver.pump(&mut app, std::time::Duration::from_millis(50)),
        0,
        "held worker defers close"
    );
    assert!(app.state.close_state.is_draining());

    // Expire the close drain deadline while the worker is still held.
    app.state.close_state = crate::state::CloseState::Draining {
        window: requested,
        deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
        save_debt: None,
        reminder_debt: None,
    };
    let _ = app.update(Message::CloseDrainTick);
    assert!(matches!(
        app.state.close_state,
        crate::state::CloseState::Vetoed {
            reason: crate::state::CloseVetoReason::Deadline,
            ..
        }
    ));
    assert_eq!(
        app.state.persist_notice.as_ref(),
        Some(&PersistNotice::PersistenceFailed(
            persistence::CLOSE_DEADLINE_SUMMARY.to_owned()
        )),
        "Deadline veto must replace non-PersistenceFailed notices so Discard and close is visible"
    );

    // Choosing Discard and close after Deadline closes immediately even with the worker held.
    let discard = app.update(Message::DiscardUnsavedAndClose);
    assert_eq!(
        crate::close_tests::CloseDriver::new(discard)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "Discard and close after a Deadline veto must close immediately"
    );
    assert!(app.state.close_state.is_idle());
}

#[test]
fn reminder_failed_veto_shows_notice_and_discard_closes() {
    let dir = TempDir::new("reminder-failed-discard");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue);
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);

    app.state.close_state = crate::state::CloseState::Draining {
        window: requested,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(10),
        save_debt: None,
        reminder_debt: Some(7),
    };
    app.observe_reminder_for_close(7, false);

    assert!(matches!(
        app.state.close_state,
        crate::state::CloseState::Vetoed {
            reason: crate::state::CloseVetoReason::ReminderFailed,
            ..
        }
    ));
    assert_eq!(
        app.state.persist_notice.as_ref(),
        Some(&PersistNotice::PersistenceFailed(
            persistence::REMINDER_CLOSE_FAILED_SUMMARY.to_owned()
        )),
        "ReminderFailed veto must surface a PersistenceFailed notice with Retry and Discard and close"
    );

    let discard = app.update(Message::DiscardUnsavedAndClose);
    assert_eq!(
        crate::close_tests::CloseDriver::new(discard)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "Discard and close after ReminderFailed must close the window"
    );
    assert!(app.state.close_state.is_idle());
}

#[test]
fn persistence_failed_discard_still_waits_for_live_worker() {
    let dir = TempDir::new("persistence-discard-waits-worker");
    let path = dir.state_file();
    let queue = PersistenceQueue::default();
    let mut app = app_at(&path, queue.clone());
    let requested = iced::window::Id::unique();
    app.shell_window.bind(requested);
    queue.inject_write_error(std::io::ErrorKind::PermissionDenied, "permission denied");

    app.step(Message::NewEvent);
    app.step(Message::EditTitle("Unsaved event".into()));
    app.step(Message::SaveEvent);

    let first = app.update(Message::Window(
        enzui_widgets::title_bar_gesture::WindowCommand::Close,
    ));
    assert_eq!(
        crate::close_tests::CloseDriver::new(first)
            .pump(&mut app, std::time::Duration::from_secs(2)),
        0,
        "first close vetoes on PersistenceFailed"
    );
    assert!(app.state.close_state.is_vetoed());

    let boot_owner = std::sync::Arc::new(
        enzui_core::blocking_task::BlockingTaskOwner::new(
            "calendar-persist-discard-boot-test",
            std::num::NonZeroUsize::new(1).unwrap(),
            enzui_core::blocking_task::DEFAULT_QUEUE_CAPACITY,
        )
        .expect("start boot owner"),
    );
    app.boot_worker = std::sync::Arc::clone(&boot_owner);
    let boot_hold = crate::close_tests::hold_owner(&boot_owner);

    let discard = app.update(Message::DiscardUnsavedAndClose);
    let mut driver = crate::close_tests::CloseDriver::new(discard);
    assert_eq!(
        driver.pump(&mut app, std::time::Duration::from_millis(80)),
        0,
        "Discard and close after PersistenceFailed must still wait for an in-flight worker"
    );
    assert!(app.state.close_state.is_draining());

    boot_hold.release();
    assert_eq!(
        driver.pump(&mut app, std::time::Duration::from_secs(2)),
        1,
        "Discard and close must emit one window close once the worker finishes"
    );
    assert!(app.state.close_state.is_idle());
}
