//! The popup bar as a wlr-layer-shell surface, for compositors that have it
//! (KDE Plasma, sway, Hyprland). A Wayland toplevel can neither place itself
//! nor hide, so without layer-shell the popup falls back to eframe on
//! XWayland (`popup_win::run`).
//!
//! The same [`PopupApp`] draws the bar: this module only feeds egui its input
//! from Wayland and paints its output with egui_glow into an EGL surface. The
//! bar's layer surface exists only while it shows, so hiding it hands the
//! keyboard back to the app underneath without activating anything.

use std::ffi::c_void;
use std::num::NonZeroU32;
use std::os::fd::{AsRawFd, OwnedFd};
use std::process::ExitCode;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glutin::config::{Config, ConfigTemplateBuilder};
use glutin::context::{ContextAttributesBuilder, NotCurrentContext, PossiblyCurrentContext};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::prelude::PossiblyCurrentGlContext;
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, WindowSurface};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::{
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, registry_handlers,
};
use vino_ui::eframe::egui;
use vino_ui::eframe::egui_glow::{self, glow};
use wayland_client::globals::{GlobalList, registry_queue_init};
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};

use crate::popup_win::PopupApp;
use crate::window_chrome::install_theme;

/// How long to sleep with nothing to do: the popup asks for a repaint far
/// sooner while it shows, and stdin wakes the loop through [`Waker`].
const IDLE_WAIT: Duration = Duration::from_millis(500);
/// Linux input event codes (linux/input-event-codes.h) wl_keyboard and
/// wl_pointer report.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// Wakes [`Backend::run`]'s poll from the stdin thread when a command lands.
#[derive(Clone)]
pub struct Waker(Arc<OwnedFd>);

impl Waker {
    pub fn wake(&self) {
        let byte = 1u8;
        // SAFETY: writes one byte from a live buffer to a pipe this owns.
        unsafe { libc::write(self.0.as_raw_fd(), (&raw const byte).cast(), 1) };
    }
}

/// A Wayland connection with wlr-layer-shell, ready to run the popup.
pub struct Backend {
    conn: Connection,
    globals: GlobalList,
    queue: EventQueue<State>,
    wake_read: OwnedFd,
    waker: Waker,
}

impl Backend {
    /// Connect and check for layer-shell, before anything is shown: an error
    /// means the caller can still fall back to XWayland.
    pub fn connect() -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland display: {e}"))?;
        let (globals, queue) =
            registry_queue_init::<State>(&conn).map_err(|e| format!("Wayland registry: {e}"))?;
        let has_layer_shell = globals
            .contents()
            .with_list(|list| list.iter().any(|g| g.interface == "zwlr_layer_shell_v1"));
        if !has_layer_shell {
            return Err("the compositor has no wlr-layer-shell".to_owned());
        }
        let (wake_read, wake_write) = pipe()?;
        Ok(Self {
            conn,
            globals,
            queue,
            wake_read,
            waker: Waker(Arc::new(wake_write)),
        })
    }

    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }

    pub fn run(self, app: PopupApp, theme_pref: &str) -> ExitCode {
        match self.run_inner(app, theme_pref) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("[vinopop-gui] layer-shell popup failed: {err}");
                ExitCode::FAILURE
            }
        }
    }

    fn run_inner(self, mut app: PopupApp, theme_pref: &str) -> Result<(), String> {
        let Self {
            conn,
            globals,
            mut queue,
            wake_read,
            waker: _waker,
        } = self;
        let qh = queue.handle();
        let mut gl = Gl::new(&conn)?;
        let ctx = egui::Context::default();
        install_theme(&ctx, theme_pref);
        app.hold_events = true;

        let mut state = State {
            registry: RegistryState::new(&globals),
            seat: SeatState::new(&globals, &qh),
            outputs: OutputState::new(&globals, &qh),
            compositor: CompositorState::bind(&globals, &qh)
                .map_err(|e| format!("wl_compositor: {e}"))?,
            layer_shell: LayerShell::bind(&globals, &qh)
                .map_err(|e| format!("wlr-layer-shell: {e}"))?,
            bar: None,
            size: (1, 1),
            events: Vec::new(),
            modifiers: egui::Modifiers::NONE,
            pointer_pos: None,
            keyboard_focus: false,
            started: Instant::now(),
            pending_textures: egui::TexturesDelta::default(),
            dirty: true,
            pointer: None,
            keyboard: None,
        };
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("Wayland roundtrip: {e}"))?;

        let mut next_frame = Instant::now();
        loop {
            queue
                .dispatch_pending(&mut state)
                .map_err(|e| format!("Wayland dispatch: {e}"))?;
            if state.dirty || Instant::now() >= next_frame || !state.events.is_empty() {
                state.dirty = false;
                let frame = state.frame(&ctx, &mut app, &qh, &mut gl)?;
                if frame.hidden || frame.close {
                    // The click's action types into whatever has the keyboard:
                    // send it only once the compositor has dropped the bar.
                    queue
                        .roundtrip(&mut state)
                        .map_err(|e| format!("Wayland roundtrip: {e}"))?;
                }
                app.release_events();
                if frame.close {
                    return Ok(());
                }
                next_frame = Instant::now() + frame.repaint_after.min(IDLE_WAIT);
            }
            conn.flush().map_err(|e| format!("Wayland flush: {e}"))?;
            let wait = if state.dirty {
                Duration::ZERO
            } else {
                next_frame.saturating_duration_since(Instant::now())
            };
            if let Some(guard) = queue.prepare_read() {
                let fd = guard.connection_fd().as_raw_fd();
                let (wayland_ready, woken) = poll2(fd, wake_read.as_raw_fd(), wait);
                if wayland_ready {
                    guard.read().map_err(|e| format!("Wayland read: {e}"))?;
                } else {
                    drop(guard);
                }
                if woken {
                    drain(&wake_read);
                    state.dirty = true;
                }
            }
        }
    }
}

