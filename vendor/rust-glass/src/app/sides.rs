//! The windows beside the main one: opening and closing them, their input, and when they draw.

use super::*;
use crate::beside::Beside;
use winit::window::WindowLevel;

/// One of them, open.
pub(super) struct Side {
    /// What the app wanted last.
    spec: WindowSpec,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    window: Arc<Window>,
    draws: Beside,
    /// As in [`Live`].
    corner: f32,
    see_through: bool,
    cursor: Cursor,
    hand: Option<CustomCursor>,
    access: accesskit_winit::Adapter,
    events: Vec<Event>,
    last: Instant,
    wake_at: Option<Instant>,
    redraw: bool,
    exposed: bool,
    paced: Paced,
    /// When the refresh rate of the display is read again.
    look_at: Instant,
    /// Where it is, as the app knows it.
    place: Option<WindowPlace>,
}

impl Side {
    pub fn id(&self) -> WindowId {
        self.window.id()
    }
    fn filled(&self) -> bool {
        self.window.fullscreen().is_some() || self.window.is_maximized()
    }
    /// Makes the window what `spec` says, where that is new. What the person did to it since stays.
    fn apply(&mut self, spec: WindowSpec) {
        let (w, old) = (&self.window, &self.spec);
        if spec.title != old.title {
            w.set_title(&spec.title)
        }
        if spec.min_size != old.min_size {
            w.set_min_inner_size(Some(LogicalSize::new(spec.min_size.0, spec.min_size.1)))
        }
        if spec.resizable != old.resizable {
            w.set_resizable(spec.resizable)
        }
        if spec.full_screen != old.full_screen {
            w.set_fullscreen(spec.full_screen.then_some(winit::window::Fullscreen::Borderless(None)))
        }
        if spec.size != old.size && self.place.is_none_or(|p| p.size != spec.size) {
            let _ = w.request_inner_size(LogicalSize::new(spec.size.0, spec.size.1));
        }
        if let Some((x, y)) = spec.at.filter(|at| spec.at != old.at && self.place.is_none_or(|p| p.at != Some(*at))) {
            w.set_outer_position(PhysicalPosition::new(x, y))
        }
        if spec.on_top != old.on_top {
            w.set_window_level(level(&spec))
        }
        if spec.click_through != old.click_through {
            pass_through(w, &spec)
        }
        // Any of these has the system write all styles of the window anew.
        keep_out_of_lists(w, &spec);
        self.redraw |= spec != self.spec;
        self.spec = spec
    }
}

fn level(spec: &WindowSpec) -> WindowLevel {
    if spec.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }
}

fn pass_through(window: &Window, spec: &WindowSpec) {
    if let Err(e) = window.set_cursor_hittest(!spec.click_through) {
        log::warn!("the pointer does not go through {}: {e}", spec.key)
    }
    #[cfg(windows)]
    if spec.click_through
        && let Some(h) = handle(window)
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetLayeredWindowAttributes(window: isize, key: u32, alpha: u8, flags: u32) -> i32;
        }
        const ALPHA: u32 = 2;
        // Letting the pointer through makes it a layered window, and one that was never told how opaque it
        // is may not show at all.
        // SAFETY: the window lives on this thread.
        unsafe { SetLayeredWindowAttributes(h, 0, 255, ALPHA) };
    }
}

#[cfg(windows)]
fn handle(window: &Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Takes a window out of the task bar and out of Alt+Tab.
#[cfg(windows)]
fn keep_out_of_lists(window: &Window, spec: &WindowSpec) {
    use winit::platform::windows::WindowExtWindows;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongW(window: isize, index: i32) -> i32;
        fn SetWindowLongW(window: isize, index: i32, value: i32) -> i32;
    }
    const EX_STYLE: i32 = -20;
    const TOOL: i32 = 0x80;
    const APP: i32 = 0x40000;
    if spec.in_taskbar {
        return;
    }
    if let Some(h) = handle(window) {
        // SAFETY: the window lives on this thread, and only two flags of its style change.
        unsafe {
            let style = GetWindowLongW(h, EX_STYLE);
            SetWindowLongW(h, EX_STYLE, style & !APP | TOOL);
        }
    }
    window.set_skip_taskbar(true)
}
#[cfg(not(windows))]
fn keep_out_of_lists(_: &Window, _: &WindowSpec) {}

