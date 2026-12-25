//! Calendar for agents with or without its window, behind `center`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use enzui_core::activation::hand_over::private_screen;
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
static HANDOVER_ON_CLOSE: AtomicBool = AtomicBool::new(false);

/// Records whether this process should keep delivering reminders after its window closes.
pub(crate) fn note_window_closing(app: &App) {
    CONTINUE_WINDOWLESS.store(app.keeps_reminders_resident(), Ordering::Release);
    HANDOVER_ON_CLOSE.store(
        app.update_installed || crate::update_handover::is_updated(),
        Ordering::Release,
    );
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
    if private_screen() {
        // A worker started from here would keep this screen and open its window there.
        if let Err(error) = start_worker_on_desktop() {
            eprintln!("enzim-calendar: reminders stop until Calendar starts again: {error}");
        }
        return exit;
    }
    if HANDOVER_ON_CLOSE.load(Ordering::Acquire) {
        match crate::update_handover::spawn_latest_background() {
            Ok(()) => return exit,
            Err(error) => {
                eprintln!(
                    "enzim-calendar: update handover on window close failed, keeping reminders alive: {error}"
                );
            }
        }
    }
    use std::os::unix::process::CommandExt;
    let Ok(executable) = std::env::current_exe() else {
        return exit;
    };
    let error = std::process::Command::new(executable)
        .arg(enzui_agent::center::background::BACKGROUND_FLAG)
        .exec();
    eprintln!("enzim-calendar: could not continue reminders without a window: {error}");
    exit
}

/// The session bus starts Calendar's service in the desktop's environment.
fn start_worker_on_desktop() -> Result<(), String> {
    const ALREADY_RUNNING: u32 = 2;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let bus = zbus::Connection::session()
            .await
            .map_err(|error| error.to_string())?;
        // The name of the closed window can take a moment to become free.
        for _ in 0..50 {
            let reply: u32 = bus
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "StartServiceByName",
                    &(crate::center::CENTER_APP_ID, 0_u32),
                )
                .await
                .and_then(|reply| reply.body().deserialize())
                .map_err(|error| error.to_string())?;
            if reply != ALREADY_RUNNING {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err("another process still has Calendar's name".into())
    })
}

pub(crate) fn launch_mode() -> Result<LaunchMode, String> {
    LaunchMode::from_args(std::env::args_os().skip(1)).map_err(|error| error.to_string())
}

pub(crate) fn export_manifest() -> std::process::ExitCode {
    enzui_agent_app::print_manifest(&crate::center::registry(), crate::center::metadata())
}

pub(crate) fn claim_for_gui() -> Result<DesktopClaim, enzui_agent_app::ApplicationServiceError> {
    let intent =
        crate::search::requested_at_launch().map_or(ApplicationIntent::Activate, |search| {
            ApplicationIntent::ActivateAction {
                name: crate::search::action_name(&search),
            }
        });
    enzui_agent_app::claim_desktop(crate::center::CENTER_APP_ID, intent)
}

pub(crate) fn run_background() -> Result<Option<App>, String> {
    let Some(service) = enzui_agent_app::claim_background(crate::center::CENTER_APP_ID)? else {
        return Ok(None);
    };
    let tasks =
        Arc::new(TaskHost::spawn().map_err(|error| format!("task host did not start: {error}"))?);
    let (mut app, mut boot) = App::new_windowless();
    app.agent = AgentProcess::windowless(Some(service), Arc::clone(&tasks));
    app.serve_search();
    let mut handover_disabled = false;
    loop {
        match enzui_agent_app::run_background(
            Background::new(app, handover_disabled),
            boot,
            &tasks,
            IDLE_EXIT,
        )
        .map_err(|error| error.to_string())?
        {
            BackgroundExit::Present(Background {
                mut app,
                update_installed,
                handover_disabled,
                ..
            }) => {
                if !handover_disabled
                    && !app.calendar_busy()
                    && (update_installed || crate::update_handover::is_updated())
                {
                    app.shutdown_center();
                    app.agent.release_application();
                    match crate::update_handover::spawn_latest_window(app.pending_search.as_ref()) {
                        Ok(()) => return Ok(None),
                        Err(error) => {
                            eprintln!(
                                "enzim-calendar: GUI update handover failed, presenting current version: {error}"
                            );
                            if let Some(service) =
                                enzui_agent_app::claim_background(crate::center::CENTER_APP_ID)?
                            {
                                app.agent =
                                    AgentProcess::windowless(Some(service), Arc::clone(&tasks));
                                app.serve_search();
                            }
                        }
                    }
                }
                return Ok(Some(app));
            }
            BackgroundExit::Idle(Background { mut app, .. }) => {
                app.shutdown_center();
                return Ok(None);
            }
            BackgroundExit::Exit(Background {
                app: mut returned,
                update_installed,
                ..
            }) => {
                let needs_handover = update_installed && returned.keeps_reminders_resident();
                returned.shutdown_center();
                returned.agent.release_application();
                if !needs_handover {
                    return Ok(None);
                }
                match crate::update_handover::spawn_latest_background() {
                    Ok(()) => return Ok(None),
                    Err(error) => {
                        eprintln!(
                            "enzim-calendar: update handover failed, keeping reminders alive: {error}"
                        );
                        let Some(service) =
                            enzui_agent_app::claim_background(crate::center::CENTER_APP_ID)?
                        else {
                            return Ok(None);
                        };
                        returned.agent =
                            AgentProcess::windowless(Some(service), Arc::clone(&tasks));
                        returned.serve_search();
                        app = returned;
                        handover_disabled = true;
                        boot = Task::none();
                    }
                }
            }
        }
    }
}

