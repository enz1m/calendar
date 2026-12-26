//! Detects an installed app update in background mode and hands work over cleanly.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use enzui_agent_app::SearchRequest;
use iced::Subscription;
use iced::futures::{SinkExt, Stream};
use zbus::zvariant::{OwnedFd, Value};

use crate::message::Message;

const FLATPAK_INFO_PATH: &str = "/.flatpak-info";
const FLATPAK_UPDATED_PATH: &str = "/app/.updated";
const FLATPAK_PORTAL_DEST: &str = "org.freedesktop.portal.Flatpak";
const FLATPAK_PORTAL_PATH: &str = "/org/freedesktop/portal/Flatpak";
const FLATPAK_PORTAL_IFACE: &str = "org.freedesktop.portal.Flatpak";

/// `FLATPAK_SPAWN_FLAGS_LATEST_VERSION` (`1 << 1`): launch the latest installed
/// Flatpak commit instead of the running sandbox's commit.
/// `FLATPAK_SPAWN_FLAGS_WATCH_BUS` is intentionally omitted so the new process
/// keeps running after this old process exits.
const FLATPAK_SPAWN_FLAGS_LATEST_VERSION: u32 = 1 << 1;

const POLL_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExeIdentity {
    dev: u64,
    ino: u64,
}

static STARTUP_EXE: OnceLock<Option<(PathBuf, ExeIdentity)>> = OnceLock::new();

fn is_flatpak() -> bool {
    Path::new(FLATPAK_INFO_PATH).is_file()
}

fn binary_replaced(started: ExeIdentity, current: Option<ExeIdentity>) -> bool {
    current.is_some_and(|now| now != started)
}

#[cfg(unix)]
fn exe_identity(path: &Path) -> Option<ExeIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then_some(ExeIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

#[cfg(unix)]
fn startup_exe() -> Option<&'static (PathBuf, ExeIdentity)> {
    STARTUP_EXE
        .get_or_init(|| {
            let path = std::env::current_exe().ok()?;
            let id = exe_identity(&path)?;
            Some((path, id))
        })
        .as_ref()
}

/// Whether a newer version of Calendar is already installed on disk.
pub(crate) fn is_updated() -> bool {
    if is_flatpak() {
        return Path::new(FLATPAK_UPDATED_PATH).exists();
    }
    #[cfg(unix)]
    if let Some((path, started)) = startup_exe() {
        return binary_replaced(*started, exe_identity(path));
    }
    false
}

/// Watches for a newly installed version of Calendar.
pub(crate) fn subscription() -> Subscription<Message> {
    Subscription::run(watch_updates)
}

fn watch_updates() -> impl Stream<Item = Message> {
    iced::stream::channel(
        1,
        |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            #[cfg(unix)]
            let _ = startup_exe();
            loop {
                if is_updated() {
                    let _ = output.send(Message::UpdateInstalled).await;
                    break;
                }
                tokio::time::sleep(POLL_INTERVAL).await;
            }
            std::future::pending::<()>().await;
        },
    )
}

/// Starts the newly installed version without a window, for resident reminders.
pub(crate) fn spawn_latest_background() -> Result<(), String> {
    spawn_latest(&[enzui_agent::center::background::BACKGROUND_FLAG.to_owned()])
}

/// Starts the newly installed version for a desktop launch, with the search choice it was for.
pub(crate) fn spawn_latest_window(search: Option<&SearchRequest>) -> Result<(), String> {
    let search = search.map(|request| format!("--{}", crate::search::action_name(request)));
    spawn_latest(search.as_slice())
}

fn spawn_latest(arguments: &[String]) -> Result<(), String> {
    if is_flatpak() {
        spawn_latest_flatpak(arguments)
    } else {
        exec_latest_native(arguments)
    }
}

fn spawn_latest_flatpak(arguments: &[String]) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("runtime for update handover failed: {error}"))?;
    runtime.block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(|error| format!("session bus unavailable: {error}"))?;
        let cwd: Vec<u8> = b"/\0".to_vec();
        let argv: Vec<Vec<u8>> = std::iter::once(env!("CARGO_BIN_NAME"))
            .chain(arguments.iter().map(String::as_str))
            .map(|argument| format!("{argument}\0").into_bytes())
            .collect();
        let fds: HashMap<u32, OwnedFd> = HashMap::new();
        let envs: HashMap<String, String> = HashMap::new();
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        let _reply = connection
            .call_method(
                Some(FLATPAK_PORTAL_DEST),
                FLATPAK_PORTAL_PATH,
                Some(FLATPAK_PORTAL_IFACE),
                "Spawn",
                &(
                    cwd,
                    argv,
                    fds,
                    envs,
                    FLATPAK_SPAWN_FLAGS_LATEST_VERSION,
                    options,
                ),
            )
            .await
            .map_err(|error| format!("Flatpak portal Spawn failed: {error}"))?;
        Ok(())
    })
}

#[cfg(unix)]
fn exec_latest_native(arguments: &[String]) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let executable = std::env::current_exe()
        .map_err(|error| format!("could not resolve executable path: {error}"))?;
    let path = executable
        .to_str()
        .and_then(|s| s.strip_suffix(" (deleted)"))
        .map_or(executable.as_path(), Path::new);
    let error = std::process::Command::new(path).args(arguments).exec();
    Err(format!("could not exec updated binary: {error}"))
}

#[cfg(not(unix))]
fn exec_latest_native(_arguments: &[String]) -> Result<(), String> {
    Err("native handover unsupported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_replacement_requires_new_existing_binary() {
        let old = ExeIdentity { dev: 1, ino: 100 };
        let new = ExeIdentity { dev: 1, ino: 101 };
        assert!(!binary_replaced(old, Some(old)), "unchanged binary");
        assert!(!binary_replaced(old, None), "missing binary");
        assert!(binary_replaced(old, Some(new)), "replaced binary");
    }
}
