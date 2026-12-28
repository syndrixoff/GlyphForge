//! Exports in the window: they run beside the editor on a copy of the project, one after the other.

use super::*;
use crate::export::{Done, Order};
use std::collections::VecDeque;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

/// Ask for a new export profile.
pub const TAG_PROFILE_NEW: u32 = 1761;
/// Run one of the three profiles that are shown.
pub const TAG_PROFILE_RUN: u32 = 1762;
/// Show the next three.
pub const TAG_PROFILE_MORE: u32 = 328;
const SHOWN: usize = 3;

struct Task {
    order: Order,
    /// The project as it was when the export was asked for.
    project: Arc<FontProject>,
}

struct Running {
    task: Task,
    job: JoinHandle<()>,
    done: mpsc::Receiver<Result<Done, String>>,
}

#[derive(Default)]
pub struct ExportsUi {
    running: Option<Running>,
    waiting: VecDeque<Task>,
    /// Which three profiles are shown.
    page: usize,
    /// Called from the export when it is done, so that a sleeping window looks.
    pub wake: Option<fn()>,
}

impl ExportsUi {
    /// What is being written, for the status line.
    pub fn busy(&self) -> Option<String> {
        let t = &self.running.as_ref()?.task;
        let more = if self.waiting.is_empty() { String::new() } else { format!(", {} waiting", self.waiting.len()) };
        Some(format!("Exporting {}…{}", t.order.title(&t.project), more))
    }

    fn start(&mut self, task: Task) -> Result<(), String> {
        let (order, project, wake) = (task.order.clone(), task.project.clone(), self.wake);
        let (tell, done) = mpsc::channel();
        // A panic ends in an error message; the files being written are removed then.
        let work = move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| order.run(&project))).unwrap_or_else(|_| Err("the font could not be made (internal error)".into()));
            drop(project);
            let _ = tell.send(made);
            if let Some(w) = wake {
                w();
            }
        };
        let job = std::thread::Builder::new().name("export".into()).stack_size(16 << 20).spawn(work).map_err(|e| format!("no thread for the export: {}", e))?;
        self.running = Some(Running { task, job, done });
        Ok(())
    }
}

impl Drop for ExportsUi {
    fn drop(&mut self) {
        // Ending the program in the middle of a write would leave a part of a file.
        if let Some(r) = self.running.take() {
            let _ = r.job.join();
        }
    }
}

impl GlyphForgeApp {
    /// Export the present master (`ttf`, `otf`, `woff2`) or the variable font (`vf`, `vf-otf`).
    pub fn export_font(&mut self, format: &str) {
        self.start_export(Order::Font { format: format.into(), master: crate::smart::home(&self.project, &self.active_master).to_string(), dir: self.export_dir.clone().into() });
    }

    /// The export that an action stands for, if it is one.
    pub(super) fn order_of(&self, id: &str, input: &str) -> Option<Order> {
        let dir = std::path::PathBuf::from(&self.export_dir);
        if let Some(id) = crate::outputs::ACTIONS.into_iter().find(|a| *a == id) {
            return Some(Order::Output { id, input: input.into(), master: crate::smart::home(&self.project, &self.active_master).to_string(), dir });
        }
        match id {
            "proof_pdf" => Some(Order::Proof { input: input.into(), master: crate::smart::home(&self.project, &self.active_master).to_string(), dir }),
            "export_instances" if !input.trim().is_empty() => Some(Order::Instances { dir: dir.join(input.trim()) }),
            "export_profile" => {
                let (name, folder) = crate::export::name_and_folder(input);
                Some(Order::Profile { name, dir: dir.join(folder) })
            }
            _ => None,
        }
    }

    /// Start an export, or let it wait for the one that runs. The same export of an unchanged
    /// font is not done twice.
    pub fn start_export(&mut self, order: Order) {
        self.poll_exports();
        self.settle_links();
        // The history is not exported and may be large.
        let p = &mut self.project;
        let (undo, redo) = (std::mem::take(&mut p.undo_stack), std::mem::take(&mut p.redo_stack));
        let copy = p.clone();
        (p.undo_stack, p.redo_stack) = (undo, redo);
        let title = order.title(&copy);
        let x = &mut self.exports;
        let tasks = || x.running.iter().map(|r| &r.task).chain(&x.waiting);
        if tasks().any(|t| t.order == order && *t.project == copy) {
            self.status_hint = format!("Already exporting {}", title);
            return;
        }
        // One copy of the same state is enough for all.
        let project = tasks().find(|t| *t.project == copy).map(|t| t.project.clone()).unwrap_or_else(|| Arc::new(copy));
        let task = Task { order, project };
        if x.running.is_none() {
            self.status_hint = x.start(task).map_or_else(|e| e, |_| format!("Exporting {}…", title));
        } else if let Some(old) = x.waiting.iter_mut().find(|t| t.order == task.order) {
            *old = task;
            self.status_hint = format!("{} waits its turn, now with your latest changes", title);
        } else {
            x.waiting.push_back(task);
            self.status_hint = format!("{} is exported next", title);
        }
        self.last_export_status = self.exports.busy().unwrap_or_default();
    }

