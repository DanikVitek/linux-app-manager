//! Compile-time-verified, O(1), zero-allocation translation catalogs.
//!
//! Each supported [`Locale`] maps in constant time to a static [`Catalog`] struct
//! whose fields are checked exhaustively by the compiler across every locale module.

mod en_us;
mod uk_ua;

use api_types::{
    AppSource,
    Category,
    LocationKind,
    StandardCategory,
};
use leptos::prelude::{
    Get as _,
    ReadSignal,
    WriteSignal,
    expect_context,
    provide_context,
    signal,
};

/// Supported UI languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    EnUs,
    UkUa,
}

impl Locale {
    /// Parse a locale tag such as `uk-UA` or `uk_UA.UTF-8`.
    pub fn from_tag(tag: &str) -> Self {
        if tag
            .get(..2)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("uk"))
        {
            Self::UkUa
        } else {
            Self::EnUs
        }
    }

    /// BCP-47 tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::UkUa => "uk-UA",
        }
    }

    /// Native display name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::EnUs => "English (United States)",
            Self::UkUa => "Українська",
        }
    }

    /// All supported locales.
    pub const fn all() -> [Self; 2] {
        [Self::EnUs, Self::UkUa]
    }

    /// O(1) access to the compile-time translation catalog for this locale.
    pub const fn t(self) -> &'static Catalog {
        match self {
            Self::EnUs => &en_us::CATALOG,
            Self::UkUa => &uk_ua::CATALOG,
        }
    }
}

/// Provide decoupled read/write [`Locale`] signals in Leptos context.
pub fn provide_locale(initial: Locale) -> ReadSignal<Locale> {
    let (locale, set_locale) = signal(initial);
    provide_context(locale);
    provide_context(set_locale);
    locale
}

/// Read-only access to the active [`Locale`] signal from Leptos context.
pub fn use_locale() -> ReadSignal<Locale> {
    expect_context::<ReadSignal<Locale>>()
}

/// Write-only setter for updating the active [`Locale`] from Leptos context.
pub fn use_set_locale() -> WriteSignal<Locale> {
    expect_context::<WriteSignal<Locale>>()
}

/// Derived reactive getter returning the active compile-time [`Catalog`] in O(1).
pub fn use_translation() -> impl Fn() -> &'static Catalog + Copy + Send + Sync + 'static {
    let locale = use_locale();
    move || locale.get().t()
}

/// Function pointer selecting a static translated string from [`Catalog`].
pub type TextSelector = fn(&'static Catalog) -> &'static str;

/// Dialog error that avoids heap allocation for static validation messages
/// and stays reactive when the active [`Locale`] changes.
#[derive(Debug, Clone)]
pub enum DialogError {
    Translated(TextSelector),
    Message(String),
}

impl DialogError {
    /// Resolve the display text for `locale`.
    pub fn as_str(&self, locale: Locale) -> &str {
        match self {
            Self::Translated(select) => select(locale.t()),
            Self::Message(message) => message,
        }
    }
}

/// Complete compile-time translation catalog for one [`Locale`].
pub struct Catalog {
    pub app: AppStrings,
    pub nav: NavStrings,
    pub search: SearchStrings,
    pub list: ListStrings,
    pub category: CategoryStrings,
    pub source: SourceStrings,
    pub details: DetailsStrings,
    pub edit: EditStrings,
    pub install: InstallStrings,
    pub settings: SettingsStrings,
    pub location: LocationStrings,
    pub system: SystemStrings,
    pub common: CommonStrings,
}

impl Catalog {
    /// O(1) localized label for a standard Freedesktop main category.
    pub const fn standard_category(&self, category: StandardCategory) -> &'static str {
        match category {
            StandardCategory::Audio => self.category.audio,
            StandardCategory::AudioVideo => self.category.audio_video,
            StandardCategory::Development => self.category.development,
            StandardCategory::Education => self.category.education,
            StandardCategory::Game => self.category.game,
            StandardCategory::Graphics => self.category.graphics,
            StandardCategory::Network => self.category.network,
            StandardCategory::Office => self.category.office,
            StandardCategory::Science => self.category.science,
            StandardCategory::Settings => self.category.settings,
            StandardCategory::System => self.category.system,
            StandardCategory::Utility => self.category.utility,
            StandardCategory::Video => self.category.video,
            StandardCategory::Other => self.category.other,
        }
    }

    /// O(1) localized label for a desktop category, falling back to the raw interned identifier.
    pub fn category(&self, category: Category) -> &'static str {
        match category {
            Category::Standard(standard) => self.standard_category(standard),
            Category::Extra(extra) => extra.as_str(),
        }
    }

    /// O(1) localized label for an application source.
    pub const fn app_source(&self, source: AppSource) -> &'static str {
        match source {
            AppSource::DesktopEntry => self.source.desktop_entry,
            AppSource::ManagedAppImage => self.source.managed_app_image,
            AppSource::ManagedArchive => self.source.managed_archive,
            AppSource::SystemPackage => self.source.system_package,
            AppSource::Flatpak => self.source.flatpak,
        }
    }

    /// O(1) localized label for a well-known XDG integration location.
    pub const fn location(&self, kind: LocationKind) -> &'static str {
        match kind {
            LocationKind::Applications => self.location.applications,
            LocationKind::Binaries => self.location.binaries,
            LocationKind::Icons => self.location.icons,
        }
    }
}

