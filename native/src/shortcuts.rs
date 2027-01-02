use super::*;
use application::{Binding, Preferences, Profile, Shortcuts};
#[cfg(not(windows))]
use nsh_core::keymap::When;
use nsh_core::platform::Os;

#[cfg(windows)]
pub use crate::win_hotkey::{MOD_ALT, MOD_CAPSLOCK, MOD_CTRL, MOD_SHIFT, MOD_WIN};
#[cfg(not(windows))]
pub const MOD_CTRL: u8 = 1;
#[cfg(not(windows))]
pub const MOD_SHIFT: u8 = 2;
#[cfg(not(windows))]
pub const MOD_ALT: u8 = 4;
#[cfg(not(windows))]
pub const MOD_WIN: u8 = 8;
#[cfg(not(windows))]
pub const MOD_CAPSLOCK: u8 = 16;

const VK_MBUTTON: u16 = 0x04;
const VK_XBUTTON1: u16 = 0x05;
const VK_XBUTTON2: u16 = 0x06;
const VK_BACK: u16 = 0x08;
const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_PAUSE: u16 = 0x13;
const VK_CAPITAL: u16 = 0x14;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_PRIOR: u16 = 0x21;
const VK_NEXT: u16 = 0x22;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_SNAPSHOT: u16 = 0x2C;
const VK_INSERT: u16 = 0x2D;
const VK_DELETE: u16 = 0x2E;
const VK_RWIN: u16 = 0x5C;
const VK_APPS: u16 = 0x5D;
const VK_MULTIPLY: u16 = 0x6A;
const VK_ADD: u16 = 0x6B;
const VK_SUBTRACT: u16 = 0x6D;
const VK_DECIMAL: u16 = 0x6E;
const VK_DIVIDE: u16 = 0x6F;
const VK_NUMLOCK: u16 = 0x90;
const VK_SCROLL: u16 = 0x91;
const VK_RSHIFT: u16 = 0xA1;
const VK_RCONTROL: u16 = 0xA3;
const VK_RMENU: u16 = 0xA5;
const VK_BROWSER_BACK: u16 = 0xA6;
const VK_BROWSER_FORWARD: u16 = 0xA7;
const VK_BROWSER_REFRESH: u16 = 0xA8;
const VK_BROWSER_STOP: u16 = 0xA9;
const VK_BROWSER_SEARCH: u16 = 0xAA;
const VK_BROWSER_FAVORITES: u16 = 0xAB;
const VK_BROWSER_HOME: u16 = 0xAC;
const VK_VOLUME_MUTE: u16 = 0xAD;
const VK_VOLUME_DOWN: u16 = 0xAE;
const VK_VOLUME_UP: u16 = 0xAF;
const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
const VK_MEDIA_STOP: u16 = 0xB2;
const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;
const VK_LAUNCH_MAIL: u16 = 0xB4;
const VK_LAUNCH_MEDIA_SELECT: u16 = 0xB5;
const VK_LAUNCH_APP1: u16 = 0xB6;
const VK_LAUNCH_APP2: u16 = 0xB7;
const VK_OEM_1: u16 = 0xBA;
const VK_OEM_PLUS: u16 = 0xBB;
const VK_OEM_COMMA: u16 = 0xBC;
const VK_OEM_MINUS: u16 = 0xBD;
const VK_OEM_PERIOD: u16 = 0xBE;
const VK_OEM_2: u16 = 0xBF;
const VK_OEM_3: u16 = 0xC0;
const VK_OEM_4: u16 = 0xDB;
const VK_OEM_5: u16 = 0xDC;
const VK_OEM_6: u16 = 0xDD;
const VK_OEM_7: u16 = 0xDE;
const VK_OEM_102: u16 = 0xE2;
const VK_MAC_FN: u16 = 0x100;
const VK_MOUSE_X3: u16 = 0x101;
const VK_MOUSE_X4: u16 = 0x102;
const VK_NUMPAD_ENTER: u16 = 0x10D;
const VK_NUMPAD_EQUAL: u16 = 0x10E;

pub const NAVIGATION: [(&str, Page); 5] = [
    ("mod+1", Page::Dictation),
    ("mod+2", Page::Captions),
    ("mod+3", Page::Transcript),
    ("mod+4", Page::Assistant),
    ("mod+,", Page::Settings),
];

pub const fn host_os() -> Os {
    if cfg!(target_os = "macos") {
        Os::MacOs
    } else if cfg!(target_os = "ios") {
        Os::Ios
    } else if cfg!(target_os = "android") {
        Os::Android
    } else {
        Os::Windows
    }
}

const CAPTION_KEY: usize = Shortcuts::LIMIT + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParsedShortcut {
    pub vk: u16,
    pub mods: u8,
}

pub(crate) fn is_caps_lock_token(token: &str) -> bool {
    matches!(
        token.trim().to_ascii_lowercase().as_str(),
        "capslock" | "caps_lock" | "caps lock"
    )
}

/// 判断整个快捷键（无论裸键还是带修饰键组合，如 `cmd+capslock`）主键是否为 Caps Lock。
pub(crate) fn is_capslock_shortcut(key: &str) -> bool {
    key.split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .next_back()
        .is_some_and(is_caps_lock_token)
}

fn is_standalone_allowed_vk(vk: u16, platform: Os) -> bool {
    if (0x70..=0x87).contains(&vk) {
        return true; // F1..=F24
    }
    if (0x60..=0x69).contains(&vk) {
        return true; // Numpad0..=Numpad9
    }
    if matches!(vk, VK_CAPITAL | VK_NUMLOCK | VK_SCROLL) {
        return true;
    }
    if matches!(vk, VK_MBUTTON | VK_XBUTTON1 | VK_XBUTTON2) {
        return true;
    }
    if platform == Os::MacOs && matches!(vk, VK_MAC_FN | VK_MOUSE_X3 | VK_MOUSE_X4) {
        return true;
    }
    if platform == Os::Windows && matches!(vk, VK_RMENU | VK_RCONTROL | VK_RSHIFT | VK_RWIN) {
        return true;
    }
    matches!(
        vk,
        VK_INSERT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_MULTIPLY
            | VK_ADD
            | VK_SUBTRACT
            | VK_DECIMAL
            | VK_DIVIDE
            | VK_NUMPAD_ENTER
            | VK_NUMPAD_EQUAL
            | VK_PAUSE
            | VK_SNAPSHOT
            | VK_APPS
            | VK_BROWSER_BACK..=VK_BROWSER_HOME
            | VK_VOLUME_MUTE..=VK_VOLUME_UP
            | VK_MEDIA_NEXT_TRACK..=VK_MEDIA_PLAY_PAUSE
            | VK_LAUNCH_MAIL..=VK_LAUNCH_APP2
    )
}

fn token_to_vk(raw: &str, platform: Os) -> Option<u16> {
    let token = raw.trim().to_ascii_lowercase();
    if token.is_empty() {
        return None;
    }
    if token.len() == 1 {
        let b = token.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some(u16::from(b.to_ascii_uppercase()));
        }
        if b.is_ascii_digit() {
            return Some(u16::from(b));
        }
    }
    if let Some(rest) = token.strip_prefix("key")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_lowercase()
    {
        return Some(u16::from(rest.as_bytes()[0].to_ascii_uppercase()));
    }
    if let Some(rest) = token.strip_prefix("digit")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_digit()
    {
        return Some(u16::from(rest.as_bytes()[0]));
    }
    if let Some(rest) = token.strip_prefix("numpad")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_digit()
    {
        return Some(0x60 + u16::from(rest.as_bytes()[0] - b'0'));
    }
    if let Some(rest) = token.strip_prefix('f')
        && !rest.is_empty()
        && let Ok(n) = rest.parse::<u16>()
        && (1..=24).contains(&n)
    {
        return Some(0x70 + n - 1);
    }
    let vk = match token.as_str() {
        "capslock" | "caps_lock" | "caps lock" => VK_CAPITAL,
        "numlock" | "num_lock" => VK_NUMLOCK,
        "scrolllock" | "scroll_lock" => VK_SCROLL,
        "altright" | "ralt" if platform == Os::Windows => VK_RMENU,
        "controlright" | "ctrlright" | "rctrl" if platform == Os::Windows => VK_RCONTROL,
        "shiftright" | "rshift" if platform == Os::Windows => VK_RSHIFT,
        "metaright" | "winright" | "rwin" if platform == Os::Windows => VK_RWIN,
        "mousemiddle" => VK_MBUTTON,
        "mousex1" => VK_XBUTTON1,
        "mousex2" => VK_XBUTTON2,
        "fn" if platform == Os::MacOs => VK_MAC_FN,
        "mousex3" if platform == Os::MacOs => VK_MOUSE_X3,
        "mousex4" if platform == Os::MacOs => VK_MOUSE_X4,
        "space" => VK_SPACE,
        "enter" | "return" => VK_RETURN,
        "numpadenter" => VK_NUMPAD_ENTER,
        "numpadequal" => VK_NUMPAD_EQUAL,
        "tab" => VK_TAB,
        "backspace" => VK_BACK,
        "insert" | "ins" => VK_INSERT,
        "delete" | "del" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" => VK_PRIOR,
        "pagedown" | "pgdn" => VK_NEXT,
        "arrowleft" | "left" => VK_LEFT,
        "arrowup" | "up" => VK_UP,
        "arrowright" | "right" => VK_RIGHT,
        "arrowdown" | "down" => VK_DOWN,
        "pause" => VK_PAUSE,
        "printscreen" | "prtsc" => VK_SNAPSHOT,
        "contextmenu" | "apps" => VK_APPS,
        "numpadmultiply" => VK_MULTIPLY,
        "numpadadd" => VK_ADD,
        "numpadsubtract" => VK_SUBTRACT,
        "numpaddecimal" => VK_DECIMAL,
        "numpaddivide" => VK_DIVIDE,
        "`" | "backquote" => VK_OEM_3,
        "-" | "minus" => VK_OEM_MINUS,
        "=" | "equal" | "plus" => VK_OEM_PLUS,
        "[" | "bracketleft" => VK_OEM_4,
        "]" | "bracketright" => VK_OEM_6,
        "\\" | "backslash" => VK_OEM_5,
        "intlbackslash" => VK_OEM_102,
        ";" | "semicolon" => VK_OEM_1,
        "'" | "quote" => VK_OEM_7,
        "," | "comma" => VK_OEM_COMMA,
        "." | "period" => VK_OEM_PERIOD,
        "/" | "slash" => VK_OEM_2,
        "browserback" => VK_BROWSER_BACK,
        "browserforward" => VK_BROWSER_FORWARD,
        "browserrefresh" => VK_BROWSER_REFRESH,
        "browserstop" => VK_BROWSER_STOP,
        "browsersearch" => VK_BROWSER_SEARCH,
        "browserfavorites" => VK_BROWSER_FAVORITES,
        "browserhome" => VK_BROWSER_HOME,
        "audiovolumemute" | "volumemute" => VK_VOLUME_MUTE,
        "audiovolumedown" | "volumedown" => VK_VOLUME_DOWN,
        "audiovolumeup" | "volumeup" => VK_VOLUME_UP,
        "mediatracknext" | "medianext" => VK_MEDIA_NEXT_TRACK,
        "mediatrackprevious" | "mediaprevious" | "mediaprev" => VK_MEDIA_PREV_TRACK,
        "mediastop" => VK_MEDIA_STOP,
        "mediaplaypause" => VK_MEDIA_PLAY_PAUSE,
        "launchmail" => VK_LAUNCH_MAIL,
        "launchmediaplayer" => VK_LAUNCH_MEDIA_SELECT,
        "launchapp1" => VK_LAUNCH_APP1,
        "launchapp2" => VK_LAUNCH_APP2,
        _ => return None,
    };
    Some(vk)
}

fn vk_to_canonical_token(vk: u16) -> Option<String> {
    if (b'A' as u16..=b'Z' as u16).contains(&vk) {
        return Some(char::from((vk as u8).to_ascii_lowercase()).to_string());
    }
    if (b'0' as u16..=b'9' as u16).contains(&vk) {
        return Some(char::from(vk as u8).to_string());
    }
    if (0x60..=0x69).contains(&vk) {
        return Some(format!("numpad{}", vk - 0x60));
    }
    if (0x70..=0x87).contains(&vk) {
        return Some(format!("f{}", vk - 0x70 + 1));
    }
    let name = match vk {
        VK_CAPITAL => "capslock",
        VK_NUMLOCK => "numlock",
        VK_SCROLL => "scrolllock",
        VK_RMENU => "altright",
        VK_RCONTROL => "controlright",
        VK_RSHIFT => "shiftright",
        VK_RWIN => "metaright",
        VK_MBUTTON => "mousemiddle",
        VK_XBUTTON1 => "mousex1",
        VK_XBUTTON2 => "mousex2",
        VK_MAC_FN => "fn",
        VK_MOUSE_X3 => "mousex3",
        VK_MOUSE_X4 => "mousex4",
        VK_SPACE => "space",
        VK_RETURN => "enter",
        VK_NUMPAD_ENTER => "numpadenter",
        VK_NUMPAD_EQUAL => "numpadequal",
        VK_TAB => "tab",
        VK_BACK => "backspace",
        VK_INSERT => "insert",
        VK_DELETE => "delete",
        VK_HOME => "home",
        VK_END => "end",
        VK_PRIOR => "pageup",
        VK_NEXT => "pagedown",
        VK_LEFT => "arrowleft",
        VK_UP => "arrowup",
        VK_RIGHT => "arrowright",
        VK_DOWN => "arrowdown",
        VK_PAUSE => "pause",
        VK_SNAPSHOT => "printscreen",
        VK_APPS => "contextmenu",
        VK_MULTIPLY => "numpadmultiply",
        VK_ADD => "numpadadd",
        VK_SUBTRACT => "numpadsubtract",
        VK_DECIMAL => "numpaddecimal",
        VK_DIVIDE => "numpaddivide",
        VK_OEM_3 => "backquote",
        VK_OEM_MINUS => "minus",
        VK_OEM_PLUS => "equal",
        VK_OEM_4 => "bracketleft",
        VK_OEM_6 => "bracketright",
        VK_OEM_5 => "backslash",
        VK_OEM_102 => "intlbackslash",
        VK_OEM_1 => "semicolon",
        VK_OEM_7 => "quote",
        VK_OEM_COMMA => "comma",
        VK_OEM_PERIOD => "period",
        VK_OEM_2 => "slash",
        VK_BROWSER_BACK => "browserback",
        VK_BROWSER_FORWARD => "browserforward",
        VK_BROWSER_REFRESH => "browserrefresh",
        VK_BROWSER_STOP => "browserstop",
        VK_BROWSER_SEARCH => "browsersearch",
        VK_BROWSER_FAVORITES => "browserfavorites",
        VK_BROWSER_HOME => "browserhome",
        VK_VOLUME_MUTE => "audiovolumemute",
        VK_VOLUME_DOWN => "audiovolumedown",
        VK_VOLUME_UP => "audiovolumeup",
        VK_MEDIA_NEXT_TRACK => "mediatracknext",
        VK_MEDIA_PREV_TRACK => "mediatrackprevious",
        VK_MEDIA_STOP => "mediastop",
        VK_MEDIA_PLAY_PAUSE => "mediaplaypause",
        VK_LAUNCH_MAIL => "launchmail",
        VK_LAUNCH_MEDIA_SELECT => "launchmediaplayer",
        VK_LAUNCH_APP1 => "launchapp1",
        VK_LAUNCH_APP2 => "launchapp2",
        _ => return None,
    };
    Some(name.into())
}

