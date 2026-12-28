//! Exports: files that appear only when they are complete, and profiles, which are named sets of
//! formats and designs written together, with a page for web fonts when wanted.

use crate::instances::Location;
use crate::model::FontProject;
use std::path::{Path, PathBuf};

// =============================================================================
// Files
// =============================================================================

/// Files that are written beside their places and put there together at the end. What is not
/// finished leaves nothing behind.
#[derive(Default)]
pub struct Batch {
    /// Temporary file, its place, the path asked for, its size.
    files: Vec<(PathBuf, PathBuf, PathBuf, usize)>,
}

impl Batch {
    pub fn add(&mut self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let fail = |e: std::io::Error| format!("cannot write {}: {}", path.display(), e);
        // A link stays one: the file it leads to is written.
        let place = if path.is_symlink() { std::fs::canonicalize(path).map_err(fail)? } else { path.to_path_buf() };
        let name = place.file_name().ok_or_else(|| format!("`{}` is not a file path", path.display()))?.to_string_lossy();
        if path.is_dir() {
            return Err(format!("cannot write {}: it is a folder", path.display()));
        }
        if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d).map_err(|e| format!("cannot make the folder {}: {}", d.display(), e))?;
        }
        let tmp = place.with_file_name(format!(".{}.{}.{}.tmp", name, std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        // Listed first, so that a failed write is cleared away, too.
        self.files.push((tmp.clone(), place, path.to_path_buf(), bytes.len()));
        let mut f = std::fs::File::create(&tmp).map_err(fail)?;
        f.write_all(bytes).and_then(|_| f.sync_all()).map_err(fail)
    }

    /// Put the files in their places. Gives each with its size.
    pub fn finish(mut self) -> Result<Vec<(PathBuf, usize)>, String> {
        let mut done = Vec::new();
        while !self.files.is_empty() {
            let (tmp, place, path, n) = &self.files[0];
            std::fs::rename(tmp, place).map_err(|e| format!("cannot write {}: {}{}", path.display(), e, if done.is_empty() { String::new() } else { format!("; {} file(s) before it are written", done.len()) }))?;
            done.push((path.clone(), *n));
            self.files.remove(0);
        }
        Ok(done)
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        for (tmp, ..) in &self.files {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

/// Write one file: complete, or not at all.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<usize, String> {
    // A device or a pipe takes the bytes itself.
    if std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
        return std::fs::write(path, bytes).map(|_| bytes.len()).map_err(|e| format!("cannot write {}: {}", path.display(), e));
    }
    let mut b = Batch::default();
    b.add(path, bytes)?;
    b.finish().map(|_| bytes.len())
}

// =============================================================================
// Profiles
// =============================================================================

/// Name, file ending, and whether it is a variable font.
pub const FORMATS: [(&str, &str, bool); 10] = [
    ("ttf", "ttf", false), ("otf", "otf", false), ("woff", "woff", false), ("woff2", "woff2", false), ("pfb", "pfb", false), ("pfa", "pfa", false),
    ("vf-ttf", "ttf", true), ("vf-otf", "otf", true), ("vf-woff", "woff", true), ("vf-woff2", "woff2", true),
];

/// Which designs a profile writes as static fonts.
#[derive(Debug, Clone, PartialEq)]
pub enum Designs {
    /// Every named instance, or every master when there are none.
    All,
    Instances(Vec<String>),
    /// Every master when none is named.
    Masters(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    /// Places in [`FORMATS`].
    formats: Vec<usize>,
    pub designs: Designs,
    /// Relative to the folder of the exports.
    pub folder: String,
    pub hinted: bool,
    /// Write a page and a style sheet for the web fonts.
    pub page: bool,
}

const HELP: &str = "a profile is `name = formats:woff2,vf-ttf instances:all folder:web page:yes hinted:no`, or with masters:all, instances:\"Light,Semi Bold\"";

impl Profile {
    /// `name = conditions`, as [`HELP`] says.
    pub fn parse(text: &str) -> Result<Profile, String> {
        let (name, rest) = text.split_once('=').map(|(n, r)| (n.trim(), r)).filter(|(n, _)| !n.is_empty()).ok_or(HELP)?;
        if name.contains(['"', ',']) || name.chars().any(char::is_control) {
            return Err("a profile name has no quotes, commas or line breaks".into());
        }
        let mut p = Profile { name: name.into(), formats: Vec::new(), designs: Designs::All, folder: String::new(), hinted: true, page: false };
        if rest.chars().any(char::is_control) {
            return Err("a profile is one line".into());
        }
        let mut chosen = false;
        for (w, _) in crate::filters::words(rest) {
            let (key, value) = w.split_once(':').ok_or_else(|| format!("`{}` is not known; {}", w, HELP))?;
            let list = || value.split(',').map(str::trim).filter(|v| !v.is_empty()).map(String::from).collect::<Vec<_>>();
            let yes = || match value {
                "yes" | "on" => Ok(true),
                "no" | "off" => Ok(false),
                _ => Err(format!("`{}` takes yes or no", key)),
            };
            match key {
                "formats" | "format" => {
                    for f in list() {
                        let i = FORMATS.iter().position(|k| k.0 == f.to_lowercase()).ok_or_else(|| format!("no format `{}`; there is: {}", f, FORMATS.map(|f| f.0).join(" ")))?;
                        if !p.formats.contains(&i) {
                            p.formats.push(i);
                        }
                    }
                }
                "instances" | "masters" => {
                    if std::mem::replace(&mut chosen, true) {
                        return Err("a profile has instances or masters, listed once; use two profiles for both".into());
                    }
                    let names = if value.trim() == "all" { Vec::new() } else { list() };
                    if names.is_empty() && value.trim() != "all" {
                        return Err(format!("`{}:` needs names or `all`", key));
                    }
                    p.designs = match (key, names.is_empty()) {
                        ("masters", _) => Designs::Masters(names),
                        (_, true) => Designs::All,
                        _ => Designs::Instances(names),
                    };
                }
                "folder" => p.folder = value.trim().to_string(),
                "page" => p.page = yes()?,
                "hinted" => p.hinted = yes()?,
                _ => return Err(format!("`{}` is not known; {}", key, HELP)),
            }
        }
        if p.formats.is_empty() {
            return Err(format!("the profile has no formats; {}", HELP));
        }
        if p.page && !p.formats.iter().any(|f| !matches!(FORMATS[*f].1, "pfb" | "pfa")) {
            return Err("a page needs one of the formats woff2, woff, ttf or otf, static or variable".into());
        }
        Ok(p)
    }

    pub fn text(&self) -> String {
        let quoted = |s: String| if s.contains(char::is_whitespace) { format!("\"{}\"", s) } else { s };
        let mut s = format!("{} = formats:{}", self.name, self.formats.iter().map(|f| FORMATS[*f].0).collect::<Vec<_>>().join(","));
        match &self.designs {
            Designs::All => s.push_str(" instances:all"),
            Designs::Instances(n) => s.push_str(&format!(" instances:{}", quoted(n.join(",")))),
            Designs::Masters(n) if n.is_empty() => s.push_str(" masters:all"),
            Designs::Masters(n) => s.push_str(&format!(" masters:{}", quoted(n.join(",")))),
        }
        if !self.folder.is_empty() {
            s.push_str(&format!(" folder:{}", quoted(self.folder.clone())));
        }
        if self.page {
            s.push_str(" page:yes");
        }
        if !self.hinted {
            s.push_str(" hinted:no");
        }
        s
    }

    /// The designs of the static formats: name, place, and whether it is a master.
    fn designs(&self, p: &FontProject) -> Result<Vec<(String, Location, bool)>, String> {
        if self.formats.iter().all(|f| FORMATS[*f].2) {
            return Ok(Vec::new());
        }
        let masters = |names: &[String]| -> Result<Vec<_>, String> {
            match names.iter().find(|n| !p.masters.iter().any(|m| m.name == **n)) {
                Some(n) => Err(format!("no master named `{}`", n)),
                None => Ok(p.masters.iter().filter(|m| names.is_empty() || names.contains(&m.name)).map(|m| (m.name.clone(), m.location.clone(), true)).collect()),
            }
        };
        match &self.designs {
            Designs::All if p.instances.is_empty() => masters(&[]),
            Designs::All => {
                let inside: Vec<_> = p.instances.iter().filter(|i| crate::instances::outside(p, &i.1).is_none()).map(|(n, at)| (n.clone(), at.clone(), false)).collect();
                if inside.is_empty() {
                    return Err(crate::instances::left_out(p).join("; "));
                }
                Ok(inside)
            }
            Designs::Instances(names) => names.iter().map(|n| p.instances.iter().find(|i| i.0 == *n).map(|(n, at)| (n.clone(), at.clone(), false)).ok_or_else(|| format!("no instance named `{}`", n))).collect(),
            Designs::Masters(names) => masters(names),
        }
    }

    /// The names of the files the profile writes, which are all different.
    pub fn files(&self, p: &FontProject) -> Result<Vec<String>, String> {
        let family = file_part(&p.family_name);
        let mut out = Vec::new();
        for (name, ..) in self.designs(p)? {
            out.extend(self.formats.iter().filter(|f| !FORMATS[**f].2).map(|f| format!("{}-{}.{}", family, file_part(&name), FORMATS[*f].1)));
        }
        if self.formats.iter().any(|f| FORMATS[*f].2) && p.axes.is_empty() {
            return Err("a variable format needs a font with axes".into());
        }
        out.extend(self.formats.iter().filter(|f| FORMATS[**f].2).map(|f| format!("{}-VF.{}", family, FORMATS[*f].1)));
        if self.page {
            out.extend([format!("{}-fonts.css", family), format!("{}-fonts.html", family)]);
        }
        // Some systems do not tell capitals from small letters.
        for (i, f) in out.iter().enumerate() {
            if out[..i].iter().any(|o| o.to_lowercase() == f.to_lowercase()) {
                return Err(format!("two designs would be written as {}: rename one", f));
            }
        }
        Ok(out)
    }
}

/// The part of a file name made from a family or style name.
fn file_part(name: &str) -> String {
    let s: String = name.chars().filter(|c| c.is_alphanumeric() || *c == '-').collect();
    if s.is_empty() { "Font".into() } else { s }
}

/// Key of the profiles in source formats.
pub(crate) const PROFILES: &str = "glyphforge.profiles";

pub fn to_text(profiles: &[Profile]) -> String {
    profiles.iter().map(Profile::text).collect::<Vec<_>>().join("\n")
}

/// Profiles of a file; those this version does not understand are named in the notes.
pub fn from_text(text: &str, notes: &mut Vec<String>) -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        match Profile::parse(l) {
            Ok(p) => out.push(p),
            Err(e) => notes.push(format!("the export profile `{}` is left out: {}", l, e)),
        }
    }
    out
}

