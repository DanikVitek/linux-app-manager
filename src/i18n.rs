//! Small catalog-based translation layer.
//!
//! Adding a language means adding one catalog array and a variant. Missing
//! keys fall back to the key itself so the UI never panics.

/// Supported UI languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    EnUs,
    UkUa,
}

impl Locale {
    /// Parse a locale tag such as `uk-UA` or `uk_UA.UTF-8`.
    pub fn from_tag(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase();
        if tag.starts_with("uk") {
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
    ("category.AudioVideo", "Audio & Video"),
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
    ("details.setDefault", "Set as default"),
    ("details.managed", "Managed"),
    ("details.categories", "Categories"),
    ("install.title", "Install application"),
    ("install.file", "From file"),
    ("install.name", "Name"),
    ("install.version", "Version"),
    ("install.genericName", "Generic name"),
    ("install.comment", "Comment"),
    ("install.executable", "Executable"),
    ("install.iconFile", "Icon file"),
    ("install.iconName", "Icon name"),
    ("install.categories", "Categories"),
    ("install.mimeTypes", "MIME types"),
    ("install.terminal", "Run in terminal"),
    ("install.startupWmClass", "Startup WM class"),
    ("install.replaceExisting", "Replace existing application"),
    ("install.replacePlaceholder", "– none (new application) –"),
    ("install.editProperties", "Edit detected properties"),
    ("install.propertiesHint", "Leave a field empty to keep the detected value"),
    ("install.noManagedApps", "No managed applications to replace"),
    ("install.suggestedUpdate", "This looks like an update of {0}"),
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
    ("install.preview", "Preview"),
    ("install.kind", "Bundle type"),
    ("install.size", "Payload size"),
    ("install.warnings", "Warnings"),
    ("install.executable", "Executable"),
    ("install.busy", "Working…"),
    ("install.done", "Installed"),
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
    ("category.AudioVideo", "Аудіо та відео"),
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
    ("details.setDefault", "Зробити типовим"),
    ("details.managed", "Керований"),
    ("details.categories", "Категорії"),
    ("install.title", "Встановити застосунок"),
    ("install.file", "З файлу"),
    ("install.name", "Назва"),
    ("install.version", "Версія"),
    ("install.genericName", "Загальна назва"),
    ("install.comment", "Опис"),
    ("install.executable", "Виконуваний файл"),
    ("install.iconFile", "Файл іконки"),
    ("install.iconName", "Ім'я іконки"),
    ("install.categories", "Категорії"),
    ("install.mimeTypes", "Типи MIME"),
    ("install.terminal", "Запускати в терміналі"),
    ("install.startupWmClass", "Клас вікна при запуску"),
    ("install.replaceExisting", "Замінити існуючий застосунок"),
    ("install.replacePlaceholder", "– ні (новий застосунок) –"),
    ("install.editProperties", "Редагувати виявлені властивості"),
    ("install.propertiesHint", "Залиште поле порожнім, щоб зберегти виявлене значення"),
    ("install.noManagedApps", "Немає керованих застосунків для заміни"),
    ("install.suggestedUpdate", "Це виглядає як оновлення {0}"),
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
    ("install.preview", "Попередній огляд"),
    ("install.kind", "Тип набору"),
    ("install.size", "Розмір даних"),
    ("install.warnings", "Попередження"),
    ("install.executable", "Виконуваний файл"),
    ("install.busy", "Виконується…"),
    ("install.done", "Встановлено"),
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