fn pretty_vk_name(vk: u16, platform: Os) -> String {
    if (b'A' as u16..=b'Z' as u16).contains(&vk) || (b'0' as u16..=b'9' as u16).contains(&vk) {
        return char::from(vk as u8).to_string();
    }
    if (0x60..=0x69).contains(&vk) {
        return format!("Num {}", vk - 0x60);
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x70 + 1);
    }
    let raw = match vk {
        VK_CAPITAL => "Caps Lock",
        VK_NUMLOCK => "Num Lock",
        VK_SCROLL => "Scroll Lock",
        VK_RMENU => {
            if platform == Os::MacOs {
                "右 Option"
            } else {
                "右 Alt"
            }
        }
        VK_RCONTROL => "右 Ctrl",
        VK_RSHIFT => "右 Shift",
        VK_RWIN => {
            if platform == Os::MacOs {
                "右 Command"
            } else {
                "右 Win"
            }
        }
        VK_MBUTTON => "鼠标中键",
        VK_XBUTTON1 => "鼠标侧键 1",
        VK_XBUTTON2 => "鼠标侧键 2",
        VK_MAC_FN => "Fn",
        VK_MOUSE_X3 => "鼠标侧键 3",
        VK_MOUSE_X4 => "鼠标侧键 4",
        VK_SPACE => "Space",
        VK_RETURN => "Enter",
        VK_NUMPAD_ENTER => "Num Enter",
        VK_NUMPAD_EQUAL => "Num =",
        VK_TAB => "Tab",
        VK_BACK => "Backspace",
        VK_INSERT => "Insert",
        VK_DELETE => "Delete",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "PgUp",
        VK_NEXT => "PgDn",
        VK_LEFT => "←",
        VK_UP => "↑",
        VK_RIGHT => "→",
        VK_DOWN => "↓",
        VK_PAUSE => "Pause",
        VK_SNAPSHOT => "PrtSc",
        VK_APPS => "菜单键",
        VK_MULTIPLY => "Num *",
        VK_ADD => "Num +",
        VK_SUBTRACT => "Num -",
        VK_DECIMAL => "Num .",
        VK_DIVIDE => "Num /",
        VK_OEM_3 => "`",
        VK_OEM_MINUS => "-",
        VK_OEM_PLUS => "=",
        VK_OEM_4 => "[",
        VK_OEM_6 => "]",
        VK_OEM_5 | VK_OEM_102 => "\\",
        VK_OEM_1 => ";",
        VK_OEM_7 => "'",
        VK_OEM_COMMA => ",",
        VK_OEM_PERIOD => ".",
        VK_OEM_2 => "/",
        VK_BROWSER_BACK => "浏览器后退",
        VK_BROWSER_FORWARD => "浏览器前进",
        VK_BROWSER_REFRESH => "浏览器刷新",
        VK_BROWSER_STOP => "浏览器停止",
        VK_BROWSER_SEARCH => "浏览器搜索",
        VK_BROWSER_FAVORITES => "浏览器收藏",
        VK_BROWSER_HOME => "浏览器主页",
        VK_VOLUME_MUTE => "静音",
        VK_VOLUME_DOWN => "音量减",
        VK_VOLUME_UP => "音量加",
        VK_MEDIA_NEXT_TRACK => "下一曲",
        VK_MEDIA_PREV_TRACK => "上一曲",
        VK_MEDIA_STOP => "媒体停止",
        VK_MEDIA_PLAY_PAUSE => "播放/暂停",
        VK_LAUNCH_MAIL => "邮件键",
        VK_LAUNCH_MEDIA_SELECT => "媒体键",
        VK_LAUNCH_APP1 => "应用键 1",
        VK_LAUNCH_APP2 => "应用键 2",
        _ => return format!("Key({vk:#x})"),
    };
    crate::i18n::t(raw).into_owned()
}

impl ParsedShortcut {
    pub fn canonical(self, platform: Os) -> Option<String> {
        let key = vk_to_canonical_token(self.vk)?;
        let mut parts = Vec::new();
        if (self.mods & MOD_CAPSLOCK) != 0 {
            parts.push("capslock".to_owned());
        }
        if (self.mods & MOD_CTRL) != 0 {
            parts.push("ctrl".to_owned());
        }
        if (self.mods & MOD_ALT) != 0 {
            parts.push("alt".to_owned());
        }
        if (self.mods & MOD_SHIFT) != 0 {
            parts.push("shift".to_owned());
        }
        if (self.mods & MOD_WIN) != 0 {
            parts.push(if platform == Os::MacOs { "cmd" } else { "win" }.to_owned());
        }
        parts.push(key);
        Some(parts.join("+"))
    }

    pub fn display(self, platform: Os) -> String {
        let mac = platform == Os::MacOs;
        let mut parts = Vec::new();
        if (self.mods & MOD_CAPSLOCK) != 0 {
            parts.push("Caps Lock".to_owned());
        }
        if (self.mods & MOD_CTRL) != 0 {
            parts.push(if mac { "⌃" } else { "Ctrl" }.to_owned());
        }
        if (self.mods & MOD_ALT) != 0 {
            parts.push(if mac { "⌥" } else { "Alt" }.to_owned());
        }
        if (self.mods & MOD_SHIFT) != 0 {
            parts.push(if mac { "⇧" } else { "Shift" }.to_owned());
        }
        if (self.mods & MOD_WIN) != 0 {
            parts.push(if mac { "⌘" } else { "Win" }.to_owned());
        }
        parts.push(pretty_vk_name(self.vk, platform));
        parts.join(" + ")
    }

    fn portable_keystroke(self, platform: Os) -> Option<String> {
        if (self.mods & MOD_CAPSLOCK) != 0 {
            return None;
        }
        let key = if (b'A' as u16..=b'Z' as u16).contains(&self.vk) {
            char::from((self.vk as u8).to_ascii_lowercase()).to_string()
        } else if (b'0' as u16..=b'9' as u16).contains(&self.vk) {
            char::from(self.vk as u8).to_string()
        } else if (0x70..=0x87).contains(&self.vk) {
            format!("f{}", self.vk - 0x70 + 1)
        } else {
            match self.vk {
                VK_SPACE => "space",
                VK_RETURN => "enter",
                VK_TAB => "tab",
                VK_BACK => "backspace",
                VK_INSERT => "insert",
                VK_DELETE => "delete",
                VK_HOME => "home",
                VK_END => "end",
                VK_PRIOR => "pageup",
                VK_NEXT => "pagedown",
                VK_LEFT => "left",
                VK_UP => "up",
                VK_RIGHT => "right",
                VK_DOWN => "down",
                VK_OEM_3 => "`",
                VK_OEM_MINUS => "-",
                VK_OEM_PLUS => "=",
                VK_OEM_4 => "[",
                VK_OEM_6 => "]",
                VK_OEM_5 | VK_OEM_102 => "\\",
                VK_OEM_1 => ";",
                VK_OEM_7 => "'",
                VK_OEM_COMMA => ",",
                VK_OEM_PERIOD => ".",
                VK_OEM_2 => "/",
                _ => return None,
            }
            .to_owned()
        };
        let mut parts = Vec::new();
        if (self.mods & MOD_CTRL) != 0 {
            parts.push("ctrl".to_owned());
        }
        if (self.mods & MOD_ALT) != 0 {
            parts.push("alt".to_owned());
        }
        if (self.mods & MOD_SHIFT) != 0 {
            parts.push("shift".to_owned());
        }
        if (self.mods & MOD_WIN) != 0 {
            parts.push(if platform == Os::MacOs { "cmd" } else { "win" }.to_owned());
        }
        parts.push(key);
        let joined = parts.join("+");
        nsh_core::keymap::Keystroke::parse(&joined, platform)
            .ok()
            .map(|k| k.to_string())
    }
}

fn parse_raw(key: &str, platform: Os) -> Result<ParsedShortcut, String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("无法识别这个组合键".into());
    }
    let raw_parts = trimmed
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if raw_parts.is_empty() {
        return Err("无法识别这个组合键".into());
    }
    let mut mods = 0u8;
    for part in &raw_parts[..raw_parts.len() - 1] {
        let lower = part.to_ascii_lowercase();
        let bit = match lower.as_str() {
            "ctrl" | "control" => MOD_CTRL,
            "shift" => MOD_SHIFT,
            "alt" | "option" | "opt" => MOD_ALT,
            "mod" => {
                if platform == Os::MacOs {
                    MOD_WIN
                } else {
                    MOD_CTRL
                }
            }
            "cmd" | "command" | "win" | "meta" | "super" => MOD_WIN,
            s if is_caps_lock_token(s) => {
                if platform != Os::Windows {
                    return Err("Caps Lock 组合修饰键目前仅支持 Windows".into());
                }
                MOD_CAPSLOCK
            }
            _ => return Err("无法识别这个组合键".into()),
        };
        mods |= bit;
    }
    let main_token = raw_parts[raw_parts.len() - 1];
    let vk = token_to_vk(main_token, platform).ok_or_else(|| "无法识别这个组合键".to_owned())?;
    if vk == VK_CAPITAL && (mods & MOD_CAPSLOCK) != 0 {
        return Err("不能将 Caps Lock 同时作为修饰键和主键".into());
    }
    Ok(ParsedShortcut { vk, mods })
}

fn is_macos_supported_regular_vk(vk: u16) -> bool {
    (b'A' as u16..=b'Z' as u16).contains(&vk)
        || (b'0' as u16..=b'9' as u16).contains(&vk)
        || (0x60..=0x69).contains(&vk) // Numpad0..=Numpad9
        || (0x70..=0x83).contains(&vk) // F1..=F20（macOS Carbon Events.h / global-hotkey 仅定义至 kVK_F20）
        || matches!(
            vk,
            VK_SPACE
                | VK_RETURN
                | VK_TAB
                | VK_BACK
                | VK_INSERT
                | VK_DELETE
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
                | VK_LEFT
                | VK_UP
                | VK_RIGHT
                | VK_DOWN
                | VK_MULTIPLY
                | VK_ADD
                | VK_SUBTRACT
                | VK_DECIMAL
                | VK_DIVIDE
                | VK_NUMPAD_ENTER
                | VK_NUMPAD_EQUAL
                | VK_NUMLOCK
                | VK_PAUSE
                | VK_SNAPSHOT
                | VK_OEM_3
                | VK_OEM_MINUS
                | VK_OEM_PLUS
                | VK_OEM_4
                | VK_OEM_6
                | VK_OEM_5
                | VK_OEM_102
                | VK_OEM_1
                | VK_OEM_7
                | VK_OEM_COMMA
                | VK_OEM_PERIOD
                | VK_OEM_2
        )
}

fn is_reserved(parsed: ParsedShortcut, platform: Os) -> bool {
    if parsed.vk == 0x77 && parsed.mods == (MOD_CTRL | MOD_SHIFT) {
        return true; // Ctrl+Shift+F8 上下文调试快捷键
    }
    if platform == Os::Windows {
        if parsed.vk == u16::from(b'L') && parsed.mods == MOD_WIN {
            return true; // Win+L
        }
        if parsed.vk == VK_DELETE && (parsed.mods & (MOD_CTRL | MOD_ALT)) == (MOD_CTRL | MOD_ALT) {
            return true; // Ctrl+Alt+Delete
        }
    }
    false
}

pub fn parse_shortcut(key: &str, platform: Os) -> Result<ParsedShortcut, String> {
    let parsed = parse_raw(key, platform)?;
    if is_reserved(parsed, platform) {
        return Err("这个快捷键已用于系统或窗口操作".into());
    }
    let has_chord_mod =
        (parsed.mods & (MOD_CTRL | MOD_ALT | MOD_SHIFT | MOD_WIN | MOD_CAPSLOCK)) != 0;
    if !has_chord_mod && !is_standalone_allowed_vk(parsed.vk, platform) {
        return Err(
            "请使用功能键、特殊键，或搭配 Ctrl、Alt、Shift、Win/Command、Caps Lock 的组合键"
                .into(),
        );
    }
    if platform == Os::MacOs
        && !is_macos_native_tap_vk(parsed.vk)
        && !is_macos_supported_regular_vk(parsed.vk)
    {
        return Err("当前平台暂不支持这个快捷键".into());
    }
    if !matches!(platform, Os::Windows | Os::MacOs)
        && parsed.portable_keystroke(platform).is_none()
    {
        return Err("当前平台暂不支持这个快捷键".into());
    }
    Ok(parsed)
}

fn is_macos_mouse_button_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_MBUTTON | VK_XBUTTON1 | VK_XBUTTON2 | VK_MOUSE_X3 | VK_MOUSE_X4
    )
}

fn is_macos_media_key_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_VOLUME_MUTE
            | VK_VOLUME_DOWN
            | VK_VOLUME_UP
            | VK_MEDIA_NEXT_TRACK
            | VK_MEDIA_PREV_TRACK
            | VK_MEDIA_PLAY_PAUSE
    )
}

fn is_macos_native_tap_vk(vk: u16) -> bool {
    vk == VK_CAPITAL
        || vk == VK_MAC_FN
        || is_macos_mouse_button_vk(vk)
        || is_macos_media_key_vk(vk)
}

fn supports_hold(vk: u16, platform: Os) -> bool {
    match platform {
        Os::Windows => true,
        Os::MacOs => vk != VK_CAPITAL,
        _ => false,
    }
}

const CAPSLOCK_HOLD_UNSUPPORTED_ERR: &str = "此平台的大写锁定键仅支持按一下开关模式";

fn validate_hold_support(vk: u16, hold: bool, platform: Os) -> Result<(), String> {
    if !hold || supports_hold(vk, platform) {
        return Ok(());
    }
    Err(CAPSLOCK_HOLD_UNSUPPORTED_ERR.into())
}

fn validate_assistant_hold(raw: &str, hold: bool, platform: Os) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !hold {
        return Ok(());
    }
    let parsed = parse_shortcut(trimmed, platform)?;
    validate_hold_support(parsed.vk, hold, platform)
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct Triggers {
    tap: bool,
    hold: bool,
}

fn bindings(entries: &Shortcuts, platform: Os) -> Result<Vec<(ParsedShortcut, Triggers)>, String> {
    let mut groups: Vec<(ParsedShortcut, Triggers)> = Vec::new();
    for entry in &entries.0 {
        if entry.key.trim().is_empty() {
            continue;
        }
        let key = parse_shortcut(&entry.key, platform)?;
        validate_hold_support(key.vk, entry.hold, platform)?;
        let idx = groups
            .iter()
            .position(|(k, _)| *k == key)
            .unwrap_or_else(|| {
                groups.push((key, Triggers::default()));
                groups.len() - 1
            });
        let mode = &mut groups[idx].1;
        let flag = if entry.hold {
            &mut mode.hold
        } else {
            &mut mode.tap
        };
        if *flag {
            return Err("该组合键已使用相同触发方式".into());
        }
        *flag = true;
    }
    Ok(groups)
}

pub(crate) fn validate_hotkeys_with_holds(
    dictation: &Shortcuts,
    assistant: &[String; 3],
    assistant_holds: &[bool; 3],
    caption: &str,
    profiles: &[Profile],
    platform: Os,
) -> Result<(), String> {
    validate_hotkeys(dictation, assistant, caption, profiles, platform)?;
    for (idx, entry) in assistant.iter().enumerate() {
        validate_assistant_hold(entry, assistant_holds[idx], platform)?;
    }
    Ok(())
}

