//! Calendar for agents with or without its window, behind `center`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use enzui_core::portal::background::{BackgroundPortal, BackgroundRequest};

use enzui_agent::center::background::Disposition;
use enzui_agent::center::task_host::{TaskHost, TaskHostError};
use enzui_agent_app::{
    AgentProcess, ApplicationIntent, BackgroundApp, BackgroundExit, DEFAULT_IDLE_EXIT, LaunchMode,
};

use super::*;

pub(crate) use enzui_agent_app::DesktopClaim;

pub(crate) const IDLE_EXIT: Duration = DEFAULT_IDLE_EXIT;

// Set when the last window closes while reminders are due and no durable scheduler exists.
static CONTINUE_WINDOWLESS: AtomicBool = AtomicBool::new(false);

/// Records whether this process should keep delivering reminders after its window closes.
pub(crate) fn note_window_closing(app: &App) {
    CONTINUE_WINDOWLESS.store(app.keeps_reminders_resident(), Ordering::Release);
}

/// Replaces this process with a windowless reminder worker when the closed window left reminders
/// that no durable scheduler will deliver.
///
/// The worker replaces the process image instead of spawning a child because an application
/// sandbox ends with its first process.
pub(crate) fn continue_windowless(exit: std::process::ExitCode) -> std::process::ExitCode {
    if exit != std::process::ExitCode::SUCCESS || !CONTINUE_WINDOWLESS.load(Ordering::Acquire) {
        return exit;
    }
    use std::os::unix::process::CommandExt;
    let Ok(executable) = std::env::current_exe() else {
        return exit;
    };
    let error = std::process::Command::new(executable)
        .arg(enzui_agent::center::background::BACKGROUND_FLAG)
        .exec();
    eprintln!("calendar-app: could not continue reminders without a window: {error}");
    exit
}

pub(crate) fn launch_mode() -> Result<LaunchMode, String> {
    LaunchMode::from_args(std::env::args_os().skip(1)).map_err(|error| error.to_string())
}

pub(crate) fn export_manifest() -> std::process::ExitCode {
    enzui_agent_app::print_manifest(&crate::center::registry(), crate::center::metadata())
}

pub(crate) fn claim_for_gui() -> Result<DesktopClaim, enzui_agent_app::ApplicationServiceError> {
    enzui_agent_app::claim_desktop(crate::center::CENTER_APP_ID, ApplicationIntent::Activate)
}

pub(crate) fn run_background() -> Result<Option<App>, String> {
    let Some(service) = enzui_agent_app::claim_background(crate::center::CENTER_APP_ID)? else {
        return Ok(None);
    };
    let tasks =
        Arc::new(TaskHost::spawn().map_err(|error| format!("task host did not start: {error}"))?);
    let (mut app, boot) = App::new_windowless();
    app.agent = AgentProcess::windowless(Some(service), Arc::clone(&tasks));
    app.serve_search();
    match enzui_agent_app::run_background(Background::new(app), boot, &tasks, IDLE_EXIT)
        .map_err(|error| error.to_string())?
    {
        BackgroundExit::Present(Background { app, .. }) => Ok(Some(app)),
        BackgroundExit::Idle(Background { mut app, .. })
        | BackgroundExit::Exit(Background { mut app, .. }) => {
            app.shutdown_center();
            Ok(None)
        }
    }
}

impl App {
    pub(crate) fn present_task(&mut self) -> Task<Message> {
        let (_launch, deferred) = self.agent.begin_presenting();
        deferred
    }

    pub(crate) fn application_wake(&mut self) -> Task<Message> {
        let calls = self.agent.take_application_calls();
        let launched = !calls.is_empty();
        let searches = self.agent.take_searches();
        if !launched && searches.is_empty() {
            return Task::none();
        }
        let messages: Vec<_> = searches
            .iter()
            .flat_map(|activation| crate::search::messages_for(&self.state, &activation.request))
            .collect();
        let mut tasks: Vec<Task<Message>> = messages
            .into_iter()
            .map(|message| self.update(message))
            .collect();
        let contexts = calls
            .into_iter()
            .map(|call| call.context)
            .chain(searches.into_iter().map(|search| search.context));
        for mut context in contexts {
            tasks.push(iced::window::latest().then(move |window| {
                match (window, context.take()) {
                    (Some(window), Some(context)) => context
                        .activate(window, Instant::now())
                        .map(|_| Message::ApplicationWake),
                    (Some(window), None) => iced::window::gain_focus(window),
                    _ => Task::none(),
                }
            }));
        }
        Task::batch(tasks)
    }

