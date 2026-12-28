//! Keyboard shortcuts in the window: running the command of a key, and giving a command a key
//! from the palette.

use super::*;
use crate::actions::ACTIONS;
use crate::keymap::{command, command_id, tool_id, Chord, Command, Keymap, Run};
use std::path::PathBuf;

/// Button on the marked line of the palette: give it a key.
pub const TAG_SET_KEY: u32 = 1760;

/// A command that waits for its new key.
#[derive(Debug, Clone)]
pub struct Waiting {
    pub cmd: Command,
    pub note: String,
    /// A key of another command, pressed once: the second time it is moved.
    tried: Option<Chord>,
}

#[derive(Default)]
pub struct KeysUi {
    pub map: Keymap,
    /// The user's file; none in tests and previews, which use the usual keys.
    file: Option<PathBuf>,
    read_at: Option<std::time::SystemTime>,
    pub waiting: Option<Waiting>,
}

impl GlyphForgeApp {
    /// Use the user's key file from now on.
    pub fn use_key_file(&mut self, file: Result<PathBuf, String>) {
        match file {
            Ok(f) => self.keys.file = Some(f),
            Err(e) => self.status_hint = format!("Own shortcuts are not kept: {}", e),
        }
        self.read_keys();
    }

    /// Read the key file again when it changed, for instance by a script.
    pub(super) fn read_keys(&mut self) {
        let Some(f) = self.keys.file.clone() else { return };
        let at = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
        if at == self.keys.read_at {
            return;
        }
        self.keys.read_at = at;
        match Keymap::load(&f) {
            Ok((m, notes)) => {
                self.keys.map = m;
                if !notes.is_empty() {
                    self.status_hint = format!("Shortcuts: {}", notes.join("; "));
                }
            }
            Err(e) => self.status_hint = format!("Shortcuts: {}", e),
        }
    }

    fn save_keys(&mut self) -> Result<(), String> {
        let Some(f) = self.keys.file.clone() else { return Ok(()) };
        self.keys.map.save(&f)?;
        self.keys.read_at = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
        Ok(())
    }

    /// Run the command of a key. `None`: the key has none here.
    pub(super) fn press_chord(&mut self, key: &Chord) -> Option<bool> {
        let studio = self.tab == WorkspaceTab::GlyphStudio;
        let cmd = self.keys.map.find(key, studio, !self.selected_nodes.is_empty())?.clone();
        self.guard.touched = true;
        self.shapes.menu = None;
        let (tab0, glyph0, theme0) = (self.tab, self.active_glyph.clone(), self.theme_mode);
        let handled = self.run_command(cmd.run);
        self.follow_links();
        self.start_motion_after(tab0, &glyph0, theme0);
        if self.theme_mode != theme0 {
            let (cx, cy) = self.last_theme_btn_center;
            self.pending_window_action = Some(WindowAction::ThemeRipple { cx, cy });
        }
        Some(handled)
    }

    pub(super) fn run_command(&mut self, run: Run) -> bool {
        match run {
            Run::Tag(t) => {
                if let Some(w) = self.handle_action_inner(InputAction::Click { tag: WidgetTag(t) }) {
                    self.pending_window_action = Some(w);
                }
                true
            }
            Run::Tool(t) => {
                (self.tab, self.tool) = (WorkspaceTab::GlyphStudio, t);
                self.status_hint = format!("Tool: {}", t.full_name());
                true
            }
            Run::Compare(n) => {
                self.compare_with(n);
                true
            }
            Run::Action(i, Some(values)) => {
                self.run_with(i, values);
                true
            }
            Run::Action(i, None) if ACTIONS[i].params.is_empty() => {
                self.run_quick(ACTIONS[i].id);
                true
            }
            // Its values are asked for.
            Run::Action(i, None) => {
                self.open_palette();
                self.ask_values(i);
                true
            }
            Run::Step(id) => self.run_step(id),
        }
    }

    /// A key that went down, before anything else looks at it. `true`: it is done with.
    pub fn key_down(&mut self, key: Chord) -> bool {
        if self.guard.ask.is_some() {
            return false;
        }
        if self.shell.palette.is_none() {
            self.keys.waiting = None;
        }
        if self.keys.waiting.is_some() {
            self.take_key(key);
            return true;
        }
        if key.key == "f2" && !key.ctrl && !key.alt && self.shell.palette.is_some() {
            self.wait_for_key();
            return true;
        }
        if self.overlay_open() {
            // Commands do not work on what the manual covers. Typing and moving in it do.
            return key.ctrl || key.alt;
        }
        // Characters alone come as text, once it is clear that no field takes them.
        if !key.ctrl && !key.alt && (key.key.chars().count() == 1 || self.panel_open()) {
            return false;
        }
        self.press_chord(&key).is_some()
    }

