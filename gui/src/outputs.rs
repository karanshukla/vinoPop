//! The session's monitors, for putting the OCR overlay on the pointer's one
//! and keeping the X11 popup inside one.

use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::{delegate_output, delegate_registry, registry_handlers};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_output;
use wayland_client::{Connection, QueueHandle};
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;

/// One output, in global logical pixels on Wayland and root window pixels on
/// X11 (where `scale` is 1). `index` is its place in winit's
/// `available_monitors()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitor {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: i32,
}

/// The pointer as the daemon's backend reports it: KWin's is logical, X11's
/// is in the monitor's physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    pub logical: bool,
}

impl Pointer {
    pub fn parse(coords: &str, logical: bool) -> Option<Self> {
        let (x, y) = coords.split_once(',')?;
        Some(Self {
            x: x.trim().parse().ok()?,
            y: y.trim().parse().ok()?,
            logical,
        })
    }
}

impl Monitor {
    fn contains(&self, pointer: Pointer) -> bool {
        let scale = if pointer.logical { 1 } else { self.scale };
        let (x, y) = (pointer.x.div_euclid(scale), pointer.y.div_euclid(scale));
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

/// The monitor under the pointer, or the first when it's on none of them.
/// None with a single monitor: the screenshot is already that one.
pub fn monitor_under(monitors: &[Monitor], pointer: Pointer) -> Option<Monitor> {
    if monitors.len() < 2 {
        return None;
    }
    monitors
        .iter()
        .find(|m| m.contains(pointer))
        .or(monitors.first())
        .copied()
}

/// `monitor`'s (x, y, w, h) in a whole-desktop screenshot. The image spans the
/// monitors' bounding box at a scale the grabber picked, so the scale comes
/// from its width.
pub fn crop_in_screenshot(
    monitors: &[Monitor],
    monitor: Monitor,
    image: (u32, u32),
) -> Option<(u32, u32, u32, u32)> {
    let left = monitors.iter().map(|m| m.x).min()?;
    let top = monitors.iter().map(|m| m.y).min()?;
    let right = monitors.iter().map(|m| m.x + m.w).max()?;
    let scale = f64::from(image.0) / f64::from(right - left);
    let px = |logical: i32| (f64::from(logical) * scale).round() as u32;
    let (x, y) = (px(monitor.x - left), px(monitor.y - top));
    let w = px(monitor.w).min(image.0.checked_sub(x)?);
    let h = px(monitor.h).min(image.1.checked_sub(y)?);
    (w > 0 && h > 0).then_some((x, y, w, h))
}

/// Where the X11 popup's top left goes so the whole bar stays on the monitor
/// it was asked for, `margin` in from the edges. All in root window pixels.
pub fn keep_on_monitor(
    monitors: &[Monitor],
    pos: (i32, i32),
    size: (i32, i32),
    margin: i32,
) -> (i32, i32) {
    let centre = (pos.0 + size.0 / 2, pos.1 + size.1 / 2);
    let distance = |m: &&Monitor| {
        let dx = (m.x - centre.0).max(centre.0 - (m.x + m.w - 1)).max(0);
        let dy = (m.y - centre.1).max(centre.1 - (m.y + m.h - 1)).max(0);
        i64::from(dx).pow(2) + i64::from(dy).pow(2)
    };
    let Some(m) = monitors.iter().min_by_key(distance) else {
        return pos;
    };
    let fit = |at: i32, len: i32, start: i32, span: i32| {
        at.min(start + span - len - margin).max(start + margin)
    };
    (fit(pos.0, size.0, m.x, m.w), fit(pos.1, size.1, m.y, m.h))
}

/// The monitors of the session the windows will open in.
pub fn session_monitors() -> Vec<Monitor> {
    let (kind, found) = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        ("Wayland", query())
    } else {
        ("X11", query_x11())
    };
    found.unwrap_or_else(|err| {
        eprintln!("[vinopop-gui] could not list {kind} monitors: {err}");
        Vec::new()
    })
}

/// The active CRTCs in the server's order, as winit lists them.
fn query_x11() -> Result<Vec<Monitor>, Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let resources = conn.randr_get_screen_resources_current(root)?.reply()?;
    let mut monitors = Vec::new();
    for crtc in resources.crtcs {
        let info = conn
            .randr_get_crtc_info(crtc, resources.config_timestamp)?
            .reply()?;
        if info.width == 0 || info.height == 0 || info.outputs.is_empty() {
            continue;
        }
        monitors.push(Monitor {
            index: monitors.len(),
            x: info.x.into(),
            y: info.y.into(),
            w: info.width.into(),
            h: info.height.into(),
            scale: 1,
        });
    }
    Ok(monitors)
}