pub(crate) fn validate_hotkeys(
    dictation: &Shortcuts,
    assistant: &[String; 3],
    caption: &str,
    profiles: &[Profile],
    platform: Os,
) -> Result<(), String> {
    let mode_label = |hold: bool| if hold { "按住" } else { "按一下" };
    let mut dictation_groups = bindings(dictation, platform)?;
    let mut profile_owners: Vec<(ParsedShortcut, bool, String)> = Vec::new();
    let mut bound_profiles = 0usize;
    for prof in profiles {
        let raw = prof.shortcut_key.trim();
        if raw.is_empty() {
            continue;
        }
        bound_profiles += 1;
        if bound_profiles > crate::application::MAX_DICTATION_SHORTCUT_PROFILES {
            return Err(format!(
                "最多只能为 {} 个听写方案设置专属快捷键",
                crate::application::MAX_DICTATION_SHORTCUT_PROFILES
            ));
        }
        let key = parse_shortcut(raw, platform)?;
        validate_hold_support(key.vk, prof.shortcut_hold, platform)?;
        if let Some((_, triggers)) = dictation_groups.iter_mut().find(|(k, _)| *k == key) {
            let dup = if prof.shortcut_hold {
                &mut triggers.hold
            } else {
                &mut triggers.tap
            };
            if *dup {
                let owner = profile_owners
                    .iter()
                    .find(|(k, h, _)| *k == key && *h == prof.shortcut_hold)
                    .map(|(_, _, name)| format!("听写方案「{name}」"))
                    .unwrap_or_else(|| "全局听写".into());
                return Err(format!(
                    "快捷键「{}」（{}）与{}冲突",
                    key.display(platform),
                    mode_label(prof.shortcut_hold),
                    owner
                ));
            }
            *dup = true;
        } else {
            dictation_groups.push((
                key,
                Triggers {
                    tap: !prof.shortcut_hold,
                    hold: prof.shortcut_hold,
                },
            ));
        }
        profile_owners.push((key, prof.shortcut_hold, prof.name.clone()));
    }
    let mut exclusive_used: Vec<(ParsedShortcut, String)> = dictation_groups
        .into_iter()
        .map(|(k, _)| {
            let owner = profile_owners
                .iter()
                .find(|(pk, _, _)| *pk == k)
                .map(|(_, _, n)| format!("听写方案「{n}」"))
                .unwrap_or_else(|| "「语音听写」".into());
            (k, owner)
        })
        .collect();
    let assistant_names = ["「翻译输入」", "「选区编辑」", "「智能助手」"];
    for (idx, entry) in assistant.iter().enumerate() {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = parse_shortcut(trimmed, platform)?;
        if let Some((_, owner)) = exclusive_used.iter().find(|(k, _)| *k == key) {
            return Err(format!(
                "快捷键「{}」已被{}占用",
                key.display(platform),
                owner
            ));
        }
        exclusive_used.push((key, assistant_names[idx].into()));
    }
    let cap_trimmed = caption.trim();
    if !cap_trimmed.is_empty() {
        let key = parse_shortcut(cap_trimmed, platform)?;
        if let Some((_, owner)) = exclusive_used.iter().find(|(k, _)| *k == key) {
            return Err(format!(
                "快捷键「{}」已被{}占用",
                key.display(platform),
                owner
            ));
        }
    }
    Ok(())
}

pub fn has_any_dictation_key(shortcuts: &Shortcuts, profiles: &[Profile]) -> bool {
    shortcuts.0.iter().any(|v| !v.key.trim().is_empty())
        || profiles
            .iter()
            .any(|p| p.enabled && !p.shortcut_key.trim().is_empty())
}

fn set_binding(s: Studio, i: usize, update: impl FnOnce(&mut Binding)) -> bool {
    let mut next = s.prefs.with_untracked(|p| p.shortcuts.clone());
    let Some(slot) = next.0.get_mut(i) else {
        return false;
    };
    update(slot);
    let valid = s.prefs.with_untracked(|p| {
        validate_hotkeys_with_holds(
            &next,
            &p.assistant_keys,
            &p.assistant_holds,
            &p.caption_key,
            &p.profiles,
            host_os(),
        )
    });
    match valid {
        Ok(()) => {
            s.prefs.update(|p| p.shortcuts = next);
            s.message.set(String::new());
            true
        }
        Err(message) => {
            s.shortcut_conflict.set(Some(message));
            false
        }
    }
}

fn format_key_for(key: &str, platform: Os) -> String {
    if key.trim().is_empty() {
        return String::new();
    }
    match parse_raw(key, platform) {
        Ok(k) => k.display(platform),
        Err(_) => key.to_owned(),
    }
}

pub fn format_key(key: &str) -> String {
    format_key_for(key, host_os())
}

pub(crate) fn refresh_macos_after_permission() {
    #[cfg(target_os = "macos")]
    macos::refresh_tap_after_permission();
}

fn format_modifier_preview(parts: &[String], os: Os) -> String {
    parts
        .iter()
        .map(|v| match (os, v.as_str()) {
            (Os::MacOs, "ctrl") => "⌃",
            (Os::MacOs, "alt") => "⌥",
            (Os::MacOs, "cmd") => "⌘",
            (Os::MacOs, _) => "⇧",
            (_, "ctrl") => "Ctrl",
            (_, "alt") => "Alt",
            (_, "cmd") => "Win",
            (_, _) => "Shift",
        })
        .collect::<Vec<_>>()
        .join(" + ")
        + " + …"
}

pub(crate) fn label(key: &str) -> String {
    if key.trim().is_empty() {
        return "点击设置".into();
    }
    let platform = host_os();
    match parse_shortcut(key, platform) {
        Ok(k) => k.display(platform),
        Err(_) => "请重新设置".into(),
    }
}

pub fn validate_profile_key(p: &Preferences, profile_id: &str, raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let mut profiles = p.profiles.clone();
    if let Some(prof) = profiles.iter_mut().find(|prof| prof.id == profile_id) {
        prof.shortcut_key = trimmed.to_owned();
        if host_os() == Os::MacOs && is_capslock_shortcut(trimmed) {
            prof.shortcut_hold = false;
        }
    }
    validate_hotkeys_with_holds(
        &p.shortcuts,
        &p.assistant_keys,
        &p.assistant_holds,
        &p.caption_key,
        &profiles,
        host_os(),
    )
}

pub fn validate_profile_hold(p: &Preferences, profile_id: &str, hold: bool) -> Result<(), String> {
    let mut profiles = p.profiles.clone();
    if let Some(prof) = profiles.iter_mut().find(|prof| prof.id == profile_id) {
        prof.shortcut_hold = hold;
    }
    validate_hotkeys_with_holds(
        &p.shortcuts,
        &p.assistant_keys,
        &p.assistant_holds,
        &p.caption_key,
        &profiles,
        host_os(),
    )
}

fn normalize_recorded_dom_key(key: &str, code: &str) -> String {
    if key.eq_ignore_ascii_case("capslock") || code.eq_ignore_ascii_case("capslock") {
        return "capslock".into();
    }
    if let Some(rest) = code.strip_prefix("Key") {
        return rest.to_ascii_lowercase();
    }
    if let Some(rest) = code.strip_prefix("Digit") {
        return rest.to_ascii_lowercase();
    }
    let from_code = match code {
        "Space" => Some("space"),
        "Enter" => Some("enter"),
        "Tab" => Some("tab"),
        "Backspace" => Some("backspace"),
        "Insert" => Some("insert"),
        "Delete" => Some("delete"),
        "Home" => Some("home"),
        "End" => Some("end"),
        "PageUp" => Some("pageup"),
        "PageDown" => Some("pagedown"),
        "ArrowLeft" => Some("arrowleft"),
        "ArrowUp" => Some("arrowup"),
        "ArrowRight" => Some("arrowright"),
        "ArrowDown" => Some("arrowdown"),
        "Minus" => Some("minus"),
        "Equal" => Some("equal"),
        "BracketLeft" => Some("bracketleft"),
        "BracketRight" => Some("bracketright"),
        "Backslash" => Some("backslash"),
        "IntlBackslash" => Some("intlbackslash"),
        "Semicolon" => Some("semicolon"),
        "Quote" => Some("quote"),
        "Backquote" => Some("backquote"),
        "Comma" => Some("comma"),
        "Period" => Some("period"),
        "Slash" => Some("slash"),
        "NumLock" => Some("numlock"),
        "ScrollLock" => Some("scrolllock"),
        "Pause" => Some("pause"),
        "PrintScreen" => Some("printscreen"),
        "ContextMenu" => Some("contextmenu"),
        "NumpadEnter" => Some("numpadenter"),
        "NumpadEqual" => Some("numpadequal"),
        "NumpadMultiply" => Some("numpadmultiply"),
        "NumpadAdd" => Some("numpadadd"),
        "NumpadSubtract" => Some("numpadsubtract"),
        "NumpadDecimal" => Some("numpaddecimal"),
        "NumpadDivide" => Some("numpaddivide"),
        _ => None,
    };
    if let Some(mapped) = from_code {
        return mapped.to_owned();
    }
    if code.starts_with("Numpad") || (code.starts_with('F') && code[1..].chars().all(|c| c.is_ascii_digit())) {
        return code.to_ascii_lowercase();
    }
    (if key == " " { "space" } else { key }).to_ascii_lowercase()
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub(crate) fn set_macos_capturing(capturing: bool) {
    macos::set_capturing(capturing);
}

#[cfg(target_os = "macos")]
thread_local! {
    static NEXT_MAC_CAPTURE_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    static ACTIVE_MAC_CAPTURE: std::cell::RefCell<Option<(u64, Box<dyn Fn(String)>)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(target_os = "macos")]
fn begin_mac_capture(preview: bool, on_complete: impl Fn(String) + 'static) -> u64 {
    let id = NEXT_MAC_CAPTURE_ID.with(|cell| {
        let next = cell.get();
        cell.set(next.wrapping_add(1));
        next
    });
    if preview {
        return id;
    }
    ACTIVE_MAC_CAPTURE.with(|slot| {
        *slot.borrow_mut() = Some((id, Box::new(on_complete)));
    });
    macos::set_capturing(true);
    id
}

#[cfg(target_os = "macos")]
fn end_mac_capture(id: u64) {
    if id == 0 {
        return;
    }
    let cleared = ACTIVE_MAC_CAPTURE.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|(active_id, _)| *active_id == id) {
            *guard = None;
            true
        } else {
            false
        }
    });
    if cleared {
        macos::set_capturing(false);
    }
}

#[cfg(target_os = "macos")]
fn dispatch_mac_capture_key(vk: u16, mods: u8) {
    let Some(canon) = macos::canonical_tap_capture(vk, mods) else {
        return;
    };
    let taken = ACTIVE_MAC_CAPTURE.with(|slot| slot.borrow_mut().take());
    macos::set_capturing(false);
    if let Some((_, on_complete)) = taken {
        on_complete(canon);
    }
}

#[cfg(windows)]
#[derive(Default)]
struct WinCaptureState {
    caps_held: bool,
    caps_chord_used: bool,
    rwin_held: bool,
    rwin_chord_used: bool,
    standalone_right_mod: Option<u16>,
    held_mods: u8,
}

#[cfg(windows)]
enum CaptureOutcome {
    Preview(String),
    Complete(String),
    Cancel,
}

#[cfg(windows)]
impl WinCaptureState {
    fn preview_string(&self) -> String {
        if let Some(vk) = self.standalone_right_mod {
            return format!("{} + …", pretty_vk_name(vk, Os::Windows));
        }
        if self.rwin_held && !self.caps_held && self.held_mods == 0 {
            return format!("{} + …", pretty_vk_name(VK_RWIN, Os::Windows));
        }
        let mut parts = Vec::new();
        if self.caps_held {
            parts.push("Caps Lock");
        }
        if (self.held_mods & MOD_CTRL) != 0 {
            parts.push("Ctrl");
        }
        if (self.held_mods & MOD_ALT) != 0 {
            parts.push("Alt");
        }
        if (self.held_mods & MOD_SHIFT) != 0 {
            parts.push("Shift");
        }
        if (self.held_mods & MOD_WIN) != 0 || self.rwin_held {
            parts.push("Win");
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("{} + …", parts.join(" + "))
        }
    }

    fn handle_key(&mut self, vk: u16, down: bool, mods: u8) -> Option<CaptureOutcome> {
        if vk == VK_ESCAPE && down {
            return Some(CaptureOutcome::Cancel);
        }
        let base_mods = mods & (MOD_CTRL | MOD_SHIFT | MOD_ALT | MOD_WIN);
        if vk == VK_CAPITAL {
            self.held_mods = base_mods;
            if down {
                self.caps_held = true;
                self.caps_chord_used = false;
                self.standalone_right_mod = None;
                return Some(CaptureOutcome::Preview(self.preview_string()));
            }
            let was_held = std::mem::replace(&mut self.caps_held, false);
            let chord_used = std::mem::replace(&mut self.caps_chord_used, false);
            if was_held && !chord_used {
                let mut final_mods = base_mods;
                if self.rwin_held {
                    final_mods |= MOD_WIN;
                }
                if let Some(canon) = (ParsedShortcut {
                    vk: VK_CAPITAL,
                    mods: final_mods,
                })
                .canonical(Os::Windows)
                {
                    return Some(CaptureOutcome::Complete(canon));
                }
            }
            return Some(CaptureOutcome::Preview(self.preview_string()));
        }

        if vk == VK_RWIN {
            self.held_mods = base_mods;
            if down {
                self.rwin_held = true;
                self.rwin_chord_used = base_mods != 0 || self.caps_held;
                self.standalone_right_mod = None;
                return Some(CaptureOutcome::Preview(self.preview_string()));
            }
            let was_held = std::mem::replace(&mut self.rwin_held, false);
            let chord_used = std::mem::replace(&mut self.rwin_chord_used, false);
            if was_held && !chord_used && base_mods == 0 && !self.caps_held {
                if let Some(canon) = (ParsedShortcut {
                    vk: VK_RWIN,
                    mods: 0,
                })
                .canonical(Os::Windows)
                {
                    return Some(CaptureOutcome::Complete(canon));
                }
            }
            return Some(CaptureOutcome::Preview(self.preview_string()));
        }

        if matches!(vk, VK_RMENU | VK_RCONTROL | VK_RSHIFT) {
            if down {
                if self.rwin_held {
                    self.rwin_chord_used = true;
                }
                let self_bit = match vk {
                    VK_RCONTROL => MOD_CTRL,
                    VK_RSHIFT => MOD_SHIFT,
                    _ => MOD_ALT,
                };
                self.held_mods = base_mods | self_bit;
                if base_mods == 0 && !self.caps_held && !self.rwin_held {
                    self.standalone_right_mod = Some(vk);
                } else {
                    self.standalone_right_mod = None;
                }
                return Some(CaptureOutcome::Preview(self.preview_string()));
            }
            self.held_mods = base_mods;
            if self.standalone_right_mod.take() == Some(vk)
                && let Some(canon) = (ParsedShortcut { vk, mods: 0 }).canonical(Os::Windows)
            {
                return Some(CaptureOutcome::Complete(canon));
            }
            return Some(CaptureOutcome::Preview(self.preview_string()));
        }

        if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0xA0 | 0xA2 | 0xA4) {
            self.standalone_right_mod = None;
            let self_bit = match vk {
                0x11 | 0xA2 => MOD_CTRL,
                0x10 | 0xA0 => MOD_SHIFT,
                0x12 | 0xA4 => MOD_ALT,
                _ => MOD_WIN,
            };
            if down {
                if self.rwin_held {
                    self.rwin_chord_used = true;
                }
                self.held_mods = base_mods | self_bit;
            } else {
                self.held_mods = base_mods & !self_bit;
            }
            return Some(CaptureOutcome::Preview(self.preview_string()));
        }