    /// The id of a line of the palette, for its keys. Glyphs have none.
    pub(super) fn entry_id(e: &shell::Entry) -> Option<String> {
        match e {
            shell::Entry::Action(i) => Some(ACTIONS[*i].id.to_string()),
            shell::Entry::Tool(t) => Some(tool_id(*t)),
            shell::Entry::Command(title, _) => Some(command_id(title)),
            shell::Entry::Step(id, _) => Some(id.to_string()),
            shell::Entry::Glyph(_) => None,
        }
    }

    /// Ask for a key for the marked line of the palette, or for its action with the values typed.
    pub(super) fn wait_for_key(&mut self) {
        let Some(p) = &self.shell.palette else { return };
        let id = match p.action {
            Some(i) if !p.query.trim().is_empty() && !ACTIONS[i].params.is_empty() => Some(format!("{} {}", ACTIONS[i].id, p.query.trim())),
            Some(i) => Some(ACTIONS[i].id.to_string()),
            None => {
                let all = self.palette_entries();
                all.get(p.sel.min(all.len().saturating_sub(1))).and_then(Self::entry_id)
            }
        };
        let Some(id) = id else {
            self.status_hint = "A glyph has no key: pick an action, a tool or a command".into();
            return;
        };
        match command(&id) {
            Ok(cmd) => {
                let now = self.keys.map.keys_of(&cmd.id);
                let note = format!("{}Backspace takes its keys away, Esc goes back", if now.is_empty() { String::new() } else { format!("Now {}.  ", now) });
                self.keys.waiting = Some(Waiting { cmd, note, tried: None });
            }
            Err(e) => self.status_hint = e,
        }
    }

    fn take_key(&mut self, key: Chord) {
        let Some(mut w) = self.keys.waiting.take() else { return };
        let alone = !key.ctrl && !key.alt && !key.shift;
        // A held-down Ctrl or Shift comes as a key without a name.
        if key.key.is_empty() || key.key == "unknown" {
            self.keys.waiting = Some(w);
            return;
        }
        if alone && key.key == "escape" {
            self.status_hint = "Shortcut not changed".into();
            return;
        }
        let keys = if alone && key.key == "backspace" { Vec::new() } else { vec![key.clone()] };
        if let Err(e) = keys.iter().try_for_each(Chord::check) {
            w.note = format!("{}: {}", key, e);
            self.keys.waiting = Some(w);
            return;
        }
        let old = self.keys.map.clone();
        match self.keys.map.set_chords(w.cmd.clone(), keys, w.tried.as_ref() == Some(&key)) {
            Ok(msg) => {
                self.status_hint = match self.save_keys() {
                    Ok(()) => format!("Shortcut  {}", msg),
                    Err(e) => {
                        self.keys.map = old;
                        format!("Shortcut not kept: {}", e)
                    }
                };
                self.shell.palette = None;
            }
            Err(e) => {
                w.note = format!("{}. Press it again to move it", e.replace("; nothing was changed", ""));
                w.tried = Some(key);
                self.keys.waiting = Some(w);
            }
        }
    }

    /// Import, export and reset of the shortcuts.
    pub(super) fn key_step(&mut self, id: &str) {
        let no_dialog = std::env::var("GLYPHFORGE_NO_DIALOG").is_ok_and(|v| v == "1");
        self.status_hint = match id {
            "import_shortcuts" => {
                let Some(from) = (if no_dialog { None } else { pick_native_open_path("Keyboard shortcuts", "Key files | *.txt") }) else {
                    self.status_hint = "No file chosen".into();
                    return;
                };
                let Some(own) = self.keys.file.clone() else { return };
                match Keymap::import(std::path::Path::new(&from), &own) {
                    Ok((m, notes)) => {
                        self.keys.map = m;
                        format!("Shortcuts of {} are in use{}{}", from, if notes.is_empty() { "" } else { "; " }, notes.join("; "))
                    }
                    Err(e) => format!("Shortcuts not changed: {}", e),
                }
            }
            "export_shortcuts" => {
                let place = format!("{}/glyphforge-keys.txt", self.export_dir.trim_end_matches('/'));
                let Some(to) = (if no_dialog { Some(place) } else { pick_native_save_path(&place, "Export keyboard shortcuts") }) else {
                    self.status_hint = "Export canceled".into();
                    return;
                };
                match crate::project_io::save_text(&self.keys.map.to_text(), std::path::Path::new(&to)) {
                    Ok(_) => format!("Shortcuts written to {}", to),
                    Err(e) => format!("Shortcuts not written: {}", e),
                }
            }
            _ => {
                let old = self.keys.map.clone();
                match self.keys.map.reset(None).and_then(|m| self.save_keys().map(|_| m)) {
                    Ok(m) => m,
                    Err(e) => {
                        self.keys.map = old;
                        format!("Shortcuts not changed: {}", e)
                    }
                }
            }
        };
    }

