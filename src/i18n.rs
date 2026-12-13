//! Small catalog-based translation layer.
//!
//! Adding a language means adding one catalog array and a variant. Missing
//! keys fall back to the key itself so the UI never panics.

use api_types::{
    Category,
    StandardCategory,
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
    pub fn tag(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::UkUa => "uk-UA",
        }
    }

    /// Native display name.
    pub fn label(self) -> &'static str {
        match self {
            Self::EnUs => "English (United States)",
            Self::UkUa => "Українська",
        }
    }

    /// All supported locales.
    pub fn all() -> [Self; 2] {
        [Self::EnUs, Self::UkUa]
    }
}

/// Translate `key` for `locale`.
pub fn t(locale: Locale, key: &str) -> &'static str {
    let catalog = match locale {
        Locale::EnUs => EN_US,
        Locale::UkUa => UK_UA,
    };
    catalog
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, value)| *value)
        .unwrap_or_else(|| {
            // Leak-free fallback: keys used by the UI are static strings.
            EN_US
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, value)| *value)
                .unwrap_or("?")
        })
}

/// Localized label for a standard desktop category.
pub fn standard_category_label(locale: Locale, category: StandardCategory) -> &'static str {
    let key = match category {
        StandardCategory::Audio => "category.Audio",
        StandardCategory::AudioVideo => "category.AudioVideo",
        StandardCategory::Development => "category.Development",
        StandardCategory::Education => "category.Education",
        StandardCategory::Game => "category.Game",
        StandardCategory::Graphics => "category.Graphics",
        StandardCategory::Network => "category.Network",
        StandardCategory::Office => "category.Office",
        StandardCategory::Science => "category.Science",
        StandardCategory::Settings => "category.Settings",
        StandardCategory::System => "category.System",
        StandardCategory::Utility => "category.Utility",
        StandardCategory::Video => "category.Video",
        StandardCategory::Other => "category.Other",
    };
    t(locale, key)
}

/// Localized label for a desktop category, falling back to the raw interned identifier.
pub fn category_label(locale: Locale, category: Category) -> &'static str {
    match category {
        Category::Standard(standard) => standard_category_label(locale, standard),
        Category::Extra(extra) => extra.as_str(),
    }
}

