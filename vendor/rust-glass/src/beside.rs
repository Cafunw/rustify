//! Windows beside the main one. Each has its own input, state and surface, and draws with the fonts,
//! glyphs, images and shaders of the main window, so another one costs little more than its pixels.

use std::sync::Arc;

use winit::window::Window;

use crate::app::{FrameInfo, run_frames, send_images};
use crate::context::Context;
use crate::geometry::Vec2;
use crate::gpu::Renderer;
use crate::input::Event;
use crate::text::Seat;

/// A window beside the main one, as the application wants it right now. See
/// [`App::windows`](crate::App::windows).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowSpec {
    /// Tells it apart from the others. A window with a new key is opened.
    pub key: &'static str,
    /// Title, which the system shows in lists of windows.
    pub title: String,
    /// Size in points. The person may change it; it applies again when this value changes.
    pub size: (f32, f32),
    /// Smallest size in points.
    pub min_size: (f32, f32),
    /// Its upper left corner in pixels of the desktop, which is all monitors together. `None` leaves
    /// the place to the system. Applies again when the value changes. Wayland does not have it.
    pub at: Option<(i32, i32)>,
    /// The desktop shows where nothing is painted. Whether that worked is in
    /// [`WindowInfo::see_through`].
    pub see_through: bool,
    /// Stays above the windows of other programs. Wayland does not have it.
    pub on_top: bool,
    /// The pointer goes through it, to whatever is below.
    pub click_through: bool,
    /// It takes the keyboard when it opens.
    pub takes_focus: bool,
    /// The person may change its size.
    pub resizable: bool,
    /// It has a button of its own in the task bar. Windows and X11 only.
    pub in_taskbar: bool,
    /// It fills the monitor that it is on.
    pub full_screen: bool,
    /// Radius of its corners in points, as in [`App::corner_radius`](crate::App::corner_radius).
    /// Windows 11 rounds one that has any its own way, with a shadow.
    pub corner: f32,
    /// Another number than before draws the window again, for news that it did not ask for itself.
    pub news: u64,
}

impl Default for WindowSpec {
    fn default() -> Self {
        Self {
            key: "",
            title: String::new(),
            size: (480.0, 320.0),
            min_size: (120.0, 40.0),
            at: None,
            see_through: false,
            on_top: false,
            click_through: false,
            takes_focus: false,
            resizable: true,
            in_taskbar: false,
            full_screen: false,
            corner: 0.0,
            news: 0,
        }
    }
}

/// A monitor. Places and sizes are in pixels of the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// Upper left corner.
    pub at: (i32, i32),
    /// Width and height.
    pub size: (u32, u32),
    /// Upper left corner of the part that task bars leave free. All of it where the system does not tell.
    pub free_at: (i32, i32),
    /// Width and height of that part.
    pub free_size: (u32, u32),
    /// Pixels per point.
    pub scale: f64,
    /// The one with the task bar.
    pub primary: bool,
}

/// Where a window is, in pixels of the desktop, and its size in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowPlace {
    /// Upper left corner. `None` where the system does not tell, as on Wayland.
    pub at: Option<(i32, i32)>,
    /// Width and height in points.
    pub size: (f32, f32),
    /// It fills its monitor, so the values are not those to come back to.
    pub filled: bool,
}

/// What an application is told about a window beside the main one while it draws it.
pub struct WindowInfo<'a> {
    /// The window, to move it with [`Window::drag_window`]. `None` in
    /// [`Headless`](crate::headless::Headless).
    pub window: Option<&'a Arc<Window>>,
    /// The desktop shows where nothing is painted. Without it there has to be a background.
    pub see_through: bool,
    /// Timings of its frames.
    pub frame: &'a FrameInfo,
}

/// The drawing side of such a window, the same with and without a real one.
pub(crate) struct Beside {
    pub ctx: Context,
    seat: Seat,
    pub renderer: Renderer,
    pub info: FrameInfo,
}

impl Beside {
    pub fn new(main: &Context, renderer: Renderer) -> Self {
        Self { ctx: Context::beside(main), seat: Seat::default(), renderer, info: FrameInfo::default() }
    }

    /// Runs the UI code of one frame, and hands what is new to the renderer of the main window.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        main: &mut Context,
        draws: &mut Renderer,
        size: Vec2,
        ppp: f32,
        time: f64,
        events: &[Event],
        run: &mut dyn FnMut(&mut Context, &FrameInfo),
    ) {
        self.ctx.follow(main);
        self.ctx.trade(main);
        self.ctx.text.sit(&mut self.seat);
        self.ctx.text.scale(ppp);
        let info = self.info;
        self.ctx.toasts_in_main = false;
        run_frames(&mut self.ctx, size, ppp, time, events, &mut |ctx| run(ctx, &info));
        if self.ctx.toasts_in_main {
            // Those that come while the main window is hidden would all be there at once later.
            const MOST: usize = 3;
            let mut all = main.take_toasts();
            all.append(&mut self.ctx.take_toasts());
            all.drain(..all.len().saturating_sub(MOST));
            main.put_toasts(all)
        }
        send_images(draws, &mut self.ctx);
        self.ctx.text.sit(&mut self.seat);
        self.ctx.trade(main);
    }

    /// Whether the frame looks different from the last one.
    pub fn changed(&mut self, draws: &mut Renderer, w: u32, h: u32) -> bool {
        draws.lend(&mut self.renderer);
        let changed = self.renderer.changed(&self.ctx.paint.data, w, h);
        draws.take_back(&mut self.renderer);
        changed
    }

    pub fn render(&mut self, draws: &mut Renderer, view: &wgpu::TextureView, w: u32, h: u32) {
        draws.lend(&mut self.renderer);
        self.renderer.render(&self.ctx.paint.data, view, w, h);
        draws.take_back(&mut self.renderer);
        self.info.gpu = self.renderer.frame_stats;
    }
}