    /// The palette while it waits for a key.
    pub(super) fn build_waiting(&mut self, scene: &mut Scene, root: ElementId, r: Rect, th: StudioTheme) -> bool {
        let Some(w) = &self.keys.waiting else { return false };
        let line = |s: &str, px: f32| s.chars().take(((r.w - 48.0) / px) as usize).collect::<String>();
        let (title, note) = (line(&format!("Press the keys for:  {}", w.cmd.title), 7.4), line(&w.note, 5.4));
        let ink = if w.tried.is_some() { th.accent } else { th.text_secondary };
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 58.0, r.w - 48.0, 20.0), &title, 13.0, th.text_primary, TextAlign::Left);
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 82.0, r.w - 48.0, 18.0), &note, 11.0, ink, TextAlign::Left);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t: &str) -> Chord {
        Chord::parse(t).unwrap()
    }

    #[test]
    fn a_command_gets_a_key_from_the_palette() {
        let dir = std::env::temp_dir().join(format!("gf-keys-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = GlyphForgeApp::new();
        a.use_key_file(Ok(dir.join("keys.txt")));
        let mut scene = Scene::new();
        // The knife gets a key that is free.
        a.open_palette();
        a.insert_text("knife");
        assert!(a.key_down(Chord::new(false, false, false, "F2")));
        a.build_scene(&mut scene, 1440.0, 900.0);
        assert!(a.key_down(key("Shift+F5")));
        assert!(a.shell.palette.is_none() && a.keys.waiting.is_none());
        assert!(a.key_down(key("Shift+F5")) && a.tool == ActiveTool::Knife);
        // The old key is gone, and a taken one is moved only by the second press.
        a.tool = ActiveTool::Contour;
        a.handle_text('k');
        assert_eq!(a.tool, ActiveTool::Contour);
        a.open_palette();
        a.insert_text("rotate");
        let at = a.palette_entries().iter().position(|e| GlyphForgeApp::entry_id(e).as_deref() == Some("rotate")).unwrap();
        a.shell.palette.as_mut().unwrap().sel = at;
        a.palette_enter();
        a.shell.palette.as_mut().unwrap().query = "45".into();
        a.wait_for_key();
        a.key_down(key("Ctrl+M"));
        assert!(a.keys.waiting.as_ref().unwrap().note.contains("Merge overlaps"));
        a.key_down(key("Ctrl+M"));
        assert!(a.keys.waiting.is_none());
        let before = a.project.glyphs["A"].layers["Regular"].clone();
        assert!(a.handle_shortcut(true, false, "m"));
        assert_ne!(a.project.glyphs["A"].layers["Regular"], before);
        // Another window reads the same keys, and a file changed outside is seen.
        let mut b = GlyphForgeApp::new();
        b.use_key_file(Ok(dir.join("keys.txt")));
        assert_eq!((b.keys.map.keys_of("rotate 45"), b.keys.map.keys_of("tool_knife")), ("Ctrl+M".into(), "Shift+F5".into()));
        b.key_step("reset_shortcuts");
        a.keys.read_at = None;
        a.open_palette();
        assert_eq!(a.keys.map.keys_of("tool_knife"), "K");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn letters_in_a_field_are_text_and_keys_with_ctrl_work_on_every_page() {
        let mut a = GlyphForgeApp::new();
        a.tab = WorkspaceTab::FontMap;
        a.handle_text('k');
        assert_eq!(a.font_map_query, "k");
        assert!(!a.key_down(Chord::new(false, false, false, "k")));
        assert!(a.key_down(key("Ctrl+1")) && a.tab == WorkspaceTab::GlyphStudio);
        a.handle_text('K');
        assert_eq!(a.tool, ActiveTool::Knife);
        assert!(!a.key_down(key("Ctrl+Alt+F9")));
    }
}
