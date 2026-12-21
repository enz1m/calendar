//! Calendar message keys and locale-aware domain formatting.
use enzui_core::localization::{Arguments, Catalog, CatalogBuilder, Locale, Localizer, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

include!(concat!(env!("OUT_DIR"), "/embedded_locales.rs"));

static KEYS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/locales/keys.json"))
        .expect("embedded message index")
});
static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    let mut builder = CatalogBuilder::new();
    for (locale, resource) in EMBEDDED_LOCALES {
        if locale == "en-US" {
            builder
                .add_resource(locale, resource)
                .expect("valid English catalog");
        } else if let Err(error) = builder.add_resource(locale, resource) {
            eprintln!("warning: skipping invalid locale {locale:?}: {error}");
        }
    }
    builder.build()
});
fn explicit_category_locale_from_env(
    category: enzui_core::localization::LocaleCategory,
    read: impl Fn(&str) -> Option<String>,
) -> Option<Locale> {
    if read("ENZUI_LOCALE")
        .and_then(|tag| tag.parse::<Locale>().ok())
        .is_some()
    {
        return None;
    }
    ["LC_ALL", category.variable()]
        .into_iter()
        .filter_map(&read)
        .find_map(|value| Locale::from_posix(&value).ok())
}

fn app_localizer_from_env(read: impl Fn(&str) -> Option<String>) -> Localizer {
    let preferred = read("ENZUI_LOCALE")
        .and_then(|tag| tag.parse().ok())
        .map_or_else(
            || enzui_core::localization::preferred_locales_from_env(&read),
            |locale| vec![locale],
        );
    let localizer = for_locales(preferred);
    for category in enzui_core::localization::LocaleCategory::ALL {
        let locale = explicit_category_locale_from_env(category, &read);
        let _ = localizer.set_category_locale(category, locale);
    }
    localizer
}

pub(crate) fn app_localizer() -> Localizer {
    app_localizer_from_env(|key| std::env::var(key).ok())
}

pub(crate) fn for_locales(locales: Vec<Locale>) -> Localizer {
    Localizer::new(
        CATALOG.clone(),
        locales,
        "en-US".parse().expect("English locale"),
    )
}
pub(crate) fn localizer() -> Localizer {
    enzui_core::localization::scoped().unwrap_or_else(app_localizer)
}
pub(crate) fn tr(source: impl AsRef<str>) -> String {
    let source = source.as_ref();
    KEYS.get(source)
        .map_or_else(|| source.to_owned(), |key| localizer().text(key))
}
pub(crate) fn format(source: &str, values: &[(&str, Value<'_>)]) -> String {
    let mut arguments = Arguments::new();
    for (name, value) in values {
        arguments.set(*name, value.clone());
    }
    let key = KEYS.get(source).map_or(source, String::as_str);
    localizer().text_with(key, &arguments)
}
pub(crate) fn date(date: enzui_core::civil_date::Date, full: bool) -> String {
    use enzui_core::localization::DateStyle;
    localizer()
        .locale_for(enzui_core::localization::LocaleCategory::Time)
        .format_date(
            date,
            if full {
                DateStyle::Full
            } else {
                DateStyle::Medium
            },
        )
        .unwrap_or_else(|_| date.to_string())
}

pub(crate) fn count(key: &str, count: usize) -> String {
    format(key, &[("count", (count as i64).into())])
}
pub(crate) fn rtl() -> bool {
    localizer().locale().direction() == enzui_core::placement::Direction::RightToLeft
}

pub(crate) fn number(value: u32) -> String {
    use enzui_core::calendar_semantics::CalendarLabels;
    localizer().scope(|| enzui_core::localization::LocalizedCalendarLabels.day_number(value))
}


#[cfg(test)]
mod tests {
    use super::*;
    use enzui_core::calendar_semantics::CalendarLabels;
    use enzui_core::civil_date::{Weekday, YearMonth};

    #[test]
    fn language_override_localizes_date_and_weekday_labels_despite_english_lang() {
        let localizer = app_localizer_from_env(|key| match key {
            "LANGUAGE" => Some("de".to_owned()),
            "LANG" => Some("en_US.UTF-8".to_owned()),
            _ => None,
        });
        localizer.scope(|| {
            let labels = enzui_core::localization::LocalizedCalendarLabels;
            assert_eq!(labels.month_year(YearMonth::new(2026, 12).expect("valid month")), "Dezember 2026");
            assert_eq!(labels.weekday_short(Weekday::Sunday), "So");
            assert_eq!(labels.weekday_short(Weekday::Monday), "Mo");
            assert_eq!(labels.weekday_narrow(Weekday::Wednesday), "M");
        });
    }

    #[test]
    fn explicit_lc_time_still_overrides_date_formatting() {
        let localizer = app_localizer_from_env(|key| match key {
            "LANGUAGE" => Some("de".to_owned()),
            "LANG" => Some("en_US.UTF-8".to_owned()),
            "LC_TIME" => Some("fr_FR.UTF-8".to_owned()),
            _ => None,
        });
        localizer.scope(|| {
            let labels = enzui_core::localization::LocalizedCalendarLabels;
            assert_eq!(labels.month_year(YearMonth::new(2026, 12).expect("valid month")), "décembre 2026");
        });
    }
}
