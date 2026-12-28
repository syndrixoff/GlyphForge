//! Earlier drawings of one glyph from the git history of its source: a UFO, a designspace, a
//! `.glyphspackage`, a `.gforge` or a `.glyphs` file.
//!
//! git is run without a shell, with paths as arguments, and with what a repository can set to
//! run programs (hooks, file monitor, signature checks, fetching) turned off. Only the history
//! is read; nothing in the repository changes.

use crate::model::{FontProject, GlyphLayer};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How many commits are looked at.
const MOST_COMMITS: usize = 200;
/// The largest old file that is read.
const MOST_BYTES: u64 = 128 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub rev: String,
    pub date: String,
    pub author: String,
    pub subject: String,
}

impl Commit {
    pub fn line(&self) -> String {
        format!("{}  {}  {}  {}", &self.rev[..self.rev.len().min(10)], self.date, self.author, self.subject)
    }
}

/// Where a glyph is kept.
enum Store {
    /// A folder with one file per glyph, and the glyph's file in it.
    Ufo { root: PathBuf, layer: PathBuf, file: String },
    Package { root: PathBuf, file: String },
    /// One file with the whole font.
    Whole { root: PathBuf, file: String, glyphs_format: bool },
}

fn git(dir: &Path, args: &[&OsStr]) -> Result<Vec<u8>, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(["--no-pager", "--literal-pathspecs", "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "log.showSignature=false"]);
    c.args(args).stdin(Stdio::null());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_NAMESPACE", "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT", "GIT_EXTERNAL_DIFF"] {
        c.env_remove(v);
    }
    // A partial clone must not reach for a server.
    c.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "").env("GIT_TERMINAL_PROMPT", "0");
    let out = c.output().map_err(|e| format!("git cannot be run: {e}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git: {}", said.lines().next().unwrap_or("it failed").trim_start_matches("fatal: ")));
    }
    Ok(out.stdout)
}

/// The most glyphs read along with one for its components.
const MOST_PARTS: usize = 200;

/// The glyphs a `.glif` is composed of.
fn bases(glif: &str) -> Vec<String> {
    glif.split("<component").skip(1).filter_map(|t| {
        let tag = t.split('>').next()?;
        let value = tag.split_once("base=")?.1;
        let quote = value.chars().next()?;
        let name = value.get(1..)?.split(quote).next()?;
        Some(name.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
    }).collect()
}

/// `file` (relative to `root`) as it was in `rev`.
fn blob(root: &Path, rev: &str, file: &str) -> Result<String, String> {
    let at = format!("{rev}:./{file}");
    let size = git(root, &["cat-file".as_ref(), "-s".as_ref(), at.as_ref()])?;
    if String::from_utf8_lossy(&size).trim().parse::<u64>().map_or(true, |n| n > MOST_BYTES) {
        return Err(format!("{file} is too large to read from the history"));
    }
    String::from_utf8(git(root, &["cat-file".as_ref(), "blob".as_ref(), at.as_ref()])?).map_err(|_| format!("{file} is not text in {rev}"))
}

/// The file of a glyph in a `contents.plist`.
fn in_contents(xml: &str, glyph: &str) -> Option<String> {
    let file = crate::formats_io::xml_plist(xml).str(glyph)?.to_string();
    // A name from a file must stay in its folder.
    (!file.is_empty() && !file.contains(['/', '\\']) && file != "..").then_some(file)
}

fn ufo_store(root: PathBuf, layer: Option<&str>, glyph: &str) -> Result<Store, String> {
    let folder = match layer {
        Some(l) => crate::formats_io::ufo_layer_folder(&root, l)?.unwrap_or_else(|| "glyphs".into()),
        None => "glyphs".into(),
    };
    let contents = std::fs::read_to_string(root.join(&folder).join("contents.plist")).map_err(|e| format!("{}: {e}", root.display()))?;
    // A glyph that was removed since is found in the last commit.
    let file = match in_contents(&contents, glyph) {
        Some(f) => f,
        None => blob(&root, "HEAD", &format!("{folder}/contents.plist")).ok().and_then(|x| in_contents(&x, glyph)).ok_or_else(|| format!("{} has no glyph `{glyph}`", root.display()))?,
    };
    Ok(Store::Ufo { root, layer: folder.into(), file })
}

fn store(source: &Path, glyph: &str, master: &str) -> Result<Store, String> {
    let lower = source.to_string_lossy().trim_end_matches('/').to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    let whole = |glyphs_format| {
        let file = source.file_name().ok_or("the source has no file name")?.to_string_lossy().into_owned();
        let root = source.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
        Ok::<_, String>(Store::Whole { root, file, glyphs_format })
    };
    match ext {
        "ufo" => ufo_store(source.to_path_buf(), None, glyph),
        "designspace" => {
            let (ufo, layer) = crate::designspace_io::source_of(source, master)?;
            ufo_store(ufo, layer.as_deref(), glyph)
        }
        "glyphspackage" => {
            let dir = source.join("glyphs");
            let named = |p: &Path| std::fs::read_to_string(p).ok().and_then(|t| crate::glyphs_io::parse_plist(&t).ok()).is_some_and(|g| g.str("glyphname") == Some(glyph));
            let found = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "glyph") && named(p));
            let file = found.and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned())).ok_or_else(|| format!("{} has no glyph `{glyph}`", source.display()))?;
            Ok(Store::Package { root: source.to_path_buf(), file })
        }
        "gforge" => whole(false),
        "glyphs" => whole(true),
        _ => Err("history needs a UFO, designspace, .glyphspackage, .glyphs or .gforge source".into()),
    }
}

