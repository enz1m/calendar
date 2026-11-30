# Calendar

Manage local events, schedules and reminders. Built with [enzUI](https://github.com/enz1m/enzui).

<table>
  <tr>
    <td align="center"><a href="docs/screenshots/basic-light.png"><img src="docs/screenshots/basic-light.png" width="200" alt="Calendar — Month · light"></a><br><sub>Month · light</sub></td>
    <td align="center"><a href="docs/screenshots/basic-dark.png"><img src="docs/screenshots/basic-dark.png" width="200" alt="Calendar — Week · dark"></a><br><sub>Week · dark</sub></td>
    <td align="center"><a href="docs/screenshots/lavender.png"><img src="docs/screenshots/lavender.png" width="200" alt="Calendar — Day events"></a><br><sub>Day events</sub></td>
    <td align="center"><a href="docs/screenshots/sage.png"><img src="docs/screenshots/sage.png" width="200" alt="Calendar — Agenda"></a><br><sub>Agenda</sub></td>
  </tr>
  <tr>
    <td align="center"><a href="docs/screenshots/ember.png"><img src="docs/screenshots/ember.png" width="200" alt="Calendar — Year"></a><br><sub>Year</sub></td>
    <td align="center"><a href="docs/screenshots/lagoon.png"><img src="docs/screenshots/lagoon.png" width="200" alt="Calendar — Repeating event"></a><br><sub>Repeating event</sub></td>
    <td align="center"><a href="docs/screenshots/precision.png"><img src="docs/screenshots/precision.png" width="200" alt="Calendar — Preferences"></a><br><sub>Preferences</sub></td>
    <td align="center"><a href="docs/screenshots/comfort.png"><img src="docs/screenshots/comfort.png" width="200" alt="Calendar — Day"></a><br><sub>Day</sub></td>
  </tr>
</table>

Click a screenshot to enlarge. Images use isolated example data and shared enzUI themes.

## Features

- Day, week, month, year and agenda views with searchable events.
- Multiple local calendars, recurring events and reminders.
- Import and export iCalendar files; drag events between applications.

## Build and run

Use Rust **1.99.1** (minimum **1.95**), a C/C++ toolchain and pkg-config.
Linux UI builds need Wayland/XKB, GLib/GIO, fontconfig and Vulkan/EGL development support.

```sh
git clone https://github.com/enz1m/calendar.git
cd calendar
cargo fetch --locked
cargo build --locked
cargo run --locked
```

Dependencies pin public [enzUI source](https://github.com/enz1m/enzui)
and its matching public foundation forks. No sibling framework checkout is needed.
Wayland is enabled by default; use `--features x11` when X11 support is needed.
Use `cargo build --release --locked` for an optimized binary.

## Files and desktop integration

Open `.ics` files to import events; exported iCalendar files work with other calendar applications.

## Requirements and limits

Calendar stores its own local calendars. Imported times resolve their TZID through the file's
VTIMEZONE rules, the IANA database (system or bundled) or a Windows zone name. A repeating event
from another zone becomes a local-time series; the import warns when that zone changes clocks on
other dates. Unknown zones are refused rather than guessed. Reminder delivery requires a running
desktop session. Native installs use the framework’s user-systemd scheduler while Calendar is
closed. Sandboxed builds, including Flatpak, keep the process running without a window
(`--agent-background`) while a reminder is due and request start at login through the Background
portal; no host filesystem or systemd permission is needed.

Shared enzUI theme settings apply live. Translations are under `assets/locales`;
locale coverage varies.

## Development

```sh
cargo fmt --all -- --check
ICED_TEST_BACKEND=software cargo test --locked --all-targets -- --test-threads=1
cargo clippy --locked --all-targets -- -D warnings
```

Reminder integration tests require Python 3, Bubblewrap, `dbus-daemon` and the
`America/New_York` timezone data. These are test fixtures; the application does
not require Python. See [isolated reminder checks](tests/fixtures/reminder_activation/README.md).

Keep tests for durable workflows, data integrity, resource ownership and security
boundaries. See [contributing](CONTRIBUTING.md).

Licensed under [MIT](LICENSE). See [third-party notices](THIRD_PARTY.md) for
dependency and test-renderer attribution.
