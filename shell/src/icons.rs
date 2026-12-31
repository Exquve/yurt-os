//! Line icons on a 24 by 24 grid, drawn for Yurt OS.
pub const GRID: &str = "M5.5 4h3a1.500 1.500 0 0 1 1.500 1.500v3a1.500 1.500 0 0 1-1.500 1.500h-3a1.500 1.500 0 0 1-1.500-1.500v-3a1.500 1.500 0 0 1 1.500-1.500zM15.500 4h3a1.500 1.500 0 0 1 1.500 1.500v3a1.500 1.500 0 0 1-1.500 1.500h-3a1.500 1.500 0 0 1-1.500-1.500v-3a1.500 1.500 0 0 1 1.500-1.500zM5.500 14h3a1.500 1.500 0 0 1 1.500 1.500v3a1.500 1.500 0 0 1-1.500 1.500h-3a1.500 1.500 0 0 1-1.500-1.500v-3a1.500 1.500 0 0 1 1.500-1.500zM15.500 14h3a1.500 1.500 0 0 1 1.500 1.500v3a1.500 1.500 0 0 1-1.500 1.500h-3a1.500 1.500 0 0 1-1.500-1.500v-3a1.500 1.500 0 0 1 1.500-1.500z";
pub const MODULES: &str = "M12 3l8 4.500v9l-8 4.500l-8-4.500v-9zM4 7.500l8 4.500l8-4.500M12 12v9";
pub const BLUETOOTH: &str = "M7 7.500l10 9l-5 4.500V3l5 4.500l-10 9";
pub const PAD: &str = "M8 7h8a5 5 0 0 1 4.900 4l1 5a2.500 2.500 0 0 1-4.400 2l-2-3h-7l-2 3a2.500 2.500 0 0 1-4.400-2l1-5a5 5 0 0 1 4.900-4zM8 9.500v3M6.500 11h3M15.500 11h.01M17.500 11h.01";
pub const VOLUME: &str = "M11 5L6 9H3v6h3l5 4zM15.500 8.500a5 5 0 0 1 0 7M18.500 5.500a9 9 0 0 1 0 13";
pub const MUTED: &str = "M11 5L6 9H3v6h3l5 4zM16 9.500l5 5M21 9.500l-5 5";
/// From weak to strong signal
pub const WIFI: [&str; 4] = [
    "M11.400 19.500a.6 .6 0 1 0 1.200 0a.6 .6 0 1 0-1.200 0z",
    "M9 16.400a5 5 0 0 1 6 0M11.400 19.500a.6 .6 0 1 0 1.200 0a.6 .6 0 1 0-1.200 0z",
    "M5.500 12.800a10 10 0 0 1 13 0M9 16.400a5 5 0 0 1 6 0M11.400 19.500a.6 .6 0 1 0 1.200 0a.6 .6 0 1 0-1.200 0z",
    "M2 9a15 15 0 0 1 20 0M5.500 12.800a10 10 0 0 1 13 0M9 16.400a5 5 0 0 1 6 0M11.400 19.500a.6 .6 0 1 0 1.200 0a.6 .6 0 1 0-1.200 0z",
];
pub const CABLE: &str = "M9 3h6v6h-6zM4 15h6v6h-6zM14 15h6v6h-6zM12 9v3M7 15v-3h10v3";
pub const CHIP: &str = "M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-10a2 2 0 0 1-2-2v-10a2 2 0 0 1 2-2zM9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3";
pub const BOLT: &str = "M13 3L5 13.500h6L10 21l8-10.500h-6z";
pub const SUN: &str = "M8 12a4 4 0 1 0 8 0a4 4 0 1 0-8 0zM12 2.500v2M12 19.500v2M2.500 12h2M19.500 12h2M5.300 5.300l1.400 1.400M17.300 17.300l1.400 1.400M5.300 18.700l1.400-1.400M17.300 6.700l1.400-1.400";
pub const TERMINAL: &str = "M5 17l6-5l-6-5M13 19h7";
pub const PAUSE: &str = "M7.500 5h1.400a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-1.400a1 1 0 0 1-1-1v-12a1 1 0 0 1 1-1zM15.100 5h1.400a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-1.400a1 1 0 0 1-1-1v-12a1 1 0 0 1 1-1z";
pub const PLAY: &str = "M8 5.500a1 1 0 0 1 1.500-.86l10 6.500a1 1 0 0 1 0 1.720l-10 6.500a1 1 0 0 1-1.500-.86z";
pub const NEXT: &str = "M6 7.300v9.400a.8 .8 0 0 0 1.250 .66l7.250-4.700a.8 .8 0 0 0 0-1.320l-7.250-4.700a.8 .8 0 0 0-1.250 .66zM17 6.500h1.800v11h-1.800z";
pub const PREVIOUS: &str = "M18 7.300v9.400a.8 .8 0 0 1-1.250 .66l-7.250-4.700a.8 .8 0 0 1 0-1.320l7.250-4.700a.8 .8 0 0 1 1.250 .66zM7 6.500h-1.800v11h1.800z";
pub const HEART: &str = "M12 20C5 15 3 12 3 8.500A4.500 4.500 0 0 1 12 7a4.500 4.500 0 0 1 9 1.500C21 12 19 15 12 20z";
pub const SHUFFLE: &str = "M3 7h3c5 0 6 10 11 10h4M3 17h3c2 0 3.300-1.500 4.500-3.500M13.500 10.500C14.500 8.500 15.500 7 17 7h4M18 4l3 3l-3 3M18 14l3 3l-3 3";
pub const REPEAT: &str = "M17 3l3.500 3.500l-3.500 3.500M3.500 12v-1.500a4 4 0 0 1 4-4h13M7 21l-3.500-3.500l3.500-3.500M20.500 12v1.500a4 4 0 0 1-4 4h-13";
pub const SEARCH: &str = "M4 11a7 7 0 1 0 14 0a7 7 0 1 0-14 0zM21 21l-4.500-4.500";
pub const POWER: &str = "M12 3v9M18.400 6.600a9 9 0 1 1-12.800 0";
pub const RESTART: &str = "M20 11a8 8 0 1 0-2.300 6.300M20 4v7h-7";
pub const LOCK: &str = "M7 11h10a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-10a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM8 11V7a4 4 0 0 1 8 0v4";
pub const BELL: &str = "M6 9a6 6 0 0 1 12 0c0 6 2.500 7 2.500 7h-17S6 15 6 9M10.300 20a2 2 0 0 0 3.400 0";
pub const MOON: &str = "M20 14.500A8.500 8.500 0 1 1 9.500 4a7 7 0 0 0 10.500 10.500z";
pub const UNDO: &str = "M9 5l-5 5l5 5M4 10h10a5 5 0 0 1 0 10h-4";
pub const FORWARD: &str = "M9 5l7 7l-7 7";
pub const BACK: &str = "M15 5l-7 7l7 7";
pub const CHECK: &str = "M20 6L9 17l-5-5";
pub const ENTER: &str = "M19 6v5a3 3 0 0 1-3 3H5M9 9.500l-4.500 4.500l4.500 4.500";
pub const TARGET: &str = "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0zM7.500 12a4.500 4.500 0 1 0 9 0a4.500 4.500 0 1 0-9 0zM11.700 12a.3 .3 0 1 0 .6 0a.3 .3 0 1 0-.6 0z";
pub const ARROW: &str = "M5 12h14M13 6l6 6l-6 6";
pub const CROSS: &str = "M5 5l14 14M19 5L5 19";
pub const MINUS: &str = "M5 12h14";
pub const PLUS: &str = "M12 5v14M5 12h14";
pub const ACTIVITY: &str = "M3 12h4l3-8l4 16l3-8h4";
pub const SLIDERS: &str = "M4 7h9M19 7h1M4 17h1M11 17h9M13 7a3 3 0 1 0 6 0a3 3 0 1 0-6 0zM5 17a3 3 0 1 0 6 0a3 3 0 1 0-6 0z";
pub const FOLDER: &str = "M5 5h4.500l2.500 3h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-14a2 2 0 0 1-2-2v-10a2 2 0 0 1 2-2z";
pub const HOME: &str = "M4 11l8-7l8 7v8a1 1 0 0 1-1 1h-14a1 1 0 0 1-1-1zM10 20v-6h4v6";
pub const DOWNLOAD: &str = "M12 4v11M7 10.500l5 5l5-5M5 20h14";
pub const DOCUMENT: &str = "M7 3h7l5 5v11a2 2 0 0 1-2 2h-10a2 2 0 0 1-2-2v-14a2 2 0 0 1 2-2zM14 3v5h5M9 13h6M9 17h6";
pub const PICTURE: &str = "M6 4h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-12a2 2 0 0 1-2-2v-12a2 2 0 0 1 2-2zM4 16l5-5l8 8M14 14l2-2l4 4M14.500 8.500a1 1 0 1 0 2 0a1 1 0 1 0-2 0z";
pub const MUSIC: &str = "M9 18V5l11-2v13M3 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0zM14 16a3 3 0 1 0 6 0a3 3 0 1 0-6 0z";
pub const VIDEO: &str = "M5 6h9a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2zM16 10.500l5-3v9l-5-3";
pub const USB: &str = "M8 9h8v9a3 3 0 0 1-3 3h-2a3 3 0 0 1-3-3zM9.500 9V3h5v6M12 14v2";
pub const TRASH: &str = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5";
pub const SCREEN: &str = "M5 4h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-14a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2zM8 21h8M12 17v4";
pub const CLOCK: &str = "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0zM12 7v5l3.500 2";
pub const INFO: &str = "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0zM12 11v5M12 7.500v.3";
pub const GLOBE: &str = "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0zM3 12h18M12 3c3 3 3.500 6 3.500 9s-.5 6-3.500 9c-3-3-3.500-6-3.500-9s.5-6 3.500-9";