const EN_US: &[(&str, &str)] = &[
    ("app.title", "Linux App Manager"),
    (
        "app.subtitle",
        "Applications, AppImages and archives in one place",
    ),
    ("nav.installed", "Installed"),
    ("nav.managed", "Managed"),
    ("nav.system", "System packages"),
    ("nav.settings", "Settings"),
    ("nav.categories", "Categories"),
    ("search.placeholder", "Search applications"),
    ("search.systemPlaceholder", "Search packages"),
    ("list.empty", "Nothing matches your filters"),
    ("list.loading", "Loading…"),
    ("category.all", "All"),
    ("category.more", "More categories"),
    ("category.filterPlaceholder", "Filter categories…"),
    ("category.Audio", "Audio"),
    ("category.AudioVideo", "Multimedia"),
    ("category.Development", "Development"),
    ("category.Education", "Education"),
    ("category.Game", "Games"),
    ("category.Graphics", "Graphics"),
    ("category.Network", "Network"),
    ("category.Office", "Office"),
    ("category.Science", "Science"),
    ("category.Settings", "Settings"),
    ("category.System", "System"),
    ("category.Utility", "Utilities"),
    ("category.Video", "Video"),
    ("category.Other", "Other"),
    ("source.desktopEntry", "Desktop entry"),
    ("source.managedAppImage", "Managed AppImage"),
    ("source.managedArchive", "Managed archive"),
    ("source.systemPackage", "System package"),
    ("source.flatpak", "Flatpak"),
    ("details.title", "Details"),
    ("details.empty", "Select an application to see its details"),
    ("details.version", "Version"),
    ("details.source", "Source"),
    ("details.executable", "Executable"),
    ("details.desktopFile", "Desktop file"),
    ("details.mime", "Handles"),
    ("details.noMime", "No MIME types or URI schemes declared"),
    ("details.uninstall", "Uninstall"),
    ("details.edit", "Edit properties"),
    ("details.renameBinary", "Rename binary to match .desktop"),
    ("details.setDefault", "Set as default"),
    ("details.isDefault", "Default"),
    ("details.managed", "Managed"),
    ("details.categories", "Categories"),
    ("edit.title", "Edit application"),
    ("edit.desktopFileName", "Desktop file name"),
    (
        "edit.renameBinary",
        "Rename binary link to match .desktop file",
    ),
    ("edit.nameRequired", "Application name must not be empty"),
    (
        "edit.desktopIdInvalid",
        "Desktop file name must contain at least one letter or digit",
    ),
    (
        "edit.systemEntryNote",
        "System desktop entries cannot be renamed; changes are saved as a user override.",
    ),
    ("install.title", "Install application"),
    ("install.file", "From file"),
    ("install.name", "Name"),
    ("install.version", "Version"),
    ("install.genericName", "Generic name"),
    (
        "install.genericNamePlaceholder",
        "e.g. Web Browser, Code Editor",
    ),
    ("install.comment", "Comment"),
    (
        "install.commentPlaceholder",
        "Short description shown in menus",
    ),
    ("install.executable", "Executable"),
    ("install.iconFile", "Icon file"),
    ("install.chooseIcon", "Choose icon…"),
    ("install.clearIcon", "Clear icon"),
    ("install.iconName", "Icon name"),
    (
        "install.iconNamePlaceholder",
        "Theme icon name or custom basename",
    ),
    ("install.categories", "Categories"),
    ("install.addCategory", "+ Add category"),
    ("install.customCategoryPlaceholder", "New custom category…"),
    ("install.addCustomCategory", "Add"),
    ("install.removeCategory", "Remove category"),
    ("install.mimeTypes", "MIME types"),
    (
        "install.mimeTypesPlaceholder",
        "e.g. text/plain or x-scheme-handler/app",
    ),
    ("install.removeMimeType", "Remove MIME type"),
    ("install.terminal", "Run in terminal"),
    ("install.startupWmClass", "Startup WM class"),
    (
        "install.startupWmClassPlaceholder",
        "Window class for taskbar grouping",
    ),
    ("install.replaceExisting", "Replace existing application"),
    ("install.replacePlaceholder", "– none (new application) –"),
    (
        "install.propertiesHint",
        "Pre-filled from the bundle; edit any field before installing",
    ),
    (
        "install.noManagedApps",
        "No managed applications to replace",
    ),
    ("install.suggestedUpdate", "Looks like an update of"),
    ("install.url", "From URL"),
    ("install.chooseFile", "Choose bundle…"),
    ("install.noFile", "No file selected"),
    ("install.inspect", "Inspect"),
    ("install.install", "Install"),
    ("install.cancel", "Cancel"),
    ("install.urlPlaceholder", "https://example.com/app.AppImage"),
    (
        "install.hashPlaceholder",
        "SHA-256 checksum (64 hex characters)",
    ),
    ("install.warnings", "Warnings"),
    ("install.busy", "Working…"),
    ("install.done", "Installed"),
    ("install.completeTitle", "Installation complete"),
    (
        "install.completeSummary",
        "is ready to use and has been added to your applications.",
    ),
    ("install.appId", "Application ID"),
    ("install.openLibrary", "Open Library"),
    (
        "install.sourceRequired",
        "Choose a file or enter a URL first",
    ),
    ("settings.title", "Settings"),
    ("settings.installRoot", "Installation root"),
    (
        "settings.installRootHint",
        "Leave empty to use ~/.local/opt",
    ),
    ("settings.locale", "Language"),
    ("settings.groupCategories", "Group applications by category"),
    ("settings.showHidden", "Show hidden desktop entries"),
    ("settings.save", "Save"),
    ("settings.saved", "Saved"),
    ("settings.integration", "System integration"),
    ("settings.kdeContextMenu", "KDE Dolphin context menu"),
    (
        "settings.kdeContextMenuDesc",
        "Adds \"Install with Linux App Manager\" to the right-click menu for .AppImage and archive files.",
    ),
    (
        "settings.kdeContextMenuToggle",
        "Install context menu for current user",
    ),
    ("settings.kdeStatusUser", "Active (user)"),
    ("settings.kdeStatusSystem", "Active (system)"),
    ("settings.kdeStatusBoth", "Active (user + system)"),
    ("settings.kdeStatusOff", "Not installed"),
    (
        "settings.kdeSystemNote",
        "A system-wide KDE service menu is already installed. Enabling the per-user entry overrides it with the current executable.",
    ),
    ("settings.kdeMenuPath", "Service menu file"),
    ("settings.kdeExecPath", "Command"),
    ("settings.locations", "Integration paths"),
    ("location.applications", "Desktop entries"),
    ("location.binaries", "Executables"),
    ("location.icons", "Icons"),
    ("system.title", "System packages"),
    (
        "system.note",
        "Read-only view of packages installed by your system package managers.",
    ),
    ("system.search", "Search"),
    ("system.empty", "No packages found"),
    ("system.manager", "Manager"),
    ("common.refresh", "Refresh"),
    ("common.close", "Close"),
    ("common.loading", "Loading…"),
    ("common.error", "Something went wrong"),
    ("common.unknown", "Unknown"),
];

