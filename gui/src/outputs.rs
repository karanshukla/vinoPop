//! The Wayland outputs, for putting the OCR overlay on the pointer's monitor.

use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::{delegate_output, delegate_registry, registry_handlers};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_output;
use wayland_client::{Connection, QueueHandle};

/// One output in global logical pixels. `index` is its place in the
/// compositor's list, which is winit's `available_monitors()` order.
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

struct State {
    registry: RegistryState,
    outputs: OutputState,
}

/// Every output of the running Wayland session; empty without one.
pub fn wayland_monitors() -> Vec<Monitor> {
    query().unwrap_or_else(|err| {
        eprintln!("[vinopop-gui] could not list monitors: {err}");
        Vec::new()
    })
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
    fn pointer_coordinates_parse() {
        assert_eq!(Pointer::parse("-5,20", true), Some(at(-5, 20, true)));
        assert_eq!(Pointer::parse("5", true), None);
    }
}
