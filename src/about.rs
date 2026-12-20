use enzui_widgets::about_dialog::AppAbout;

pub(crate) const INFO: AppAbout = AppAbout {
    name: "Calendar",
    icon: include_bytes!("../assets/dev.enzim.Calendar.svg"),
    description: "Plan events and manage your calendars.",
    version: env!("CARGO_PKG_VERSION"),
    license: env!("CARGO_PKG_LICENSE"),
    repository: env!("CARGO_PKG_REPOSITORY"),
};