    /// Take in an export that is done, and start the next.
    pub fn poll_exports(&mut self) {
        match self.exports.running.as_ref().map(|r| r.done.try_recv()) {
            None | Some(Err(mpsc::TryRecvError::Empty)) => {}
            Some(Ok(made)) => self.take_export(made),
            Some(Err(_)) => self.take_export(Err("it stopped".into())),
        }
    }

    /// Wait until everything asked for is written.
    pub fn finish_exports(&mut self) {
        while let Some(r) = &self.exports.running {
            let made = r.done.recv().unwrap_or_else(|_| Err("it stopped".into()));
            self.take_export(made);
        }
    }

    fn take_export(&mut self, made: Result<Done, String>) {
        let Some(Running { task, job, .. }) = self.exports.running.take() else { return };
        let _ = job.join();
        match made {
            Ok(done) => {
                self.status_hint = done.line();
                self.last_export_status = Done { notes: Vec::new(), ..done.clone() }.line();
                if self.last_export_status.is_empty() {
                    self.last_export_status = done.line();
                }
            }
            Err(e) => {
                self.status_hint = format!("Export failed: {}", e);
                self.last_export_status = format!("Failed: {}", task.order.title(&task.project));
            }
        }
        if let Some(next) = self.exports.waiting.pop_front() {
            if let Err(e) = self.exports.start(next) {
                self.status_hint = e;
            }
        }
    }

    pub(super) fn profile_click(&mut self, tag: u32) {
        if tag == TAG_PROFILE_NEW {
            if let Some(i) = crate::actions::ACTIONS.iter().position(|a| a.id == "save_profile") {
                self.open_palette();
                self.ask_values(i);
            }
        } else if tag == TAG_PROFILE_MORE {
            self.exports.page = (self.exports.page + 1) % self.profile_pages();
        } else if let Some(p) = self.project.profiles.get(self.exports.page * SHOWN + (tag - TAG_PROFILE_RUN) as usize) {
            let order = Order::Profile { name: p.name.clone(), dir: self.export_dir.clone().into() };
            self.start_export(order);
        }
    }

    fn profile_pages(&self) -> usize {
        self.project.profiles.len().div_ceil(SHOWN).max(1)
    }

    pub(super) fn export_card_h(&self) -> f32 {
        if self.project.profiles.is_empty() { 120.0 } else { 154.0 }
    }