struct State {
    registry: RegistryState,
    outputs: OutputState,
}

fn query() -> Result<Vec<Monitor>, Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let mut state = State {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &queue.handle()),
    };
    queue.roundtrip(&mut state)?;
    let monitors = state
        .outputs
        .outputs()
        .enumerate()
        .filter_map(|(index, output)| {
            let info = state.outputs.info(&output)?;
            let ((x, y), (w, h)) = (info.logical_position?, info.logical_size?);
            Some(Monitor {
                index,
                x,
                y,
                w,
                h,
                scale: info.scale_factor.max(1),
            })
        })
        .collect();
    Ok(monitors)
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

delegate_output!(State);
delegate_registry!(State);

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Monitor = Monitor {
        index: 0,
        x: 0,
        y: 360,
        w: 1280,
        h: 720,
        scale: 2,
    };
    const DESK: Monitor = Monitor {
        index: 1,
        x: 1280,
        y: 0,
        w: 1920,
        h: 1080,
        scale: 1,
    };

    fn at(x: i32, y: i32, logical: bool) -> Pointer {
        Pointer { x, y, logical }
    }

    #[test]
    fn the_overlay_goes_to_the_pointers_monitor() {
        let both = [LAPTOP, DESK];
        assert_eq!(monitor_under(&both, at(1300, 5, true)), Some(DESK));
        assert_eq!(monitor_under(&both, at(100, 400, true)), Some(LAPTOP));
        assert_eq!(monitor_under(&both, at(2000, 1000, false)), Some(LAPTOP));
        assert_eq!(monitor_under(&both, at(-9, -9, true)), Some(LAPTOP));
        assert_eq!(monitor_under(&[LAPTOP], at(100, 400, true)), None);
    }

    #[test]
    fn a_monitor_is_cut_out_at_the_screenshots_own_scale() {
        let both = [LAPTOP, DESK];
        assert_eq!(
            crop_in_screenshot(&both, DESK, (3200, 1080)),
            Some((1280, 0, 1920, 1080))
        );
        assert_eq!(
            crop_in_screenshot(&both, LAPTOP, (6400, 2160)),
            Some((0, 720, 2560, 1440))
        );
        assert_eq!(crop_in_screenshot(&both, LAPTOP, (3200, 100)), None);
    }

    #[test]
    fn the_x11_popup_stays_on_its_monitor() {
        let left = Monitor { scale: 1, ..LAPTOP };
        let both = [left, DESK];
        let keep = |pos, size| keep_on_monitor(&both, pos, size, 8);
        assert_eq!(keep((1500, 100), (400, 52)), (1500, 100));
        assert_eq!(keep((3000, 1060), (400, 52)), (2792, 1020));
        assert_eq!(keep((900, 1070), (400, 52)), (872, 1020));
        assert_eq!(keep((9000, -500), (400, 52)), (2792, 8));
        assert_eq!(keep((1400, 100), (5000, 52)), (1288, 100));
        assert_eq!(keep_on_monitor(&[], (5, 6), (400, 52), 8), (5, 6));
    }

    #[test]
    fn pointer_coordinates_parse() {
        assert_eq!(Pointer::parse("-5,20", true), Some(at(-5, 20, true)));
        assert_eq!(Pointer::parse("5", true), None);
    }
}
