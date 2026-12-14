//! The window and its drawing loop: winit + OpenGL (glutin) + egui, without eframe.
//!
//! Why not eframe: a trailer behind the home screen changes 30 times a second while everything drawn over it
//! stays still. eframe can only show a new video picture by running the whole interface again (layout,
//! turning shapes into triangles, uploading them). This loop keeps the triangles of the last pass and, when
//! only the video moved, draws those again with the new picture: a small fraction of the work.
//!
//! Otherwise it does what eframe's glow backend does for a single window: the window starts hidden and is
//! shown after the first picture (no white flash), egui passes run when egui asks for one (input, animations,
//! timers, other threads), only the app logic runs while the window is minimized, and closing works through
//! egui's close event so the app can save first.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{ViewportId, ViewportInfo};
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

/// Why the loop woke up from another thread.
#[derive(Debug)]
pub enum Wake {
    /// egui wants a pass at this time (input from a worker thread, a timer, an animation)
    Pass(Instant),
    /// a video picture was decoded while none was waiting
    Video,
}

/// A handle other threads use to wake the loop when a video picture is ready.
#[derive(Clone)]
pub struct Waker(EventLoopProxy<Wake>);

impl Waker {
    pub fn video(&self) {
        let _ = self.0.send_event(Wake::Video);
    }
}

/// What the loop needs from the GPU side when the app makes its own textures.
pub struct Gfx<'a> {
    pub gl: &'a Arc<glow::Context>,
    pub painter: &'a mut egui_glow::Painter,
}

/// What a video-only redraw did.
pub enum VideoStep {
    /// no new picture was due after all
    Nothing,
    /// a new picture is in its texture: drawing the last pass's triangles again shows it
    NewFrame,
    /// something besides the picture changed (first picture, new size, an error): run a full pass
    NeedsPass,
}

/// The app inside the window.
pub trait Content {
    /// Runs on every pass, including while the window is minimized (nothing is drawn then).
    fn logic(&mut self, ctx: &egui::Context, hwnd: isize);
    /// Draws. Only while the window can be seen.
    fn ui(&mut self, ui: &mut egui::Ui, gfx: &mut Gfx<'_>);
    /// When the next video picture is due, if a video is showing.
    fn video_due(&self, now: Instant) -> Option<Instant>;
    /// Puts the due video picture into its texture.
    fn video_step(&mut self, gfx: &mut Gfx<'_>) -> VideoStep;
    fn clear_color(&self) -> [f32; 4];
    /// The window is about to close (after the app saw the close event in `logic`).
    fn on_exit(&mut self) {}
}

/// Opens the window and runs until it closes.
pub fn run<C: Content + 'static>(
    builder: egui::ViewportBuilder,
    ctx: egui::Context,
    make: impl FnOnce(&egui::Context, Waker) -> C + 'static,
) -> Result<(), String> {
    let event_loop = EventLoop::<Wake>::with_user_event().build().map_err(|e| format!("event loop: {e}"))?;
    let proxy = event_loop.create_proxy();
    {
        let proxy = proxy.clone();
        ctx.set_request_repaint_callback(move |info| {
            let at = Instant::now().checked_add(info.delay).unwrap_or_else(|| Instant::now() + Duration::from_secs(3600));
            let _ = proxy.send_event(Wake::Pass(at));
        });
    }
    let content = make(&ctx, Waker(proxy));
    let mut runner = Runner {
        ctx,
        content,
        builder,
        win: None,
        start: Instant::now(),
        next_pass: Some(Instant::now()),
        pending: egui::RawInput::default(),
        error: None,
        exiting: false,
    };
    event_loop.run_app(&mut runner).map_err(|e| format!("event loop: {e}"))?;
    match runner.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

struct Win {
    window: Arc<Window>,
    hwnd: isize,
    gl_ctx: PossiblyCurrentContext,
    surface: Surface<WindowSurface>,
    gl: Arc<glow::Context>,
    painter: egui_glow::Painter,
    state: egui_winit::State,
    info: ViewportInfo,
    actions: Vec<egui_winit::ActionRequested>,
    /// the last full pass's triangles, drawn again when only the video changed
    cached: Vec<egui::ClippedPrimitive>,
    cached_ppp: f32,
    shown: bool,
}

struct Runner<C: Content> {
    ctx: egui::Context,
    content: C,
    builder: egui::ViewportBuilder,
    win: Option<Win>,
    start: Instant,
    /// when egui wants its next pass
    next_pass: Option<Instant>,
    /// input that a logic-only pass (minimized window) didn't use up, for the next full pass
    pending: egui::RawInput,
    error: Option<String>,
    exiting: bool,
}

fn earliest(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, None) => x,
        (None, y) => y,
    }
}

