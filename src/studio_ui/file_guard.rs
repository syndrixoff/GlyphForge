//! New font, the question before unsaved work is dropped by New, Open or Close, and recovery copies.
//!
//! A changed project is copied to the user data folder at intervals, never to the user's own file.
//! The copy goes when the project is saved or given up. One still there at the next start, with no
//! running program holding its lock, is offered back.

use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Seconds between two copies.
pub const COPY_EVERY: u64 = 30;

pub const TAG_FILE_NEW: u32 = 2051;
const TAG_ASK_BACK: u32 = 2052;
/// The three answers.
const TAG_ASK: u32 = 2053;

/// What waits for an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    New,
    Open(String),
    Close,
    /// Bring back the first of the copies found.
    Recover,
}

#[derive(Default)]
pub struct Guard {
    pub ask: Option<Ask>,
    /// The project as it was last opened, made or saved.
    clean: Option<u64>,
    /// Something was done since the last copy.
    pub(super) touched: bool,
    store: Option<Store>,
    /// The copy being written; it ends with the state it holds, or `None` when nothing needed one.
    job: Option<std::thread::JoinHandle<Result<Option<u64>, String>>>,
    /// Copies left by programs that ended early, newest first.
    found: Vec<Found>,
}

/// Where this program puts its copy.
struct Store {
    file: PathBuf,
    /// Held while the program runs, so that another one leaves the copy alone.
    _lock: std::fs::File,
    /// State in the copy on disk.
    held: Option<u64>,
}

struct Found {
    file: PathBuf,
    family: String,
    /// The file the font came from.
    from: String,
    when: SystemTime,
    _lock: Option<std::fs::File>,
}

/// Folder of the recovery copies: `GLYPHFORGE_DATA_DIR`, else the place the system keeps user data in.
pub fn recovery_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = var("GLYPHFORGE_DATA_DIR").or_else(|| {
        let data = if cfg!(windows) {
            var("APPDATA")
        } else if cfg!(target_os = "macos") {
            var("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            var("XDG_DATA_HOME").filter(|d| d.is_absolute()).or_else(|| var("HOME").map(|h| h.join(".local/share")))
        };
        data.map(|d| d.join("glyphforge"))
    })?;
    Some(base.join("recovery"))
}

/// The note beside a copy: family name and the file the font came from.
fn note(file: &Path) -> PathBuf {
    file.with_extension("txt")
}

fn lock_of(file: &Path) -> PathBuf {
    file.with_extension("lock")
}

fn remove_copy(file: &Path) {
    for f in [file.to_path_buf(), note(file)] {
        let _ = std::fs::remove_file(f);
    }
}

fn write_copy(project: &FontProject, from: &str, file: &Path, clean: Option<u64>, held: Option<u64>) -> Result<Option<u64>, String> {
    let text = crate::project_io::project_to_string(project);
    let state = text_state(&text);
    if clean == Some(state) {
        remove_copy(file);
        return Ok(None);
    }
    if held != Some(state) {
        std::fs::write(note(file), format!("{}\n{}\n", project.family_name.replace('\n', " "), from)).map_err(|e| e.to_string())?;
        crate::project_io::save_text(&text, file)?;
    }
    Ok(Some(state))
}

/// Copies in `dir` that no running program holds.
fn left_behind(dir: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = e.path();
        let when = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let ext = file.extension().and_then(|x| x.to_str()).unwrap_or("");
        if ext != "gforge" {
            // Locks and half-written files of programs long gone.
            let old = when.elapsed().is_ok_and(|t| t > Duration::from_secs(7 * 24 * 3600));
            if old && (ext == "tmp" || ext == "lock" && !file.with_extension("gforge").exists() && std::fs::File::open(&file).is_ok_and(|f| f.try_lock().is_ok())) {
                let _ = std::fs::remove_file(&file);
            }
            continue;
        }
        let lock = std::fs::File::create(lock_of(&file)).ok();
        if lock.as_ref().is_some_and(|l| matches!(l.try_lock(), Err(std::fs::TryLockError::WouldBlock))) {
            continue;
        }
        let text = std::fs::read_to_string(note(&file)).unwrap_or_default();
        let mut lines = text.lines().map(String::from);
        let family = lines.next().filter(|f| !f.is_empty()).unwrap_or("a font".into());
        out.push(Found { file, family, from: lines.next().unwrap_or_default(), when, _lock: lock });
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.when));
    out
}

