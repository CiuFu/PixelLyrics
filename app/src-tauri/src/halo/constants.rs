// HID identity and protocol constants for EDIFIER Halo PixelBar.
// Adapted from Seraph310/halo-pixelbar-mcp (MIT). See THIRD_PARTY.md.

pub const VENDOR_ID: u16 = 0x2D99;
pub const PRODUCT_ID: u16 = 0xA106;
pub const INTERFACE_NUMBER: i32 = 4;
pub const PACKET_LENGTH: usize = 64;
pub const CONTROL_USAGE_PAGE: u16 = 0xFF14;
pub const CONTROL_USAGE: u16 = 0x01;
pub const EDIFIER_DEVICE_TYPE: u8 = 0xED;

pub const CMD_TEXT_QUERY: u8 = 0xE7;
pub const CMD_TEXT_SET: u8 = 0xE8;
pub const CMD_PIXEL_STATE_QUERY: u8 = 0xEE;
pub const CMD_PIXEL_SETTING: u8 = 0xEF;

pub const TEXT_MAX_BYTES: usize = 48;
pub const DISPLAY_WIDTH_UNITS: usize = 32;
pub const DEFAULT_RGB: [u8; 3] = [0x66, 0xAF, 0xFF];

pub fn layout_bytes(layout: &str) -> Option<(u8, u8)> {
    match layout {
        "left" => Some((0, 0)),
        "center" => Some((0, 1)),
        "right" => Some((0, 2)),
        "stretch" => Some((0, 3)),
        "scroll_left_to_right" => Some((1, 0)),
        "scroll_right_to_left" => Some((1, 1)),
        _ => None,
    }
}

pub fn scene_id(scene: &str) -> Option<u8> {
    match scene {
        "clock" => Some(0),
        "game" => Some(1),
        "work" => Some(2),
        "read" => Some(3),
        "cats" => Some(4),
        "dogs" => Some(5),
        "memes" => Some(6),
        "cyber" => Some(7),
        "waves" => Some(8),
        _ => None,
    }
}

pub fn scene_name_from_id(id: u8) -> Option<&'static str> {
    match id {
        0 => Some("clock"),
        1 => Some("game"),
        2 => Some("work"),
        3 => Some("read"),
        4 => Some("cats"),
        5 => Some("dogs"),
        6 => Some("memes"),
        7 => Some("cyber"),
        8 => Some("waves"),
        _ => None,
    }
}