impl<C: Content> Runner<C> {
    fn want_pass(&mut self, at: Instant) {
        self.next_pass = earliest(self.next_pass, Some(at));
    }

    fn create(&mut self, event_loop: &ActiveEventLoop) -> Result<Win, String> {
        // full screen is applied once the window is shown (see `pass`): asked for at creation, while the window is
        // hidden, Windows drops it but winit still believes it, and would then ignore the real request as no change
        let mut builder = self.builder.clone();
        builder.fullscreen = None;
        let attrs = egui_winit::create_winit_window_attributes(&self.ctx, builder.clone()).with_visible(false);
        let template = ConfigTemplateBuilder::new().prefer_hardware_accelerated(None).with_depth_size(0).with_stencil_size(0).with_transparency(false);
        let display_builder = glutin_winit::DisplayBuilder::new().with_preference(glutin_winit::ApiPreference::FallbackEgl).with_window_attributes(Some(attrs));
        // glutin hands the config picker every match; there is always at least one when `build` succeeds
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            display_builder.build(event_loop, template, |mut configs| configs.next().expect("an OpenGL configuration"))
        }))
        .map_err(|_| "no OpenGL configuration".to_string())?
        .map_err(|e| format!("OpenGL display: {e}"))?;
        let (window, config) = built;
        let window = window.ok_or("no window")?;
        egui_winit::apply_viewport_builder_to_window(&self.ctx, &window, &builder);
        let raw = window.window_handle().map_err(|e| format!("window handle: {e}"))?.as_raw();
        let hwnd = match raw {
            RawWindowHandle::Win32(w) => w.hwnd.get(),
            _ => 0,
        };
        let display = config.display();
        let tries = [
            ContextAttributesBuilder::new().build(Some(raw)),
            ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(None)).build(Some(raw)),
            ContextAttributesBuilder::new().with_profile(GlProfile::Compatibility).build(Some(raw)),
        ];
        let mut last = String::new();
        let mut not_current = None;
        for a in &tries {
            // SAFETY: `raw` is this live window's handle.
            match unsafe { display.create_context(&config, a) } {
                Ok(c) => {
                    not_current = Some(c);
                    break;
                }
                Err(e) => last = e.to_string(),
            }
        }
        let not_current = not_current.ok_or_else(|| format!("OpenGL context: {last}"))?;
        let (w, h): (u32, u32) = window.inner_size().into();
        let surface_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(raw, NonZeroU32::new(w).unwrap_or(NonZeroU32::MIN), NonZeroU32::new(h).unwrap_or(NonZeroU32::MIN));
        // SAFETY: `raw` is this live window's handle; the surface is dropped before the window.
        let surface = unsafe { display.create_window_surface(&config, &surface_attrs) }.map_err(|e| format!("OpenGL surface: {e}"))?;
        let gl_ctx = not_current.make_current(&surface).map_err(|e| format!("OpenGL make current: {e}"))?;
        // wait for the screen's refresh when swapping (no tearing, no drawing faster than the screen)
        let _ = surface.set_swap_interval(&gl_ctx, SwapInterval::Wait(NonZeroU32::MIN));
        // SAFETY: the context is current on this thread; the loader returns its function pointers.
        let gl = Arc::new(unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) });
        let painter = egui_glow::Painter::new(gl.clone(), "", None, true).map_err(|e| format!("OpenGL painter: {e}"))?;
        let state = egui_winit::State::new(self.ctx.clone(), ViewportId::ROOT, event_loop, Some(window.scale_factor() as f32), event_loop.system_theme(), Some(painter.max_texture_side()));
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
        Ok(Win {
            window: Arc::new(window),
            hwnd,
            gl_ctx,
            surface,
            gl,
            painter,
            state,
            info,
            actions: Vec::new(),
            cached: Vec::new(),
            cached_ppp: 1.0,
            shown: false,
        })
    }

    /// Draws what is due: a full egui pass, or only the new video picture over the last pass's triangles.
    fn redraw(&mut self, event_loop: &ActiveEventLoop, os_asked: bool) {
        let now = Instant::now();
        if self.next_pass.is_some_and(|t| t <= now) {
            self.next_pass = None;
            self.pass(event_loop);
            return;
        }
        let Some(win) = self.win.as_mut() else { return };
        let visible = win.info.visible().unwrap_or(true);
        if visible && self.content.video_due(now).is_some_and(|t| t <= now) {
            crate::hang::at("trailer: next picture");
            let mut gfx = Gfx { gl: &win.gl, painter: &mut win.painter };
            match self.content.video_step(&mut gfx) {
                VideoStep::NewFrame => self.paint_cached(),
                VideoStep::NeedsPass => self.pass(event_loop),
                VideoStep::Nothing => {}
            }
            return;
        }
        if os_asked && visible {
            // Windows wants the window painted (uncovered, restored): the last picture is still right
            if win.cached.is_empty() {
                self.pass(event_loop);
            } else {
                self.paint_cached();
            }
        }
    }

    fn paint_cached(&mut self) {
        let clear = self.content.clear_color();
        let Some(win) = self.win.as_mut() else { return };
        let size: [u32; 2] = win.window.inner_size().into();
        if size[0] == 0 || size[1] == 0 {
            return;
        }
        crate::hang::at("trailer: paint");
        win.painter.clear(size, clear);
        win.painter.paint_primitives(size, win.cached_ppp, &win.cached);
        if let Err(e) = win.surface.swap_buffers(&win.gl_ctx) {
            gs_core::log::error(&format!("swap: {e}"));
        }
    }

    /// One egui pass: logic, then (when the window can be seen) the interface, painted and shown.
    fn pass(&mut self, event_loop: &ActiveEventLoop) {
        if self.pass_inner() {
            self.close(event_loop);
        }
    }

    /// Returns true when the window should close.
    fn pass_inner(&mut self) -> bool {
        let clear = self.content.clear_color();
        let fullscreen = &(self.builder.fullscreen == Some(true));
        let Runner { ctx, content, win, start, pending, next_pass, .. } = self;
        let Some(win) = win.as_mut() else { return false };
        egui_winit::update_viewport_info(&mut win.info, ctx, &win.window, false);
        let visible = win.info.visible().unwrap_or(true) || win.actions.iter().any(egui_winit::ActionRequested::wants_paint);
        let mut raw = std::mem::take(pending);
        raw.append(win.state.take_egui_input(&win.window));
        raw.time = Some(start.elapsed().as_secs_f64());
        raw.viewports = std::iter::once((ViewportId::ROOT, win.info.clone())).collect();
        let close_requested = raw.viewport().close_requested();
        let hwnd = win.hwnd;

        if !visible {
            // minimized or hidden: the app logic keeps ticking, nothing is drawn
            let out = ctx.run_logic(&raw, |ctx| content.logic(ctx, hwnd));
            // nothing was drawn, so the input waits for the next full pass (like eframe)
            *pending = raw;
            win.info.events.clear();
            win.state.handle_platform_output(&win.window, out.platform_output);
            let mut cancel = false;
            for (id, cmds) in out.viewport_commands {
                if id == ViewportId::ROOT {
                    cancel |= cmds.contains(&egui::ViewportCommand::CancelClose);
                    egui_winit::process_viewport_commands(ctx, &mut win.info, cmds, &win.window, &mut win.actions);
                }
            }
            if close_requested && !cancel {
                return true;
            }
            if !win.info.events.is_empty() {
                // a close asked for by the app is seen on the next pass
                *next_pass = earliest(*next_pass, Some(Instant::now()));
            }
            // don't spin while nothing can be seen (eframe sleeps 10 ms here)
            if let Some(t) = next_pass.as_mut() {
                *t = (*t).max(Instant::now() + Duration::from_millis(10));
            }
            return false;
        }

        let out = {
            let mut gfx = Gfx { gl: &win.gl, painter: &mut win.painter };
            ctx.run_ui(raw, |ui| {
                content.logic(ui.ctx(), hwnd);
                content.ui(ui, &mut gfx);
            })
        };
        win.info.events.clear();
        win.state.handle_platform_output(&win.window, out.platform_output);

        crate::hang::at("tessellate");
        let size: [u32; 2] = win.window.inner_size().into();
        let ppp = out.pixels_per_point;
        let prims = ctx.tessellate(out.shapes, ppp);
        let mut delta = out.textures_delta;
        if size[0] > 0 && size[1] > 0 {
            win.painter.clear(size, clear);
            crate::hang::at("paint");
            win.painter.paint_and_update_textures(size, ppp, &prims, &mut delta);
            let mut shots = Vec::new();
            for a in win.actions.drain(..) {
                if let egui_winit::ActionRequested::Screenshot(cb) = a {
                    shots.push(cb);
                }
            }
            if !shots.is_empty() {
                let image = Arc::new(win.painter.read_screen_rgba(size));
                for cb in shots {
                    cb.complete(image.clone());
                }
            }
            crate::hang::at("swap buffers");
            if let Err(e) = win.surface.swap_buffers(&win.gl_ctx) {
                gs_core::log::error(&format!("swap: {e}"));
            }
            if !win.shown {
                win.shown = true;
                win.window.set_visible(true);
                if *fullscreen {
                    // Windows ignores full screen asked for while the window is hidden, so it goes here
                    win.window.set_fullscreen(Some(winit::window::Fullscreen::Borderless(None)));
                }
            }
        } else {
            // textures still have to be created and freed
            win.painter.paint_and_update_textures([1, 1], ppp, &[], &mut delta);
        }
        win.cached = prims;
        win.cached_ppp = ppp;

        let mut cancel = false;
        for (id, vo) in out.viewport_output {
            if id == ViewportId::ROOT {
                cancel |= vo.commands.contains(&egui::ViewportCommand::CancelClose);
                egui_winit::process_viewport_commands(ctx, &mut win.info, vo.commands, &win.window, &mut win.actions);
                if vo.repaint_delay < Duration::from_secs(3600) {
                    *next_pass = earliest(*next_pass, Some(Instant::now() + vo.repaint_delay));
                }
            }
        }
        if close_requested && !cancel {
            return true;
        }
        if !win.info.events.is_empty() || !win.actions.is_empty() {
            *next_pass = earliest(*next_pass, Some(Instant::now()));
        }
        false
    }

    fn close(&mut self, event_loop: &ActiveEventLoop) {
        if !self.exiting {
            self.exiting = true;
            self.content.on_exit();
        }
        event_loop.exit();
    }
}

