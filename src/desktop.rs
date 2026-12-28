//! Native desktop window host for **GlyphForge** powered by `min-host`
//! (`winit` 0.30 + `wgpu` 30 GPU compositor with automatic `softbuffer` CPU fallback).
//!
//! Launches a frameless dark OLED studio window with:
//! - Interactive tab switching (`Glyph Studio`, `Variations & Sigma`, `Superkerning`, `Notepad Specimen`)
//! - Interactive 16-tool FontLab 9 rail & feature pills (`Quick Preview`, `Snap`, `Rainbow`, `Elem Color`)
//! - Live Bézier node dragging with 10u grid snapping & Quick Preview on drag
//! - Mouse-wheel zoom, master switching, and keyboard shortcuts (`Ctrl+Z`, `Ctrl+Y`, `Ctrl+R`, `Ctrl+1..4`)

use min_engine::input::{InputAction, InputCx, InteractionEngine, Key, KeyEvent};
use min_engine::scene::{Scene, WidgetTag};
use min_host::{Demo, FrameCtx, HostApp, HostCommand, RedrawPolicy};

use crate::keymap::Chord;
use crate::studio_ui::{file_guard, GlyphForgeApp, WindowAction};

pub struct GlyphForgeDesktop {
    pub app: GlyphForgeApp,
    pending_cmd: Option<HostCommand>,
}

impl Default for GlyphForgeDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl GlyphForgeDesktop {
    pub fn new() -> Self {
        let mut app = GlyphForgeApp::new();
        app.play_intro();
        Self { app, pending_cmd: None }
    }
}

fn to_host(act: WindowAction) -> HostCommand {
    match act {
        WindowAction::DragWindow => HostCommand::DragWindow,
        WindowAction::Minimize => HostCommand::Minimize,
        WindowAction::ToggleMaximize => HostCommand::ToggleMaximize,
        WindowAction::Close => HostCommand::Close,
        WindowAction::ThemeRipple { cx, cy } => HostCommand::StartThemeRipple { cx, cy },
    }
}