    pub(crate) fn serve_search(&mut self) {
        self.search_index.refresh(&self.state);
        if let Err(error) = self.agent.serve_search(self.search_index.provider()) {
            eprintln!("calendar-app: Search provider unavailable: {error}");
        }
    }

    pub(crate) fn agent_subscription(&self) -> Subscription<Message> {
        self.agent
            .subscription(|_| Message::ApplicationWake, Message::BackgroundTaskRefused)
    }

    fn calendar_busy(&self) -> bool {
        matches!(self.state.overlay, Overlay::Booting { .. }) || self.pending_save.is_some()
    }

    /// Whether reminders depend on this process staying alive: some reminder is still due and
    /// no durable scheduler can start Calendar for it.
    pub(crate) fn keeps_reminders_resident(&self) -> bool {
        self.persist.is_enabled()
            && !self.notifier.can_schedule_durable()
            && reminder_due_later(&self.state)
    }

    fn next_reminder_wake(&self) -> Option<Instant> {
        let desired = crate::reminder_activation::desired(&self.state).ok()??;
        let wait = desired.instant().duration_since(SystemTime::now()).ok()?;
        Some(Instant::now() + wait)
    }

    pub(crate) fn reminder_subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            crate::startup::minute_tick(),
            self.notifier
                .wake_subscription()
                .map(|_| Message::NotificationWake),
        ])
    }
}

/// Whether any visible reminder or snooze is still to be delivered.
fn reminder_due_later(state: &crate::state::AppState) -> bool {
    crate::reminder_activation::desired(state)
        .ok()
        .flatten()
        .is_some()
}

struct Background {
    app: App,
    portal: Option<BackgroundPortal>,
}

impl Background {
    fn new(app: App) -> Self {
        Self { app, portal: None }
    }

    // The desktop lists a resident worker as a background app and starts it at login.
    fn request_residency(&mut self) {
        if self.portal.is_some() || !self.app.keeps_reminders_resident() {
            return;
        }
        let mut portal = BackgroundPortal::new();
        portal.request(
            BackgroundRequest::new(crate::l10n::tr(
                "Calendar delivers event reminders while its window is closed.",
            ))
            .autostart([
                env!("CARGO_BIN_NAME").to_owned(),
                enzui_agent::center::background::BACKGROUND_FLAG.to_owned(),
            ]),
        );
        portal.set_status(Some(&crate::l10n::tr("Waiting for event reminders")));
        self.portal = Some(portal);
    }
}

impl std::fmt::Debug for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Background").field(&self.app.agent).finish()
    }
}

impl BackgroundApp for Background {
    type Message = Message;

    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.app.update(message);
        if !matches!(self.app.state.overlay, Overlay::Booting { .. }) {
            self.request_residency();
        }
        task
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.app.center_subscription(),
            self.app.agent_subscription(),
            self.app.reminder_subscription(),
        ])
    }

    fn disposition(&self) -> Disposition {
        let app = &self.app;
        // Loading state without a connector is pending application work, not a disconnected broker.
        if app.center.is_none() && app.calendar_busy() {
            return Disposition::Working;
        }
        match enzui_agent_app::disposition(app.center.as_ref(), &app.agent, app.calendar_busy()) {
            Disposition::Idle | Disposition::Exit if app.keeps_reminders_resident() => {
                Disposition::Working
            }
            disposition => disposition,
        }
    }

    fn wake_at(&self) -> Option<Instant> {
        let call = self
            .app
            .center
            .as_ref()
            .and_then(enzui_agent_app::deadline_instant);
        match (call, self.app.next_reminder_wake()) {
            (Some(call), Some(reminder)) => Some(call.min(reminder)),
            (call, reminder) => call.or(reminder),
        }
    }

    fn wake(&mut self) -> Task<Message> {
        if let Some(host) = self.app.center.as_mut() {
            let _ended = host.poll_ended();
        }
        self.app
            .update(crate::startup::minute_message(Instant::now()))
    }

    fn refused(&mut self, error: TaskHostError) -> Task<Message> {
        self.app
            .update(Message::BackgroundTaskRefused(error.to_string()))
    }
}

#[cfg(test)]
#[path = "background_tests.rs"]
mod tests;