        if !down {
            return None;
        }
        self.standalone_right_mod = None;
        let mut final_mods = base_mods;
        if self.caps_held || (mods & MOD_CAPSLOCK) != 0 {
            self.caps_chord_used = true;
            final_mods |= MOD_CAPSLOCK;
        }
        if self.rwin_held {
            self.rwin_chord_used = true;
            final_mods |= MOD_WIN;
        }
        let canon = (ParsedShortcut {
            vk,
            mods: final_mods,
        })
        .canonical(Os::Windows)?;
        Some(CaptureOutcome::Complete(canon))
    }
}

#[cfg(windows)]
struct ActiveWinCapture {
    id: u64,
    state: WinCaptureState,
    on_preview: Box<dyn Fn(String)>,
    on_complete: Box<dyn Fn(String)>,
    on_cancel: Box<dyn Fn()>,
}

#[cfg(windows)]
thread_local! {
    static NEXT_CAPTURE_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    static ACTIVE_CAPTURE: std::cell::RefCell<Option<ActiveWinCapture>> = const { std::cell::RefCell::new(None) };
}

#[cfg(windows)]
fn begin_win_capture(
    preview: bool,
    on_preview: impl Fn(String) + 'static,
    on_complete: impl Fn(String) + 'static,
    on_cancel: impl Fn() + 'static,
) -> u64 {
    let id = NEXT_CAPTURE_ID.with(|cell| {
        let next = cell.get();
        cell.set(next.wrapping_add(1));
        next
    });
    if preview {
        return id;
    }
    let previous_cancel = ACTIVE_CAPTURE.with(|slot| {
        let prev = slot.borrow_mut().replace(ActiveWinCapture {
            id,
            state: WinCaptureState::default(),
            on_preview: Box::new(on_preview),
            on_complete: Box::new(on_complete),
            on_cancel: Box::new(on_cancel),
        });
        prev.map(|p| p.on_cancel)
    });
    if let Some(cancel_prev) = previous_cancel {
        cancel_prev();
    }
    crate::win_hotkey::set_capturing(true);
    id
}

#[cfg(windows)]
fn end_win_capture(id: u64) {
    if id == 0 {
        return;
    }
    let cleared = ACTIVE_CAPTURE.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_some_and(|active| active.id == id) {
            *guard = None;
            true
        } else {
            false
        }
    });
    if cleared {
        crate::win_hotkey::set_capturing(false);
    }
}

#[cfg(windows)]
fn cancel_active_win_capture() {
    let taken = ACTIVE_CAPTURE.with(|slot| slot.borrow_mut().take());
    crate::win_hotkey::set_capturing(false);
    if let Some(active) = taken {
        (active.on_cancel)();
    }
}

#[cfg(windows)]
fn dispatch_win_capture_key(vk: u16, down: bool, mods: u8) {
    let outcome = ACTIVE_CAPTURE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let active = guard.as_mut()?;
        active.state.handle_key(vk, down, mods)
    });
    let Some(outcome) = outcome else {
        return;
    };
    match outcome {
        CaptureOutcome::Preview(txt) => {
            ACTIVE_CAPTURE.with(|slot| {
                if let Some(active) = slot.borrow().as_ref() {
                    (active.on_preview)(txt);
                }
            });
        }
        CaptureOutcome::Complete(key) => {
            let taken = ACTIVE_CAPTURE.with(|slot| slot.borrow_mut().take());
            crate::win_hotkey::set_capturing(false);
            if let Some(active) = taken {
                (active.on_complete)(key);
            }
        }
        CaptureOutcome::Cancel => {
            let taken = ACTIVE_CAPTURE.with(|slot| slot.borrow_mut().take());
            crate::win_hotkey::set_capturing(false);
            if let Some(active) = taken {
                (active.on_cancel)();
            }
        }
    }
}

pub fn profile_recorder(
    s: Studio,
    slot: usize,
    current_key: impl Fn() -> String + Copy + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_save: impl Fn(String) + Copy + 'static,
) -> View {
    let t = theme();
    let anchor = element_ref();
    let active = computed(move || s.recording_key.get() == Some(slot));
    let preview = signal(String::new());
    #[cfg(any(windows, target_os = "macos"))]
    let capture_token = stored(0u64);
    let cancel = move || {
        #[cfg(windows)]
        {
            let token = capture_token.replace(0);
            end_win_capture(token);
        }
        #[cfg(target_os = "macos")]
        {
            let token = capture_token.replace(0);
            end_mac_capture(token);
        }
        if s.recording_key.get_untracked() == Some(slot) {
            s.recording_key.set(None);
        }
        preview.set(String::new());
    };
    cleanup(move || {
        #[cfg(windows)]
        {
            let token = capture_token.replace(0);
            end_win_capture(token);
        }
        #[cfg(target_os = "macos")]
        {
            let token = capture_token.replace(0);
            end_mac_capture(token);
        }
        if s.recording_key.try_get() == Some(Some(slot)) {
            s.recording_key.set(None);
        }
    });
    effect(move || {
        if !active.get() {
            #[cfg(windows)]
            {
                let token = capture_token.replace(0);
                end_win_capture(token);
            }
            #[cfg(target_os = "macos")]
            {
                let token = capture_token.replace(0);
                end_mac_capture(token);
            }
            preview.set(String::new());
        } else if !s.preview && desk::window_state().is_some_and(|w| !w.focused) {
            cancel();
        }
    });
    let down = move |e: &KeyEvent| {
        if e.repeat || e.modifiers.alt_graph {
            return;
        }
        let key = e.key.as_ref();
        if !active.get_untracked() {
            if matches!(key, "Delete" | "Backspace") && e.modifiers == Default::default() {
                on_save(String::new());
            }
            return;
        }
        #[cfg(windows)]
        if !s.preview {
            return;
        }
        if key == "Escape" {
            cancel();
            return;
        }
        let m = e.modifiers;
        let mut parts = Vec::<String>::new();
        for (held, name) in [
            (m.ctrl, "ctrl"),
            (m.alt, "alt"),
            (m.shift, "shift"),
            (m.cmd, "cmd"),
        ] {
            if held {
                parts.push(name.into());
            }
        }
        if matches!(key, "Control" | "Meta" | "Shift" | "Alt") {
            preview.set(format_modifier_preview(&parts, host_os()));
            return;
        }
        parts.push(normalize_recorded_dom_key(key, e.code.as_ref()));
        on_save(parts.join("+").to_ascii_lowercase());
        cancel();
    };
    let up = move |e: &KeyEvent| {
        if !active.get_untracked() {
            return;
        }
        let m = e.modifiers;
        let mut parts = Vec::<String>::new();
        for (held, name) in [
            (m.ctrl, "ctrl"),
            (m.alt, "alt"),
            (m.shift, "shift"),
            (m.cmd, "cmd"),
        ] {
            if held {
                parts.push(name.into());
            }
        }
        preview.set(if parts.is_empty() {
            String::new()
        } else {
            format_modifier_preview(&parts, host_os())
        });
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(4.))
        .child(
            action("录制方案快捷键", move || {
                if disabled() {
                    return;
                }
                if active.get_untracked() {
                    cancel();
                    return;
                }
                anchor.focus();
                s.recording_key.set(Some(slot));
                #[cfg(windows)]
                {
                    let token = begin_win_capture(
                        s.preview,
                        move |txt| preview.set(txt),
                        move |recorded| {
                            on_save(recorded);
                            cancel();
                        },
                        cancel,
                    );
                    capture_token.replace(token);
                }
                #[cfg(target_os = "macos")]
                {
                    let token = begin_mac_capture(s.preview, move |recorded| {
                        on_save(recorded);
                        cancel();
                    });
                    capture_token.replace(token);
                }
            })
            .element_ref(&anchor)
            .on_key_down(down)
            .on_key_up(up)
            .on_blur(cancel)
            .disabled(disabled)
            .h(px(28.))
            .min_w(px(124.))
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(move || rgb(if active.get() { t.accent } else { t.edge }))
            .bg(move || if active.get() { rgb(t.soft) } else { t.surface_bg() })
            .hover(move |v| v.border_color(rgb(t.accent)))
            .child(dynamic(move || {
                let raw = current_key();
                let txt = if active.get() {
                    let pv = preview.get();
                    if pv.is_empty() {
                        "按下组合键…".to_owned()
                    } else {
                        pv
                    }
                } else if raw.is_empty() {
                    "点击设置".to_owned()
                } else {
                    format_key(&raw)
                };
                line(
                    txt,
                    12.,
                    if active.get() {
                        t.accent
                    } else if raw.is_empty() {
                        t.subtle
                    } else {
                        t.fg
                    },
                )
            })),
        )
        .child(when(
            move || !current_key().is_empty(),
            move || {
                tool("清除快捷键", CLOSE, move || {
                    cancel();
                    on_save(String::new());
                })
                .w(px(26.))
                .h(px(26.))
            },
        ))
}

pub fn primary(s: Studio) -> Option<Binding> {
    s.prefs.with(|p| {
        p.shortcuts
            .0
            .iter()
            .find(|b| !b.key.trim().is_empty())
            .cloned()
    })
}

pub fn key_label(s: Studio) -> String {
    primary(s).map_or_else(|| "未设置".into(), |entry| label(&entry.key))
}

pub fn hold(s: Studio) -> bool {
    primary(s).is_some_and(|b| b.hold)
}

pub fn prompt(s: Studio) -> String {
    if primary(s).is_none() {
        return "请先设置快捷键".into();
    }
    format!(
        "{} {}",
        if hold(s) { "按住" } else { "按一下" },
        key_label(s)
    )
}

pub(crate) fn toggle_live_captions_from_hotkey(s: Studio) {
    if s.recording_key.get_untracked().is_some()
        || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
    {
        return;
    }
    if matches!(
        s.busy.get_untracked(),
        Some((Page::Captions, Activity::Preparing | Activity::Mic))
    ) {
        s.stop();
        return;
    }
    let notify_if_background = |msg: &str| {
        s.message.set(msg.to_owned());
        if !s.foreground.get_untracked() && !s.preview {
            let prefs = s.prefs.get_untracked();
            crate::indicator::show_notice(&prefs, msg);
        }
    };
    if s.prefs.with_untracked(|p| p.needs_setup) {
        notify_if_background("请先完成首次设置引导后再开启实时字幕");
        return;
    }
    if s.busy.get_untracked().is_some()
        || s.meeting_state.get_untracked().is_some()
        || s.lab.recording.get_untracked()
        || s.file_busy.get_untracked() == Some(Page::Captions)
    {
        notify_if_background("当前有其他任务正在进行，请先结束后再开启实时字幕");
        return;
    }
    s.start(Page::Captions, engine::Source::Live);
    if !matches!(
        s.busy.get_untracked(),
        Some((Page::Captions, Activity::Preparing | Activity::Mic))
    ) && !s.foreground.get_untracked()
        && !s.preview
    {
        let msg = s.message.get_untracked();
        if !msg.trim().is_empty() {
            let prefs = s.prefs.get_untracked();
            crate::indicator::show_notice(&prefs, &msg);
        }
    }
}

#[cfg(windows)]
static WIN_HOTKEY_TASK_STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

#[cfg(windows)]
fn start_win_hotkey_task(s: Studio) {
    if WIN_HOTKEY_TASK_STARTED.set(()).is_err() {
        return;
    }
    let Some(mut events) = crate::win_hotkey::events() else {
        return;
    };
    spawn(async move {
        while let Some(event) = events.recv().await {
            match event {
                crate::win_hotkey::Event::CaptureKey { vk, down, mods } => {
                    dispatch_win_capture_key(vk, down, mods);
                    continue;
                }
                crate::win_hotkey::Event::CaptureLostFocus => {
                    cancel_active_win_capture();
                    continue;
                }
                _ => {}
            }
            if s.exiting.get() || s.recording_key.get_untracked().is_some() {
                continue;
            }
            if s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                && s.busy.get_untracked().is_none()
            {
                continue;
            }
            match event {
                crate::win_hotkey::Event::CaptureKey { .. }
                | crate::win_hotkey::Event::CaptureLostFocus => {}
                crate::win_hotkey::Event::DictationCancel => {
                    if s.answer.with(|c| c.stop_voice_from_hotkey(s, true)) {
                        continue;
                    }
                    if matches!(
                        s.busy.get_untracked(),
                        Some((
                            Page::Dictation | Page::Assistant,
                            Activity::Preparing | Activity::Mic | Activity::Processing
                        ))
                    ) {
                        s.cancel_active();
                    }
                }
                crate::win_hotkey::Event::DictationToggle { profile_id, target } => {
                    if s.answer.with(|c| c.stop_voice_from_hotkey(s, false)) {
                        continue;
                    }
                    if s.busy.get_untracked().is_none()
                        && s.answer.with(|c| c.hotkey_follows_up())
                    {
                        match s.answer.with(|c| c.prepare_voice_from_hotkey(s)) {
                            Ok(true) => s.start(Page::Assistant, engine::Source::Live),
                            Ok(false) => {}
                            Err(err) => {
                                let prefs = s.prefs.get_untracked();
                                crate::indicator::show_notice(&prefs, &err);
                            }
                        }
                        continue;
                    }
                    let target = target.or_else(delivery::Target::foreground);
                    match profile_id {
                        Some(pid) => delivery::trigger_profile(s, target, pid),
                        None => delivery::trigger(s, target),
                    }
                }
                crate::win_hotkey::Event::DictationPressStart { profile_id, target } => {
                    if s.answer.with(|c| c.stop_voice_from_hotkey(s, false)) {
                        continue;
                    }
                    if let Some((owner, activity)) = s.busy.get_untracked()
                        && !s.is_dev_smart_test_untracked()
                    {
                        if activity == Activity::Mic
                            && (owner == Page::Dictation
                                || (owner == Page::Assistant
                                    && !s.interpreting.active.get_untracked()))
                        {
                            s.stop();
                        }
                        continue;
                    }
                    if !s.is_dev_smart_test_untracked()
                        && s.answer.with(|c| c.hotkey_follows_up())
                    {
                        match s.answer.with(|c| c.prepare_voice_from_hotkey(s)) {
                            Ok(true) => s.start(Page::Assistant, engine::Source::Live),
                            Ok(false) => {}
                            Err(err) => {
                                let prefs = s.prefs.get_untracked();
                                crate::indicator::show_notice(&prefs, &err);
                            }
                        }
                        continue;
                    }
                    let target = target.or_else(delivery::Target::foreground);
                    match profile_id {
                        Some(pid) => delivery::trigger_profile(s, target, pid),
                        None => delivery::trigger(s, target),
                    }
                }
                crate::win_hotkey::Event::DictationPressEnd => {
                    if s.answer.with(|c| c.stop_voice_from_hotkey(s, false)) {
                        continue;
                    }
                    if let Some((owner, Activity::Mic)) = s.busy.get_untracked()
                        && (owner == Page::Dictation
                            || (owner == Page::Assistant
                                && !s.interpreting.active.get_untracked()))
                    {
                        s.stop();
                    }
                }
                crate::win_hotkey::Event::SubtitleToggle => {
                    toggle_live_captions_from_hotkey(s);
                }
                crate::win_hotkey::Event::AssistantPress {
                    slot,
                    press_hold,
                    target,
                } => {
                    if press_hold && let Some((owner, activity)) = s.busy.get_untracked() {
                        if activity == Activity::Mic
                            && (owner == Page::Dictation
                                || (owner == Page::Assistant
                                    && !s.interpreting.active.get_untracked()))
                        {
                            s.stop();
                        }
                        continue;
                    }
                    delivery::trigger_assistant(s, slot, target);
                }
                crate::win_hotkey::Event::AssistantRelease { slot } => {
                    let matches_slot = match s.output.get_untracked() {
                        Some((_, origin)) => origin == delivery::Origin::Assistant(slot),
                        None => s.voice.get() == Some(slot),
                    };
                    if s.busy.get_untracked() == Some((Page::Assistant, Activity::Mic))
                        && !s.interpreting.active.get_untracked()
                        && matches_slot
                    {
                        s.stop();
                    }
                }
            }
        }
    });
}

