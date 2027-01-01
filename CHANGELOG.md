# Changelog

## 0.1.43

- Calendar keeps syncing when a server sends a cancelled event. Moving a repeating event keeps the date you chose.

## 0.1.42

- The Assistant shows which event it wants to change and asks which days you mean before it changes a repeating event. Repeating events keep their time zone.

## 0.1.41

- Preview moves and resizes while dragging events. Saved events stay visible in the week view.

## 0.1.40

- The first window uses your chosen light or dark colors immediately. The app also redraws more reliably with software rendering.

## 0.1.39

- Choose a name and color for a new calendar, repeat events on selected weekdays and follow a second time zone.

## 0.1.38

- Calendar keeps invalid times visible so you can correct them before saving.

## 0.1.37 — 2026-12-28

- Calendar asks you to correct invalid email addresses before inviting guests.

## 0.1.36 — 2026-12-28

- Short events are easier to read. When you export a calendar, Calendar tells you if it is empty or turned off.

## 0.1.35 — 2026-12-28

- Calendar warns you if an event ends before it starts.

## 0.1.34 — 2026-12-28

- See the filename when you export a calendar.

## 0.1.33 — 2026-12-26

- In full screen, the app reaches every edge of the screen.

## 0.1.32 — 2026-12-26

- When you ask about an event that runs past midnight, the answer can now include the day it ends.

## 0.1.31 — 2026-12-26

- Reminders also appear while something else is open in Calendar.
- Deleting or restoring a repeating event includes the dates you moved.
- Calendar opens on a connected phone while reminders run in the background.

## 0.1.30 — 2026-12-23

- Set the start and end of an event, date and time, in one place.
- Calendar asks before an unsaved event is replaced by another one.
- Hours outside the working day are tinted, and event times are shorter.
- A reminder stays due until it has really been shown.
- Search on the desktop also finds your events.
- Settings has a sidebar with its pages.
- Everything in the app grows with the text size you choose in Settings.
- Menus are calmer and wide enough for their text, and tooltips appear only where an icon needs explaining.
- The new texts are available in all supported languages.

## Unreleased

- The desktop’s Search shows your events, also when Calendar is closed and you choose to search inside it.
- The view and calendar choosers are as tall as the search field beside them.
- An event chosen in the desktop’s Search also opens right after Calendar was updated.
- Settings has its pages in a sidebar, and working hours have a row for the start and the end.
- A reminder the desktop could not show is tried again, and waits for you in Calendar if that fails too.
- An event’s time names AM or PM once when both ends share it, the hours outside your working day match the page, and days with events have a round dot in the small month.
- Opening an event from the desktop’s Search or a reminder while you are still writing another one asks whether to save it first.

## 0.1.29 — 2026-12-22

- Press Enter to save a new event. Clicking outside the form keeps your draft.
- Dates follow the language of the app.
- The full-screen view has a solid background, and the all-day label is translated.
- Closing an event you have changed asks whether to save it.

## 0.1.28 — 2026-12-21

- Allow closing the window after a save failure and detect replaced state files.

## 0.1.27 — 2026-12-20

- Add Assistant support for updating and deleting calendar events with recurrence safety.

## 0.1.26 — 2026-12-20

- Accept local clock times when creating events with Assistant.

## 0.1.25 — 2026-12-20

- Let Assistant list events and add appointments with your permission.

## 0.1.24 — 2026-12-20

- Open About in Settings to see the app version, licence, website and source code.

## 0.1.23 — 2026-12-20

- This update includes enzUI support for clearing search fields and more even borders around full-width content.

## 0.1.22 — 2026-12-16

- Screen readers can now see and read the app.
- The app now uses the 26.08 Freedesktop runtime.

## 0.1.21 — 2026-12-16

- The app command is now enzim-calendar, and integration with the desktop uses the dev.enzim service names.

## 0.1.20 — 2026-12-15

- The app ID is now dev.enzim.Calendar.

## 0.1.9 — 2026-12-02

- Switch periods faster in Month, Year, and Agenda views when your calendar has many events.

## 0.1.8 — 2026-11-30

- Reminders arrive while the window is closed. In the Flatpak, Calendar keeps running without a window while reminders are due and asks the desktop to start it at login.
- Imported invitations in time zones with daylight saving time keep their exact time, including Outlook's Windows zone names and repeating events.
- New events start at the next hour today, events ending at midnight show 00:00, and the week view opens at the current time.

## 0.1.6 — 2026-11-30

- Translate the app into the supported desktop languages.

## 0.1.4

- Open the Calendar Flatpak without a background reminder warning. The Reminders settings explain when reminders are delivered.

## 0.1.2

- Exported calendars keep the time information for recurring events with a scheduled end date.
- The calendar window can appear without waiting for display setup on Wayland.

## 0.1.0

- Manage local events, schedules and reminders.
- Public enzUI Alpha 0.1 with native themes and system/theme fonts.