fn ago(when: SystemTime) -> String {
    let m = when.elapsed().map_or(0, |d| d.as_secs() / 60);
    let of = |n: u64, unit: &str| format!("{} {}{} ago", n, unit, if n == 1 { "" } else { "s" });
    match m {
        0 => "just now".into(),
        1..=59 => of(m, "minute"),
        60..=1439 => of(m / 60, "hour"),
        _ => of(m / 1440, "day"),
    }
}

/// A number that differs when anything a project file holds differs.
fn state_of(p: &FontProject) -> u64 {
    text_state(&crate::project_io::project_to_string(p))
}

fn text_state(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

impl GlyphForgeApp {
    /// The open project has changes that no file holds.
    pub fn unsaved(&self) -> bool {
        self.guard.clean != Some(state_of(&self.project))
    }

    pub(super) fn mark_saved(&mut self) {
        self.guard.clean = Some(state_of(&self.project));
        self.guard.touched = false;
        self.finish_copy();
        if let Some(s) = &mut self.guard.store {
            remove_copy(&s.file);
            s.held = None;
        }
    }

    /// Keep recovery copies in `dir` from now on, and offer those left there.
    pub fn start_recovery(&mut self, dir: &Path) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("no recovery copies in {}: {}", dir.display(), e);
        std::fs::create_dir_all(dir).map_err(fail)?;
        self.guard.found = left_behind(dir);
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let file = dir.join(format!("{}-{}.gforge", now, std::process::id()));
        let lock = std::fs::File::create(lock_of(&file)).map_err(fail)?;
        let _ = lock.try_lock();
        self.guard.store = Some(Store { file, _lock: lock, held: None });
        if !self.guard.found.is_empty() {
            self.guard.ask = Some(Ask::Recover);
        }
        Ok(())
    }

    /// Wait for the copy being written. A failed one is told and tried again.
    fn finish_copy(&mut self) {
        let Some(job) = self.guard.job.take() else { return };
        match job.join().unwrap_or_else(|_| Err("it stopped".into())) {
            Ok(held) => {
                if let Some(s) = &mut self.guard.store {
                    s.held = held;
                }
            }
            Err(e) => {
                self.guard.touched = true;
                self.status_hint = format!("The recovery copy was not written: {}", e);
            }
        }
    }

    /// Called at intervals: copy the project in the background when something was done to it.
    pub fn keep_copy(&mut self) {
        if self.guard.job.as_ref().is_some_and(|j| !j.is_finished()) {
            return;
        }
        self.finish_copy();
        let Some((file, held)) = self.guard.store.as_ref().map(|s| (s.file.clone(), s.held)) else { return };
        if !std::mem::take(&mut self.guard.touched) {
            return;
        }
        // The history is not part of a file and may be large.
        let p = &mut self.project;
        let (undo, redo) = (std::mem::take(&mut p.undo_stack), std::mem::take(&mut p.redo_stack));
        let project = p.clone();
        (p.undo_stack, p.redo_stack) = (undo, redo);
        let (from, clean) = (self.current_project_path.clone().unwrap_or_default(), self.guard.clean);
        self.guard.job = Some(std::thread::spawn(move || write_copy(&project, &from, &file, clean, held)));
    }

    /// The program ends without a question, such as when the system closes the window. Unsaved
    /// work stays as a copy for the next start. `Err` when there is some and it could not be kept.
    pub fn leave_copy(&mut self) -> Result<(), String> {
        self.finish_copy();
        let from = self.current_project_path.clone().unwrap_or_default();
        let kept = match &self.guard.store {
            Some(s) => write_copy(&self.project, &from, &s.file, self.guard.clean, s.held)?,
            None if self.unsaved() => return Err("there is no folder for it".into()),
            None => None,
        };
        if kept.is_none() {
            self.end_recovery();
        }
        Ok(())
    }

    /// Nothing is left to recover from this program.
    fn end_recovery(&mut self) {
        self.finish_copy();
        if let Some(s) = self.guard.store.take() {
            remove_copy(&s.file);
            let _ = std::fs::remove_file(lock_of(&s.file));
        }
    }

    /// Open the first copy found. It stays unsaved, and its old file is not touched.
    fn recover(&mut self) {
        let file = self.guard.found[0].file.clone();
        let project = match crate::project_io::load_project(&file) {
            Ok(p) => p,
            Err(e) => {
                self.status_hint = format!("The copy does not open: {} ({})", e, file.display());
                return;
            }
        };
        self.show_project(project, None);
        (self.guard.clean, self.guard.touched) = (None, true);
        let f = self.guard.found.remove(0);
        // The copy becomes this program's own, so that it is never without one.
        if let Some(s) = &self.guard.store {
            let _ = std::fs::rename(note(&f.file), note(&s.file));
            if std::fs::rename(&f.file, &s.file).is_ok() {
                let _ = std::fs::remove_file(lock_of(&f.file));
            }
        }
        let more = self.guard.found.len();
        self.guard.found.clear();
        self.guard.ask = None;
        self.status_hint = format!("Recovered {}. Save it to keep it", f.family);
        if more > 0 {
            self.status_hint += &format!(". {} more will be offered at the next start", more);
        }
    }

    fn answer_recover(&mut self, i: u32) {
        match i {
            0 => self.recover(),
            1 => {
                let f = self.guard.found.remove(0);
                remove_copy(&f.file);
                let _ = std::fs::remove_file(lock_of(&f.file));
                self.status_hint = format!("The copy of {} is deleted", f.family);
                if self.guard.found.is_empty() {
                    self.guard.ask = None;
                }
            }
            _ => {
                self.guard.found.clear();
                self.guard.ask = None;
                self.status_hint = "The copies stay for the next start".into();
            }
        }
    }

    /// Put another project in place of the open one; nothing of the old one stays selected.
    pub(super) fn show_project(&mut self, project: FontProject, path: Option<String>) {
        self.active_master = project.masters.iter().find(|m| m.name == "Regular").or(project.masters.first()).map_or("Regular".into(), |m| m.name.clone());
        let first = if project.glyphs.contains_key("A") { Some("A") } else { project.glyphs.keys().map(String::as_str).find(|k| *k != ".notdef") };
        self.active_glyph = first.unwrap_or(".notdef").to_string();
        self.project = project;
        self.links = crate::links::Watch::new(&self.project);
        self.current_project_path = path;
        (self.selected_node, self.dragging_node, self.drag_from, self.pen_active_contour, self.kern_sel) = (None, None, None, None, None);
        self.selected_nodes.clear();
        self.recent.clear();
        self.var_loc.clear();
        // The line and the card hold names and shapes of the font that goes.
        self.line_ui.reset();
        self.parts = Default::default();
        self.feat_cache.0.clear();
        // Findings and history are those of the font that goes.
        self.close_panels();
        (self.checks, self.history) = Default::default();
        (self.hint.pick, self.colors.layer, self.sketch.pick) = (None, None, None);
        (self.tab, self.font_map_page) = (WorkspaceTab::FontMap, 0);
        self.mark_saved();
    }

    /// Start a new font, open `path` or close, after asking when that would drop unsaved work.
    pub fn leave_for(&mut self, next: Ask) -> Option<WindowAction> {
        if self.unsaved() {
            self.ask(next);
            return None;
        }
        self.go_on(next)
    }

    fn ask(&mut self, ask: Ask) {
        self.guard.ask = Some(ask);
        self.shell.palette = None;
        (self.dragging_node, self.pan_drag, self.space_held) = (None, None, false);
        self.status_hint = "This font has unsaved changes".into();
    }

    fn go_on(&mut self, next: Ask) -> Option<WindowAction> {
        match next {
            Ask::New => {
                self.show_project(crate::model::new_blank_font("Untitled", &crate::glyph_db::latin_start()), None);
                self.status_hint = format!("New font with {} empty glyphs. The accented letters come from the action Build accented glyph", self.project.glyphs.len());
            }
            Ask::Open(path) => {
                if let Err(e) = self.open_project_path(&path) {
                    self.status_hint = format!("Not opened: {}", e);
                }
            }
            Ask::Close => {
                self.end_recovery();
                return Some(WindowAction::Close);
            }
            Ask::Recover => {}
        }
        None
    }

    /// The `i`th button of the question.
    pub fn answer(&mut self, i: u32) -> Option<WindowAction> {
        let ask = self.guard.ask.clone()?;
        if ask == Ask::Recover {
            self.answer_recover(i);
            return None;
        }
        // A save that failed or was called off drops nothing: the question stays.
        if i == 0 && self.save_project_interactive(false).is_err() {
            return None;
        }
        self.guard.ask = None;
        if i == 2 {
            self.status_hint = "Nothing changed".into();
            return None;
        }
        self.go_on(ask)
    }

    /// While a question is open only its buttons and the window itself answer.
    pub(super) fn ask_action(&mut self, action: InputAction) -> Option<WindowAction> {
        match action {
            InputAction::Press { tag } if tag.0 == TAG_TITLEBAR_DRAG => Some(WindowAction::DragWindow),
            InputAction::Click { tag } => match tag.0 {
                TAG_WIN_MINIMIZE => Some(WindowAction::Minimize),
                TAG_WIN_MAXIMIZE => Some(WindowAction::ToggleMaximize),
                TAG_WIN_CLOSE if self.guard.ask == Some(Ask::Recover) => {
                    self.answer_recover(2);
                    self.leave_for(Ask::Close)
                }
                t if (TAG_ASK..TAG_ASK + 3).contains(&t) => self.answer(t - TAG_ASK),
                _ => None,
            },
            _ => None,
        }
    }

    pub(super) fn ask_key(&mut self, key: &str) -> bool {
        let i = match key {
            "enter" => 0,
            "escape" => 2,
            _ => return true,
        };
        self.pending_window_action = self.answer(i);
        true
    }

    /// Title, what happens, and the three answers.
    pub(super) fn question(&self) -> Option<(String, String, [&'static str; 3])> {
        let what = match self.guard.ask.as_ref()? {
            Ask::New => "A new font takes its place.".to_string(),
            Ask::Open(p) => format!("{} takes its place.", std::path::Path::new(p).file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned())),
            Ask::Close => "GlyphForge closes.".to_string(),
            Ask::Recover => {
                let f = self.guard.found.first()?;
                let more = self.guard.found.len() - 1;
                let title = format!("Recover {}?{}", f.family, if more > 0 { format!(" ({} more after it)", more) } else { String::new() });
                let from = if f.from.is_empty() { "It was in no file yet.".to_string() } else { format!("Its file is as it was: {}", f.from) };
                return Some((title, format!("GlyphForge ended before it was saved. Last copy: {}.\n{}", ago(f.when), from), ["Recover", "Delete the copy", "Later"]));
            }
        };
        Some((format!("Save the changes to {}?", self.project.family_name), what, ["Save", "Don't save", "Cancel"]))
    }

    pub(super) fn build_ask(&mut self, scene: &mut Scene, root: ElementId, width: f32, height: f32, th: StudioTheme) {
        let Some((title, what, answers)) = self.question() else { return };
        self.build_scrim(scene, root, Rect::new(0.0, 52.0, width, height - 52.0), TAG_ASK_BACK);
        let w = 480.0f32.min(width - 40.0);
        let r = Rect::new((width - w) * 0.5, height * 0.3, w, 160.0);
        self.raised(scene, root, r, 20.0, th);
        let fit = |s: &str, px: f32| {
            let n = ((w - 48.0) / px) as usize;
            if s.chars().count() > n { s.chars().take(n - 1).chain(['…']).collect() } else { s.to_string() }
        };
        self.text(scene, root, Rect::new(r.x + 24.0, r.y + 18.0, w - 48.0, 24.0), &fit(&title, 8.6), 15.0, th.text_primary, TextAlign::Left);
        for (i, line) in what.lines().enumerate() {
            self.text(scene, root, Rect::new(r.x + 24.0, r.y + 46.0 + i as f32 * 20.0, w - 48.0, 18.0), &fit(line, 6.4), 12.0, th.text_secondary, TextAlign::Left);
        }
        let bw = (w - 48.0 - 16.0) / 3.0;
        for (i, label) in answers.into_iter().enumerate() {
            let b = Rect::new(r.x + 24.0 + i as f32 * (bw + 8.0), r.y + 106.0, bw, 34.0);
            let tag = TAG_ASK + i as u32;
            let (hv, first) = (self.hover_amt(tag), i == 0);
            let fill = if first { th.accent } else { th.surface_elev };
            let id = scene.insert(Some(root), b, Primitive::Rect { fill, radius: 14.0, border_color: Some(th.border_strong.lerp(th.accent, hv)), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            self.text(scene, root, b, label, 12.5, if first { Color::rgb(255, 255, 255) } else { th.text_primary }, TextAlign::Center);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(a: &mut GlyphForgeApp, tag: u32) -> Option<WindowAction> {
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) })
    }

    #[test]
    fn new_font_asks_before_work_is_dropped() {
        let mut a = GlyphForgeApp::new();
        assert!(!a.unsaved(), "a font just opened has nothing to save");
        click(&mut a, TAG_FILE_NEW);
        assert_eq!((a.project.family_name.as_str(), &a.guard.ask), ("Untitled", &None));
        assert!(!a.unsaved() && a.project.glyphs.len() > 100 && a.project.glyphs.contains_key(&a.active_glyph));

        // A change, made without the undo history.
        a.active_layer_mut().unwrap().advance_width = 640.0;
        a.handle_shortcut(true, false, "n");
        assert_eq!(a.guard.ask, Some(Ask::New));
        // Nothing behind the question takes a key or a click.
        a.handle_text('x');
        a.handle_shortcut(true, false, "z");
        click(&mut a, 1002);
        assert!(a.tab == WorkspaceTab::FontMap && a.font_map_query.is_empty());
        click(&mut a, TAG_ASK + 2);
        assert_eq!((a.active_layer_mut().unwrap().advance_width, &a.guard.ask), (640.0, &None));

        a.leave_for(Ask::New);
        click(&mut a, TAG_ASK + 1);
        assert_eq!(a.active_layer_mut().unwrap().advance_width, 500.0);
    }

    #[test]
    fn a_font_opened_by_a_script_is_not_edited_by_what_was_watched() {
        let mut other = crate::align::tests::font();
        for l in other.glyphs.get_mut("base").unwrap().layers.values_mut() {
            l.anchors[0].pt.x = 260.0;
        }
        let file = std::env::temp_dir().join(format!("gf-script-open-{}.gforge", std::process::id()));
        crate::project_io::save_project(&other, &file).unwrap();
        let mut a = GlyphForgeApp::new();
        a.show_project(crate::align::tests::font(), None);
        a.codemode_script = format!("open(\"{}\")", file.display());
        click(&mut a, TAG_RUN_CODEMODE);
        let l = &a.project.glyphs["both"].layers[&a.project.default_master_name()];
        assert_eq!(l.elements[1].offset.x, 200.0, "{}", a.status_hint);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_new_font_carries_nothing_of_the_example() {
        let p = crate::model::new_blank_font("Mine", &crate::glyph_db::latin_start());
        assert!(p.designer.is_empty() && p.font_guides.is_empty());
        assert!(p.glyphs.values().all(|g| g.unicode.is_some()));
        assert_eq!((p.glyphs["germandbls"].unicode, p.glyphs["acute"].unicode), (Some(0xDF), Some(0xB4)));
        // No empty name record where the designer would be.
        for font in [crate::ttf_compiler::compile_static_ttf(&p, "Regular"), crate::otf_cff::compile_static_otf(&p, "Regular")] {
            let u16_at = |o: usize| u16::from_be_bytes([font[o], font[o + 1]]) as usize;
            let at = (0..u16_at(4)).map(|i| 12 + i * 16).find(|&o| &font[o..o + 4] == b"name").unwrap();
            let name = u32::from_be_bytes(font[at + 8..at + 12].try_into().unwrap()) as usize;
            let ids: Vec<usize> = (0..u16_at(name + 2)).map(|i| u16_at(name + 6 + i * 12 + 6)).collect();
            assert!(ids.contains(&1) && !ids.contains(&9), "{ids:?}");
        }
    }

    #[test]
    fn close_and_open_ask_and_a_saved_font_does_not() {
        let dir = std::env::temp_dir().join(format!("gf-guard-{}", std::process::id()));
        let file = dir.join("one.gforge").to_string_lossy().into_owned();
        let mut a = GlyphForgeApp::new();
        a.project.family_name = "Changed".into();
        assert!(click(&mut a, TAG_WIN_CLOSE).is_none() && a.guard.ask == Some(Ask::Close));
        a.handle_nav_key("escape");
        assert!(a.guard.ask.is_none() && a.pending_window_action.is_none());
        a.save_project_path(&file).unwrap();
        assert_eq!(click(&mut a, TAG_WIN_CLOSE), Some(WindowAction::Close));

        a.project.family_name = "Again".into();
        a.leave_for(Ask::Open(file.clone()));
        assert_eq!(a.project.family_name, "Again");
        // The answer Save writes the file that is open, then goes on.
        click(&mut a, TAG_ASK);
        assert_eq!((a.project.family_name.as_str(), a.unsaved()), ("Again", false));
        assert_eq!(crate::project_io::load_project(std::path::Path::new(&file)).unwrap().family_name, "Again");

        // A file that does not open leaves the font as it is, still to be saved.
        a.project.family_name = "Third".into();
        a.leave_for(Ask::Open(dir.join("none.gforge").to_string_lossy().into_owned()));
        click(&mut a, TAG_ASK + 1);
        assert!(a.project.family_name == "Third" && a.unsaved() && a.status_hint.starts_with("Not opened"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_copy_is_kept_of_changed_work_and_offered_back() {
        let dir = std::env::temp_dir().join(format!("gf-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let own = dir.join("own.gforge").to_string_lossy().into_owned();
        let copies = || std::fs::read_dir(dir.join("r")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "gforge")).count();
        let tick = |a: &mut GlyphForgeApp| {
            a.keep_copy();
            a.finish_copy();
        };
        let mut a = GlyphForgeApp::new();
        a.start_recovery(&dir.join("r")).unwrap();
        a.save_project_path(&own).unwrap();
        let saved = std::fs::read(&own).unwrap();
        // Looking around is no change.
        click(&mut a, 1002);
        tick(&mut a);
        assert_eq!(copies(), 0);
        a.tab = WorkspaceTab::GlyphStudio;
        a.handle_shortcut(true, false, "h");
        assert!(a.unsaved());
        tick(&mut a);
        assert_eq!((copies(), std::fs::read(&own).unwrap() == saved), (1, true));
        // Undone by hand: nothing to recover.
        a.handle_shortcut(true, false, "z");
        tick(&mut a);
        assert_eq!(copies(), 0);
        a.handle_shortcut(true, false, "h");
        tick(&mut a);
        let mirrored = a.project.glyphs.clone();

        // A second program leaves the copy of a running one alone.
        let mut b = GlyphForgeApp::new();
        b.start_recovery(&dir.join("r")).unwrap();
        assert!(b.guard.ask.is_none());
        b.end_recovery();

        // Other tests start programs, and a child holds our locks until it has started.
        let released = || {
            let locks = || std::fs::read_dir(dir.join("r")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "lock"));
            let held = |e: std::fs::DirEntry| std::fs::File::open(e.path()).is_ok_and(|f| f.try_lock().is_err());
            for _ in 0..500 {
                if !locks().any(held) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };

        // The first one is gone without a word.
        drop(a);
        released();
        let mut c = GlyphForgeApp::new();
        c.start_recovery(&dir.join("r")).unwrap();
        assert_eq!(c.guard.ask, Some(Ask::Recover));
        assert!(c.question().unwrap().1.contains(&own));
        click(&mut c, TAG_ASK);
        assert!(c.guard.ask.is_none() && c.project.glyphs == mirrored);
        assert!(c.unsaved() && c.current_project_path.is_none(), "saving asks for a place");
        assert_eq!((copies(), std::fs::read(&own).unwrap() == saved), (1, true));
        // It ends again at once: the copy is still there. Later keeps it, Delete does not.
        drop(c);
        released();
        let mut d = GlyphForgeApp::new();
        d.start_recovery(&dir.join("r")).unwrap();
        click(&mut d, TAG_ASK + 2);
        assert!(d.guard.ask.is_none() && copies() == 1);
        assert_eq!(click(&mut d, TAG_WIN_CLOSE), Some(WindowAction::Close));
        released();
        let mut e = GlyphForgeApp::new();
        e.start_recovery(&dir.join("r")).unwrap();
        click(&mut e, TAG_ASK + 1);
        assert!(e.guard.ask.is_none() && copies() == 0);

        // Closed by the system with work unsaved: kept. Saved or given up: not.
        e.project.family_name = "Late".into();
        e.leave_copy().unwrap();
        assert_eq!(copies(), 1);
        e.leave_for(Ask::Close);
        assert_eq!(click(&mut e, TAG_ASK + 1), Some(WindowAction::Close));
        assert_eq!(std::fs::read_dir(dir.join("r")).unwrap().count(), 0, "nothing stays behind");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