impl Demo for GlyphForgeDesktop {
    fn title(&self) -> &'static str {
        "GlyphForge — Craft type. Shape identity."
    }

    fn initial_size(&self) -> (f32, f32) {
        (1440.0, 900.0)
    }

    fn on_start(&mut self) {
        self.app.use_key_file(crate::keymap::user_file());
        if let Some(dir) = file_guard::recovery_dir().and_then(|d| d.parent().map(|p| p.to_path_buf())) {
            self.app.init_onboarding(&dir);
        }
        self.app.exports.wake = Some(min_host::wake);
        let started = file_guard::recovery_dir().ok_or("there is no user data folder".to_string()).and_then(|d| self.app.start_recovery(&d));
        if let Err(e) = started {
            self.app.status_hint = format!("Unsaved work is not copied: {}", e);
            return;
        }
        // The window sleeps while nothing happens; this wakes it to look for changes to copy.
        std::thread::spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_secs(file_guard::COPY_EVERY));
            min_host::wake();
        });
    }

    fn on_wake(&mut self) {
        self.app.poll_exports();
        self.app.keep_copy();
    }

    fn on_close(&mut self) -> bool {
        if self.app.leave_copy().is_ok() {
            self.app.finish_exports();
            return true;
        }
        // The work can be kept nowhere: come back and ask.
        self.app.leave_for(file_guard::Ask::Close);
        self.pending_cmd = Some(HostCommand::Show);
        min_host::wake();
        false
    }

    fn build_scene(&mut self, scene: &mut Scene, ctx: &FrameCtx<'_>) {
        self.app.build_scene(scene, ctx.width, ctx.height);
    }

    fn on_action(&mut self, action: InputAction, input: &InteractionEngine, redraw: &mut bool) {
        self.app.pointer = (input.pointer_x, input.pointer_y);
        self.app.shift_held = input.modifiers.shift;
        self.app.alt_held = input.modifiers.alt;
        self.app.ctrl_held = input.modifiers.ctrl || input.modifiers.meta;
        if let Some(win_act) = self.app.handle_action(action) {
            self.pending_cmd = Some(to_host(win_act));
        }
        *redraw = true;
    }

    fn on_drag(&mut self, tag: WidgetTag, x: f32, y: f32, input: &InteractionEngine) {
        self.app.shift_held = input.modifiers.shift;
        self.app.alt_held = input.modifiers.alt;
        self.app.ctrl_held = input.modifiers.ctrl || input.modifiers.meta;
        self.app.pointer = (x, y);
        let _ = self.app.handle_drag(tag, x, y);
    }

    fn on_pointer_move(&mut self, x: f32, y: f32, _input: &InteractionEngine) -> bool {
        self.app.hover_canvas(x, y)
    }

    fn on_key(&mut self, key: KeyEvent, cx: &mut InputCx<'_>) -> bool {
        // Space held over the canvas moves it with a drag.
        if key.key == Key::Space && !(key.pressed && (key.modifiers.ctrl || key.modifiers.alt || key.modifiers.meta)) {
            return self.app.hold_space(key.pressed);
        }
        // Tab walks the selected point along its contour; with nothing selected it moves the focus.
        if key.key == Key::Tab && key.pressed && self.app.handle_nav_key(if key.modifiers.shift { "backtab" } else { "tab" }) {
            cx.redraw = true;
            return true;
        }
        // A command that waits for its key takes the next one.
        let m = key.modifiers;
        let chord = Chord::new(m.ctrl || m.meta, m.alt, m.shift, &key.key.name());
        if key.pressed && self.app.keys.waiting.is_some() {
            cx.redraw = true;
            return self.app.key_down(chord);
        }
        // Paste, copy and cut in the text field of the page; other keys take the usual route.
        if !key.pressed {
            return false;
        }
        let c = if let (Key::Char(c), true) = (key.key, m.ctrl || m.meta) { c.to_ascii_lowercase() } else { ' ' };
        let done = match (c, self.app.text_field().map(|f| f.clone())) {
            ('v', Some(_)) => cx.clipboard_text().is_some_and(|t| self.app.insert_text(&t)),
            (c @ ('c' | 'x'), Some(text)) if !text.is_empty() => {
                cx.set_clipboard_text(&text);
                if c == 'x' {
                    self.app.text_field().into_iter().for_each(String::clear);
                }
                true
            }
            _ => self.app.key_down(chord),
        };
        cx.redraw |= done;
        done
    }

    fn on_text(&mut self, ch: char) {
        let _ = self.app.handle_text(ch);
    }

    fn on_backspace(&mut self) {
        let _ = self.app.handle_backspace();
    }

    fn on_nav_key(&mut self, key: &str) {
        let _ = self.app.handle_nav_key(key);
    }

    fn on_shortcut(&mut self, ctrl: bool, alt: bool, key: &str) -> bool {
        self.app.handle_shortcut(ctrl, alt, key)
    }

    fn take_command(&mut self) -> Option<HostCommand> {
        let cmd = self.app.pending_window_action.take().map(to_host).or_else(|| self.pending_cmd.take());
        if cmd == Some(HostCommand::Close) {
            // The window goes, but what was asked for is still written.
            self.app.finish_exports();
        }
        cmd
    }

    fn step_animation(&mut self, dt: f32, reduced_motion: bool) -> bool {
        self.app.step_animation(dt, reduced_motion)
    }

    fn redraw_policy(&self) -> RedrawPolicy {
        RedrawPolicy::OnDemand
    }

    fn log_dir(&self) -> Option<&'static str> {
        None
    }
}

/// Launch the native **GlyphForge** desktop application window, optionally loading a `.vfj`, `.ttf`, or `.ufo` file.
pub fn run_desktop_with_path(path: Option<&str>) {
    let mut desk = GlyphForgeDesktop::new();
    if let Some(p) = path {
        let _ = desk.app.open_project_path(p);
    }
    // Further files are the list of compare mode.
    for other in std::env::args().skip(2) {
        if let Err(e) = desk.app.add_reference(&other) {
            eprintln!("{}: {}", other, e);
        }
    }
    if std::env::args().count() > 2 {
        desk.app.compare_with(2);
    }
    HostApp::run(desk);
}

/// Launch the native **GlyphForge** desktop application window.
pub fn run_desktop() {
    let arg = std::env::args().nth(1);
    run_desktop_with_path(arg.as_deref());
}
