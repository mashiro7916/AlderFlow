//! All GPUI views for the AlderFlow window are painted on the foreground thread.
//! Native thumbnails bypass the palette so their pixels stay unchanged.
use gpui::{Rgba, Window, WindowAppearance};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
};

thread_local! {
    static DARK:Cell<bool>=const{Cell::new(false)};
}

#[derive(Copy, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}
impl Theme {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => crate::tr!("跟隨系統", "システムに従う", "System"),
            Self::Dark => crate::tr!("深色", "ダーク", "Dark"),
            Self::Light => crate::tr!("淺色", "ライト", "Light"),
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::System => "\u{e7f4}",
            Self::Dark => "\u{e708}",
            Self::Light => "\u{e706}",
        }
    }
    pub fn apply(self, window: &mut Window) {
        let dark = match self {
            Self::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            Self::Light => false,
            Self::Dark => true,
        };
        DARK.set(dark);
        window.refresh();
        if let Ok(handle) = HasWindowHandle::window_handle(window) {
            if let RawWindowHandle::Win32(w) = handle.as_raw() {
                let hwnd = HWND(w.hwnd.get() as _);
                let value = i32::from(dark);
                // DWM consumes the BOOL synchronously. Older Windows may ignore it.
                let _ = unsafe {
                    DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_USE_IMMERSIVE_DARK_MODE,
                        (&value as *const i32).cast(),
                        size_of::<i32>() as u32,
                    )
                };
            }
        }
    }
}
// Keys are the light values. Each role declares both appearances so new surfaces
// cannot silently inherit light-mode text or control borders on a dark background.
macro_rules! palette {
    ($($role:ident = $day:literal, $night:literal;)+) => {
        $(pub(super) const $role: u32 = $day;)+

        fn night_color(color: u32) -> u32 {
            match color {
                $($role => $night,)+
                other => other,
            }
        }
    };
}

palette! {
    PAPER       = 0xffffff, 0x19212e;
    SUBTLE      = 0xf8fafd, 0x161e2b;
    SOFT        = 0xf2f5fa, 0x131b28;
    CHROME      = 0xeaf0f8, 0x101824;
    INK         = 0x18263a, 0xe9effa;
    SECONDARY   = 0x354863, 0xc7d3e7;
    MUTED       = 0x526279, 0xafbed5;
    DIM         = 0x627188, 0x99aac4;
    DISABLED    = 0x919eb2, 0x708198;
    BORDER      = 0xd8e0eb, 0x303e52;
    CONTROL     = 0xb9c8dc, 0x465974;
    HOVER       = 0xe5ebf5, 0x28384e;
    ACCENT      = 0x2256bc, 0x98c1ff;
    SELECTION   = 0xe2edff, 0x203d64;
    ACTIVE_LINE = 0x7299df, 0x739fe1;
    GOLD        = 0xbc730b, 0xf3bd5b;
    RED         = 0xb62e39, 0xff9a9f;
    DANGER_WASH = 0xffebee, 0x4d272f;
    SUCCESS     = 0x14714f, 0x7ddcb2;
    METER       = 0x477bcf, 0x84aff9;
}

pub fn rgb(light: u32) -> Rgba {
    // The same roles are used by text input, popups, and code that supplies
    // a color directly. Keep file-type glyphs and native preview pixels distinct.
    let color = match light {
        0x202c39 | 0x1f2937 => INK,
        0x667487 => MUTED,
        0x94a0ae | 0x94a3b8 => DIM,
        0xdfe5eb | 0xd9e0e6 => BORDER,
        0xf5f7fa => SOFT,
        0x087568 => ACCENT,
        0xdef2ec => SELECTION,
        0xc54139 => RED,
        0xeaf0f4 | 0xdce3eb | 0xe4ebef | 0xf0f5f8 | 0xe3ebf0 => HOVER,
        0xfce9e8 => DANGER_WASH,
        0xe5a02e => GOLD,
        0xb4bdc8 => DISABLED,
        0x425366 | 0x536679 => SECONDARY,
        0xafbdca | 0xc7d0d8 | 0xcfd9e0 | 0xc0ccd4 => CONTROL,
        0xeff3f6 => CHROME,
        0xfafbfd | 0xf8fafb | 0xfafcfd => SUBTLE,
        0x8eb5b0 | 0x84cabe | 0x74b6ab => ACTIVE_LINE,
        other => other,
    };
    if !DARK.get() {
        return gpui::rgb(color);
    }
    let dark = match color {
        0x7e939e => 0x798da6,
        0xbfdbfe => 0x335787,
        0x9b60c4 => 0xc499ea,
        0xcc6e96 => 0xf59dbc,
        0x6675cf => 0x99a5ff,
        0xb68648 => 0xe6b06e,
        0xd95044 => 0xff8674,
        0x3a7dcc => 0x7fb8fb,
        0x239364 => 0x66cd9b,
        0x3d83bf => 0x80bef4,
        0x446e9c => 0x8aaee0,
        0x8292a8 => 0xa3b2c7,
        other => night_color(other),
    };
    gpui::rgb(dark)
}