fn find<'a>(p: &'a FontProject, name: &str) -> Result<&'a Profile, String> {
    let low = name.trim().to_lowercase();
    p.profiles.iter().find(|f| f.name.to_lowercase() == low).ok_or_else(|| match p.profiles.len() {
        0 => "the font has no export profiles; make one with save_profile".to_string(),
        _ => format!("no export profile `{}`; there is: {}", name.trim(), p.profiles.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")),
    })
}

/// `name, folder`, as the action and the script command take it.
pub fn name_and_folder(text: &str) -> (String, String) {
    text.split_once(',').map_or((text.trim().to_string(), String::new()), |(n, f)| (n.trim().to_string(), f.trim().to_string()))
}

/// The actions of this file.
pub(crate) fn run_action(p: &mut FontProject, id: &str, text: &str) -> Result<String, String> {
    match id {
        "save_profile" => {
            let new = Profile::parse(text)?;
            let files = new.files(p)?;
            let msg = format!("Profile {} writes {} file(s): {}", new.name, files.len(), files.join(", "));
            match p.profiles.iter_mut().find(|f| f.name.to_lowercase() == new.name.to_lowercase()) {
                Some(old) => *old = new,
                None => p.profiles.push(new),
            }
            Ok(msg)
        }
        "remove_profile" => {
            let name = find(p, text)?.name.clone();
            p.profiles.retain(|f| f.name != name);
            Ok(format!("Removed the export profile {}", name))
        }
        _ => {
            let (name, folder) = name_and_folder(text);
            Order::Profile { name, dir: PathBuf::from(folder) }.run(p).map(|d| d.line())
        }
    }
}