/// What one egui pass asked of the surface.
struct Frame {
    close: bool,
    hidden: bool,
    repaint_after: Duration,
}

/// The EGL display and context, made once; each showing of the bar gets its
/// own window surface.
struct Gl {
    display: Display,
    config: Config,
    context: PossiblyCurrentContext,
    painter: egui_glow::Painter,
}

impl Gl {
    fn new(conn: &Connection) -> Result<Self, String> {
        let display_ptr = NonNull::new(conn.backend().display_ptr().cast::<c_void>())
            .ok_or("no wl_display pointer")?;
        let raw_display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display_ptr));
        // SAFETY: the wl_display outlives the EGL display: both live until run returns.
        let display = unsafe { Display::new(raw_display, DisplayApiPreference::Egl) }
            .map_err(|e| format!("EGL display: {e}"))?;
        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_transparency(true)
            .build();
        // SAFETY: the template asks for nothing tied to a window.
        let config = unsafe { display.find_configs(template) }
            .map_err(|e| format!("EGL configs: {e}"))?
            .max_by_key(glutin::config::GlConfig::alpha_size)
            .ok_or("no EGL config with alpha")?;
        let attributes = ContextAttributesBuilder::new().build(None);
        // SAFETY: the config comes from this display.
        let context = match unsafe { display.create_context(&config, &attributes) }
            .map_err(|e| format!("EGL context: {e}"))?
        {
            // Current with no surface: the bar's surfaces come and go.
            NotCurrentContext::Egl(context) => PossiblyCurrentContext::Egl(
                context
                    .make_current_surfaceless()
                    .map_err(|e| format!("EGL surfaceless context: {e}"))?,
            ),
            #[allow(unreachable_patterns)]
            _ => return Err("not an EGL context".to_owned()),
        };
        // SAFETY: the context is current, and the loader is this display's.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        let painter = egui_glow::Painter::new(Arc::new(gl), "", None, false)
            .map_err(|e| format!("egui_glow: {e}"))?;
        Ok(Self {
            display,
            config,
            context,
            painter,
        })
    }
}

struct OutputMatch {
    output: Option<wl_output::WlOutput>,
    origin: (i32, i32),
    logical_size: Option<(i32, i32)>,
    scale: i32,
}

/// The bar while it shows: its EGL surface (declared first so it always drops
/// before the wl_surface it draws into) and its layer surface.
struct Bar {
    egl: Option<Surface<WindowSurface>>,
    layer: LayerSurface,
    scale: i32,
    configured: bool,
    /// Where the bar was asked to be, from its output's corner.
    wanted: (i32, i32),
    output_size: Option<(i32, i32)>,
}