/// The part of a monitor that task bars leave free, if the system tells.
#[cfg(windows)]
fn free_part(m: &winit::monitor::MonitorHandle) -> Option<[i32; 4]> {
    use winit::platform::windows::MonitorHandleExtWindows;
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        size: u32,
        whole: [i32; 4],
        free: [i32; 4],
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetMonitorInfoW(monitor: isize, info: *mut Info) -> i32;
    }
    let mut info = Info { size: size_of::<Info>() as u32, ..Default::default() };
    // SAFETY: the structure is the one that the function fills, and tells its own size.
    (unsafe { GetMonitorInfoW(m.hmonitor() as isize, &mut info) } != 0).then_some(info.free)
}
#[cfg(not(windows))]
fn free_part(m: &winit::monitor::MonitorHandle) -> Option<[i32; 4]> {
    let (at, size) = (m.position(), m.size());
    Some([at.x, at.y, at.x + size.width as i32, at.y + size.height as i32])
}

fn screens(el: &ActiveEventLoop) -> Vec<Screen> {
    let first = el.primary_monitor();
    let of = |m: winit::monitor::MonitorHandle| {
        // Fails for one that was just unplugged, where winit would panic below.
        let [x0, y0, x1, y1] = free_part(&m)?;
        Some(Screen {
            at: m.position().into(),
            size: m.size().into(),
            free_at: (x0, y0),
            free_size: ((x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32),
            scale: m.scale_factor(),
            primary: first.as_ref() == Some(&m),
        })
    };
    el.available_monitors().filter_map(of).collect()
}

/// The device, and the renderer that keeps the images and glyphs, while there are any.
fn drawing<'a>(live: &'a mut Option<Live>, parked: &'a mut Option<Parked>) -> Option<(&'a Gpu, &'a mut Renderer)> {
    match (live, parked) {
        (Some(l), _) => l.renderer.as_mut().map(|r| (&l.gpu, r)),
        (_, Some(p)) => p.renderer.as_mut().map(|r| (&p.gpu, r)),
        _ => None,
    }
}

impl<A: App> Host<A> {
    /// Opens and closes windows until they are those the app wants.
    pub(super) fn sync_sides(&mut self, el: &ActiveEventLoop) {
        let software = self.live.as_ref().is_some_and(|l| l.raster.is_some());
        let lost = match (&self.live, &self.parked) {
            (Some(l), _) => l.gpu.lost(),
            (_, Some(p)) => p.gpu.lost(),
            _ => return,
        };
        let wanted = if software { Vec::new() } else { self.app.windows(&|| screens(el)) };
        self.failed.retain(|key| wanted.iter().any(|w| w.key == *key));
        if lost {
            // They come back with the next device.
            self.sides.clear();
            self.spare = None;
            if !wanted.is_empty() && self.live.is_some() {
                self.restore();
            }
            return;
        }
        let mut n = 0;
        while n < self.sides.len() {
            if wanted.iter().any(|w| w.key == self.sides[n].spec.key) {
                n += 1;
                continue;
            }
            let side = self.sides.remove(n);
            let _ = side.window.set_visible(false);
            let mut draws = side.draws;
            draws.renderer.rest();
            self.spare = Some((side.config.format, side.see_through, draws.renderer))
        }
        for spec in wanted {
            let key = spec.key;
            if let Some(s) = self.sides.iter_mut().find(|s| s.spec.key == key) {
                s.apply(spec)
            } else if !self.failed.contains(&key) {
                match self.open_side(el, spec) {
                    Ok(side) => self.sides.push(side),
                    Err(e) => {
                        log::warn!("the window {key} stays closed: {e}");
                        self.failed.push(key);
                        self.app.window_closed(key)
                    }
                }
            }
        }
    }