#[cfg(windows)]
fn apply_windows_hotkeys(
    dictation_keys: &Shortcuts,
    assistant_keys: &[String; 3],
    assistant_holds: [bool; 3],
    subtitle: &str,
    profile_list: &[Profile],
) -> std::collections::BTreeMap<String, String> {
    let mut reg_errors = std::collections::BTreeMap::new();
    let mut dict_bindings = Vec::new();
    let mut dict_canon_keys = Vec::new();

    for entry in &dictation_keys.0 {
        if entry.key.trim().is_empty() {
            continue;
        }
        let Ok(parsed) = parse_shortcut(&entry.key, Os::Windows) else {
            continue;
        };
        let canon = parsed.canonical(Os::Windows).unwrap_or_default();
        if let Err(err) = crate::win_hotkey::check_binding(parsed.vk, "语音输入快捷键") {
            if !canon.is_empty() {
                reg_errors.insert(canon, err);
            }
            continue;
        }
        if dict_bindings.len() >= crate::win_hotkey::MAX_DICTATION_BINDINGS {
            if !canon.is_empty() {
                reg_errors.insert(
                    canon,
                    format!(
                        "语音输入快捷键不能超过 {} 个",
                        crate::win_hotkey::MAX_DICTATION_BINDINGS
                    ),
                );
            }
            continue;
        }
        dict_bindings.push(crate::win_hotkey::HotkeyBinding {
            vk: parsed.vk,
            mods: parsed.mods,
            profile_id: None,
            press_hold_mode: entry.hold,
        });
        if !canon.is_empty() {
            dict_canon_keys.push(canon);
        }
    }

    for prof in profile_list {
        if !prof.enabled || prof.shortcut_key.trim().is_empty() {
            continue;
        }
        let Ok(parsed) = parse_shortcut(&prof.shortcut_key, Os::Windows) else {
            continue;
        };
        if dict_bindings.iter().any(|b| {
            b.vk == parsed.vk && b.mods == parsed.mods && b.press_hold_mode == prof.shortcut_hold
        }) {
            continue;
        }
        let canon = parsed.canonical(Os::Windows).unwrap_or_default();
        if let Err(err) = crate::win_hotkey::check_binding(parsed.vk, "语音输入快捷键") {
            if !canon.is_empty() {
                reg_errors.insert(canon, err);
            }
            continue;
        }
        if dict_bindings.len() >= crate::win_hotkey::MAX_DICTATION_BINDINGS {
            if !canon.is_empty() {
                reg_errors.insert(
                    canon,
                    format!(
                        "语音输入快捷键不能超过 {} 个",
                        crate::win_hotkey::MAX_DICTATION_BINDINGS
                    ),
                );
            }
            continue;
        }
        dict_bindings.push(crate::win_hotkey::HotkeyBinding {
            vk: parsed.vk,
            mods: parsed.mods,
            profile_id: Some(prof.id.clone()),
            press_hold_mode: prof.shortcut_hold,
        });
        if !canon.is_empty() {
            dict_canon_keys.push(canon);
        }
    }

    if let Err(err) = crate::win_hotkey::set_hotkeys(&dict_bindings) {
        for canon in dict_canon_keys {
            reg_errors.insert(canon, err.clone());
        }
    }

    if !subtitle.trim().is_empty()
        && let Ok(parsed) = parse_shortcut(subtitle, Os::Windows)
    {
        if let Err(err) = crate::win_hotkey::set_subtitle_hotkey(parsed.vk, parsed.mods)
            && let Some(canon) = parsed.canonical(Os::Windows)
        {
            reg_errors.insert(canon, err);
        }
    } else {
        crate::win_hotkey::clear_subtitle_hotkey();
    }

    let mut assistant_bindings = Vec::new();
    let mut assistant_canon_keys = Vec::new();
    for (slot, raw) in assistant_keys.iter().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        let Ok(parsed) = parse_shortcut(raw, Os::Windows) else {
            continue;
        };
        let canon = parsed.canonical(Os::Windows).unwrap_or_default();
        if let Err(err) = crate::win_hotkey::check_binding(parsed.vk, "智能助手快捷键") {
            if !canon.is_empty() {
                reg_errors.insert(canon, err);
            }
            continue;
        }
        assistant_bindings.push(crate::win_hotkey::AssistantHotkeyBinding {
            slot,
            vk: parsed.vk,
            mods: parsed.mods,
            press_hold_mode: assistant_holds[slot],
        });
        if !canon.is_empty() {
            assistant_canon_keys.push(canon);
        }
    }

    if let Err(err) = crate::win_hotkey::set_assistant_hotkeys(&assistant_bindings) {
        for canon in assistant_canon_keys {
            reg_errors.insert(canon, err.clone());
        }
    }

    reg_errors
}

#[cfg(any(windows, target_os = "macos"))]
fn dictation_esc_active(s: Studio) -> bool {
    match s.busy.get() {
        Some((
            Page::Dictation,
            Activity::Preparing | Activity::Mic | Activity::Processing,
        )) => true,
        Some((Page::Assistant, Activity::Preparing | Activity::Mic)) => {
            !s.interpreting.active.get()
        }
        Some((Page::Assistant, Activity::Processing)) => {
            !s.interpreting.active.get()
                && (s.output.get().is_some() || s.answer.with(|c| c.active_voice()))
        }
        _ => false,
    }
}

pub fn bind(s: Studio, global: bool) {
    if s.preview {
        return;
    }
    #[cfg(windows)]
    {
        if !global {
            return;
        }
        start_win_hotkey_task(s);
        effect(move || {
            crate::win_hotkey::set_dictation_active(dictation_esc_active(s));
        });
        let keys = computed(move || s.prefs.with(|p| p.shortcuts.clone()));
        let assistants =
            computed(move || s.prefs.with(|p| (p.assistant_keys.clone(), p.assistant_holds)));
        let caption = computed(move || s.prefs.with(|p| p.caption_key.clone()));
        let profiles = computed(move || s.prefs.with(|p| p.profiles.clone()));
        let setup_pending = computed(move || s.prefs.with(|p| p.needs_setup));
        let prev_reg_err = stored(Option::<String>::None);
        effect(move || {
            let _ = s.recheck.get();
            let onboarding_open = s.modal.get() == Some(crate::onboarding::DIALOG);
            let dictation_keys = keys.get();
            let (assistant_keys, assistant_holds) = assistants.get();
            let subtitle = caption.get();
            let profile_list = profiles.get();
            if setup_pending.get() || onboarding_open {
                let _ = crate::win_hotkey::set_hotkeys(&[]);
                crate::win_hotkey::clear_subtitle_hotkey();
                let _ = crate::win_hotkey::set_assistant_hotkeys(&[]);
                s.shortcut_reg_errors.set(Default::default());
                return;
            }
            if let Err(e) = validate_hotkeys_with_holds(
                &dictation_keys,
                &assistant_keys,
                &assistant_holds,
                &subtitle,
                &profile_list,
                Os::Windows,
            ) {
                s.message.set(e);
                return;
            }
            let reg_errors = apply_windows_hotkeys(
                &dictation_keys,
                &assistant_keys,
                assistant_holds,
                &subtitle,
                &profile_list,
            );
            if let Some((_, first_err)) = reg_errors.iter().next() {
                s.message.set(first_err.clone());
                prev_reg_err.replace(Some(first_err.clone()));
            } else if let Some(old_err) = prev_reg_err.replace(None)
                && s.message.get_untracked() == old_err
            {
                s.message.set(String::new());
            }
            s.shortcut_reg_errors.set(reg_errors);
        });
    }

    #[cfg(target_os = "macos")]
    {
        if !global {
            return;
        }
        static MAC_HOTKEY_TASK_STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            if MAC_HOTKEY_TASK_STARTED.set(()).is_ok()
                && let Some(mut events) = macos::events()
            {
                spawn(async move {
                    while let Some(event) = events.recv().await {
                        if let macos::TapEvent::CaptureKey { vk, mods } = event {
                            dispatch_mac_capture_key(vk, mods);
                            continue;
                        }
                        if matches!(event, macos::TapEvent::ReleaseMouseCapture) {
                            macos::refresh_tap_after_mouse_release();
                            continue;
                        }
                        if matches!(event, macos::TapEvent::ReleaseFnCapture) {
                            macos::refresh_tap_after_fn_release();
                            continue;
                        }
                        if s.exiting.get() || s.recording_key.get_untracked().is_some() {
                            continue;
                        }
                        if s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
                            && s.busy.get_untracked().is_none()
                        {
                            continue;
                        }
                        match event {
                            macos::TapEvent::CaptureKey { .. }
                            | macos::TapEvent::ReleaseMouseCapture
                            | macos::TapEvent::ReleaseFnCapture => {}
                            macos::TapEvent::DictationCancel => {
                                if s.answer.with(|c| c.stop_voice_from_hotkey(s, true)) {
                                    continue;
                                }
                                if matches!(
                                    s.busy.get_untracked(),
                                    Some((
                                        Page::Dictation | Page::Assistant,
                                        Activity::Preparing | Activity::Mic | Activity::Processing
                                    ))
                                ) {
                                    s.cancel_active();
                                }
                            }
                            macos::TapEvent::DictationToggle { profile_id, target } => {
                                if s.answer.with(|c| c.stop_voice_from_hotkey(s, false)) {
                                    continue;
                                }
                                if s.busy.get_untracked().is_none()
                                    && s.answer.with(|c| c.hotkey_follows_up())
                                {
                                    match s.answer.with(|c| c.prepare_voice_from_hotkey(s)) {
                                        Ok(true) => s.start(Page::Assistant, engine::Source::Live),
                                        Ok(false) => {}
                                        Err(err) => {
                                            let prefs = s.prefs.get_untracked();
                                            crate::indicator::show_notice(&prefs, &err);
                                        }
                                    }
                                    continue;
                                }
                                let target = target.or_else(delivery::Target::foreground);
                                match profile_id {
                                    Some(pid) => delivery::trigger_profile(s, target, pid),
                                    None => delivery::trigger(s, target),
                                }
                            }
                            macos::TapEvent::DictationPressStart { profile_id, target } => {
                                if s.answer.with(|c| c.stop_voice_from_hotkey(s, false)) {
                                    continue;
                                }
                                if let Some((owner, activity)) = s.busy.get_untracked()
                                    && !s.is_dev_smart_test_untracked()
                                {
                                    if activity == Activity::Mic
                                        && (owner == Page::Dictation
                                            || (owner == Page::Assistant
                                                && !s.interpreting.active.get_untracked()))
                                    {
                                        s.stop();
                                    }
                                    continue;
                                }
                                if !s.is_dev_smart_test_untracked()
                                    && s.answer.with(|c| c.hotkey_follows_up())
                                {
                                    match s.answer.with(|c| c.prepare_voice_from_hotkey(s)) {
                                        Ok(true) => s.start(Page::Assistant, engine::Source::Live),
                                        Ok(false) => {}
                                        Err(err) => {
                                            let prefs = s.prefs.get_untracked();
                                            crate::indicator::show_notice(&prefs, &err);
                                        }
                                    }
                                    continue;
                                }
                                let target = target.or_else(delivery::Target::foreground);
                                match profile_id {
                                    Some(pid) => delivery::trigger_profile(s, target, pid),
                                    None => delivery::trigger(s, target),
                                }
                            }
                            macos::TapEvent::DictationPressEnd => {
                                if s.answer.with(|c| c.stop_voice_from_hotkey(s, false)) {
                                    continue;
                                }
                                if let Some((owner, Activity::Mic)) = s.busy.get_untracked()
                                    && (owner == Page::Dictation
                                        || (owner == Page::Assistant
                                            && !s.interpreting.active.get_untracked()))
                                {
                                    s.stop();
                                }
                            }
                            macos::TapEvent::SubtitleToggle => {
                                toggle_live_captions_from_hotkey(s);
                            }
                            macos::TapEvent::AssistantPress {
                                slot,
                                press_hold,
                                target,
                            } => {
                                if press_hold && let Some((owner, activity)) = s.busy.get_untracked() {
                                    if activity == Activity::Mic
                                        && (owner == Page::Dictation
                                            || (owner == Page::Assistant
                                                && !s.interpreting.active.get_untracked()))
                                    {
                                        s.stop();
                                    }
                                    continue;
                                }
                                delivery::trigger_assistant(s, slot, target);
                            }
                            macos::TapEvent::AssistantRelease { slot } => {
                                let matches_slot = match s.output.get_untracked() {
                                    Some((_, origin)) => origin == delivery::Origin::Assistant(slot),
                                    None => s.voice.get() == Some(slot),
                                };
                                if s.busy.get_untracked() == Some((Page::Assistant, Activity::Mic))
                                    && !s.interpreting.active.get_untracked()
                                    && matches_slot
                                {
                                    s.stop();
                                }
                            }
                        }
                    }
                });
            }
            effect(move || {
                macos::set_dictation_active(dictation_esc_active(s));
            });
            cleanup(macos::stop);

        let keys = computed(move || s.prefs.with(|p| p.shortcuts.clone()));
        let assistants =
            computed(move || s.prefs.with(|p| (p.assistant_keys.clone(), p.assistant_holds)));
        let caption = computed(move || s.prefs.with(|p| p.caption_key.clone()));
        let profiles = computed(move || s.prefs.with(|p| p.profiles.clone()));
        let setup_pending = computed(move || s.prefs.with(|p| p.needs_setup));
        let prev_reg_err = stored(Option::<String>::None);
        type MacHotkeySnapshot = (
            Shortcuts,
            [String; 3],
            [bool; 3],
            String,
            Vec<(String, bool, String, bool)>,
        );
        let last_good = stored(Option::<MacHotkeySnapshot>::None);
        let rolled_back_err = stored(Option::<String>::None);
        let rolling_back = stored(false);
        effect(move || {
            let _ = s.recheck.get();
            let onboarding_open = s.modal.get() == Some(crate::onboarding::DIALOG);
            let recording = s.recording_key.get().is_some();
            if recording || onboarding_open || setup_pending.get() {
                let _ = macos::configure(&[], &[], None);
                return;
            }
            let dictation_keys = keys.get();
            let (entries, assistant_holds) = assistants.get();
            let subtitle = caption.get();
            let profile_list = profiles.get();
            let snapshot: MacHotkeySnapshot = (
                dictation_keys.clone(),
                entries.clone(),
                assistant_holds,
                subtitle.clone(),
                profile_list
                    .iter()
                    .map(|p| (p.id.clone(), p.enabled, p.shortcut_key.clone(), p.shortcut_hold))
                    .collect(),
            );
            if let Err(e) = validate_hotkeys_with_holds(
                &dictation_keys,
                &entries,
                &assistant_holds,
                &subtitle,
                &profile_list,
                Os::MacOs,
            ) {
                s.message.set(e);
                return;
            }

            let mut tap_dictation = Vec::new();
            let mut tap_assistants = Vec::new();
            let mut tap_subtitle = None;

            if !subtitle.trim().is_empty()
                && let Ok(parsed) = parse_shortcut(&subtitle, Os::MacOs)
            {
                tap_subtitle = Some((parsed.vk, parsed.mods));
            }

            for (i, key) in entries
                .iter()
                .enumerate()
                .filter(|(_, v)| !v.trim().is_empty())
            {
                let Ok(parsed) = parse_shortcut(key, Os::MacOs) else {
                    continue;
                };
                tap_assistants.push(macos::TapAssistantBinding {
                    slot: i,
                    vk: parsed.vk,
                    mods: parsed.mods,
                    press_hold_mode: assistant_holds[i],
                });
            }

            for entry in &dictation_keys.0 {
                if entry.key.trim().is_empty() {
                    continue;
                }
                let Ok(parsed) = parse_shortcut(&entry.key, Os::MacOs) else {
                    continue;
                };
                tap_dictation.push(macos::TapDictationBinding {
                    vk: parsed.vk,
                    mods: parsed.mods,
                    profile_id: None,
                    press_hold_mode: entry.hold,
                });
            }

            for prof in profile_list
                .iter()
                .filter(|p| p.enabled && !p.shortcut_key.trim().is_empty())
            {
                let Ok(parsed) = parse_shortcut(&prof.shortcut_key, Os::MacOs) else {
                    continue;
                };
                tap_dictation.push(macos::TapDictationBinding {
                    vk: parsed.vk,
                    mods: parsed.mods,
                    profile_id: Some(prof.id.clone()),
                    press_hold_mode: prof.shortcut_hold,
                });
            }

            let was_rolling_back = rolling_back.replace(false);
            let reg_errors = macos::configure(&tap_dictation, &tap_assistants, tap_subtitle);
            if let Some((_, first_err)) = reg_errors.iter().next() {
                // 新绑定的热键被系统或其他应用占用时原子回滚到上一份可用热键，避免旧绑定失效且新失效配置落盘。
                if !was_rolling_back
                    && let Some(prev) = last_good.get()
                    && prev != snapshot
                {
                    rolling_back.replace(true);
                    rolled_back_err.replace(Some(first_err.clone()));
                    s.message.set(first_err.clone());
                    s.shortcut_conflict.set(Some(first_err.clone()));
                    s.prefs.update(|p| {
                        p.shortcuts = prev.0.clone();
                        p.assistant_keys = prev.1.clone();
                        p.assistant_holds = prev.2;
                        p.caption_key = prev.3.clone();
                        for prof in &mut p.profiles {
                            if let Some((_, enabled, key, hold)) =
                                prev.4.iter().find(|(pid, ..)| pid == &prof.id)
                            {
                                prof.enabled = *enabled;
                                prof.shortcut_key = key.clone();
                                prof.shortcut_hold = *hold;
                            } else {
                                // 新增方案绑定冲突时清空其快捷键，保留方案条目本身且不触发二次回滚死循环。
                                prof.shortcut_key.clear();
                            }
                        }
                    });
                    return;
                }
                s.message.set(first_err.clone());
                prev_reg_err.replace(Some(first_err.clone()));
                s.shortcut_reg_errors.set(reg_errors);
            } else {
                last_good.replace(Some(snapshot));
                if let Some(rb_err) = rolled_back_err.replace(None) {
                    prev_reg_err.replace(Some(rb_err));
                } else if let Some(old_err) = prev_reg_err.replace(None)
                    && s.message.get_untracked() == old_err
                {
                    s.message.set(String::new());
                }
                s.shortcut_reg_errors.set(reg_errors);
            }
        });
    }
}