/// The bar's (left, top), moved in from the output's right and bottom edges.
fn keep_on_output(
    wanted: (i32, i32),
    size: (u32, u32),
    output_size: Option<(i32, i32)>,
) -> (i32, i32) {
    let (left, top) = (wanted.0.max(0), wanted.1.max(0));
    match output_size {
        Some((w, h)) => (
            left.min((w - size.0 as i32).max(0)),
            top.min((h - size.1 as i32).max(0)),
        ),
        None => (left, top),
    }
}

struct State {
    registry: RegistryState,
    seat: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    bar: Option<Bar>,
    /// The bar's size in logical pixels, from the popup's InnerSize.
    size: (u32, u32),
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    pointer_pos: Option<egui::Pos2>,
    keyboard_focus: bool,
    started: Instant,
    /// Texture changes from frames drawn before the bar had a surface: the
    /// first one uploads the font atlas, which every fill samples.
    pending_textures: egui::TexturesDelta,
    /// Set by stdin wakeup or compositor configure so the loop runs a frame immediately.
    dirty: bool,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
}

impl State {
    fn frame(
        &mut self,
        ctx: &egui::Context,
        app: &mut PopupApp,
        qh: &QueueHandle<Self>,
        gl: &mut Gl,
    ) -> Result<Frame, String> {
        let scale = self.bar.as_ref().map_or(1, |b| b.scale);
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(self.size.0 as f32, self.size.1 as f32),
            )),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut self.events),
            focused: self.keyboard_focus,
            ..Default::default()
        };
        if let Some(root) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            root.native_pixels_per_point = Some(scale as f32);
            root.focused = Some(self.keyboard_focus);
        }
        let output = ctx.run_ui(raw, |ui| app.show(ui));

        let mut frame = Frame {
            close: false,
            hidden: false,
            repaint_after: IDLE_WAIT,
        };
        if let Some(root) = output.viewport_output.get(&egui::ViewportId::ROOT) {
            frame.repaint_after = root.repaint_delay;
            for command in &root.commands {
                match command {
                    egui::ViewportCommand::Close => frame.close = true,
                    egui::ViewportCommand::Visible(false) => {
                        frame.hidden |= self.bar.is_some();
                        self.hide();
                    }
                    egui::ViewportCommand::InnerSize(size) => self.resize(*size),
                    // Sent with the position, after InnerSize, on every show.
                    egui::ViewportCommand::OuterPosition(_) => self.show(ctx, app, qh),
                    _ => {}
                }
            }
        }
        if frame.close {
            self.hide();
            return Ok(frame);
        }
        self.paint(ctx, output, gl)?;
        Ok(frame)
    }

    /// A fresh layer surface on the output under the popup's position: each
    /// show may be on another monitor, and takes the keyboard only when the
    /// hotkey opened it.
    fn show(&mut self, ctx: &egui::Context, app: &PopupApp, qh: &QueueHandle<Self>) {
        let (pos, via_hotkey) = match app.state.lock() {
            Ok(st) if st.visible => (st.pos, st.via_hotkey),
            _ => return,
        };
        vino_ui::theme::follow_desktop(ctx);
        self.hide();
        let OutputMatch {
            output,
            origin,
            logical_size,
            scale,
        } = self.output_at(pos);
        let surface = self.compositor.create_surface(qh);
        surface.set_buffer_scale(scale);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("vinopop-popup"),
            output.as_ref(),
        );
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        // -1: placed from the output's edge, not pushed aside by panels.
        layer.set_exclusive_zone(-1);
        let wanted = (pos[0] as i32 - origin.0, pos[1] as i32 - origin.1);
        let (left, top) = keep_on_output(wanted, self.size, logical_size);
        layer.set_margin(top, 0, 0, left);
        layer.set_size(self.size.0, self.size.1);
        layer.set_keyboard_interactivity(if via_hotkey {
            KeyboardInteractivity::Exclusive
        } else {
            KeyboardInteractivity::None
        });
        layer.commit();
        self.bar = Some(Bar {
            egl: None,
            layer,
            scale,
            configured: false,
            wanted,
            output_size: logical_size,
        });
    }

    fn hide(&mut self) {
        // The EGL surface goes before the wl_surface it draws into.
        if let Some(mut bar) = self.bar.take() {
            bar.egl = None;
        }
        if self.pointer_pos.take().is_some() {
            self.events.push(egui::Event::PointerGone);
        }
        self.keyboard_focus = false;
    }

    fn resize(&mut self, size: egui::Vec2) {
        let new = (size.x.max(1.0).ceil() as u32, size.y.max(1.0).ceil() as u32);
        if new == self.size {
            return;
        }
        self.size = new;
        if let Some(bar) = &self.bar {
            let (left, top) = keep_on_output(bar.wanted, new, bar.output_size);
            bar.layer.set_margin(top, 0, 0, left);
            bar.layer.set_size(new.0, new.1);
            bar.layer.commit();
        }
    }

    /// The output containing `pos` (global logical pixels), its origin, logical size, and scale.
    fn output_at(&self, pos: [f32; 2]) -> OutputMatch {
        let (x, y) = (pos[0] as i32, pos[1] as i32);
        let mut first = None;
        for output in self.outputs.outputs() {
            let Some(info) = self.outputs.info(&output) else {
                continue;
            };
            let (Some((ox, oy)), Some((w, h))) = (info.logical_position, info.logical_size) else {
                continue;
            };
            let found = OutputMatch {
                output: Some(output.clone()),
                origin: (ox, oy),
                logical_size: Some((w, h)),
                scale: info.scale_factor.max(1),
            };
            if x >= ox && x < ox + w && y >= oy && y < oy + h {
                return found;
            }
            first.get_or_insert(found);
        }
        first.unwrap_or(OutputMatch {
            output: None,
            origin: (0, 0),
            logical_size: None,
            scale: 1,
        })
    }

    fn paint(
        &mut self,
        ctx: &egui::Context,
        output: egui::FullOutput,
        gl: &mut Gl,
    ) -> Result<(), String> {
        self.pending_textures.append(output.textures_delta);
        let Some(bar) = self.bar.as_mut() else {
            return Ok(());
        };
        if !bar.configured {
            return Ok(());
        }
        let (w, h) = (
            self.size.0 * bar.scale as u32,
            self.size.1 * bar.scale as u32,
        );
        let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
            return Ok(());
        };
        if bar.egl.is_none() {
            let surface_ptr = NonNull::new(bar.layer.wl_surface().id().as_ptr().cast::<c_void>())
                .ok_or("no wl_surface pointer")?;
            let raw = RawWindowHandle::Wayland(WaylandWindowHandle::new(surface_ptr));
            let attributes = SurfaceAttributesBuilder::<WindowSurface>::new().build(raw, nw, nh);
            // SAFETY: the wl_surface lives in `bar` and outlives this EGL surface (see hide).
            let surface = unsafe { gl.display.create_window_surface(&gl.config, &attributes) }
                .map_err(|e| format!("EGL surface: {e}"))?;
            bar.egl = Some(surface);
        }
        let Some(surface) = bar.egl.as_ref() else {
            return Ok(());
        };
        gl.context
            .make_current(surface)
            .map_err(|e| format!("EGL make current: {e}"))?;
        surface.resize(&gl.context, nw, nh);
        let ppp = bar.scale as f32;
        let primitives = ctx.tessellate(output.shapes, ppp);
        let mut textures = std::mem::take(&mut self.pending_textures);
        gl.painter.clear([w, h], [0.0, 0.0, 0.0, 0.0]);
        gl.painter
            .paint_and_update_textures([w, h], ppp, &primitives, &mut textures);
        surface
            .swap_buffers(&gl.context)
            .map_err(|e| format!("EGL swap: {e}"))?;
        Ok(())
    }

    fn our_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.bar
            .as_ref()
            .is_some_and(|b| b.layer.wl_surface() == surface)
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if let Some(bar) = self.bar.as_mut()
            && bar.layer.wl_surface() == surface
        {
            bar.scale = factor.max(1);
            surface.set_buffer_scale(bar.scale);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self
            .bar
            .as_ref()
            .is_some_and(|b| b.layer.wl_surface() == layer.wl_surface())
        {
            self.hide();
            self.dirty = true;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(bar) = self.bar.as_mut()
            && bar.layer.wl_surface() == layer.wl_surface()
        {
            bar.configured = true;
            let (w, h) = configure.new_size;
            if w > 0 && h > 0 {
                self.size = (w, h);
            }
            self.dirty = true;
        }
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Pointer => {
                if self.pointer.is_none()
                    && let Ok(ptr) = self.seat.get_pointer(qh, &seat)
                {
                    self.pointer = Some(ptr);
                }
            }
            // Raw wl_keyboard: the popup needs a few keys, not xkbcommon.
            Capability::Keyboard if self.keyboard.is_none() => {
                self.keyboard = Some(seat.get_keyboard(qh, ()));
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Pointer => {
                if let Some(ptr) = self.pointer.take() {
                    ptr.release();
                }
            }
            Capability::Keyboard => {
                if let Some(kbd) = self.keyboard.take() {
                    kbd.release();
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {
        if let Some(ptr) = self.pointer.take() {
            ptr.release();
        }
        if let Some(kbd) = self.keyboard.take() {
            kbd.release();
        }
    }
}

impl PointerHandler for State {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if !self.our_surface(&event.surface) {
                continue;
            }
            let pos = egui::pos2(event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.pointer_pos = Some(pos);
                    self.events.push(egui::Event::PointerMoved(pos));
                }
                PointerEventKind::Leave { .. } => {
                    self.pointer_pos = None;
                    self.events.push(egui::Event::PointerGone);
                }
                PointerEventKind::Press { button, .. }
                | PointerEventKind::Release { button, .. } => {
                    let button = match button {
                        BTN_LEFT => egui::PointerButton::Primary,
                        BTN_RIGHT => egui::PointerButton::Secondary,
                        _ => continue,
                    };
                    self.events.push(egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: matches!(event.kind, PointerEventKind::Press { .. }),
                        modifiers: self.modifiers,
                    });
                }
                PointerEventKind::Axis { .. } => {}
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { surface, .. } => {
                state.keyboard_focus = state.our_surface(&surface);
            }
            wl_keyboard::Event::Leave { .. } => state.keyboard_focus = false,
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                // The core modifier bits of every standard keymap.
                state.modifiers = egui::Modifiers {
                    shift: mods_depressed & 0x1 != 0,
                    ctrl: mods_depressed & 0x4 != 0,
                    alt: mods_depressed & 0x8 != 0,
                    command: mods_depressed & 0x4 != 0,
                    mac_cmd: false,
                };
                state
                    .events
                    .push(egui::Event::ModifiersChanged(state.modifiers));
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(key_state),
                ..
            } if state.keyboard_focus => {
                if let Some(key) = egui_key(key) {
                    state.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: key_state == wl_keyboard::KeyState::Pressed,
                        repeat: false,
                        modifiers: state.modifiers,
                    });
                }
            }
            // The keymap's fd closes as the event drops: the popup reads key codes.
            _ => {}
        }
    }
}