// =============================================================================
// Running an export
// =============================================================================

/// One export, as asked for. It works on a project of its own, so it can run beside the editor.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    /// `ttf`, `otf` or `woff2` of a master, `vf` or `vf-otf` of the font.
    Font { format: String, master: String, dir: PathBuf },
    /// The design at a place on the axes.
    Place { at: Location, name: String, path: PathBuf },
    Instances { dir: PathBuf },
    Profile { name: String, dir: PathBuf },
    Proof { input: String, master: String, dir: PathBuf },
    /// One of [`crate::outputs::ACTIONS`].
    Output { id: &'static str, input: String, master: String, dir: PathBuf },
}

/// What an export wrote, and what to know about it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    pub files: Vec<(PathBuf, usize)>,
    pub notes: Vec<String>,
}

impl Done {
    pub fn line(&self) -> String {
        let size = |n: usize| if n < 1024 * 1024 { format!("{:.1} KB", n as f32 / 1024.0) } else { format!("{:.1} MB", n as f32 / 1048576.0) };
        let mut s = match &self.files[..] {
            [] => String::new(),
            [(f, n)] => format!("Exported {} ({})", f.file_name().map_or_else(|| f.display().to_string(), |f| f.to_string_lossy().to_string()), size(*n)),
            all => format!("Exported {} files ({}) to {}", all.len(), size(all.iter().map(|f| f.1).sum()), all[0].0.parent().map_or(String::new(), |d| if d.as_os_str().is_empty() { ".".into() } else { d.display().to_string() })),
        };
        for n in &self.notes {
            s.push_str(if s.is_empty() { "" } else { ". " });
            s.push_str(n);
        }
        s
    }