pub fn assistant_label(s: Studio, index: usize) -> Option<String> {
    s.prefs.with(|p| {
        p.assistant_keys
            .get(index)
            .filter(|v| !v.trim().is_empty())
            .map(|v| label(v))
    })
}

pub fn caption_row(s: Studio) -> View {
    row("快捷键", recorder(s, CAPTION_KEY, false)).tooltip(tip("按一下开始实时字幕，再按一下结束。"))
}

fn trigger_mode_dropdown(
    _s: Studio,
    read_hold: Box<dyn Fn() -> bool>,
    set_hold: Box<dyn Fn(bool)>,
    disable_hold: Box<dyn Fn() -> bool>,
) -> View {
    let t = theme();
    let open = signal(false);
    let place_up = signal(false);
    let cursor = signal(None::<usize>);
    let anchor = element_ref();
    let read_cur = std::rc::Rc::new(read_hold);
    let read_menu = read_cur.clone();
    let read_toggle = read_cur.clone();
    let write_fn = std::rc::Rc::new(set_hold);
    let disable_hold_rc = std::rc::Rc::new(disable_hold);
    let close = move || {
        open.set(false);
        cursor.set(None);
    };
    let toggle = {
        let read_toggle = read_toggle.clone();
        move || {
            if open.get_untracked() {
                close();
                return;
            }
            cursor.set(Some(usize::from(read_toggle())));
            open.set(true);
            spawn(async move {
                if let (Some(rect), Some(win)) = (
                    anchor.measure().await,
                    nsh_core::element::desktop::window_state(),
                ) {
                    let below = (win.bounds.size.height.0
                        - (rect.page.y.0 + rect.frame.size.height.0)
                        - 16.)
                        .max(0.);
                    let above = (rect.page.y.0 - 16.).max(0.);
                    place_up.try_set(below < 140. && above > below);
                }
            });
        }
    };
    let toggle_key = toggle.clone();
    view()
        .child(
            action("触发方式", toggle)
                .element_ref(&anchor)
                .role(AccessibilityRole::Combobox)
                .accessibility_state(move || AccessibilityState {
                    expanded: Some(open.get()),
                    has_popup: true,
                    ..Default::default()
                })
                .on_key_down(move |e: &KeyEvent| {
                    if matches!(e.key.as_ref(), "ArrowDown" | "ArrowUp") && !open.get_untracked() {
                        toggle_key();
                    }
                })
                .h(px(28.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(6.))
                .hover(move |v| v.bg(t.hover_bg()))
                .child(dynamic(move || {
                    line(if read_cur() { "按住" } else { "按一下" }, 13., t.fg)
                }))
                .child(
                    view()
                        .transition_transform()
                        .duration(duration(FAST))
                        .rotate(move || deg(if open.get() { 180. } else { 0. }))
                        .child(glyph(DOWN, t.muted, 14.)),
                ),
        )
        .child(dynamic(move || {
            if !open.get() || outgoing() {
                return view().h(px(0.)).into_element();
            }
            let cur_hold = read_menu();
            let hold_disabled = disable_hold_rc();
            let w1 = write_fn.clone();
            let w2 = write_fn.clone();
            let w_enter = write_fn.clone();
            for key in ["down", "up"] {
                on_key_with(
                    key,
                    KeyOptions {
                        when: nsh_core::keymap::When::NotEditing,
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| {
                        if !open.get_untracked() {
                            return;
                        }
                        if hold_disabled {
                            cursor.set(Some(0));
                        } else {
                            cursor.update(|c| *c = Some(usize::from(*c != Some(1))));
                        }
                    },
                );
            }
            on_key_with(
                "enter",
                KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    if !open.get_untracked() {
                        return;
                    }
                    let idx = cursor.get_untracked().unwrap_or(0);
                    let hold_val = idx == 1;
                    if !(hold_val && hold_disabled) {
                        w_enter(hold_val);
                        close();
                        anchor.focus();
                    }
                },
            );
            let up = place_up.get();
            overlay()
                .anchor(&anchor)
                .align(nsh_core::overlay::Align::Start)
                .placement(if up {
                    nsh_core::overlay::Placement::Top
                } else {
                    nsh_core::overlay::Placement::Bottom
                })
                .offset(px(4.))
                .margin(px(8.))
                .w(px(108.))
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus();
                })
                .child(
                    view()
                        .role(AccessibilityRole::Listbox)
                        .label(crate::i18n::t("触发方式").into_owned())
                        .p(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .bg(t.overlay_bg())
                        .when(t.glass, |v| v.backdrop_blur(px(12.)))
                        .shadow(menu_shadow())
                        .children([(false, "按一下"), (true, "按住")].into_iter().enumerate().map(|(idx, (hold_val, lbl))| {
                            let active = cur_hold == hold_val;
                            let disabled = hold_val && hold_disabled;
                            let wf = if hold_val { w2.clone() } else { w1.clone() };
                            action(lbl, move || {
                                if disabled {
                                    return;
                                }
                                wf(hold_val);
                                close();
                                anchor.focus();
                            })
                            .role(AccessibilityRole::Option)
                            .accessibility_state(AccessibilityState {
                                selected: active,
                                disabled,
                                ..Default::default()
                            })
                            .disabled(move || disabled)
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(5.))
                            .justify_between()
                            .when(disabled, |v| v.opacity(0.45))
                            .when(active && !disabled, |v| {
                                v.bg(rgb(accent())).hover(|v| v.bg(rgb(accent())))
                            })
                            .when(!active && !disabled, |v| {
                                v.bg(move || {
                                    if cursor.get() == Some(idx) {
                                        t.hover_bg()
                                    } else {
                                        rgba(0)
                                    }
                                })
                                .hover(move |v| v.bg(t.hover_bg()))
                            })
                            .child(line(
                                lbl,
                                13.,
                                if active && !disabled { on_accent() } else { t.fg },
                            ))
                        })),
                )
                .into_element()
        }))
}

pub fn assistant_row(s: Studio, index: usize, title: &str) -> View {
    row(
        title,
        view()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(when(
                move || {
                    !s.preview
                        && s.prefs.with(|p| !p.assistant_keys[index].trim().is_empty())
                },
                move || {
                    trigger_mode_dropdown(
                        s,
                        Box::new(move || s.prefs.with(|p| p.assistant_holds[index])),
                        Box::new(move |hold| {
                            let raw = s.prefs.with_untracked(|p| p.assistant_keys[index].clone());
                            match validate_assistant_hold(&raw, hold, host_os()) {
                                Ok(()) => {
                                    s.message.set(String::new());
                                    s.prefs.update(|p| p.assistant_holds[index] = hold);
                                }
                                Err(err) => s.shortcut_conflict.set(Some(err)),
                            }
                        }),
                        Box::new(move || {
                            cfg!(target_os = "macos")
                                && s.prefs
                                    .with(|p| is_capslock_shortcut(&p.assistant_keys[index]))
                        }),
                    )
                },
            ))
            .child(recorder(s, Shortcuts::LIMIT + index, false)),
    )
}

pub fn assistant_guide_recorder(
    s: Studio,
    index: usize,
    guide_presets: &'static [&'static str],
) -> View {
    recorder_inner(s, Shortcuts::LIMIT + index, true, Some(guide_presets), None)
}

pub fn guide_key(key: &str) -> String {
    if key.trim().is_empty() {
        "未设置".into()
    } else {
        label(key)
    }
}

fn presets() -> [String; 3] {
    if host_os() == Os::MacOs {
        ["fn".into(), "alt+space".into(), "capslock".into()]
    } else {
        ["capslock".into(), "alt+space".into(), "ctrl+space".into()]
    }
}

pub fn guide(s: Studio, pending_caps: Signal<bool>) -> View {
    let t = theme();
    let selected = computed(move || s.prefs.with(|p| p.shortcuts.0[0].key.clone()));
    let prev_key = stored(selected.get_untracked());
    effect(move || {
        let cur = selected.get();
        if cur != prev_key.get() {
            prev_key.replace(cur);
            pending_caps.set(false);
        }
    });
    #[cfg(target_os = "macos")]
    effect(move || {
        let _ = (s.recheck.get(), s.foreground.get(), lifecycle());
        if pending_caps.get() && crate::onboarding::mac_perm::input_monitoring_granted() {
            pending_caps.set(false);
            set_binding(s, 0, |b| {
                b.key = "capslock".into();
                b.hold = false;
            });
        }
    });
    view()
        .py(px(16.))
        .gap(px(14.))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(12.))
                .items_center()
                .justify_between()
                .child(line("选择或自定义按键", 13., t.fg).font_weight(FontWeight::MEDIUM))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.))
                        .items_center()
                        .max_w(relative(1.))
                        .children(presets().map(move |key| {
                            let caption = label(&key);
                            let name = caption.clone();
                            let is_caps = is_capslock_shortcut(&key);
                            let selected = computed(move || {
                                if s.recording_key.get().is_some() {
                                    return false;
                                }
                                if pending_caps.get() {
                                    is_caps
                                } else {
                                    label(&selected.get()) == name
                                }
                            });
                            action(&caption, move || {
                                s.recording_key.set(None);
                                if cfg!(target_os = "macos")
                                    && is_caps
                                    && !crate::onboarding::mac_perm::input_monitoring_granted()
                                {
                                    pending_caps.set(true);
                                    return;
                                }
                                pending_caps.set(false);
                                set_binding(s, 0, |b| {
                                    b.key = key.clone();
                                    if host_os() == Os::MacOs && is_caps {
                                        b.hold = false;
                                    }
                                });
                            })
                            .accessibility_state(move || AccessibilityState {
                                pressed: Some(if selected.get() {
                                    nsh_core::Checked::True
                                } else {
                                    nsh_core::Checked::False
                                }),
                                ..Default::default()
                            })
                            .h(px(28.))
                            .rounded(px(5.))
                            .px(px(12.))
                            .border_1()
                            .border_color(move || {
                                rgb(if selected.get() { t.control.bg } else { t.edge })
                            })
                            .bg(move || {
                                if selected.get() {
                                    rgb(t.control.bg)
                                } else {
                                    t.surface_bg()
                                }
                            })
                            .hover(move |v| v.border_color(rgb(t.accent)))
                            .child(
                                text(crate::i18n::t(&caption).into_owned())
                                    .font_family(FONT)
                                    .text_size(px(12.))
                                    .text_color(move || {
                                        rgb(if selected.get() {
                                            t.control.fg
                                        } else {
                                            t.muted
                                        })
                                    }),
                            )
                        }))
                        .child(recorder_inner(s, 0, true, None, Some(pending_caps)).flex_none()),
                ),
        )
        .child(when(
            move || {
                let _ = (s.recheck.get(), s.foreground.get(), lifecycle());
                cfg!(target_os = "macos")
                    && (pending_caps.get() || is_capslock_shortcut(&selected.get()))
                    && !crate::onboarding::mac_perm::input_monitoring_granted()
            },
            move || {
                crate::onboarding::permission_callout(
                    true,
                    "使用 Caps Lock 需要「输入监控」权限",
                    "macOS 需要授予输入监控权限后才能监听 Caps Lock 键。授权后自动生效。",
                    "打开系统设置",
                    move || {
                        crate::onboarding::mac_perm::spawn_grant_permission(
                            s,
                            crate::onboarding::mac_perm::MacPermKind::InputMonitoring,
                        );
                    },
                )
            },
        ))
        .child(
            view()
                .border_t_1()
                .border_color(rgb(t.line))
                .pt(px(14.))
                .flex_row()
                .items_center()
                .justify_between()
                .child(line("触发方式", 13., t.fg).font_weight(FontWeight::MEDIUM))
                .child(mode_with_pending(s, 0, true, Some(pending_caps))),
        )
}

fn recorder(s: Studio, i: usize, guide: bool) -> View {
    recorder_inner(s, i, guide, None, None)
}