pub struct AppStrings {
    pub title: &'static str,
    pub subtitle: &'static str,
}

pub struct NavStrings {
    pub menu: &'static str,
    pub installed: &'static str,
    pub managed: &'static str,
    pub system: &'static str,
    pub settings: &'static str,
    pub categories: &'static str,
}

pub struct SearchStrings {
    pub placeholder: &'static str,
    pub system_placeholder: &'static str,
}

pub struct ListStrings {
    pub empty: &'static str,
}

pub struct CategoryStrings {
    pub all: &'static str,
    pub more: &'static str,
    pub filter_placeholder: &'static str,
    pub audio: &'static str,
    pub audio_video: &'static str,
    pub development: &'static str,
    pub education: &'static str,
    pub game: &'static str,
    pub graphics: &'static str,
    pub network: &'static str,
    pub office: &'static str,
    pub science: &'static str,
    pub settings: &'static str,
    pub system: &'static str,
    pub utility: &'static str,
    pub video: &'static str,
    pub other: &'static str,
}

pub struct SourceStrings {
    pub desktop_entry: &'static str,
    pub managed_app_image: &'static str,
    pub managed_archive: &'static str,
    pub system_package: &'static str,
    pub flatpak: &'static str,
}

pub struct DetailsStrings {
    pub version: &'static str,
    pub source: &'static str,
    pub executable: &'static str,
    pub desktop_file: &'static str,
    pub mime: &'static str,
    pub no_mime: &'static str,
    pub uninstall: &'static str,
    pub edit: &'static str,
    pub rename_binary: &'static str,
    pub set_default: &'static str,
    pub is_default: &'static str,
    pub managed: &'static str,
    pub categories: &'static str,
}

pub struct EditStrings {
    pub title: &'static str,
    pub desktop_file_name: &'static str,
    pub rename_binary: &'static str,
    pub name_required: &'static str,
    pub desktop_id_invalid: &'static str,
    pub system_entry_note: &'static str,
}

pub struct InstallStrings {
    pub title: &'static str,
    pub file: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub generic_name: &'static str,
    pub generic_name_placeholder: &'static str,
    pub comment: &'static str,
    pub comment_placeholder: &'static str,
    pub executable: &'static str,
    pub icon_file: &'static str,
    pub choose_icon: &'static str,
    pub clear_icon: &'static str,
    pub icon_name: &'static str,
    pub icon_name_placeholder: &'static str,
    pub categories: &'static str,
    pub add_category: &'static str,
    pub custom_category_placeholder: &'static str,
    pub add_custom_category: &'static str,
    pub remove_category: &'static str,
    pub mime_types: &'static str,
    pub mime_types_placeholder: &'static str,
    pub remove_mime_type: &'static str,
    pub terminal: &'static str,
    pub startup_wm_class: &'static str,
    pub startup_wm_class_placeholder: &'static str,
    pub replace_existing: &'static str,
    pub replace_placeholder: &'static str,
    pub properties_hint: &'static str,
    pub no_managed_apps: &'static str,
    pub suggested_update: &'static str,
    pub url: &'static str,
    pub choose_file: &'static str,
    pub no_file: &'static str,
    pub inspect: &'static str,
    pub install: &'static str,
    pub cancel: &'static str,
    pub url_placeholder: &'static str,
    pub hash_placeholder: &'static str,
    pub warnings: &'static str,
    pub busy: &'static str,
    pub complete_title: &'static str,
    pub complete_summary: &'static str,
    pub app_id: &'static str,
    pub open_library: &'static str,
    pub source_required: &'static str,
}