impl Store {
    fn root(&self) -> &Path {
        match self {
            Store::Ufo { root, .. } | Store::Package { root, .. } | Store::Whole { root, .. } => root,
        }
    }

    fn path(&self) -> String {
        match self {
            Store::Ufo { layer, file, .. } => layer.join(file).to_string_lossy().into_owned(),
            Store::Package { file, .. } => format!("glyphs/{file}"),
            Store::Whole { file, .. } => file.clone(),
        }
    }

    /// The glyph as `rev` has it.
    fn read(&self, rev: &str, glyph: &str, master: &str) -> Result<GlyphLayer, String> {
        let font = match self {
            Store::Whole { root, file, glyphs_format: false } => crate::project_io::project_from_str(&blob(root, rev, file)?)?,
            Store::Whole { root, file, glyphs_format: true } => crate::glyphs_io::import_glyphs_text(&blob(root, rev, file)?)?,
            // The importers read folders: give them one with this glyph alone.
            Store::Ufo { root, layer, file } => {
                let folder = layer.to_string_lossy().into_owned();
                let contents = blob(root, rev, &format!("{folder}/contents.plist"))?;
                let then = in_contents(&contents, glyph).unwrap_or_else(|| file.clone());
                let glif = blob(root, rev, &format!("{folder}/{then}"))?;
                let dir = Scratch::new()?;
                std::fs::create_dir(dir.0.join("glyphs")).map_err(|e| e.to_string())?;
                for f in ["metainfo.plist", "fontinfo.plist"] {
                    if let Ok(t) = blob(root, rev, f) {
                        dir.write(f, &t)?;
                    }
                }
                // A turned component is drawn from its glyph, so that must be there too.
                let mut all = vec![(glyph.to_string(), glif)];
                let mut i = 0;
                while i < all.len() && all.len() <= MOST_PARTS {
                    for base in bases(&all[i].1) {
                        if all.len() <= MOST_PARTS && !all.iter().any(|a| a.0 == base) {
                            if let Some(t) = in_contents(&contents, &base).and_then(|f| blob(root, rev, &format!("{folder}/{f}")).ok()) {
                                all.push((base, t));
                            }
                        }
                    }
                    i += 1;
                }
                let mut listed = String::new();
                for (n, (name, text)) in all.iter().enumerate() {
                    listed.push_str(&format!("<key>{}</key><string>g{n}.glif</string>", crate::formats_io::xml_escape(name)));
                    dir.write(&format!("glyphs/g{n}.glif"), text)?;
                }
                dir.write("glyphs/contents.plist", &format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>{listed}</dict></plist>\n"))?;
                crate::formats_io::import_ufo_v3(&dir.0)?
            }
            Store::Package { root, file } => {
                let dir = Scratch::new()?;
                std::fs::create_dir(dir.0.join("glyphs")).map_err(|e| e.to_string())?;
                dir.write("fontinfo.plist", &blob(root, rev, "fontinfo.plist")?)?;
                dir.write("glyphs/glyph.glyph", &blob(root, rev, &format!("glyphs/{file}"))?)?;
                crate::glyphs_io::import_glyphspackage(&dir.0)?
            }
        };
        let g = font.glyphs.get(glyph).ok_or_else(|| format!("{rev} has no glyph `{glyph}`"))?;
        // A source of one master has one layer, whatever it is called.
        let layer = match self {
            Store::Ufo { .. } => g.layers.values().next(),
            _ => g.layers.get(master).or_else(|| g.layers.values().next().filter(|_| font.masters.len() == 1)),
        };
        let mut layer = layer.cloned().ok_or_else(|| format!("{rev} has no drawing of `{glyph}` in the master {master}"))?;
        // A UFO gives the height of a glyph to the glyph, not to its layer.
        if matches!(self, Store::Ufo { .. }) {
            layer.vertical = g.vertical;
        }
        Ok(layer)
    }
}

/// A folder of our own for a moment.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("gf-history-{}-{n}-{now}", std::process::id()));
        let mut make = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
        // It must be new: nothing that another left there is used.
        make.create(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The commits that changed the drawing of `glyph`, newest first, and whether older ones were
/// not looked at. For a source with one file per glyph these are the commits of that file.
pub fn commits(source: &Path, glyph: &str, master: &str) -> Result<(Vec<Commit>, bool), String> {
    let store = store(source, glyph, master)?;
    let most = format!("-{}", MOST_COMMITS + 1);
    let path = store.path();
    let log = git(store.root(), &["log".as_ref(), most.as_ref(), "--no-show-signature".as_ref(), "--no-textconv".as_ref(), "--no-ext-diff".as_ref(), "--no-renames".as_ref(), "--date=format:%Y-%m-%d %H:%M".as_ref(), "--format=%H%x1f%ad%x1f%an%x1f%s%x1e".as_ref(), "--".as_ref(), path.as_ref()])?;
    let mut all: Vec<Commit> = String::from_utf8_lossy(&log)
        .split('\u{1e}')
        .filter_map(|r| {
            let mut f = r.trim_start_matches('\n').split('\u{1f}');
            Some(Commit { rev: f.next().filter(|h| !h.is_empty())?.into(), date: f.next()?.into(), author: f.next()?.into(), subject: f.next()?.into() })
        })
        .collect();
    let more = all.len() > MOST_COMMITS;
    if let Store::Whole { .. } = store {
        // The file changes with every glyph: keep the commits where this one differs.
        let drawn: Vec<Option<String>> = all.iter().map(|c| store.read(&c.rev, glyph, master).ok().map(|l| format!("{l:?}"))).collect();
        let mut i = 0;
        all.retain(|_| {
            i += 1;
            drawn[i - 1] != drawn.get(i).cloned().flatten()
        });
    }
    // The one commit more was read to compare the oldest of the others with.
    if more {
        let extra = String::from_utf8_lossy(&log).split('\u{1e}').filter(|r| r.len() > 1).nth(MOST_COMMITS).and_then(|r| r.trim_start_matches('\n').split('\u{1f}').next().map(String::from));
        all.retain(|c| Some(&c.rev) != extra.as_ref());
    }
    Ok((all, more))
}

/// The drawing of `glyph` in a commit, given by its hash.
pub fn drawing(source: &Path, rev: &str, glyph: &str, master: &str) -> Result<GlyphLayer, String> {
    // A hash only, so that nothing can be read as an option or another kind of name.
    if !(4..=64).contains(&rev.len()) || !rev.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("`{rev}` is not a commit: give its hash, as `history` lists it"));
    }
    store(source, glyph, master)?.read(rev, glyph, master)
}

