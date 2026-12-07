//! Mapping of freedesktop categories to the main categories used for grouping.

/// Map a (possibly additional) category to its main category.
pub fn main_for(category: &str) -> &'static str {
    match category {
        "AudioVideo" | "Audio" | "Video" | "Player" | "Recorder" | "Mixer" | "TV" | "Music"
        | "Sequencer" | "Tuner" => "AudioVideo",
        "Development" | "IDE" | "Debugger" | "GUIDesigner" | "Profiling" | "RevisionControl"
        | "Translation" | "Database" | "WebDevelopment" => "Development",
        "Education" | "Art" | "Languages" => "Education",
        "Game" | "ActionGame" | "AdventureGame" | "ArcadeGame" | "BoardGame" | "BlocksGame"
        | "CardGame" | "KidsGame" | "LogicGame" | "RolePlaying" | "Shooter" | "Simulation"
        | "SportsGame" | "StrategyGame" => "Game",
        "Graphics" | "2DGraphics" | "3DGraphics" | "VectorGraphics" | "RasterGraphics"
        | "Photography" | "Publishing" | "Scanning" | "Viewer" | "Drawing" => "Graphics",
        "Network" | "Email" | "InstantMessaging" | "IRCClient" | "Feed" | "FileTransfer"
        | "HamRadio" | "News" | "P2P" | "RemoteAccess" | "Telephony" | "WebBrowser" | "Dialup"
        | "VideoConference" => "Network",
        "Office" | "Calendar" | "ContactManagement" | "Dictionary" | "Chart" | "Spreadsheet"
        | "WordProcessor" | "Finance" | "FlowChart" | "PDA" | "ProjectManagement"
        | "Presentation" | "TextEditor" => "Office",
        "Science" | "Astronomy" | "Biology" | "Chemistry" | "Geology" | "MedicalSoftware"
        | "Physics" | "Math" => "Science",
        "Settings" | "DesktopSettings" | "HardwareSettings" | "Printing" | "PackageManager" => {
            "Settings"
        }
        "System" | "Emulator" | "FileTools" | "FileManager" | "TerminalEmulator" | "Filesystem"
        | "Monitor" | "Security" | "Accessibility" | "Screensaver" | "Administration"
        | "PowerManagement" | "Backup" => "System",
        "Utility" | "TextTools" | "TelephonyTools" | "Archiving" | "Compression" | "Calculator"
        | "Clock" | "Documentation" | "Core" | "DiscBurning" | "Building" | "Applet" | "Shell" => {
            "Utility"
        }
        _ => "Other",
    }
}

/// Main categories for a desktop entry, in the order they appear.
pub fn main_categories(categories: &[Box<str>]) -> Vec<Box<str>> {
    let mut result: Vec<Box<str>> = Vec::new();
    for category in categories {
        let main = main_for(category);
        if !result.iter().any(|existing| existing.as_ref() == main) {
            result.push(main.into());
        }
    }
    if result.is_empty() {
        result.push("Other".into());
    }
    result
}