    fn warn(&mut self, all: impl IntoIterator<Item = String>) {
        for w in all.into_iter().map(|w| format!("Warning: {}", w)) {
            if !self.notes.contains(&w) {
                self.notes.push(w);
            }
        }
    }

    fn warn_variable(&mut self, p: &FontProject, cubic: bool) {
        self.warn(crate::ttf_compiler::avar2_warning(p).map(String::from));
        let still = crate::variations::unmatched(p);
        if !still.is_empty() {
            self.warn([format!("{} glyph(s) do not vary, their masters have different points: {}{}", still.len(), still[..still.len().min(12)].join(", "), if still.len() > 12 { " …" } else { "" })]);
        }
        self.warn(crate::checks::export_warnings(p, None, if cubic { crate::checks::MAX_COORD_CFF2 } else { crate::checks::MAX_COORD }));
    }
}

/// Bytes of a static font of `master`, by file ending.
fn static_font(p: &FontProject, master: &str, ext: &str, hinted: bool) -> Result<Vec<u8>, String> {
    let ttf = || if hinted { crate::ttf_compiler::compile_static_ttf_hinted(p, master) } else { crate::ttf_compiler::compile_static_ttf(p, master) };
    match ext {
        "otf" => Ok(crate::otf_cff::compile_static_otf(p, master)),
        "woff2" => crate::woff::encode_woff2(&ttf()),
        "woff" => crate::woff::encode_woff1(&ttf()),
        "pfb" | "pfa" => crate::postscript::compile_type1(p, master, ext == "pfa"),
        _ => Ok(ttf()),
    }
}

fn variable_font(p: &FontProject, ext: &str, hinted: bool) -> Result<Vec<u8>, String> {
    let ttf = || if hinted { crate::ttf_compiler::try_compile_variable_ttf(p) } else { crate::ttf_compiler::try_compile_variable_ttf_unhinted(p) };
    match ext {
        "otf" => crate::ttf_compiler::try_compile_variable_otf(p),
        "woff2" => crate::woff::encode_woff2(&ttf()?),
        "woff" => crate::woff::encode_woff1(&ttf()?),
        _ => ttf(),
    }
}

impl Order {
    /// What the status line calls it.
    pub fn title(&self, p: &FontProject) -> String {
        match self {
            Order::Font { format, master, .. } => match format.as_str() {
                "vf" => "the variable TTF".into(),
                "vf-otf" => "the variable OTF".into(),
                f => format!("{} {}", master, f.to_uppercase()),
            },
            Order::Place { name, .. } => name.clone(),
            Order::Instances { .. } => format!("{} static fonts", if p.instances.is_empty() { p.masters.len() } else { p.instances.len() }),
            Order::Profile { name, .. } => format!("the profile {}", name),
            Order::Proof { .. } => "the PDF proof".into(),
            Order::Output { id, .. } => crate::actions::find(id).map_or(*id, |a| a.title).to_string(),
        }
    }

