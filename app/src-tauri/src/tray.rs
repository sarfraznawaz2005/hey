//! Tray icon pictures, the tray menu, and where the quick window goes (PLAN 8.1, 8.2).
use serde_json::Value;
use std::time::{Duration, Instant};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Runtime};

/// A rectangle in physical pixels: x, y, width, height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Top-left corner of the quick window page (`w` x `h`, without the invisible frame).
/// Taskbar at the bottom or right (also the overflow flyout): snapped into the bottom-right
/// corner of the work area (the screen without the taskbar). Taskbar at the top or left: next to
/// the tray icon, kept inside the work area.
pub fn quick_pos(tray: R, work: R, w: i32, h: i32, gap: i32) -> (i32, i32) {
    let (cx, cy) = (tray.x + tray.w / 2, tray.y + tray.h / 2);
    let (right, bottom) = (work.x + work.w, work.y + work.h);
    let clamp = |v: i32, lo: i32, hi: i32| v.min(hi).max(lo);
    if cy < work.y {
        // top: below the icon
        (
            clamp(cx - w / 2, work.x + gap, right - w - gap),
            work.y + gap,
        )
    } else if cx < work.x {
        // left: right of the icon
        (
            work.x + gap,
            clamp(cy - h / 2, work.y + gap, bottom - h - gap),
        )
    } else {
        (right - w, bottom - h)
    }
}

/// The quick window size in logical pixels (Windows scaling multiplies it). Same as tauri.conf.json.
pub const QUICK_SIZE: (f64, f64) = (600.0, 700.0);

/// The page size (physical pixels) for the quick window: `want`, made smaller when the work area
/// has less room (a small screen, a big scale, or a size saved on a bigger screen).
pub fn fit_size(want: (i32, i32), work: R, gap: i32) -> (i32, i32) {
    let max_w = work.w - 2 * gap;
    let max_h = work.h - 2 * gap;
    (want.0.min(max_w).max(320), want.1.min(max_h).max(360))
}

/// Is this the last button up of a double click (Windows: down, up, DOUBLE, up)?
pub fn after_double(now: Instant, double: Option<Instant>) -> bool {
    double.is_some_and(|d| now - d < Duration::from_millis(600))
}

/// Does a left button up on the tray icon open the (hidden) quick window? No when this click
/// just took the focus from the open quick window, which then hid: that click means "close".
pub fn up_opens(now: Instant, down: Option<Instant>, blur_hidden: Option<Instant>) -> bool {
    !blur_hidden
        .is_some_and(|h| now - h < Duration::from_millis(300) || down.is_some_and(|d| h >= d))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    /// No model in RAM (or the engine is off): yellow.
    NoModel,
    /// A model is in RAM and ready: green.
    Loaded,
    /// A model is loading: green, blinking.
    Loading,
    /// An answer is being written (any client): blue.
    Generating,
}

/// The app icon with a status dot in the lower right that always shows the state.
/// `blink` hides the dot (loading animation).
pub fn icon(look: Look, blink: bool) -> Image<'static> {
    let base = Image::from_bytes(include_bytes!("../icons/32x32.png")).expect("bundled icon");
    let (w, h) = (base.width(), base.height());
    let mut px = base.rgba().to_vec();
    let color = match look {
        _ if blink => return Image::new_owned(px, w, h),
        Look::NoModel => [0xea, 0xb3, 0x08], // yellow
        Look::Loaded | Look::Loading => [0x16, 0xa3, 0x4a], // green
        Look::Generating => [0x25, 0x63, 0xeb], // blue
    };
    let (cx, cy, r) = (w as f32 - 7.5, h as f32 - 7.5, 7.0f32);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            if d <= r {
                let i = ((y * w + x) * 4) as usize;
                // A white ring keeps the dot visible on a dark or a light taskbar.
                let c = if d > r - 1.6 {
                    [0xff, 0xff, 0xff]
                } else {
                    color
                };
                px[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 0xff]);
            }
        }
    }
    Image::new_owned(px, w, h)
}

/// What the menu shows. Rebuilt only when this changes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuState {
    /// None = the engine is not running.
    pub port: Option<u16>,
    pub loaded: Vec<String>,
    /// (id, display name)
    pub models: Vec<(String, String)>,
}