impl App {
    pub(crate) fn present_task(&mut self) -> Task<Message> {
        let (_launch, deferred) = self.agent.begin_presenting();
        // The window shows the reminders the desktop has not accepted.
        self.state.reminders.desktop_only = false;
        reminders::mark_shown(&mut self.state);
        reminders::check_alerts(&mut self.state);
        let save = self.schedule_persistence().unwrap_or_else(Task::none);
        Task::batch([deferred, save, self.open_pending_search()])
    }

    // A search choice waits for the window and the loaded events. An update can hand it to the
    // new version before that.
    pub(crate) fn open_pending_search(&mut self) -> Task<Message> {
        if self.agent.is_windowless() || matches!(self.state.overlay, Overlay::Booting { .. }) {
            return Task::none();
        }
        let Some(request) = self.pending_search.take() else {
            return Task::none();
        };
        self.update(Message::OpenSearchChoice(request))
    }

    pub(crate) fn application_wake(&mut self) -> Task<Message> {
        let calls = self.agent.take_application_calls();
        let launched = !calls.is_empty();
        let searches = self.agent.take_searches();
        if !launched && searches.is_empty() {
            return Task::none();
        }
        let handed_over = calls.iter().filter_map(|call| match &call.intent {
            ApplicationIntent::ActivateAction { name } => crate::search::from_action_name(name),
            _ => None,
        });
        if let Some(request) = handed_over
            .chain(searches.iter().map(|activation| activation.request.clone()))
            .last()
        {
            self.pending_search = Some(request);
        }
        let mut tasks = vec![self.open_pending_search()];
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
            eprintln!("enzim-calendar: Search provider unavailable: {error}");
        }
    }

    pub(crate) fn agent_subscription(&self) -> Subscription<Message> {
        self.agent
            .subscription(|_| Message::ApplicationWake, Message::BackgroundTaskRefused)
    }

    fn calendar_busy(&self) -> bool {
        matches!(self.state.overlay, Overlay::Booting { .. })
            || self.pending_save.is_some()
            || (self.state.reminders.desktop_only && self.notifier.awaits_answer())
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
    update_installed: bool,
    handover_disabled: bool,
}

impl Background {
    fn new(app: App, handover_disabled: bool) -> Self {
        Self {
            app,
            portal: None,
            update_installed: false,
            handover_disabled,
        }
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
        if matches!(message, Message::UpdateInstalled) {
            self.update_installed = true;
            return Task::none();
        }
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
            if self.handover_disabled {
                Subscription::none()
            } else {
                crate::update_handover::subscription()
            },
        ])
    }

    fn disposition(&self) -> Disposition {
        let app = &self.app;
        // Loading state without a connector is pending application work, not a disconnected broker.
        if app.center.is_none() && app.calendar_busy() {
            return Disposition::Working;
        }
        let base =
            enzui_agent_app::disposition(app.center.as_ref(), &app.agent, app.calendar_busy());
        if self.update_installed && matches!(base, Disposition::Idle | Disposition::Exit) {
            return Disposition::Exit;
        }
        match base {
            Disposition::Idle | Disposition::Exit if app.keeps_reminders_resident() => {
                Disposition::Working
            }
            disposition => disposition,
        }
    }

    // Due reminders keep the worker resident, but any instance can deliver them.
    fn can_leave(&self) -> bool {
        let app = &self.app;
        !app.calendar_busy()
            && matches!(
                enzui_agent_app::disposition(app.center.as_ref(), &app.agent, false),
                Disposition::Idle | Disposition::Exit
            )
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