    pub fn run(&self, p: &FontProject) -> Result<Done, String> {
        let mut done = Done::default();
        match self {
            Order::Font { format, master, dir } => {
                let part = |s: &str| s.replace([' ', '/', '\\'], "");
                let family = part(&p.family_name);
                let (file, bytes) = match format.as_str() {
                    "vf" | "vf-otf" => {
                        done.warn_variable(p, format == "vf-otf");
                        let ext = if format == "vf" { "ttf" } else { "otf" };
                        (format!("{}-VF.{}", family, ext), variable_font(p, ext, true)?)
                    }
                    "ttf" | "otf" | "woff2" => {
                        done.warn(crate::checks::export_warnings(p, Some(master), crate::checks::MAX_COORD));
                        (format!("{}-{}.{}", family, part(master), format), static_font(p, master, format, true)?)
                    }
                    other => return Err(format!("Unsupported export format: {}", other)),
                };
                let path = dir.join(file);
                done.files.push((path.clone(), write_file(&path, &bytes)?));
            }
            Order::Place { at, name, path } => {
                done.files.push((path.clone(), crate::instances::export_static(p, at, name, path)?));
                done.warn(crate::checks::export_warnings(p, None, crate::checks::MAX_COORD));
            }
            Order::Instances { dir } => {
                done.files = crate::instances::export_all(p, dir)?.into_iter().map(|(f, n)| (PathBuf::from(f), n)).collect();
                done.warn(crate::checks::export_warnings(p, None, crate::checks::MAX_COORD));
            }
            Order::Profile { name, dir } => done = run_profile(p, find(p, name)?, dir)?,
            Order::Proof { input, master, dir } => done.notes.push(crate::pdf::action(p, input, dir, master)?),
            Order::Output { id, input, master, dir } => done = crate::outputs::run(p, id, input, master, dir)?,
        }
        Ok(done)
    }
}

/// Everything of a profile. The files take their places only when all of them are made.
fn run_profile(p: &FontProject, profile: &Profile, base: &Path) -> Result<Done, String> {
    let of = |e: String| format!("profile {}: {}", profile.name, e);
    let mut names = profile.files(p).map_err(of)?.into_iter();
    let dir = if profile.folder.is_empty() { base.to_path_buf() } else { base.join(&profile.folder) };
    let (mut done, mut batch, mut faces) = (Done::default(), Batch::default(), Vec::new());
    let mut next = || names.next().unwrap_or_default();
    for (name, at, master) in profile.designs(p).map_err(of)? {
        let one = crate::instances::design(p, &name, &at, master).map_err(of)?;
        let mut files = Vec::new();
        for f in profile.formats.iter().filter(|f| !FORMATS[**f].2) {
            let file = next();
            batch.add(&dir.join(&file), &static_font(&one, &name, FORMATS[*f].1, profile.hinted).map_err(|e| of(format!("{}: {}", file, e)))?)?;
            files.push((FORMATS[*f].1, file));
        }
        done.warn(crate::checks::export_warnings(&one, Some(&name), crate::checks::MAX_COORD));
        faces.push(Face::fixed(&one, &name, files));
    }
    let mut files = Vec::new();
    for f in profile.formats.iter().filter(|f| FORMATS[**f].2) {
        let file = next();
        batch.add(&dir.join(&file), &variable_font(p, FORMATS[*f].1, profile.hinted).map_err(|e| of(format!("{}: {}", file, e)))?)?;
        done.warn_variable(p, FORMATS[*f].1 == "otf");
        files.push((FORMATS[*f].1, file));
    }
    if !files.is_empty() {
        faces.push(Face::variable(p, files));
    }
    if profile.page {
        let (css, html) = (next(), next());
        for (file, text) in [(&css, style_sheet(p, &mut faces)), (&html, page(p, &faces, &css))] {
            let path = dir.join(file);
            // A page that somebody wrote is not replaced.
            if std::fs::read(&path).is_ok_and(|old| !old.windows(MARK.len()).any(|w| w == MARK.as_bytes())) {
                return Err(of(format!("{} is there already and was not made by this export: move it away", path.display())));
            }
            batch.add(&path, text.as_bytes())?;
        }
    }
    done.files = batch.finish()?;
    Ok(done)
}

// =============================================================================
// The page for web fonts
// =============================================================================

const MARK: &str = "Made by GlyphForge";