const UK_UA: &[(&str, &str)] = &[
    ("app.title", "Менеджер застосунків Linux"),
    (
        "app.subtitle",
        "Застосунки, AppImage та архіви в одному місці",
    ),
    ("nav.installed", "Встановлені"),
    ("nav.managed", "Керовані"),
    ("nav.system", "Системні пакети"),
    ("nav.settings", "Налаштування"),
    ("nav.categories", "Категорії"),
    ("search.placeholder", "Пошук застосунків"),
    ("search.systemPlaceholder", "Пошук пакетів"),
    ("list.empty", "Нічого не знайдено"),
    ("list.loading", "Завантаження…"),
    ("category.all", "Усі"),
    ("category.more", "Інші категорії"),
    ("category.filterPlaceholder", "Фільтр категорій…"),
    ("category.Audio", "Аудіо"),
    ("category.AudioVideo", "Мультимедіа"),
    ("category.Development", "Розробка"),
    ("category.Education", "Освіта"),
    ("category.Game", "Ігри"),
    ("category.Graphics", "Графіка"),
    ("category.Network", "Мережа"),
    ("category.Office", "Офіс"),
    ("category.Science", "Наука"),
    ("category.Settings", "Налаштування"),
    ("category.System", "Система"),
    ("category.Utility", "Утиліти"),
    ("category.Video", "Відео"),
    ("category.Other", "Інше"),
    ("source.desktopEntry", "Запис .desktop"),
    ("source.managedAppImage", "Керований AppImage"),
    ("source.managedArchive", "Керований архів"),
    ("source.systemPackage", "Системний пакет"),
    ("source.flatpak", "Flatpak"),
    ("details.title", "Подробиці"),
    (
        "details.empty",
        "Виберіть застосунок, щоб побачити подробиці",
    ),
    ("details.version", "Версія"),
    ("details.source", "Джерело"),
    ("details.executable", "Виконуваний файл"),
    ("details.desktopFile", "Файл .desktop"),
    ("details.mime", "Обробляє"),
    ("details.noMime", "Типи MIME або схеми URI не вказані"),
    ("details.uninstall", "Видалити"),
    ("details.edit", "Редагувати властивості"),
    (
        "details.renameBinary",
        "Перейменувати бінарник відповідно до .desktop",
    ),
    ("details.setDefault", "Зробити типовим"),
    ("details.isDefault", "Типовий"),
    ("details.managed", "Керований"),
    ("details.categories", "Категорії"),
    ("edit.title", "Редагувати застосунок"),
    ("edit.desktopFileName", "Назва файлу .desktop"),
    (
        "edit.renameBinary",
        "Перейменувати посилання на виконуваний файл відповідно до .desktop",
    ),
    (
        "edit.nameRequired",
        "Назва застосунку не може бути порожньою",
    ),
    (
        "edit.desktopIdInvalid",
        "Назва файлу .desktop має містити хоча б одну літеру або цифру",
    ),
    (
        "edit.systemEntryNote",
        "Системні записи .desktop не можна перейменовувати; зміни збережуться як локальне перевизначення.",
    ),
    ("install.title", "Встановити застосунок"),
    ("install.file", "З файлу"),
    ("install.name", "Назва"),
    ("install.version", "Версія"),
    ("install.genericName", "Загальна назва"),
    (
        "install.genericNamePlaceholder",
        "напр. Веббраузер, Редактор коду",
    ),
    ("install.comment", "Опис"),
    (
        "install.commentPlaceholder",
        "Короткий опис у меню застосунків",
    ),
    ("install.executable", "Виконуваний файл"),
    ("install.iconFile", "Файл іконки"),
    ("install.chooseIcon", "Вибрати іконку…"),
    ("install.clearIcon", "Прибрати іконку"),
    ("install.iconName", "Ім'я іконки"),
    (
        "install.iconNamePlaceholder",
        "Ім'я іконки з теми або власна назва",
    ),
    ("install.categories", "Категорії"),
    ("install.addCategory", "+ Додати категорію"),
    (
        "install.customCategoryPlaceholder",
        "Нова власна категорія…",
    ),
    ("install.addCustomCategory", "Додати"),
    ("install.removeCategory", "Прибрати категорію"),
    ("install.mimeTypes", "Типи MIME"),
    (
        "install.mimeTypesPlaceholder",
        "напр. text/plain або x-scheme-handler/app",
    ),
    ("install.removeMimeType", "Прибрати тип MIME"),
    ("install.terminal", "Запускати в терміналі"),
    ("install.startupWmClass", "Клас вікна при запуску"),
    (
        "install.startupWmClassPlaceholder",
        "Клас вікна для групування на панелі",
    ),
    ("install.replaceExisting", "Замінити існуючий застосунок"),
    ("install.replacePlaceholder", "– ні (новий застосунок) –"),
    (
        "install.propertiesHint",
        "Заповнено з пакунка; змініть потрібні поля перед встановленням",
    ),
    (
        "install.noManagedApps",
        "Немає керованих застосунків для заміни",
    ),
    ("install.suggestedUpdate", "Схоже на оновлення"),
    ("install.url", "З URL"),
    ("install.chooseFile", "Вибрати файл…"),
    ("install.noFile", "Файл не вибрано"),
    ("install.inspect", "Оглянути"),
    ("install.install", "Встановити"),
    ("install.cancel", "Скасувати"),
    ("install.urlPlaceholder", "https://example.com/app.AppImage"),
    (
        "install.hashPlaceholder",
        "Контрольна сума SHA-256 (64 шістнадцяткові символи)",
    ),
    ("install.warnings", "Попередження"),
    ("install.busy", "Виконується…"),
    ("install.done", "Встановлено"),
    ("install.completeTitle", "Встановлення завершено"),
    (
        "install.completeSummary",
        "готовий до роботи та доданий до ваших застосунків.",
    ),
    ("install.appId", "ID застосунку"),
    ("install.openLibrary", "Відкрити бібліотеку"),
    (
        "install.sourceRequired",
        "Спочатку виберіть файл або введіть URL",
    ),
    ("settings.title", "Налаштування"),
    ("settings.installRoot", "Корінь встановлення"),
    (
        "settings.installRootHint",
        "Порожньо — використовувати ~/.local/opt",
    ),
    ("settings.locale", "Мова"),
    (
        "settings.groupCategories",
        "Групувати застосунки за категоріями",
    ),
    (
        "settings.showHidden",
        "Показувати приховані записи .desktop",
    ),
    ("settings.save", "Зберегти"),
    ("settings.saved", "Збережено"),
    ("settings.integration", "Системна інтеграція"),
    ("settings.kdeContextMenu", "Контекстне меню KDE Dolphin"),
    (
        "settings.kdeContextMenuDesc",
        "Додає пункт «Встановити за допомогою Linux App Manager» до контекстного меню для файлів .AppImage та архівів.",
    ),
    (
        "settings.kdeContextMenuToggle",
        "Встановити контекстне меню для поточного користувача",
    ),
    ("settings.kdeStatusUser", "Активно (користувач)"),
    ("settings.kdeStatusSystem", "Активно (система)"),
    ("settings.kdeStatusBoth", "Активно (користувач + система)"),
    ("settings.kdeStatusOff", "Не встановлено"),
    (
        "settings.kdeSystemNote",
        "Системне контекстне меню KDE вже встановлено. Увімкнення локального запису перевизначить його поточним виконуваним файлом.",
    ),
    ("settings.kdeMenuPath", "Файл контекстного меню"),
    ("settings.kdeExecPath", "Команда"),
    ("settings.locations", "Шляхи інтеграції"),
    ("location.applications", "Записи .desktop"),
    ("location.binaries", "Виконувані файли"),
    ("location.icons", "Іконки"),
    ("system.title", "Системні пакети"),
    (
        "system.note",
        "Перегляд лише для читання пакетів, встановлених системними менеджерами.",
    ),
    ("system.search", "Пошук"),
    ("system.empty", "Пакетів не знайдено"),
    ("system.manager", "Менеджер"),
    ("common.refresh", "Оновити"),
    ("common.close", "Закрити"),
    ("common.loading", "Завантаження…"),
    ("common.error", "Щось пішло не так"),
    ("common.unknown", "Невідомо"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_have_identical_keys() {
        let en_keys: Vec<&str> = EN_US.iter().map(|(k, _)| *k).collect();
        let uk_keys: Vec<&str> = UK_UA.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys, uk_keys);
    }
}