/// The keys the popup handles, from their evdev codes.
fn egui_key(code: u32) -> Option<egui::Key> {
    Some(match code {
        1 => egui::Key::Escape,
        15 => egui::Key::Tab,
        28 | 96 => egui::Key::Enter,
        57 => egui::Key::Space,
        103 => egui::Key::ArrowUp,
        105 => egui::Key::ArrowLeft,
        106 => egui::Key::ArrowRight,
        108 => egui::Key::ArrowDown,
        _ => return None,
    })
}

fn pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills both fds on success, which OwnedFd then owns.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(format!("pipe: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: both fds were just opened and nothing else owns them.
    Ok(unsafe {
        (
            std::os::fd::FromRawFd::from_raw_fd(fds[0]),
            std::os::fd::FromRawFd::from_raw_fd(fds[1]),
        )
    })
}

fn drain(fd: &OwnedFd) {
    let mut buf = [0u8; 64];
    // SAFETY: reads into a live buffer from a non-blocking pipe this owns.
    while unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
}

/// Wait up to `timeout` for either fd to become readable.
fn poll2(a: i32, b: i32, timeout: Duration) -> (bool, bool) {
    let mut fds = [
        libc::pollfd {
            fd: a,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: b,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    // SAFETY: both pollfds are live for the call.
    let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
    if n <= 0 {
        return (false, false);
    }
    (fds[0].revents != 0, fds[1].revents != 0)
}

delegate_compositor!(State);
delegate_output!(State);
delegate_seat!(State);
delegate_pointer!(State);
delegate_layer!(State);
delegate_registry!(State);

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

#[cfg(test)]
mod tests {
    use super::keep_on_output;

    #[test]
    fn a_bar_that_grew_moves_in_from_the_edge() {
        let output = Some((1920, 1080));
        assert_eq!(keep_on_output((1400, 500), (450, 52), output), (1400, 500));
        assert_eq!(keep_on_output((1400, 500), (978, 52), output), (942, 500));
        assert_eq!(keep_on_output((-5, 1070), (450, 52), output), (0, 1028));
        assert_eq!(keep_on_output((10, 10), (2500, 52), output), (0, 10));
    }
}