/// One `@font-face`.
struct Face {
    title: String,
    /// The `font-family` it is used by.
    family: String,
    /// Lines of the rule that choose it: weight, width, slope.
    rule: String,
    /// The same as an element asks for it.
    ask: String,
    files: Vec<(&'static str, String)>,
    axes: Vec<crate::model::DesignAxis>,
}

impl Face {
    fn fixed(one: &FontProject, name: &str, files: Vec<(&'static str, String)>) -> Face {
        let s = crate::ttf_compiler::Style::of(one, name);
        let wide = [50.0, 62.5, 75.0, 87.5, 100.0, 112.5, 125.0, 150.0, 200.0][(s.width_class.clamp(1, 9) - 1) as usize];
        let rule = format!("  font-weight: {};\n  font-stretch: {}%;\n  font-style: {};\n", s.weight_class, wide, if s.italic { "italic" } else { "normal" });
        Face { title: name.into(), family: one.family_name.clone(), ask: rule.clone(), rule, files, axes: Vec::new() }
    }

    fn variable(p: &FontProject, files: Vec<(&'static str, String)>) -> Face {
        let mut rule = String::new();
        for a in &p.axes {
            match a.tag.as_str() {
                "wght" => rule.push_str(&format!("  font-weight: {} {};\n", a.min.max(1.0), a.max.min(1000.0))),
                "wdth" => rule.push_str(&format!("  font-stretch: {}% {}%;\n", a.min, a.max)),
                // The sheet counts angles the other way round.
                "slnt" => rule.push_str(&format!("  font-style: oblique {}deg {}deg;\n", 0.0 - a.max, 0.0 - a.min)),
                _ => {}
            }
        }
        // The sliders start at the default place, which need not be the one a page takes by itself.
        let at: Vec<String> = p.axes.iter().map(|a| format!("{} {}", css_text(&a.tag), a.default)).collect();
        let ask = if at.is_empty() { String::new() } else { format!("  font-variation-settings: {};\n", at.join(", ")) };
        Face { title: "Variable".into(), family: format!("{} Variable", p.family_name), rule, ask, files, axes: p.axes.clone() }
    }
}

fn css_text(s: &str) -> String {
    let safe: String = s.chars().map(|c| match c {
        '"' | '\\' | '<' | '>' | '&' => format!("\\{:x} ", c as u32),
        c if c.is_control() => " ".into(),
        c => c.to_string(),
    }).collect();
    format!("\"{}\"", safe)
}

fn style_sheet(p: &FontProject, faces: &mut [Face]) -> String {
    // In a comment nothing may end it.
    let mut s = format!("@charset \"utf-8\";\n/* {}: {} */\n", MARK, p.family_name.replace('*', ""));
    for i in 0..faces.len() {
        // Two designs that differ in nothing a style sheet can ask for get families of their own.
        if faces[..i].iter().any(|f| f.family == faces[i].family && f.rule == faces[i].rule) {
            faces[i].family = format!("{} {}", faces[i].family, faces[i].title);
        }
        let f = &faces[i];
        let kinds = [("woff2", "woff2"), ("woff", "woff"), ("ttf", "truetype"), ("otf", "opentype")];
        let src: Vec<String> = kinds.iter().filter_map(|(ext, kind)| f.files.iter().find(|g| g.0 == *ext).map(|g| format!("url({}) format(\"{}\")", css_text(&g.1), kind))).collect();
        s.push_str(&format!("\n@font-face {{\n  font-family: {};\n  src: {};\n{}  font-display: swap;\n}}\n", css_text(&f.family), src.join(",\n       "), f.rule));
    }
    s
}

fn page(p: &FontProject, faces: &[Face], css: &str) -> String {
    let esc = crate::formats_io::xml_escape;
    let sample = crate::samples::pick(p, &Default::default()).map(|s| s.0).unwrap_or_else(|_| p.ordered_glyphs().iter().filter_map(|(_, g)| char::from_u32(g.unicode?)).filter(|c| !c.is_control()).take(40).collect());
    let sample: String = sample.lines().map(|l| format!("<span dir=\"auto\">{}</span>", esc(l))).collect::<Vec<_>>().join("\n");
    let (mut styles, mut body) = (String::new(), String::new());
    for (i, f) in faces.iter().enumerate() {
        styles.push_str(&format!(".f{} {{\n  font-family: {};\n{}}}\n", i, css_text(&f.family), f.ask));
        body.push_str(&format!("<section>\n<h2>{}</h2>\n", esc(&f.title)));
        if !f.axes.is_empty() {
            body.push_str(&format!("<div class=\"axes\" data-for=\"s{}\">\n", i));
            for a in &f.axes {
                let step = if a.max - a.min > 20.0 { "1" } else { "any" };
                body.push_str(&format!("<label>{} <input type=\"range\" data-tag=\"{}\" min=\"{}\" max=\"{}\" value=\"{}\" step=\"{}\"> <output>{}</output></label>\n", esc(&a.name), esc(&a.tag), a.min, a.max, a.default, step, a.default));
            }
            body.push_str("</div>\n");
        }
        body.push_str(&format!("<p id=\"s{}\" class=\"sample f{}\" contenteditable spellcheck=\"false\">{}</p>\n", i, i, sample));
        body.push_str(&format!("<p class=\"files\">{}</p>\n</section>\n", f.files.iter().map(|g| format!("<a href=\"{0}\" download>{0}</a>", esc(&g.1))).collect::<Vec<_>>().join(" ")));
    }
    format!(
        r#"<!DOCTYPE html>
<!-- {MARK} -->
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{family}</title>
<link rel="stylesheet" href="{css}">
<style>
:root {{ color-scheme: light dark; --line: color-mix(in srgb, currentColor 18%, transparent); }}
body {{ margin: 0 auto; max-width: 72rem; padding: 2rem 1.25rem 4rem; font: 1rem/1.5 system-ui, sans-serif; }}
h1 {{ font-size: 1.5rem; font-weight: 600; margin: 0 0 1rem; }}
h2 {{ font-size: .875rem; font-weight: 600; margin: 0 0 .75rem; }}
section {{ border-top: 1px solid var(--line); padding: 1.5rem 0; }}
.sample {{ font-size: var(--size, 3rem); line-height: 1.3; margin: 0 0 .75rem; overflow-wrap: anywhere; outline-offset: .5rem; }}
.sample span {{ display: block; }}
.files, label {{ font-size: .875rem; }}
.axes, .top {{ display: flex; flex-wrap: wrap; gap: .5rem 1.5rem; margin-bottom: 1rem; }}
output {{ font-variant-numeric: tabular-nums; }}
input {{ vertical-align: middle; }}
{styles}</style>
</head>
<body>
<h1>{family}</h1>
<div class="top"><label>Size <input id="size" type="range" min="12" max="160" value="48"> <output>48</output> px</label></div>
{body}<script>
document.getElementById("size").addEventListener("input", e => {{
  document.body.style.setProperty("--size", e.target.value + "px");
  e.target.nextElementSibling.value = e.target.value;
}});
for (const box of document.querySelectorAll(".axes")) {{
  box.addEventListener("input", e => {{
    e.target.nextElementSibling.value = Math.round(e.target.value * 100) / 100;
    document.getElementById(box.dataset.for).style.fontVariationSettings =
      [...box.querySelectorAll("input")].map(i => `"${{i.dataset.tag}}" ${{i.value}}`).join(", ");
  }});
}}
</script>
</body>
</html>
"#,
        family = esc(&p.family_name),
        css = esc(css),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::run;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gf-export-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn listed(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    }

    fn font() -> FontProject {
        let mut p = crate::opentype::seed_demo_project();
        p.family_name = "Web \"Test\"**//".into();
        p.instances = vec![("Regular".into(), [("wght".to_string(), 400.0)].into()), ("Semi Bold".into(), [("wght".to_string(), 600.0)].into())];
        p
    }

    #[test]
    fn a_batch_writes_all_or_nothing() {
        let d = dir("batch");
        write_file(&d.join("a.bin"), b"old").unwrap();
        let mut b = Batch::default();
        b.add(&d.join("a.bin"), b"new").unwrap();
        b.add(&d.join("b.bin"), b"new").unwrap();
        assert_eq!(std::fs::read(d.join("a.bin")).unwrap(), b"old");
        drop(b);
        assert_eq!(listed(&d), ["a.bin"]);
        assert_eq!(write_file(&d.join("a.bin"), b"newer").unwrap(), 5);
        assert!(write_file(&d, b"x").is_err());
        assert_eq!((listed(&d), std::fs::read(d.join("a.bin")).unwrap()), (vec!["a.bin".to_string()], b"newer".to_vec()));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("a.bin", d.join("link.bin")).unwrap();
            write_file(&d.join("link.bin"), b"through").unwrap();
            assert!(d.join("link.bin").is_symlink());
            assert_eq!((listed(&d).len(), std::fs::read(d.join("a.bin")).unwrap()), (2, b"through".to_vec()));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn profiles_are_read_written_and_checked() {
        let mut p = font();
        let line = "Web = formats:woff2,vf-woff2 instances:\"Regular,Semi Bold\" folder:\"for web\" page:yes hinted:no";
        assert!(run(&mut p, "save_profile", line, &[]).unwrap().contains("5 file(s)"));
        assert_eq!(p.profiles[0].text(), line);
        run(&mut p, "save_profile", "web = formats:ttf", &[]).unwrap();
        assert_eq!((p.profiles.len(), p.profiles[0].text()), (1, "web = formats:ttf instances:all".to_string()));
        for bad in ["x", "x = ", "x = formats:exe", "x = formats:ttf instances:Heavy", "x = formats:ttf masters:all instances:all", "x = formats:pfb page:yes", "x = formats:ttf page:maybe", "x = formats:ttf colour:red", "x = formats:ttf folder:\"a\nb\""] {
            assert!(run(&mut p, "save_profile", bad, &[]).is_err(), "{bad}");
        }
        // Names that end up as the same file.
        p.instances.push(("SemiBold".into(), [("wght".to_string(), 610.0)].into()));
        assert!(run(&mut p, "save_profile", "y = formats:ttf", &[]).unwrap_err().contains("rename one"));
        run(&mut p, "remove_profile", "WEB", &[]).unwrap();
        assert!(p.profiles.is_empty() && run(&mut p, "export_profile", "Web", &[]).is_err());
    }

    #[test]
    fn a_profile_writes_its_fonts_and_the_page() {
        let mut p = font();
        let d = dir("profile");
        run(&mut p, "save_profile", "Web = formats:woff2,ttf,otf,vf-ttf instances:all folder:site page:yes", &[]).unwrap();
        let done = Order::Profile { name: "web".into(), dir: d.clone() }.run(&p).unwrap();
        let names = ["WebTest-Regular.otf", "WebTest-Regular.ttf", "WebTest-Regular.woff2", "WebTest-SemiBold.otf", "WebTest-SemiBold.ttf", "WebTest-SemiBold.woff2", "WebTest-VF.ttf", "WebTest-fonts.css", "WebTest-fonts.html"];
        assert_eq!((listed(&d.join("site")), done.files.len()), (names.map(String::from).to_vec(), 9));
        let read = |f: &str| std::fs::read(d.join("site").join(f)).unwrap();
        assert_eq!(&read("WebTest-SemiBold.woff2")[..4], b"wOF2");
        assert_eq!(&read("WebTest-Regular.otf")[..4], b"OTTO");
        let css = String::from_utf8(read("WebTest-fonts.css")).unwrap();
        assert_eq!(css.matches("@font-face").count(), 3);
        assert!(css.contains("font-weight: 600;") && css.contains("url(\"WebTest-VF.ttf\") format(\"truetype\")") && css.contains("font-family: \"Web \\22 Test\\22 **//\"") && css.lines().nth(1) == Some("/* Made by GlyphForge: Web \"Test\"// */"), "{css}");
        let html = String::from_utf8(read("WebTest-fonts.html")).unwrap();
        assert!(html.contains("<title>Web &quot;Test&quot;**//</title>") && html.contains("font-variation-settings: \"wght\" 400") && html.contains("data-tag=\"wght\""), "{html}");
        // Its own page is made again; that of somebody else stops the export before anything is written.
        Order::Profile { name: "web".into(), dir: d.clone() }.run(&p).unwrap();
        std::fs::write(d.join("site/WebTest-fonts.html"), "mine").unwrap();
        std::fs::write(d.join("site/WebTest-VF.ttf"), "old").unwrap();
        assert!(Order::Profile { name: "web".into(), dir: d.clone() }.run(&p).unwrap_err().contains("move it away"));
        assert_eq!((read("WebTest-fonts.html"), read("WebTest-VF.ttf")), (b"mine".to_vec(), b"old".to_vec()));
        assert_eq!(listed(&d.join("site")).len(), 9);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn profiles_are_in_every_source_format() {
        let mut p = font();
        p.family_name = "Kept".into();
        run(&mut p, "save_profile", "Web = formats:woff2 instances:\"Semi Bold\" folder:\"a b\" page:yes", &[]).unwrap();
        run(&mut p, "save_profile", "Desk = formats:otf,ttf masters:all", &[]).unwrap();
        let d = dir("kept");
        for file in ["t.gforge", "t.ufo", "t.designspace", "t.glyphs", "t.glyphspackage", "t.fontra"] {
            let path = d.join(file);
            std::fs::create_dir_all(&d).unwrap();
            if file.ends_with("gforge") {
                crate::project_io::save_project(&p, &path).unwrap();
            } else {
                crate::formats_io::save_source(&p, "Regular", &path).unwrap();
            }
            assert_eq!(crate::formats_io::open_any(&path).unwrap().profiles, p.profiles, "{file}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