pub struct SettingsStrings {
    pub title: &'static str,
    pub install_root: &'static str,
    pub install_root_hint: &'static str,
    pub locale: &'static str,
    pub group_categories: &'static str,
    pub show_hidden: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub integration: &'static str,
    pub kde_context_menu: &'static str,
    pub kde_context_menu_desc: &'static str,
    pub kde_context_menu_toggle: &'static str,
    pub kde_status_user: &'static str,
    pub kde_status_system: &'static str,
    pub kde_status_both: &'static str,
    pub kde_status_off: &'static str,
    pub kde_system_note: &'static str,
    pub kde_menu_path: &'static str,
    pub kde_exec_path: &'static str,
    pub locations: &'static str,
}

pub struct LocationStrings {
    pub applications: &'static str,
    pub binaries: &'static str,
    pub icons: &'static str,
}

pub struct SystemStrings {
    pub title: &'static str,
    pub note: &'static str,
    pub search: &'static str,
    pub empty: &'static str,
}

pub struct CommonStrings {
    pub refresh: &'static str,
    pub close: &'static str,
    pub loading: &'static str,
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn locale_tag_roundtrips_for_all_supported_locales() {
        for locale in Locale::all() {
            assert_eq!(Locale::from_tag(locale.tag()), locale);
            assert!(!locale.label().is_empty());
        }
    }

    #[test]
    fn standard_category_labels_are_non_empty_in_every_locale() {
        for locale in Locale::all() {
            for cat in StandardCategory::REGISTERED {
                assert!(!locale.t().standard_category(cat).is_empty());
            }
            assert!(
                !locale
                    .t()
                    .standard_category(StandardCategory::Other)
                    .is_empty()
            );
        }
    }

    #[test]
    fn app_source_and_location_labels_are_non_empty_in_every_locale() {
        let sources = [
            AppSource::DesktopEntry,
            AppSource::ManagedAppImage,
            AppSource::ManagedArchive,
            AppSource::SystemPackage,
            AppSource::Flatpak,
        ];
        let locations = [
            LocationKind::Applications,
            LocationKind::Binaries,
            LocationKind::Icons,
        ];
        for locale in Locale::all() {
            for source in sources {
                assert!(!locale.t().app_source(source).is_empty());
            }
            for kind in locations {
                assert!(!locale.t().location(kind).is_empty());
            }
        }
    }

    #[test]
    fn dialog_error_translated_follows_active_locale() {
        let err = DialogError::Translated(|t| t.edit.name_required);
        assert_eq!(
            err.as_str(Locale::EnUs),
            Locale::EnUs.t().edit.name_required
        );
        assert_eq!(
            err.as_str(Locale::UkUa),
            Locale::UkUa.t().edit.name_required
        );
        assert_ne!(err.as_str(Locale::EnUs), err.as_str(Locale::UkUa));
    }

    proptest! {
        #[test]
        fn from_tag_matches_uk_prefix_case_insensitively(
            u in prop_oneof![Just('u'), Just('U')],
            k in prop_oneof![Just('k'), Just('K')],
            suffix in ".*",
        ) {
            let tag = format!("{u}{k}{suffix}");
            prop_assert_eq!(Locale::from_tag(&tag), Locale::UkUa);
        }

        #[test]
        fn from_tag_defaults_non_uk_inputs_to_en_us(raw in ".*") {
            let is_uk = raw
                .get(..2)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("uk"));
            if !is_uk {
                prop_assert_eq!(Locale::from_tag(&raw), Locale::EnUs);
            }
        }
    }
}