/// Ids of the loaded models in a /hey/status answer.
pub fn loaded(status: &Value) -> Vec<String> {
    status["loaded"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

impl MenuState {
    /// From a /hey/status answer.
    pub fn from(port: u16, status: &Value) -> MenuState {
        let models = status["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m["id"].as_str()?.to_string();
                let name = m["display_name"].as_str().unwrap_or(&id).to_string();
                Some((id, name))
            })
            .collect();
        MenuState {
            port: Some(port),
            loaded: loaded(status),
            models,
        }
    }

    pub fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.models
            .iter()
            .find(|m| m.0 == id)
            .map_or(id, |m| m.1.as_str())
    }

    /// `ram` = bytes the loaded models use.
    pub fn tooltip(&self, ram: u64) -> String {
        match (self.port, self.loaded.first()) {
            (None, _) => "Hey".into(),
            (Some(_), None) => "Hey · no model loaded".into(),
            (Some(_), Some(id)) => {
                format!("Hey · {} · {:.1} GB RAM", self.name(id), ram as f64 / 1e9)
            }
        }
    }
}

pub fn menu<R: Runtime>(app: &AppHandle<R>, st: &MenuState) -> tauri::Result<Menu<R>> {
    let item = |id: &str, text: &str, on: bool| MenuItem::with_id(app, id, text, on, None::<&str>);
    let sep = || PredefinedMenuItem::separator(app);
    let title = match st.loaded.first() {
        Some(id) => format!("Model: {}", st.name(id)),
        None => "Model: none loaded".into(),
    };
    let models = Submenu::with_id(app, "models", title, st.port.is_some())?;
    models.append(&item("unload", "Unload from RAM", !st.loaded.is_empty())?)?;
    let others: Vec<_> = st
        .models
        .iter()
        .filter(|m| !st.loaded.contains(&m.0))
        .collect();
    if !others.is_empty() {
        models.append(&sep()?)?;
    }
    for (id, name) in others {
        models.append(&item(
            &format!("load:{id}"),
            &format!("Switch to {name}"),
            true,
        )?)?;
    }
    let api = match st.port {
        Some(p) => item(
            "copy_api",
            &format!("API: on at 127.0.0.1:{p} (copy URL)"),
            true,
        )?,
        None => item("copy_api", "API: off (starts with the next message)", false)?,
    };
    Menu::with_items(
        app,
        &[
            &item("open", "Open Hey", true)?,
            &item("new", "New chat", true)?,
            &sep()?,
            &models,
            &api,
            &item("settings", "Settings", true)?,
            &sep()?,
            &item("quit", "Quit Hey", true)?,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // A 1920x1080 screen with a 48 px taskbar on each side in turn. The window is 420x640, gap 8.
    const W: i32 = 420;
    const H: i32 = 640;

    #[test]
    fn bottom_taskbar_snaps_into_the_bottom_right_corner() {
        let work = R {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let tray = R {
            x: 1500,
            y: 1040,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (1920 - 420, 1032 - 640));
    }

    #[test]
    fn right_taskbar_snaps_into_the_bottom_right_corner() {
        let work = R {
            x: 0,
            y: 0,
            w: 1872,
            h: 1080,
        };
        let tray = R {
            x: 1880,
            y: 1000,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (1872 - 420, 1080 - 640));
    }

    #[test]
    fn icon_in_the_overflow_flyout_also_snaps() {
        let work = R {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let tray = R {
            x: 1600,
            y: 950,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (1500, 392));
    }

    #[test]
    fn top_taskbar_puts_the_window_below_the_icon() {
        let work = R {
            x: 0,
            y: 48,
            w: 1920,
            h: 1032,
        };
        let tray = R {
            x: 1500,
            y: 8,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (1306, 56));
        // Near the corner it stays on screen.
        let tray = R {
            x: 1880,
            y: 8,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (1920 - 420 - 8, 56));
    }

    #[test]
    fn left_taskbar_puts_the_window_right_of_the_icon() {
        let work = R {
            x: 48,
            y: 0,
            w: 1872,
            h: 1080,
        };
        let tray = R {
            x: 8,
            y: 500,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (56, 516 - 320));
        // Near the bottom it stays on screen.
        let tray = R {
            x: 8,
            y: 1040,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (56, 1080 - 640 - 8));
    }

    #[test]
    fn second_monitor_with_negative_coordinates() {
        let work = R {
            x: -1920,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let tray = R {
            x: -300,
            y: 1040,
            w: 32,
            h: 32,
        };
        assert_eq!(quick_pos(tray, work, W, H, 8), (-420, 392));
    }

    #[test]
    fn quick_size_shrinks_only_when_the_screen_is_small() {
        // 1920x1080 at 125%: work area 1920x1020, wanted 750x875 fits.
        assert_eq!(
            fit_size(
                (750, 875),
                R {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1020
                },
                10
            ),
            (750, 875)
        );
        // 1280x720 at 125%: work area 1280x660 -> height 660 - 20 = 640.
        assert_eq!(
            fit_size(
                (750, 875),
                R {
                    x: 0,
                    y: 0,
                    w: 1280,
                    h: 660
                },
                10
            ),
            (750, 640)
        );
        // A narrow screen also limits the width.
        assert_eq!(
            fit_size(
                (750, 875),
                R {
                    x: 0,
                    y: 0,
                    w: 700,
                    h: 2000
                },
                10
            ),
            (680, 875)
        );
        // Never smaller than a usable minimum.
        assert_eq!(
            fit_size(
                (750, 875),
                R {
                    x: 0,
                    y: 0,
                    w: 200,
                    h: 200
                },
                10
            ),
            (320, 360)
        );
    }

    #[test]
    fn which_clicks_open_the_quick_window() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        // A plain click: down at 0, up at 100.
        assert!(up_opens(ms(100), Some(ms(0)), None));
        // The last up of a double click (double at 250, up at 330), and much later.
        assert!(after_double(ms(330), Some(ms(250))));
        assert!(!after_double(ms(5000), Some(ms(250))));
        assert!(!after_double(ms(100), None));
        // The click took the focus from the open quick window (hid at 20, after down at 0): close.
        assert!(!up_opens(ms(100), Some(ms(0)), Some(ms(20))));
        // The same, with the button held 1 s.
        assert!(!up_opens(ms(1000), Some(ms(0)), Some(ms(20))));
        // The quick window hid long ago (focus moved to another app), then a new click: open.
        assert!(up_opens(ms(9000), Some(ms(8900)), Some(ms(20))));
    }

    #[test]
    fn status_dot_colors() {
        let px = |img: &Image, x: u32, y: u32| {
            let i = ((y * img.width() + x) * 4) as usize;
            img.rgba()[i..i + 3].to_vec()
        };
        let (w, h) = (
            icon(Look::NoModel, false).width(),
            icon(Look::NoModel, false).height(),
        );
        let (x, y) = (w - 8, h - 8);
        assert_eq!(
            px(&icon(Look::NoModel, false), x, y),
            vec![0xea, 0xb3, 0x08]
        );
        assert_eq!(px(&icon(Look::Loaded, false), x, y), vec![0x16, 0xa3, 0x4a]);
        assert_eq!(
            px(&icon(Look::Loading, false), x, y),
            vec![0x16, 0xa3, 0x4a]
        );
        assert_eq!(
            px(&icon(Look::Generating, false), x, y),
            vec![0x25, 0x63, 0xeb]
        );
        // The blink frame has no dot: the plain app icon.
        let plain = Image::from_bytes(include_bytes!("../icons/32x32.png")).unwrap();
        assert_eq!(px(&icon(Look::Loading, true), x, y), px(&plain, x, y));
    }

    #[test]
    fn menu_state_reads_status_and_models() {
        let st = MenuState::from(
            4747,
            &serde_json::json!({"loaded": ["g"], "models": [{"id": "g", "display_name": "Granite"}, {"id": "q"}]}),
        );
        assert_eq!(st.loaded, vec!["g"]);
        assert_eq!(
            st.models,
            vec![("g".into(), "Granite".into()), ("q".into(), "q".into())]
        );
        assert_eq!(st.tooltip(4_920_000_000), "Hey · Granite · 4.9 GB RAM");
        assert_eq!(MenuState::default().tooltip(0), "Hey");
    }
}