fn recorder_inner(
    s: Studio,
    i: usize,
    guide: bool,
    assistant_presets: Option<&'static [&'static str]>,
    pending_caps: Option<Signal<bool>>,
) -> View {
    let t = theme();
    let anchor = element_ref();
    let active = computed(move || s.recording_key.get() == Some(i));
    let preview = signal(String::new());
    #[cfg(any(windows, target_os = "macos"))]
    let capture_token = stored(0u64);
    let cancel = move || {
        #[cfg(windows)]
        {
            let token = capture_token.replace(0);
            end_win_capture(token);
        }
        #[cfg(target_os = "macos")]
        {
            let token = capture_token.replace(0);
            end_mac_capture(token);
        }
        if s.recording_key.get_untracked() == Some(i) {
            s.recording_key.set(None);
        }
        preview.set(String::new());
    };
    cleanup(move || {
        #[cfg(windows)]
        {
            let token = capture_token.replace(0);
            end_win_capture(token);
        }
        #[cfg(target_os = "macos")]
        {
            let token = capture_token.replace(0);
            end_mac_capture(token);
        }
        if s.recording_key.try_get() == Some(Some(i)) {
            s.recording_key.set(None);
        }
    });
    let save = move |key: String| {
        if i >= Shortcuts::LIMIT {
            let (mut keys, mut holds, mut caption) = s.prefs.with_untracked(|p| {
                (
                    p.assistant_keys.clone(),
                    p.assistant_holds,
                    p.caption_key.clone(),
                )
            });
            if i == CAPTION_KEY {
                caption = key;
            } else {
                let slot = i - Shortcuts::LIMIT;
                keys[slot] = key;
                // 引导第 7 步固定按一下模式；macOS 助手按键改录为 Caps Lock 时亦自动切回「按一下」。
                if assistant_presets.is_some()
                    || (host_os() == Os::MacOs
                        && holds[slot]
                        && is_capslock_shortcut(&keys[slot]))
                {
                    holds[slot] = false;
                }
            }
            match s.prefs.with_untracked(|p| {
                validate_hotkeys_with_holds(
                    &p.shortcuts,
                    &keys,
                    &holds,
                    &caption,
                    &p.profiles,
                    host_os(),
                )
            }) {
                Err(e) => {
                    s.shortcut_conflict.set(Some(e));
                    cancel();
                }
                Ok(()) => {
                    s.prefs.update(|p| {
                        p.assistant_keys = keys;
                        p.assistant_holds = holds;
                        p.caption_key = caption;
                    });
                    s.message.set(String::new());
                    cancel();
                }
            }
        } else if i > 0 && key.is_empty() {
            s.prefs.update(|p| {
                if i < p.shortcuts.0.len() {
                    p.shortcuts.0.remove(i);
                }
            });
            s.message.set(String::new());
            cancel();
        } else {
            if i == 0
                && let Some(pc) = pending_caps
            {
                if cfg!(target_os = "macos")
                    && is_capslock_shortcut(&key)
                    && !crate::onboarding::mac_perm::input_monitoring_granted()
                {
                    pc.set(true);
                    cancel();
                    return;
                }
                pc.set(false);
            }
            let _ = set_binding(s, i, |b| {
                #[cfg(target_os = "macos")]
                if is_capslock_shortcut(&key) {
                    b.hold = false;
                }
                b.key = key;
            });
            cancel();
        }
    };
    effect(move || {
        if !active.get() {
            #[cfg(windows)]
            {
                let token = capture_token.replace(0);
                end_win_capture(token);
            }
            #[cfg(target_os = "macos")]
            {
                let token = capture_token.replace(0);
                end_mac_capture(token);
            }
            preview.set(String::new());
        } else if !s.preview && desk::window_state().is_some_and(|w| !w.focused) {
            cancel();
        }
    });
    let down = move |e: &KeyEvent| {
        if e.repeat || e.modifiers.alt_graph {
            return;
        }
        let key = e.key.as_ref();
        if !active.get_untracked() {
            if matches!(key, "Delete" | "Backspace") && e.modifiers == Default::default() {
                save(String::new());
            }
            return;
        }
        #[cfg(windows)]
        if !s.preview {
            return;
        }
        if key == "Escape" {
            cancel();
            return;
        }
        let m = e.modifiers;
        let mut parts = Vec::<String>::new();
        for (held, name) in [
            (m.ctrl, "ctrl"),
            (m.alt, "alt"),
            (m.shift, "shift"),
            (m.cmd, "cmd"),
        ] {
            if held {
                parts.push(name.into());
            }
        }
        if matches!(key, "Control" | "Meta" | "Shift" | "Alt") {
            preview.set(format_modifier_preview(&parts, host_os()));
            return;
        }
        parts.push(normalize_recorded_dom_key(key, e.code.as_ref()));
        save(parts.join("+").to_ascii_lowercase());
    };
    let up = move |e: &KeyEvent| {
        if !active.get_untracked() {
            return;
        }
        let m = e.modifiers;
        let mut parts = Vec::<String>::new();
        for (held, name) in [
            (m.ctrl, "ctrl"),
            (m.alt, "alt"),
            (m.shift, "shift"),
            (m.cmd, "cmd"),
        ] {
            if held {
                parts.push(name.into());
            }
        }
        preview.set(if parts.is_empty() {
            String::new()
        } else {
            format_modifier_preview(&parts, host_os())
        });
    };
    let custom_active = move || -> bool {
        if let Some(ap) = assistant_presets {
            let slot = i.saturating_sub(Shortcuts::LIMIT);
            s.prefs.with(|p| {
                let k = p.assistant_keys.get(slot).map(String::as_str).unwrap_or("");
                !k.trim().is_empty() && !ap.iter().any(|pk| k.eq_ignore_ascii_case(pk))
            })
        } else if guide {
            if pending_caps.is_some_and(|pc| pc.get()) {
                return false;
            }
            s.prefs.with(|p| {
                let key = &p.shortcuts.0[0].key;
                !key.is_empty() && !presets().iter().any(|k| label(k) == label(key))
            })
        } else {
            false
        }
    };
    view()
        .flex_row()
        .items_center()
        .max_w(relative(if !guide && i == 0 { 0.68 } else { 1. }))
        .min_w(px(0.))
        .child(
            action("录制快捷键", move || {
                if active.get_untracked() {
                    cancel();
                    return;
                }
                anchor.focus();
                s.recording_key.set(Some(i));
                #[cfg(windows)]
                {
                    let token = begin_win_capture(
                        s.preview,
                        move |txt| preview.set(txt),
                        save,
                        cancel,
                    );
                    capture_token.replace(token);
                }
                #[cfg(target_os = "macos")]
                {
                    let token = begin_mac_capture(s.preview, save);
                    capture_token.replace(token);
                }
            })
            .element_ref(&anchor)
            .on_key_down(down)
            .on_key_up(up)
            .on_blur(cancel)
            .when(guide, |v| {
                v.accessibility_state(move || AccessibilityState {
                    pressed: Some(if active.get() || custom_active() {
                        nsh_core::Checked::True
                    } else {
                        nsh_core::Checked::False
                    }),
                    ..Default::default()
                })
                .h(px(28.))
                .rounded(px(5.))
                .bg(move || {
                    if active.get() || custom_active() {
                        rgb(t.soft)
                    } else {
                        t.surface_bg()
                    }
                })
            })
            .min_w(px(0.))
            .border_1()
            .border_color(move || -> AdaptiveColor {
                if active.get() || (guide && custom_active()) {
                    rgb(t.accent).into()
                } else if guide {
                    rgb(t.edge).into()
                } else {
                    rgba(0).into()
                }
            })
            .child(
                text(move || {
                    if active.get() {
                        let v = preview.get();
                        if v.is_empty() {
                            crate::i18n::t("请按下按键…").into_owned()
                        } else {
                            v
                        }
                    } else if let Some(ap) = assistant_presets {
                        let slot = i.saturating_sub(Shortcuts::LIMIT);
                        s.prefs.with(|p| {
                            let key = p.assistant_keys.get(slot).map(String::as_str).unwrap_or("");
                            if key.trim().is_empty()
                                || ap.iter().any(|pk| key.eq_ignore_ascii_case(pk))
                            {
                                crate::i18n::t("录制自定义").into_owned()
                            } else {
                                crate::i18n::t(&label(key)).into_owned()
                            }
                        })
                    } else if guide {
                        if pending_caps.is_some_and(|pc| pc.get()) {
                            crate::i18n::t("自定义录制").into_owned()
                        } else {
                            s.prefs.with(|p| {
                                let key = &p.shortcuts.0[0].key;
                                if key.is_empty() || presets().iter().any(|k| label(k) == label(key)) {
                                    crate::i18n::t("自定义录制").into_owned()
                                } else {
                                    let re = crate::i18n::t("重录");
                                    if crate::i18n::current() == crate::i18n::Locale::En {
                                        format!("{} ({re})", label(key))
                                    } else {
                                        format!("{}（{re}）", label(key))
                                    }
                                }
                            })
                        }
                    } else if i == CAPTION_KEY {
                        s.prefs.with(|p| {
                            if p.caption_key.trim().is_empty() {
                                crate::i18n::t("点击设置").into_owned()
                            } else {
                                crate::i18n::t(&label(&p.caption_key)).into_owned()
                            }
                        })
                    } else if i >= Shortcuts::LIMIT {
                        assistant_label(s, i - Shortcuts::LIMIT)
                            .map(|v| crate::i18n::t(&v).into_owned())
                            .unwrap_or_else(|| crate::i18n::t("点击设置").into_owned())
                    } else {
                        s.prefs.with(|p| {
                            p.shortcuts
                                .0
                                .get(i)
                                .map_or(String::new(), |b| crate::i18n::t(&label(&b.key)).into_owned())
                        })
                    }
                })
                .font_family(FONT)
                .text_size(px(if assistant_presets.is_some() { 12. } else { 13. }))
                .min_w(px(0.))
                .truncate()
                .text_color(move || -> AdaptiveColor {
                    if active.get() || (guide && custom_active()) {
                        rgb(t.accent).into()
                    } else if assistant_presets.is_some() {
                        rgb(t.muted).into()
                    } else {
                        rgb(t.fg).into()
                    }
                }),
            ),
        )
        .child(when(
            move || active.get(),
            move || tool("取消录制", CLOSE, cancel).w(px(24.)),
        ))
        .child(when(
            move || {
                !guide
                    && !active.get()
                    && if i == CAPTION_KEY {
                        s.prefs.with(|p| !p.caption_key.trim().is_empty())
                    } else if i >= Shortcuts::LIMIT {
                        assistant_label(s, i - Shortcuts::LIMIT).is_some()
                    } else {
                        s.prefs.with(|p| {
                            p.shortcuts
                                .0
                                .get(i)
                                .is_some_and(|b| !b.key.trim().is_empty())
                        })
                    }
            },
            move || tool("清除快捷键", CLOSE, move || save(String::new())).w(px(24.)),
        ))
}

fn mode(s: Studio, i: usize, guide: bool) -> View {
    mode_with_pending(s, i, guide, None)
}

fn mode_with_pending(
    s: Studio,
    i: usize,
    guide: bool,
    pending_caps: Option<Signal<bool>>,
) -> View {
    let labels = ["按一下", if guide { "按住说话" } else { "按住" }];
    let mac_caps = computed(move || {
        cfg!(target_os = "macos")
            && (pending_caps.is_some_and(|pc| pc.get())
                || s.prefs.with(|p| {
                    p.shortcuts
                        .0
                        .get(i)
                        .is_some_and(|b| is_capslock_shortcut(&b.key))
                }))
    });
    segments_with(
        &labels,
        move || {
            if pending_caps.is_some_and(|pc| pc.get()) {
                0
            } else {
                s.prefs
                    .with(|p| usize::from(p.shortcuts.0.get(i).is_some_and(|b| b.hold)))
            }
        },
        move |idx| {
            set_binding(s, i, |b| b.hold = idx == 1);
        },
        move |idx| idx == 1 && mac_caps.get(),
        move |idx| {
            (idx == 1 && mac_caps.get()).then(|| "macOS 上 CapsLock 仅支持按一下开关模式".into())
        },
    )
    .label(crate::i18n::t("触发方式").into_owned())
    .w(px(if guide { 146. } else { 130. }))
}

pub fn rows(s: Studio) -> View {
    let count = computed(move || s.prefs.with(|p| p.shortcuts.0.len()));
    view()
        .child(row("快捷键", recorder(s, 0, false)))
        .child(row("触发方式", mode(s, 0, false)))
        .child(when(
            move || {
                cfg!(target_os = "macos")
                    && s.prefs
                        .with(|p| p.shortcuts.0.first().is_some_and(|b| is_capslock_shortcut(&b.key)))
            },
            move || {
                line("Caps Lock 在 macOS 上仅支持按一下开关。", 12., theme().muted)
                    .pb(px(6.))
            },
        ))
        .child(
            row(
                "备用快捷键",
                secondary("＋  添加备用快捷键", move || {
                    reveal();
                    s.prefs.update(|p| {
                        let hold = p.shortcuts.0[0].hold;
                        p.shortcuts.0.push(Binding {
                            key: String::new(),
                            hold,
                        })
                    })
                })
                .disabled(move || count.get() >= Shortcuts::LIMIT),
            )
            .tooltip(tip("可添加多个备用快捷键，任一快捷键都能独立启动或停止语音输入。")),
        )
        .child(dynamic(move || {
            view().children((1..count.get()).map(move |i| {
                view()
                    .flex_row()
                    .items_center()
                    .min_h(px(42.))
                    .pl(px(14.))
                    .gap(px(8.))
                    .child(line(format!("备用 {i}"), 12., theme().muted))
                    .child(trigger_mode_dropdown(
                        s,
                        Box::new(move || {
                            s.prefs
                                .with(|p| p.shortcuts.0.get(i).is_some_and(|b| b.hold))
                        }),
                        Box::new(move |hold| {
                            let _ = set_binding(s, i, |b| b.hold = hold);
                        }),
                        Box::new(move || {
                            cfg!(target_os = "macos")
                                && s.prefs.with(|p| {
                                    p.shortcuts
                                        .0
                                        .get(i)
                                        .is_some_and(|b| is_capslock_shortcut(&b.key))
                                })
                        }),
                    ))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .items_end()
                            .child(recorder(s, i, false)),
                    )
                    .child(danger_icon_button(
                        "删除备用快捷键",
                        "M3 6H21M9 6V3H15V6M5 6L6 21H18L19 6M10 10V17M14 10V17",
                        14.,
                        move || {
                            s.recording_key.set(None);
                            reveal();
                            s.prefs.update(|p| {
                                if i < p.shortcuts.0.len() {
                                    p.shortcuts.0.remove(i);
                                }
                            });
                        },
                    ))
            }))
        }))
}

