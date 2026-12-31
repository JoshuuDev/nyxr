//! A second top-level window. It can outlive the chat surface (in the tray)
//! but never the watch. Its size, focus, shortcuts and cursor are independent.

use super::*;
use crate::canvas::Canvas;
use serde::{Deserialize, Serialize};
use winit::dpi::LogicalSize;
use winit::window::Fullscreen;

#[derive(Serialize, Deserialize)]
struct Geometry {
    size: [u32; 2],
    full: bool,
}

impl Geometry {
    fn load(app: &mut App) -> Self {
        let saved = std::fs::read(crate::config_dir().join("popout.json")).ok();
        let mut g: Self = saved
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Self { size: app.pop_size(), full: false });
        g.size[0] = g.size[0].clamp(360, 7680);
        g.size[1] = g.size[1].clamp(200, 4320);
        g
    }

    fn save(&self) -> std::io::Result<()> {
        let dir = crate::config_dir();
        crate::os::own_dir(&dir)?;
        let tmp = dir.join("popout.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, dir.join("popout.json"))
    }
}

pub(super) struct VideoWindow {
    win: Rc<Window>,
    surface: Surface,
    title: String,
    geometry: Geometry,
    mods: ModifiersState,
    cursor: Option<CursorIcon>,
    last: Rect,
    occluded: bool,
    empty: bool,
}

impl Drop for VideoWindow {
    fn drop(&mut self) {
        let _ = self.geometry.save();
    }
}

impl Win {
    pub(super) fn settle_pop(&mut self, el: &ActiveEventLoop) {
        let Some(title) = self.app.pop_title() else {
            self.pop = None;
            return;
        };
        if self.pop.is_none() {
            self.pop = VideoWindow::open(el, &mut self.app, &title);
        }
        let Some(video) = &mut self.pop else {
            self.app.watch_pop(false);
            return self.app.say("Couldn't open a window for the video.");
        };
        if video.title != title {
            video.win.set_title(&title);
            video.title = title;
            self.app.pop_redraw();
        }
        let full = self.app.pop_full() == Some(true);
        if video.geometry.full != full {
            video.geometry.full = full;
            video.win.set_fullscreen(full.then(|| Fullscreen::Borderless(video.win.current_monitor())));
        }
        let cursor = self.app.pop_cursor();
        if video.cursor != cursor {
            if let Some(icon) = cursor {
                video.win.set_cursor(icon);
            }
            video.win.set_cursor_visible(cursor.is_some());
            video.cursor = cursor;
        }
        if self.app.pop_dirty() {
            video.win.request_redraw();
        }
    }
}

impl VideoWindow {
    fn open(el: &ActiveEventLoop, app: &mut App, title: &str) -> Option<Self> {
        let geometry = Geometry::load(app);
        let [w, h] = geometry.size;
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(w, h))
            .with_min_inner_size(LogicalSize::new(360, 200))
            .with_fullscreen(geometry.full.then_some(Fullscreen::Borderless(None)));
        #[cfg(windows)]
        let attrs = crate::os::dress(attrs, true);
        #[cfg(not(windows))]
        let attrs = crate::os::dress(attrs);
        let win = Rc::new(el.create_window(attrs).ok()?);
        let ctx = softbuffer::Context::new(el.owned_display_handle()).ok()?;
        let surface = Surface::new(&ctx, win.clone()).ok()?;
        app.pop_set_full(geometry.full);
        Some(Self {
            win,
            surface,
            geometry,
            title: title.into(),
            mods: ModifiersState::empty(),
            cursor: Some(CursorIcon::Default),
            last: Rect::default(),
            occluded: false,
            empty: false,
        })
    }

    pub(super) fn id(&self) -> WindowId {
        self.win.id()
    }

    fn draw(&mut self, app: &mut App) -> Result<(), softbuffer::SoftBufferError> {
        let size = self.win.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Ok(()) };
        self.surface.resize(w, h)?;
        let mut buf = self.surface.buffer_mut()?;
        let full = Rect::new(0, 0, size.width as i32, size.height as i32);
        let dirty = app.pop_damage(full);
        let clip = match buf.age() {
            1 => dirty,
            2 => dirty.union(&self.last),
            _ => full,
        }
        .intersect(&full);
        if clip.empty() {
            return Ok(());
        }
        app.paint_pop(&mut Canvas { buf: &mut buf, w: full.w, clip }, self.win.scale_factor() as f32);
        self.last = dirty.union(&if buf.age() == 0 { full } else { Rect::default() });
        self.win.pre_present_notify();
        let r = softbuffer::Rect {
            x: clip.x as u32,
            y: clip.y as u32,
            width: NonZeroU32::new(clip.w as u32).unwrap(),
            height: NonZeroU32::new(clip.h as u32).unwrap(),
        };
        buf.present_with_damage(&[r])
    }

    pub(super) fn event(&mut self, app: &mut App, event: WindowEvent) {
        if app.pop_full().is_none() {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                app.pop_up(true);
                app.watch_pop(false);
            }
            WindowEvent::Occluded(hidden) => {
                self.occluded = hidden;
                app.pop_hidden(hidden || self.empty);
            }
            WindowEvent::Resized(size) => {
                self.empty = size.width == 0 || size.height == 0;
                app.pop_hidden(self.occluded || self.empty);
                if self.empty {
                    return;
                }
                // Also follow changes made by the window manager itself.
                self.geometry.full = self.win.fullscreen().is_some();
                app.pop_set_full(self.geometry.full);
                if !self.geometry.full && !self.win.is_maximized() {
                    let s = size.to_logical::<u32>(self.win.scale_factor());
                    self.geometry.size = [s.width, s.height];
                }
                app.pop_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => app.pop_redraw(),
            WindowEvent::RedrawRequested if !self.empty && !self.occluded => {
                if !app.pop_dirty() {
                    app.pop_redraw();
                }
                if self.draw(app).is_err() {
                    app.watch_pop(false);
                    app.say("Couldn't draw the video in its own window.");
                }
            }
            WindowEvent::Focused(false) => {
                self.mods = ModifiersState::empty();
                app.pop_up(true);
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => app.pop_move(position.x as i32, position.y as i32),
            WindowEvent::MouseInput { button: MouseButton::Left, state, .. } => {
                if state == ElementState::Pressed {
                    app.pop_down();
                } else {
                    app.pop_up(false);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => app.pop_wheel(match delta {
                MouseScrollDelta::LineDelta(_, y) => y,
                MouseScrollDelta::PixelDelta(p) => (p.y / (60. * self.win.scale_factor())) as f32,
            }),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                app.pop_key(&event.logical_key, self.mods)
            }
            _ => {}
        }
    }
}

impl App {
    pub(crate) fn pop_key(&mut self, key: &Key, mods: ModifiersState) {
        let ctrl = primary(mods);
        let alt = mods.alt_key();
        match key {
            Key::Named(NamedKey::Escape) => self.pop_set_full(false),
            Key::Named(NamedKey::F11) => self.pop_set_full(self.pop_full() == Some(false)),
            Key::Character(c) if !ctrl && !alt && c.eq_ignore_ascii_case("f") => {
                self.pop_set_full(self.pop_full() == Some(false));
            }
            Key::Character(c) => {
                self.pop_shortcut(&KeyIn { k: K::Char, text: c.to_string(), ctrl, shift: mods.shift_key(), alt })
            }
            _ => {}
        }
    }
}
