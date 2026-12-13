//! Mapping of freedesktop categories to the main categories used for grouping.

use api_types::{
    Category,
    IndexSet,
    StandardCategory,
};

/// Map a (possibly additional) category to its main category.
pub fn main_for(category: Category) -> StandardCategory {
    match category {
        Category::Standard(standard) => standard,
        Category::Extra(extra) => match extra.as_str() {
            "Audio" | "Video" | "Player" | "Recorder" | "Mixer" | "TV" | "Music" | "Sequencer"
            | "Tuner" => StandardCategory::AudioVideo,
            "IDE" | "Debugger" | "GUIDesigner" | "Profiling" | "RevisionControl"
            | "Translation" | "Database" | "WebDevelopment" => StandardCategory::Development,
            "Art" | "Languages" => StandardCategory::Education,
            "ActionGame" | "AdventureGame" | "ArcadeGame" | "BoardGame" | "BlocksGame"
            | "CardGame" | "KidsGame" | "LogicGame" | "RolePlaying" | "Shooter" | "Simulation"
            | "SportsGame" | "StrategyGame" => StandardCategory::Game,
            "2DGraphics" | "3DGraphics" | "VectorGraphics" | "RasterGraphics" | "Photography"
            | "Publishing" | "Scanning" | "Viewer" | "Drawing" => StandardCategory::Graphics,
            "Email" | "InstantMessaging" | "IRCClient" | "Feed" | "FileTransfer" | "HamRadio"
            | "News" | "P2P" | "RemoteAccess" | "Telephony" | "WebBrowser" | "Dialup"
            | "VideoConference" => StandardCategory::Network,
            "Calendar" | "ContactManagement" | "Dictionary" | "Chart" | "Spreadsheet"
            | "WordProcessor" | "Finance" | "FlowChart" | "PDA" | "ProjectManagement"
            | "Presentation" | "TextEditor" => StandardCategory::Office,
            "Astronomy" | "Biology" | "Chemistry" | "Geology" | "MedicalSoftware" | "Physics"
            | "Math" => StandardCategory::Science,
            "DesktopSettings" | "HardwareSettings" | "Printing" | "PackageManager" => {
                StandardCategory::Settings
            }
            "Emulator" | "FileTools" | "FileManager" | "TerminalEmulator" | "Filesystem"
            | "Monitor" | "Security" | "Accessibility" | "Screensaver" | "Administration"
            | "PowerManagement" | "Backup" => StandardCategory::System,
            "TextTools" | "TelephonyTools" | "Archiving" | "Compression" | "Calculator"
            | "Clock" | "Documentation" | "Core" | "DiscBurning" | "Building" | "Applet"
            | "Shell" => StandardCategory::Utility,
            _ => StandardCategory::Other,
        },
    }
}

/// Main categories for a desktop entry, in the order they appear.
pub fn main_categories(categories: &IndexSet<Category>) -> IndexSet<StandardCategory> {
    let mut result: IndexSet<StandardCategory> = IndexSet::new();
    for &category in categories {
        result.insert(main_for(category));
    }
    if result.is_empty() {
        result.insert(StandardCategory::Other);
    }
    result
}