impl<C: Content> ApplicationHandler<Wake> for Runner<C> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let _pass = crate::hang::Pass::begin();
        if self.win.is_some() {
            return;
        }
        match self.create(event_loop) {
            Ok(w) => {
                self.win = Some(w);
                self.want_pass(Instant::now());
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: Wake) {
        let _pass = crate::hang::Pass::begin();
        match event {
            Wake::Pass(at) => self.want_pass(at),
            Wake::Video => {} // `about_to_wait` asks the app when the picture is due
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let _pass = crate::hang::Pass::begin();
        crate::hang::at("window event");
        let Some(win) = self.win.as_mut() else { return };
        let mut now_please = false;
        match &event {
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop, true);
                return;
            }
            WindowEvent::Resized(_) => {
                // the event can be stale; a 0 size means minimized
                let (w, h): (u32, u32) = win.window.inner_size().into();
                if let (Some(w), Some(h)) = (NonZeroU32::new(w), NonZeroU32::new(h)) {
                    win.surface.resize(&win.gl_ctx, w, h);
                    now_please = true;
                }
            }
            WindowEvent::CloseRequested => {
                win.info.events.push(egui::ViewportEvent::Close);
                self.next_pass = Some(Instant::now());
            }
            WindowEvent::Occluded(o) => win.info.occluded = Some(*o),
            _ => {}
        }
        crate::hang::at("window event: egui");
        let r = win.state.on_window_event(&win.window, &event);
        if r.repaint || now_please {
            self.want_pass(Instant::now());
        }
        if now_please {
            // Windows expects a resized window to be painted before the event returns (else it flickers)
            self.redraw(event_loop, false);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let _pass = crate::hang::Pass::begin();
        if self.exiting {
            return;
        }
        let now = Instant::now();
        let visible = self.win.as_ref().is_some_and(|w| w.info.visible().unwrap_or(true));
        let video = if visible { self.content.video_due(now) } else { None };
        match earliest(self.next_pass, video) {
            Some(t) if t <= now => {
                self.redraw(event_loop, false);
                // whatever is due next decides the sleep, so check again right away
                let now = Instant::now();
                let next = earliest(self.next_pass, if visible { self.content.video_due(now) } else { None });
                match next {
                    Some(t) if t <= now => event_loop.set_control_flow(ControlFlow::Poll),
                    Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
                    None => event_loop.set_control_flow(ControlFlow::Wait),
                }
            }
            Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(mut w) = self.win.take() {
            w.cached.clear();
            w.painter.destroy();
        }
    }
}