/// Put an old drawing in place of the present one in `master`.
pub fn restore(project: &mut FontProject, source: &Path, rev: &str, glyph: &str, master: &str) -> Result<String, String> {
    let mut old = drawing(source, rev, glyph, master)?;
    if !project.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{master}`"));
    }
    old.master_name = master.into();
    // A glyph file alone does not hold these: the present ones stay.
    let per_glyph = !matches!(store(source, glyph, master)?, Store::Whole { .. });
    if let Some(g) = project.glyphs.get(glyph) {
        if let Some(now) = g.layers.get(master) {
            // Formats without guides for a glyph: the present ones stay.
            let has = ["gforge", "ufo", "designspace", "glyphs", "glyphspackage", "fontra"];
            if !source.extension().is_some_and(|e| has.iter().any(|h| e.eq_ignore_ascii_case(h))) {
                old.guides = now.guides.clone();
            }
            if now.vertical.is_none() && old.vertical == g.vertical {
                old.vertical = None;
            }
        }
    }
    if let Some(now) = project.glyphs.get(glyph).and_then(|g| g.layers.get(master)).filter(|_| per_glyph) {
        if old.bracket_layers.is_empty() {
            old.bracket_layers = now.bracket_layers.clone();
        }
        if old.sigma_trajectories.is_empty() {
            old.sigma_trajectories = now.sigma_trajectories.clone();
        }
        if old.color_layers.is_empty() {
            old.color_layers = now.color_layers.clone();
        }
        if old.sketch.is_empty() {
            old.sketch = now.sketch.clone();
        }
    }
    let gone: Vec<&str> = old.elements.iter().filter_map(|e| e.component_ref.as_deref()).filter(|c| !project.glyphs.contains_key(*c)).collect();
    let warn = if gone.is_empty() { String::new() } else { format!("; it uses glyphs the font no longer has: {}", gone.join(", ")) };
    if !project.glyphs.contains_key(glyph) {
        let mut g = crate::model::Glyph::new(glyph, crate::glyph_db::unicode_for_name(glyph));
        for m in &project.masters {
            g.layers.insert(m.name.clone(), GlyphLayer { master_name: m.name.clone(), ..old.clone() });
        }
        crate::actions::add_glyph(project, g);
    } else if let Some(g) = project.glyphs.get_mut(glyph) {
        g.layers.insert(master.into(), old);
    }
    let apart = project.glyphs.get(glyph).is_some_and(|g| {
        let restored = g.layers.get(master);
        g.layers.iter().filter(|l| l.0 != master).any(|l| restored.is_some_and(|r| crate::variations::check_master_compatibility(r, l.1) == crate::variations::MasterMatchStatus::RedIncompatible))
    });
    let apart = if apart { "; it no longer interpolates with the other masters: see `compat`" } else { "" };
    Ok(format!("Restored {glyph} in {master} from {}{warn}{apart}", &rev[..rev.len().min(10)]))
}

/// A drawing as text: width, then each contour, component and anchor.
pub fn describe(l: &GlyphLayer) -> Vec<String> {
    let n = |v: f32| (v * 100.0).round() / 100.0;
    let contours = l.all_contours();
    let points: usize = contours.iter().map(|c| c.nodes.len()).sum();
    let mut out = vec![format!("width {}, {} contours with {points} points", n(l.advance_width), contours.len())];
    for (i, c) in contours.iter().enumerate() {
        let shown: Vec<String> = c.nodes.iter().take(40).map(|p| format!("{},{}", n(p.pt.x), n(p.pt.y))).collect();
        let more = if c.nodes.len() > 40 { " ..." } else { "" };
        out.push(format!("  contour {i} ({}): {}{more}", if c.closed { "closed" } else { "open" }, shown.join(" ")));
    }
    out.extend(l.elements.iter().filter_map(|e| e.component_ref.as_ref()).map(|c| format!("  component {c}")));
    out.extend(l.anchors.iter().map(|a| format!("  anchor {} {},{}", a.name, n(a.pt.x), n(a.pt.y))));
    out
}

/// Left, bottom, right and top that hold the advance, the usual heights and all of the drawings.
pub(crate) fn frame(project: &FontProject, master: &str, layers: &[&GlyphLayer]) -> (f32, f32, f32, f32) {
    let m = project.masters.iter().find(|m| m.name == master).map(|m| m.metrics.clone()).unwrap_or_default();
    let start = (0.0, m.descender.min(-m.upm * 0.2), m.upm * 0.5, m.ascender.max(m.upm * 0.8));
    layers.iter().fold(start, |a, l| {
        let a = (a.0, a.1, a.2.max(l.advance_width), a.3);
        match crate::ttf_compiler::flatten_layer_components(project, l, master).bounds() {
            Some(b) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
            None => a,
        }
    })
}

/// The old drawing in black over the present one in grey.
pub fn picture(project: &FontProject, old: &GlyphLayer, glyph: &str, master: &str) -> Result<crate::proof::Image, String> {
    const OLD: &str = "\u{1}old";
    let mut with = project.clone();
    let mut g = crate::model::Glyph::new(OLD, None);
    g.layers.insert(master.into(), GlyphLayer { master_name: master.into(), ..old.clone() });
    with.glyphs.insert(OLD.into(), g);
    if !with.masters.iter().any(|m| m.name == master) {
        return Err(format!("no master named `{master}`"));
    }
    let drawn: Vec<&GlyphLayer> = [glyph, OLD].iter().filter_map(|n| with.glyphs.get(*n)?.layers.get(master)).collect();
    let (left, bottom, right, top) = frame(&with, master, &drawn);
    let scale = 500.0 / (top - bottom).max(1.0);
    let margin = 30.0;
    let (w, h) = ((((right - left) * scale) + 2.0 * margin).clamp(1.0, 4000.0) as usize, 500 + 2 * margin as usize);
    let to = [scale, 0.0, 0.0, -scale, margin - left * scale, margin + top * scale];
    let mut pixels = vec![255u8; w * h];
    crate::proof::cover(&with, master, &[(glyph.to_string(), 0.0, 0.0)], &to, w, h, |i, a| pixels[i] = 255 - (u16::from(a) * 70 / 255) as u8);
    crate::proof::cover(&with, master, &[(OLD.to_string(), 0.0, 0.0)], &to, w, h, |i, a| pixels[i] = (u16::from(pixels[i]) * (255 - u16::from(a) * 3 / 4) / 255) as u8);
    Ok(crate::proof::Image { width: w, height: h, pixels, rgba: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.templateDir=", "-c", "core.hooksPath=/dev/null"]).args(args).output().unwrap();
        assert!(ok.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    fn set(p: &mut FontProject, glyph: &str, width: f32) {
        p.glyphs.get_mut(glyph).unwrap().layers.get_mut("Regular").unwrap().advance_width = width;
    }

    #[test]
    fn a_glyph_is_followed_and_restored_in_each_source_without_running_anything_of_the_repository() {
        let dir = std::env::temp_dir().join(format!("gf-history-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q"]);
        let mut p = crate::opentype::seed_demo_project();
        let sources = ["f.ufo", "f.glyphspackage", "f.gforge", "f.glyphs"].map(|n| dir.join(n));
        let save = |p: &FontProject, message: &str| {
            for s in &sources {
                if crate::formats_io::save_source(p, "Regular", s).unwrap().is_none() {
                    crate::project_io::save_project(p, s).unwrap();
                }
            }
            run(&dir, &["add", "-A"]);
            run(&dir, &["commit", "-q", "-m", message]);
        };
        set(&mut p, "A", 500.0);
        save(&p, "first");
        set(&mut p, "A", 640.0);
        save(&p, "wider A");
        set(&mut p, "O", 710.0);
        save(&p, "wider O");
        // What a repository may set to run programs.
        let ran = dir.join("ran");
        let script = dir.join("run.sh");
        std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::PermissionsExt::set_mode(&mut std::fs::metadata(&script).unwrap().permissions(), 0o755);
        run(&dir, &["config", "core.fsmonitor", &script.to_string_lossy()]);
        run(&dir, &["config", "log.showSignature", "true"]);
        run(&dir, &["config", "gpg.program", &script.to_string_lossy()]);
        for s in &sources {
            let (list, more) = commits(s, "A", "Regular").unwrap_or_else(|e| panic!("{}: {e}", s.display()));
            assert_eq!(list.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["wider A", "first"], "{}", s.display());
            assert!(!more);
            let old = drawing(s, &list[1].rev, "A", "Regular").unwrap();
            assert_eq!(old.advance_width, 500.0, "{}", s.display());
            assert_eq!(old.all_contours().len(), p.glyphs["A"].layers["Regular"].all_contours().len());
            let mut q = p.clone();
            // What a glyph file cannot hold stays.
            crate::actions::add_swap(&mut q, "A", &[("wght".to_string(), 500.0, 900.0)], "O").unwrap();
            let per_glyph = s.extension().is_some_and(|e| e == "ufo" || e == "glyphspackage");
            restore(&mut q, s, &list[1].rev[..12], "A", "Regular").unwrap();
            assert_eq!(q.glyphs["A"].layers["Regular"].advance_width, 500.0);
            assert_eq!(!q.glyphs["A"].layers["Regular"].bracket_layers.is_empty(), per_glyph, "{}", s.display());
            assert_eq!(q.glyphs["O"], p.glyphs["O"]);
            // A glyph the font has lost comes back.
            q.glyphs.remove("A");
            restore(&mut q, s, &list[0].rev, "A", "Regular").unwrap();
            assert_eq!(q.glyphs["A"].layers["Regular"].advance_width, 640.0);
            assert!(picture(&q, &old, "A", "Regular").unwrap().pixels.iter().any(|v| *v < 100));
        }
        assert!(!ran.exists());
        // A turned component is drawn from its glyph at that commit.
        let glif = dir.join("f.ufo/glyphs/O_.glif");
        let text = std::fs::read_to_string(&glif).unwrap();
        let outline = "<outline><component base=\"A\" xScale=\"0\" xyScale=\"1\" yxScale=\"-1\" yScale=\"0\"/></outline>";
        let start = text.find("<outline>").unwrap();
        let end = text.find("</outline>").unwrap() + "</outline>".len();
        std::fs::write(&glif, format!("{}{outline}{}", &text[..start], &text[end..])).unwrap();
        // A drawing that no longer fits the other masters is named.
        let mut two = p.clone();
        let mut bold = two.masters[0].clone();
        bold.name = "Bold".into();
        two.masters.push(bold);
        let regular = two.glyphs["O"].layers["Regular"].clone();
        two.glyphs.get_mut("O").unwrap().layers.insert("Bold".into(), regular);
        let first = commits(&sources[0], "O", "Regular").unwrap().0.last().unwrap().rev.clone();
        assert!(!restore(&mut two, &sources[0], &first, "O", "Regular").unwrap().contains("interpolates"));
        two.glyphs.get_mut("O").unwrap().layers.get_mut("Bold").unwrap().elements.clear();
        assert!(restore(&mut two, &sources[0], &first, "O", "Regular").unwrap().contains("no longer interpolates"));
        run(&dir, &["commit", "-qam", "turned"]);
        let (list, _) = commits(&sources[0], "O", "Regular").unwrap();
        let mut q = p.clone();
        let guide = crate::opentype::seed_demo_project().font_guides.first().cloned();
        q.glyphs.get_mut("O").unwrap().layers.get_mut("Regular").unwrap().guides.extend(guide.clone());
        restore(&mut q, &sources[0], &list[0].rev, "O", "Regular").unwrap();
        let o = &q.glyphs["O"].layers["Regular"];
        assert_eq!(o.all_contours().len(), p.glyphs["A"].layers["Regular"].all_contours().len());
        assert!(o.guides.is_empty(), "the drawing of that commit has no guides");
        assert!(drawing(&sources[0], "--output=x", "A", "Regular").unwrap_err().contains("not a commit"));
        assert!(commits(&dir.join("f.ufo"), "no such", "Regular").is_err());
        assert!(commits(&dir.join("f.ttf"), "A", "Regular").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