pub const PRINTER: &str = "M7 8V3h10v5M7 17h-2a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2M7 14h10v7h-10z";

/// Icon and colour of our own apps.
pub fn own(id: &str) -> Option<(&'static str, crate::draw::Color)> {
    use crate::draw::Color;
    Some(match id {
        "yurt-files" => (FOLDER, Color(217, 154, 43, 1.0)),
        "yurt-store" => (PLUS, Color(74, 130, 118, 1.0)),
        "yurt-install" => (DOWNLOAD, Color(190, 112, 60, 1.0)),
        "yurt-settings" => (SLIDERS, Color(111, 130, 133, 1.0)),
        "yurt-share" => (SCREEN, Color(190, 112, 60, 1.0)),
        "galculator" => (CALCULATOR, Color(74, 130, 118, 1.0)),
        "org.gnome.DiskUtility" => (DISK, Color(96, 116, 150, 1.0)),
        "mpv" => (VIDEO, Color(183, 92, 128, 1.0)),
        "yurt-text" => (DOCUMENT, Color(74, 140, 122, 1.0)),
        "yurt-view" => (PICTURE, Color(143, 119, 183, 1.0)),
        "yurt-measure" => (CLOCK, Color(96, 116, 150, 1.0)),
        "yurt-phone" => (PHONE, Color(96, 116, 150, 1.0)),
        "yurt-tasks" => (ACTIVITY, Color(219, 106, 91, 1.0)),
        "foot" | "org.codeberg.dnkl.foot" => (TERMINAL, Color(52, 73, 79, 1.0)),
        _ => return None,
    })
}
pub const EJECT: &str = "M12 5l7 9h-14zM5 19h14";
pub const TILES: &str = "M5.500 5h13a1.500 1.500 0 0 1 1.500 1.500v4h-16v-4A1.500 1.500 0 0 1 5.500 5zM4 14h7v5h-5.500A1.500 1.500 0 0 1 4 17.500zM14 14h6v3.500a1.500 1.500 0 0 1-1.500 1.500h-4.500z";
pub const LIST: &str = "M9 6.500h11M9 12h11M9 17.500h11M4.500 6.500h.500M4.500 12h.500M4.500 17.500h.500";
pub const DOWN: &str = "M6 9.500l6 6l6-6";
pub const UP: &str = "M6 14.500l6-6l6 6";
pub const PHONE: &str = "M9 3h6a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-6a2 2 0 0 1-2-2v-14a2 2 0 0 1 2-2zM11 18h2";
pub const CALCULATOR: &str = "M7 3h10a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-10a2 2 0 0 1-2-2v-14a2 2 0 0 1 2-2zM8.500 7h7v2.500h-7zM8.500 13.500h.100M12 13.500h.100M15.500 13.500h.100M8.500 17h.100M12 17h.100M15.500 17h.100";
pub const DISK: &str = "M6 4h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-12a2 2 0 0 1-2-2v-12a2 2 0 0 1 2-2zM4 14h16M16.500 17h.100M8 17h4";
pub const WARNING: &str = "M12 4l9 16h-18zM12 10v4.500M12 17.200v.100";
pub const TENT_LEFT: &str = "M7.300 3.200v15.800a1.300 1.300 0 0 1-1.300 1.300h-4.500a1.500 1.500 0 0 1-1.500-1.500v-6.300C0 7 2.600 3 5.800 1.900a1.200 1.200 0 0 1 1.500 1.300z";
pub const TENT_RIGHT: &str = "M16.700 3.200v15.800a1.300 1.300 0 0 0 1.300 1.300h4.500a1.500 1.500 0 0 0 1.500-1.500v-6.300C24 7 21.400 3 18.200 1.900a1.200 1.200 0 0 0-1.500 1.300z";