    /// Gets back what keeps the images while the main window is hidden and has given up everything.
    fn wake_drawing(&mut self) {
        if !self.asleep {
            return;
        }
        if self.live.is_some() {
            self.wake();
        } else if let Some(p) = &mut self.parked {
            p.renderer = Some(Renderer::new(&p.gpu, p.config.format, self.app.see_through()));
            self.asleep = false;
            self.app.awake(&mut self.ctx)
        }
    }

    fn open_side(&mut self, el: &ActiveEventLoop, spec: WindowSpec) -> Result<Side, String> {
        self.wake_drawing();
        let spare = self.spare.take();
        let (gpu, main) = drawing(&mut self.live, &mut self.parked).ok_or("nothing to draw with")?;
        let clear = spec.see_through || spec.corner > 0.0 && !cfg!(windows);
        let mut attrs = Window::default_attributes()
            .with_title(&spec.title)
            .with_decorations(false)
            .with_transparent(clear)
            .with_resizable(spec.resizable)
            .with_inner_size(LogicalSize::new(spec.size.0, spec.size.1))
            .with_min_inner_size(LogicalSize::new(spec.min_size.0, spec.min_size.1))
            .with_window_level(level(&spec))
            .with_active(spec.takes_focus)
            // Shown after the first frame, so there is no flash.
            .with_visible(false);
        if let Some((x, y)) = spec.at {
            attrs = attrs.with_position(PhysicalPosition::new(x, y))
        }
        if let Some(i) = &self.options.icon {
            attrs = attrs.with_window_icon(winit::window::Icon::from_rgba(i.rgba.clone(), i.width, i.height).ok())
        }
        #[cfg(windows)]
        let attrs = {
            use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
            let round = spec.corner > 0.0 && !spec.see_through;
            let attrs = attrs
                .with_skip_taskbar(!spec.in_taskbar)
                .with_undecorated_shadow(round)
                .with_corner_preference(if round { CornerPreference::Round } else { CornerPreference::DoNotRound })
                // Only DirectComposition shows anything without that bitmap, and lets the desktop through.
                .with_no_redirection_bitmap(clear && gpu.adapter.get_info().backend == wgpu::Backend::Dx12);
            if spec.see_through { attrs.with_border_color(None) } else { attrs }
        };
        #[cfg(target_os = "linux")]
        let attrs = {
            use winit::platform::{wayland::WindowAttributesExtWayland, x11::{WindowAttributesExtX11, WindowType}};
            let app = &self.options.app_id;
            let attrs = WindowAttributesExtWayland::with_name(attrs, app, app);
            if spec.in_taskbar { attrs } else { attrs.with_x11_window_type(vec![WindowType::Utility]) }
        };
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        // Must exist before the window is shown.
        let access = accesskit_winit::Adapter::with_event_loop_proxy(el, &window, self.proxy.clone());
        if spec.at.is_some() {
            // The size was counted in points of the monitor it was made on, which may be another one.
            let _ = window.request_inner_size(LogicalSize::new(spec.size.0, spec.size.1));
        }
        let surface = gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps.formats.iter().copied().find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm));
        let format = format.or(caps.formats.first().copied()).ok_or("the surface has no format")?;
        let size = window.inner_size();
        let mut config = surface.get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1)).ok_or("the surface is not supported by the adapter")?;
        config.format = format;
        config.present_mode = if self.options.vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
        // As for the main window.
        config.desired_maximum_frame_latency = if cfg!(target_os = "macos") { 2 } else { 1 };
        let corner = if clear { round_corners(&window, &caps, &mut config, spec.corner, spec.see_through) } else { 0.0 };
        let see_through = spec.see_through && !matches!(config.alpha_mode, wgpu::CompositeAlphaMode::Auto | wgpu::CompositeAlphaMode::Opaque);
        surface.configure(&gpu.device, &config);
        let renderer = match spare {
            Some((f, s, mut r)) if (f, s) == (format, see_through) => {
                r.forget();
                r
            }
            _ => main.beside(format, see_through),
        };
        if spec.full_screen {
            window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)))
        }
        if spec.click_through {
            pass_through(&window, &spec)
        }
        let now = Instant::now();
        let mut side = Side {
            draws: Beside::new(&self.ctx, renderer),
            hand: hand(el, &window),
            spec,
            surface,
            config,
            window,
            corner,
            see_through,
            cursor: Cursor::Default,
            access,
            events: Vec::new(),
            last: now,
            wake_at: None,
            redraw: true,
            exposed: true,
            paced: Paced::No,
            look_at: now,
            place: None,
        };
        self.draw_side(&mut side);
        keep_out_of_lists(&side.window, &side.spec);
        side.window.set_visible(true);
        keep_out_of_lists(&side.window, &side.spec);
        if side.spec.takes_focus {
            side.window.focus_window()
        }
        side.exposed = true;
        side.redraw = true;
        Ok(side)
    }

    /// Draws a frame of one of them.
    fn draw_side(&mut self, side: &mut Side) {
        let Some((gpu, main)) = drawing(&mut self.live, &mut self.parked) else { return };
        let PhysicalSize { width, height } = side.window.inner_size();
        if width == 0 || height == 0 || gpu.lost() {
            return;
        }
        if (width, height) != (side.config.width, side.config.height) {
            (side.config.width, side.config.height) = (width, height);
            side.surface.configure(&gpu.device, &side.config);
            side.exposed = true;
        }
        let now = Instant::now();
        if now >= side.look_at {
            side.look_at = now + Duration::from_secs(2);
            let hz = side.window.current_monitor().and_then(|m| m.refresh_rate_millihertz());
            side.draws.info.refresh_hz = hz.unwrap_or(0) as f32 / 1000.0
        }
        side.last = now;
        side.wake_at = None;
        side.paced = Paced::No;
        let stats = side.draws.renderer.poll_stats();
        side.draws.ctx.apply_stats(stats);
        let key = side.spec.key;
        let ppp = pixels_per_point(PhysicalSize { width, height }, side.window.scale_factor(), self.app.window_zoom(key), side.spec.min_size);
        let mut events = std::mem::take(&mut side.events);
        // A new scale moves everything under a pointer that rests.
        let old = side.draws.ctx.pixels_per_point;
        if old != ppp
            && let Some(p) = side.draws.ctx.input.pointer
        {
            events.insert(0, Event::PointerMoved(p * (old / ppp)));
        }
        let (app, window, see_through) = (&mut self.app, &side.window, side.see_through);
        let size = vec2(width as f32, height as f32) / ppp;
        side.draws.update(&mut self.ctx, main, size, ppp, (now - self.start).as_secs_f64(), &events, &mut |ctx, frame| {
            app.update_window(key, ctx, &WindowInfo { window: Some(window), see_through, frame })
        });
        // They mean the main window, whichever one asked.
        self.ctx.host_commands.append(&mut side.draws.ctx.host_commands);
        let ctx = &side.draws.ctx;
        if ctx.accessibility() {
            let title = &side.spec.title;
            side.access.update_if_active(|| ctx.access_update(title))
        }
        let ui_ms = now.elapsed().as_secs_f32() * 1000.0;
        side.wake_at = ctx.repaint_deadline().map(|at| self.start + Duration::from_secs_f64(at.max(0.0)));
        side.redraw = ctx.wants_repaint();
        let encode = Instant::now();
        if !side.draws.changed(main, width, height) && !side.exposed {
            side.draws.info.gpu = side.draws.renderer.frame_stats;
            side.paced = Paced::Same;
        } else {
            use wgpu::CurrentSurfaceTexture as C;
            let frame = match side.surface.get_current_texture() {
                C::Success(t) => t,
                C::Suboptimal(t) => {
                    side.config.width = 0;
                    t
                }
                C::Outdated | C::Lost => {
                    side.surface.configure(&gpu.device, &side.config);
                    side.draws.renderer.forget();
                    (side.exposed, side.redraw) = (true, true);
                    return;
                }
                C::Occluded => {
                    side.draws.renderer.forget();
                    side.exposed = true;
                    side.redraw = false;
                    side.wake_at = Some(now + COVERED_INTERVAL);
                    return;
                }
                _ => {
                    side.draws.renderer.forget();
                    side.exposed = true;
                    side.redraw = side.window.is_minimized() != Some(true);
                    return;
                }
            };
            let view = frame.texture.create_view(&Default::default());
            side.draws.renderer.corner = if side.corner <= 0.0 || side.filled() { 0.0 } else { side.corner * ppp };
            side.draws.render(main, &view, width, height);
            side.window.pre_present_notify();
            gpu.queue.present(frame);
            side.paced = Paced::Display;
            side.exposed = false;
        }
        let (info, encode_ms) = (&mut side.draws.info, encode.elapsed().as_secs_f32() * 1000.0);
        (info.ui_ms, info.encode_ms) = (ui_ms, encode_ms);
        info.last = FrameTimes { ui_ms, encode_ms, gpu_ms: info.gpu.gpu_ms_last, interval_ms: 0.0 };
        if side.cursor != side.draws.ctx.cursor {
            side.cursor = side.draws.ctx.cursor;
            show_cursor(&side.window, side.cursor, side.hand.as_ref())
        }
    }

    /// Takes an event of one of them.
    pub(super) fn side_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        let Some(n) = self.sides.iter().position(|s| s.id() == id) else { return };
        let mut side = self.sides.remove(n);
        side.access.process_event(&side.window, &ev);
        let (key, size) = (side.spec.key, side.window.inner_size());
        let ppp = pixels_per_point(size, side.window.scale_factor(), self.app.window_zoom(key), side.spec.min_size);
        match ev {
            WindowEvent::RedrawRequested => {
                side.redraw = false;
                self.draw_side(&mut side)
            }
            WindowEvent::CloseRequested => self.app.window_closed(key),
            WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Occluded(false) => {
                if matches!(ev, WindowEvent::ScaleFactorChanged { .. }) {
                    side.hand = hand(el, &side.window)
                }
                if !matches!(ev, WindowEvent::Moved(_)) {
                    (side.exposed, side.redraw) = (true, true)
                }
                side.look_at = Instant::now();
                self.tell_place(&mut side)
            }
            ev => {
                let held = side.draws.ctx.input.modifiers;
                let clipboard = &mut self.clipboard;
                side.redraw |= take_input(ev, ppp, &mut side.events, held, &mut || paste(el, clipboard))
            }
        }
        self.sides.insert(n, side)
    }

    fn tell_place(&mut self, side: &mut Side) {
        let w = &side.window;
        // Windows moves a minimized window far away.
        if w.is_minimized() == Some(true) {
            return;
        }
        let size = w.inner_size().to_logical::<f32>(w.scale_factor());
        let at = w.outer_position().ok().map(|p| (p.x, p.y));
        let place = WindowPlace { at, size: (size.width, size.height), filled: side.filled() };
        if side.place != Some(place) {
            side.place = Some(place);
            self.app.window_moved(side.spec.key, place)
        }
    }

    /// Takes what a screen reader asks of one of them.
    pub(super) fn side_access(&mut self, id: WindowId, ev: &accesskit_winit::WindowEvent) {
        if let Some(side) = self.sides.iter_mut().find(|s| s.id() == id) {
            hear(ev, &mut side.draws.ctx, &mut side.events);
            side.redraw = true
        }
    }

    /// Asks for the frames that are due. Returns when to look again.
    pub(super) fn pace_sides(&mut self, now: Instant) -> Option<Instant> {
        let limit = self.app.frame_limit();
        let mut until: Option<Instant> = None;
        for s in &mut self.sides {
            let mut look = |at: Instant| until = Some(until.map_or(at, |u| u.min(at)));
            if s.wake_at.is_some_and(|at| at <= now) {
                s.wake_at = None;
                s.redraw = true
            }
            if s.redraw {
                match frame_interval(limit, s.paced, s.draws.info.refresh_hz).map(|dt| s.last + dt) {
                    Some(ready) if now < ready => look(ready),
                    _ => s.window.request_redraw(),
                }
                continue;
            }
            if let Some(at) = s.wake_at {
                look(at)
            }
            // Nothing to draw, but measurements may still be on their way.
            if s.draws.renderer.stats_pending() {
                let stats = s.draws.renderer.poll_stats();
                if s.draws.ctx.apply_stats(stats) {
                    s.window.request_redraw()
                }
                look(now + Duration::from_millis(8))
            }
        }
        until
    }
}