pub fn overview(s: Studio) -> View {
    let t = theme();
    let count = computed(move || s.prefs.with(|p| p.shortcuts.0.len()));
    let profiles = computed(move || {
        s.prefs.with(|p| {
            p.profiles
                .iter()
                .enumerate()
                .filter(|(_, prof)| !prof.shortcut_key.trim().is_empty())
                .map(|(idx, prof)| {
                    let title = if prof.name.trim().is_empty() {
                        format!("听写方案 {}", idx + 1)
                    } else {
                        prof.name.clone()
                    };
                    (prof.id.clone(), idx, title)
                })
                .collect::<Vec<_>>()
        })
    });
    let toggle_badge = move |has_key: bool| {
        if has_key {
            line("按一下", 12., t.subtle).flex_none().into_element()
        } else {
            view().into_element()
        }
    };
    let mode_select = move |read_hold: Box<dyn Fn() -> bool>,
                            set_hold: Box<dyn Fn(bool)>,
                            disable_hold: Box<dyn Fn() -> bool>| {
        trigger_mode_dropdown(s, read_hold, set_hold, disable_hold)
    };
    let reg_error_for = move |raw_key: String| -> Option<String> {
        let canon = parse_shortcut(&raw_key, host_os())
            .ok()
            .and_then(|p| p.canonical(host_os()))?;
        s.shortcut_reg_errors.with(|m| m.get(&canon).cloned())
    };
    let error_line = move |raw_key: Box<dyn Fn() -> String>| {
        dynamic(move || {
            let key = raw_key();
            if let Some(err) = reg_error_for(key) {
                line(format!("未生效：{err}"), 11.5, t.err)
                    .pb(px(4.))
                    .into_element()
            } else {
                view().into_element()
            }
        })
    };
    view()
        .child(group("语音输入"))
        .child(
            line(
                if cfg!(target_os = "macos") {
                    "支持修饰键组合与常用功能键；Caps Lock 在 macOS 上仅支持按一下开关。"
                } else {
                    "支持单键（如 Caps Lock、右 Alt、F1-F12）与修饰键组合，可分别设置按一下或按住说话。"
                },
                12.,
                t.subtle,
            )
            .pb(px(6.)),
        )
        .child(row(
            "主快捷键",
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(when(
                    move || s.prefs.with(|p| !p.shortcuts.0[0].key.trim().is_empty()),
                    move || {
                        mode_select(
                            Box::new(move || s.prefs.with(|p| p.shortcuts.0[0].hold)),
                            Box::new(move |hold| {
                                let _ = set_binding(s, 0, |b| b.hold = hold);
                            }),
                            Box::new(move || {
                                cfg!(target_os = "macos")
                                    && s.prefs.with(|p| is_capslock_shortcut(&p.shortcuts.0[0].key))
                            }),
                        )
                    },
                ))
                .child(recorder(s, 0, false)),
        ))
        .child(error_line(Box::new(move || {
            s.prefs.with(|p| p.shortcuts.0[0].key.clone())
        })))
        .child(dynamic(move || {
            view().children((1..count.get()).map(move |i| {
                view()
                    .child(row(
                        &format!("备用快捷键 {i}"),
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(when(
                                move || {
                                    s.prefs.with(|p| {
                                        p.shortcuts
                                            .0
                                            .get(i)
                                            .is_some_and(|b| !b.key.trim().is_empty())
                                    })
                                },
                                move || {
                                    mode_select(
                                        Box::new(move || {
                                            s.prefs.with(|p| {
                                                p.shortcuts.0.get(i).is_some_and(|b| b.hold)
                                            })
                                        }),
                                        Box::new(move |hold| {
                                            let _ = set_binding(s, i, |b| b.hold = hold);
                                        }),
                                        Box::new(move || {
                                            cfg!(target_os = "macos")
                                                && s.prefs.with(|p| {
                                                    p.shortcuts.0.get(i).is_some_and(|b| {
                                                        is_capslock_shortcut(&b.key)
                                                    })
                                                })
                                        }),
                                    )
                                },
                            ))
                            .child(recorder(s, i, false)),
                    ))
                    .child(error_line(Box::new(move || {
                        s.prefs.with(|p| {
                            p.shortcuts
                                .0
                                .get(i)
                                .map(|b| b.key.clone())
                                .unwrap_or_default()
                        })
                    })))
            }))
        }))
        .child(dynamic(move || {
            view().children(profiles.get().into_iter().map(move |(pid, idx, title)| {
                let id_for_read = stored(pid.clone());
                let id_for_mode = stored(pid.clone());
                let id_for_err = stored(pid.clone());
                let id_for_save = stored(pid);
                view()
                    .child(row(
                    &title,
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(mode_select(
                            Box::new(move || {
                                s.prefs.with(|p| {
                                    p.profiles
                                        .iter()
                                        .find(|v| v.id == id_for_mode.get())
                                        .is_some_and(|v| v.shortcut_hold)
                                })
                            }),
                            Box::new(move |hold| {
                                let target = id_for_mode.get();
                                let mut next = s.prefs.get_untracked();
                                if let Some(prof) =
                                    next.profiles.iter_mut().find(|v| v.id == target)
                                {
                                    prof.shortcut_hold = hold;
                                }
                                match validate_hotkeys_with_holds(
                                    &next.shortcuts,
                                    &next.assistant_keys,
                                    &next.assistant_holds,
                                    &next.caption_key,
                                    &next.profiles,
                                    host_os(),
                                ) {
                                    Ok(()) => {
                                        s.message.set(String::new());
                                        s.prefs.set(next);
                                    }
                                    Err(err) => s.shortcut_conflict.set(Some(err)),
                                }
                            }),
                            Box::new(move || {
                                cfg!(target_os = "macos")
                                    && s.prefs.with(|p| {
                                        p.profiles
                                            .iter()
                                            .find(|v| v.id == id_for_mode.get())
                                            .is_some_and(|v| is_capslock_shortcut(&v.shortcut_key))
                                    })
                            }),
                        ))
                        .child(profile_recorder(
                            s,
                            1000 + idx,
                            move || {
                                s.prefs.with(|p| {
                                    p.profiles
                                        .iter()
                                        .find(|v| v.id == id_for_read.get())
                                        .map(|v| v.shortcut_key.clone())
                                        .unwrap_or_default()
                                })
                            },
                            move || {
                                let target_id = id_for_read.get();
                                s.prefs.with(|p| {
                                    let has_own = p
                                        .profiles
                                        .iter()
                                        .find(|v| v.id == target_id)
                                        .is_some_and(|v| v.has_shortcut());
                                    let bound = p
                                        .profiles
                                        .iter()
                                        .filter(|v| v.has_shortcut())
                                        .count();
                                    !has_own
                                        && bound
                                            >= crate::application::MAX_DICTATION_SHORTCUT_PROFILES
                                })
                            },
                            move |key| {
                                let target = id_for_save.get();
                                if let Err(err) =
                                    s.prefs.with_untracked(|p| validate_profile_key(p, &target, &key))
                                {
                                    s.shortcut_conflict.set(Some(err));
                                    return;
                                }
                                s.message.set(String::new());
                                s.prefs.update(|p| {
                                    if let Some(prof) =
                                        p.profiles.iter_mut().find(|v| v.id == target)
                                    {
                                        #[cfg(target_os = "macos")]
                                        if is_capslock_shortcut(&key) {
                                            prof.shortcut_hold = false;
                                        }
                                        prof.shortcut_key = key;
                                        if prof.shortcut_key.trim().is_empty()
                                            && !prof.has_matchers()
                                        {
                                            prof.enabled = false;
                                        }
                                    }
                                });
                            },
                        )),
                    ))
                    .child(error_line(Box::new(move || {
                        s.prefs.with(|p| {
                            p.profiles
                                .iter()
                                .find(|v| v.id == id_for_err.get())
                                .map(|v| v.shortcut_key.clone())
                                .unwrap_or_default()
                        })
                    })))
            }))
        }))
        .child(group("助手"))
        .children((0..3).map(move |i| {
            let title = crate::panels::tabs(Page::Assistant)[i];
            view()
                .child(row(
                    title,
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(when(
                            move || s.prefs.with(|p| !p.assistant_keys[i].trim().is_empty()),
                            move || {
                                mode_select(
                                    Box::new(move || s.prefs.with(|p| p.assistant_holds[i])),
                                    Box::new(move |hold| {
                                        let raw = s.prefs.with_untracked(|p| p.assistant_keys[i].clone());
                                        match validate_assistant_hold(&raw, hold, host_os()) {
                                            Ok(()) => {
                                                s.message.set(String::new());
                                                s.prefs.update(|p| p.assistant_holds[i] = hold);
                                            }
                                            Err(err) => s.shortcut_conflict.set(Some(err)),
                                        }
                                    }),
                                    Box::new(move || {
                                        cfg!(target_os = "macos")
                                            && s.prefs
                                                .with(|p| is_capslock_shortcut(&p.assistant_keys[i]))
                                    }),
                                )
                            },
                        ))
                        .child(recorder(s, Shortcuts::LIMIT + i, false)),
                ))
                .child(error_line(Box::new(move || {
                    s.prefs.with(|p| p.assistant_keys[i].clone())
                })))
        }))
        .child(group("字幕"))
        .child(row(
            "实时字幕",
            view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(dynamic(move || {
                    toggle_badge(s.prefs.with(|p| !p.caption_key.trim().is_empty()))
                }))
                .child(recorder(s, CAPTION_KEY, false)),
        ))
        .child(error_line(Box::new(move || {
            s.prefs.with(|p| p.caption_key.clone())
        })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_keep_the_default_for_existing_preferences_and_reject_conflicts() {
        assert!(serde_json::from_str::<Preferences>(r#"{"shortcuts":[]}"#).is_err());
        let mut p: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(
            p.shortcuts.0[0].key,
            if cfg!(target_os = "macos") {
                "fn"
            } else {
                "capslock"
            }
        );
        p.shortcuts.0[0].key = "mod+shift+d".into();
        p.shortcuts.0.push(Binding {
            key: "ctrl+shift+d".into(),
            hold: true,
        });
        let groups = bindings(&p.shortcuts, Os::Windows).unwrap();
        assert_eq!(groups.len(), 1);
        assert!(groups[0].1.hold && groups[0].1.tap);
        p.shortcuts.0[1].hold = false;
        assert!(bindings(&p.shortcuts, Os::Windows).is_err());
        assert!(parse_shortcut("ctrl+shift+f8", Os::Windows).is_err());
        assert!(parse_shortcut("ctrl+alt+delete", Os::Windows).is_err());
        assert!(parse_shortcut("shift+a", Os::Windows).is_ok());
        assert!(parse_shortcut("insert", Os::Windows).is_ok());
        assert!(parse_shortcut("numpad0", Os::MacOs).is_ok());
        assert!(parse_shortcut("d", Os::Windows).is_err());
        p.shortcuts.0[1].key = "ctrl+alt+k".into();
        assert!(bindings(&p.shortcuts, Os::Windows).is_ok());
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                "mod+alt+k",
                &p.profiles,
                Os::Windows
            )
            .is_err()
        );
        p.assistant_keys[1] = "mod+alt+k".into();
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                &p.caption_key,
                &p.profiles,
                Os::Windows
            )
            .is_err()
        );
        p.assistant_keys[1].clear();
        let mut prof = Profile::preset_raw();
        prof.shortcut_key = "ctrl+alt+p".into();
        p.profiles.push(prof);
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                "ctrl+alt+p",
                &p.profiles,
                Os::Windows
            )
            .is_err()
        );
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                &p.caption_key,
                &p.profiles,
                Os::Windows
            )
            .is_ok()
        );
    }

    #[test]
    fn capslock_standalone_and_modifier_chords_work_across_dictation_and_assistant() {
        let mut p: Preferences = serde_json::from_str("{}").unwrap();
        p.shortcuts.0[0].key = "capslock".into();
        p.shortcuts.0.push(Binding {
            key: "ctrl+shift+alt+l".into(),
            hold: false,
        });
        p.assistant_keys = ["capslock+a".into(), String::new(), "capslock+q".into()];
        assert!(
            validate_hotkeys(
                &p.shortcuts,
                &p.assistant_keys,
                &p.caption_key,
                &p.profiles,
                Os::Windows
            )
            .is_ok()
        );
        assert_eq!(format_key_for("capslock", Os::Windows), "Caps Lock");
        assert_eq!(format_key_for("capslock+a", Os::Windows), "Caps Lock + A");
        assert_eq!(format_key_for("altright", Os::Windows), "右 Alt");
        assert_eq!(format_key_for("mousex1", Os::Windows), "鼠标侧键 1");
        assert_eq!(format_key_for("capslock", Os::MacOs), "Caps Lock");
        assert_eq!(format_key_for("fn", Os::MacOs), "Fn");
        assert!(parse_shortcut("altright", Os::MacOs).is_err());
        assert_eq!(format_key_for("mousex1", Os::MacOs), "鼠标侧键 1");
        assert!(parse_shortcut("capslock+a", Os::MacOs).is_err());
        assert!(parse_shortcut("capslock", Os::MacOs).is_ok());
        assert!(parse_shortcut("fn", Os::MacOs).is_ok());
        assert!(parse_shortcut("mousex1", Os::MacOs).is_ok());
        assert!(parse_shortcut("mousex3", Os::MacOs).is_ok());
        assert!(parse_shortcut("audiovolumemute", Os::MacOs).is_ok());
        let mut mac_caps_hold = Shortcuts::default();
        mac_caps_hold.0[0] = Binding {
            key: "capslock".into(),
            hold: true,
        };
        assert!(bindings(&mac_caps_hold, Os::MacOs).is_err());
        let mut mac_fn_hold = Shortcuts::default();
        mac_fn_hold.0[0] = Binding {
            key: "fn".into(),
            hold: true,
        };
        assert!(bindings(&mac_fn_hold, Os::MacOs).is_ok());
        let mut mac_portable_hold = Shortcuts::default();
        mac_portable_hold.0[0] = Binding {
            key: "cmd+/".into(),
            hold: true,
        };
        assert!(bindings(&mac_portable_hold, Os::MacOs).is_ok());
        assert_eq!(normalize_recorded_dom_key("\u{00a0}", "Space"), "space");
        assert_eq!(normalize_recorded_dom_key("÷", "Slash"), "slash");
        assert!(parse_shortcut("cmd+/", Os::MacOs).is_ok());
        assert!(parse_shortcut("cmd+[", Os::MacOs).is_ok());
        assert!(parse_shortcut("win+l", Os::Windows).is_err());
        assert!(parse_shortcut("ctrl+shift+f8", Os::Windows).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn win_capture_state_records_standalone_capslock_chords_and_right_modifiers() {
        let mut cap = WinCaptureState::default();
        assert!(matches!(
            cap.handle_key(VK_CAPITAL, true, 0),
            Some(CaptureOutcome::Preview(ref s)) if s == "Caps Lock + …"
        ));
        assert!(matches!(
            cap.handle_key(VK_CAPITAL, false, 0),
            Some(CaptureOutcome::Complete(ref s)) if s == "capslock"
        ));

        let mut chord = WinCaptureState::default();
        let _ = chord.handle_key(VK_CAPITAL, true, 0);
        assert!(matches!(
            chord.handle_key(u16::from(b'A'), true, MOD_CAPSLOCK),
            Some(CaptureOutcome::Complete(ref s)) if s == "capslock+a"
        ));

        let mut ralt = WinCaptureState::default();
        assert!(matches!(
            ralt.handle_key(VK_RMENU, true, 0),
            Some(CaptureOutcome::Preview(ref s)) if s == "右 Alt + …"
        ));
        assert!(matches!(
            ralt.handle_key(VK_RMENU, false, 0),
            Some(CaptureOutcome::Complete(ref s)) if s == "altright"
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_hotkey_registration_populates_and_clears_per_key_errors() {
        let _guard = crate::win_hotkey::test_lock();
        crate::win_hotkey::set_hook_errors_for_test(None, None);

        let mut dictation = Shortcuts::default();
        dictation.0 = vec![
            Binding {
                key: "capslock".into(),
                hold: false,
            },
            Binding {
                key: "mousex1".into(),
                hold: false,
            },
        ];
        let assistants = [
            "capslock+a".into(),
            "mousemiddle".into(),
            "capslock+q".into(),
        ];
        let holds = [false; 3];
        let subtitle = "mousex2";

        crate::win_hotkey::set_hook_errors_for_test(
            None,
            Some("安装系统鼠标钩子失败：拒绝访问".into()),
        );
        let errs = apply_windows_hotkeys(&dictation, &assistants, holds, subtitle, &[]);
        assert!(errs.contains_key("mousex1"));
        assert!(errs.contains_key("mousex2"));
        assert!(errs.contains_key("mousemiddle"));
        assert!(!errs.contains_key("capslock"));
        assert!(!errs.contains_key("capslock+a"));
        assert!(!errs.contains_key("capslock+q"));

        crate::win_hotkey::set_hook_errors_for_test(None, None);
        let resolved = apply_windows_hotkeys(&dictation, &assistants, holds, subtitle, &[]);
        assert!(resolved.is_empty());

        let _ = crate::win_hotkey::set_hotkeys(&[]);
        crate::win_hotkey::clear_subtitle_hotkey();
        let _ = crate::win_hotkey::set_assistant_hotkeys(&[]);
    }
}