    /// The profiles of the export card, and its status line.
    pub(super) fn build_profiles(&mut self, scene: &mut Scene, root: ElementId, x: f32, cy: f32, w: f32, h: f32, th: StudioTheme) {
        let mut pill = |s: &mut Self, r: Rect, tag: u32, label: &str, tip: String| {
            let id = scene.insert(Some(root), r, Primitive::Rect { fill: th.surface_elev, radius: 10.0, border_color: Some(th.border_subtle), border_width: 1.0 });
            scene.set_interactive(id, WidgetTag(tag), true);
            s.text(scene, root, r, label, if r.h < 24.0 { 10.5 } else { 11.0 }, th.accent, TextAlign::Center);
            s.tooltips.push((tag, r, tip, false));
        };
        pill(self, Rect::new(x + w - 108.0, cy + 5.0, 84.0, 19.0), TAG_PROFILE_NEW, "New profile", "Name a set of formats to export together".into());
        let pages = self.profile_pages();
        // Profiles may have been removed, or another font opened.
        self.exports.page = self.exports.page.min(pages - 1);
        if pages > 1 {
            let at = format!("More {}/{}", self.exports.page + 1, pages);
            pill(self, Rect::new(x + w - 186.0, cy + 5.0, 72.0, 19.0), TAG_PROFILE_MORE, &at, "Show the other export profiles".into());
        }
        let shown: Vec<(String, String)> = self.project.profiles.iter().skip(self.exports.page * SHOWN).take(SHOWN).map(|p| (p.name.clone(), p.text())).collect();
        let one = (w - 48.0 - 6.0 * (shown.len().max(1) - 1) as f32) / shown.len().max(1) as f32;
        for (i, (name, text)) in shown.into_iter().enumerate() {
            let label: String = name.chars().take((one / 7.0) as usize).collect();
            pill(self, Rect::new(x + 24.0 + i as f32 * (one + 6.0), cy + 96.0, one, 28.0), TAG_PROFILE_RUN + i as u32, &label, text);
        }
        let busy = self.exports.busy();
        let ink = if busy.is_some() { th.accent } else { th.text_secondary };
        let line: String = busy.unwrap_or_else(|| self.last_export_status.clone()).chars().take(((w - 48.0) / 5.0) as usize).collect();
        self.text(scene, root, Rect::new(x + 24.0, cy + h - 24.0, w - 48.0, 16.0), &line, 10.0, ink, TextAlign::Left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> (GlyphForgeApp, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("gf-export-ui-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = GlyphForgeApp::new();
        a.export_dir = dir.to_string_lossy().to_string();
        (a, dir)
    }

    fn click(a: &mut GlyphForgeApp, tag: u32) {
        a.handle_action(InputAction::Click { tag: WidgetTag(tag) });
    }

    #[test]
    fn an_export_has_the_font_as_it_was_and_is_not_done_twice() {
        let (mut a, dir) = app("once");
        a.exports.wake = Some(|| ());
        let want = crate::ttf_compiler::compile_static_ttf_hinted(&a.project, "Regular");
        a.export_font("vf");
        a.export_font("ttf");
        a.export_font("ttf");
        assert!(a.status_hint.starts_with("Already") || a.exports.running.is_none(), "{}", a.status_hint);
        // An edit made now is not in the file that was asked for before.
        crate::actions::run(&mut a.project, "width", "1111", &["A".into()]).unwrap();
        a.finish_exports();
        let got = std::fs::read(std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with("-Regular.ttf")).unwrap()).unwrap();
        let hmtx = |f: &[u8]| crate::importers::import_ttf_bytes(f).unwrap().glyphs["A"].layers.values().next().unwrap().advance_width;
        assert_eq!(hmtx(&got), hmtx(&want));
        assert_ne!(hmtx(&got), 1111.0);
        // Asked again, it has the edit; a waiting one takes the latest state.
        a.export_font("vf");
        a.export_font("ttf");
        crate::actions::run(&mut a.project, "width", "1212", &["A".into()]).unwrap();
        a.export_font("ttf");
        a.finish_exports();
        assert!(a.exports.waiting.is_empty() && a.exports.busy().is_none());
        assert!(a.last_export_status.starts_with("Exported"), "{}", a.last_export_status);
        let files: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert_eq!(files.len(), 2, "{files:?}");
        let got = std::fs::read(dir.join(files.iter().find(|f| f.ends_with("-Regular.ttf")).unwrap())).unwrap();
        assert_eq!(hmtx(&got), 1212.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_profile_can_be_reached_and_run() {
        let (mut a, dir) = app("many");
        for i in 0..7 {
            crate::actions::run(&mut a.project, "save_profile", &format!("P{i} = formats:ttf masters:Regular folder:p{i}"), &[]).unwrap();
        }
        let mut scene = Scene::new();
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, TAG_PROFILE_MORE);
        click(&mut a, TAG_PROFILE_MORE);
        click(&mut a, TAG_PROFILE_RUN);
        a.finish_exports();
        assert!(dir.join("p6").is_dir(), "{}", a.status_hint);
        // Round to the first three again.
        click(&mut a, TAG_PROFILE_MORE);
        click(&mut a, TAG_PROFILE_RUN + 2);
        a.finish_exports();
        assert!(dir.join("p2").is_dir(), "{}", a.status_hint);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn buttons_and_actions_run_profiles_and_name_failures() {
        let (mut a, dir) = app("profiles");
        let mut scene = Scene::new();
        click(&mut a, TAG_PROFILE_NEW);
        a.shell.palette.as_mut().unwrap().query = "Two = formats:ttf,woff2 masters:Regular folder:two".into();
        a.handle_nav_key("enter");
        assert_eq!(a.project.profiles.len(), 1, "{}", a.status_hint);
        a.build_scene(&mut scene, 1440.0, 900.0);
        click(&mut a, TAG_PROFILE_RUN);
        a.finish_exports();
        assert_eq!(std::fs::read_dir(dir.join("two")).unwrap().count(), 2, "{}", a.status_hint);
        a.project.masters.iter_mut().find(|m| m.name == "Regular").unwrap().name = "Book".into();
        click(&mut a, TAG_PROFILE_RUN);
        a.finish_exports();
        assert!(a.status_hint.contains("no master named `Regular`"), "{}", a.status_hint);
        let i = crate::actions::ACTIONS.iter().position(|x| x.id == "export_instances").unwrap();
        a.run_with(i, "all".into());
        a.finish_exports();
        assert_eq!(std::fs::read_dir(dir.join("all")).unwrap().count(), a.project.masters.len(), "{}", a.status_hint);
        // Bitmap fonts are written beside the editor, and one is opened as background.
        a.active_master = "Book".into();
        let i = crate::actions::ACTIONS.iter().position(|x| x.id == "export_bdf").unwrap();
        a.run_with(i, "12 bitmaps".into());
        a.finish_exports();
        let bdf = std::fs::read_dir(dir.join("bitmaps")).unwrap().flatten().next().unwrap().path();
        a.open_project_path(&bdf.to_string_lossy()).unwrap();
        assert!(a.project.glyphs.values().any(|g| g.background.is_some()), "{}", a.status_hint);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
