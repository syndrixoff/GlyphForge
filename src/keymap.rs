//! Keyboard shortcuts: what each command has by default, and the file of the user's own keys.
//!
//! The file is `keys.txt` in the config folder of the user, a line for each changed command:
//! `merge_overlaps = Ctrl+Shift+O, F5`. Nothing after the `=` takes all keys away.

use crate::actions::ACTIONS;
use crate::studio_ui::{shell, ActiveTool};
use std::path::{Path, PathBuf};

/// A key with what is held down.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Lower case: `a`, `5`, `/`, `f5`, `up`.
    pub key: String,
}

/// Names of keys that are no characters, as the window gives them, and as they are written.
const NAMED: [(&str, &str); 14] = [
    ("enter", "Enter"), ("escape", "Esc"), ("tab", "Tab"), ("space", "Space"), ("backspace", "Backspace"), ("delete", "Delete"), ("insert", "Insert"),
    ("home", "Home"), ("end", "End"), ("pageup", "PageUp"), ("pagedown", "PageDown"), ("left", "Left"), ("right", "Right"), ("up", "Up"),
];
/// Characters that a list of keys is written with.
const SIGNS: [(&str, &str); 3] = [(",", "Comma"), ("+", "Plus"), ("=", "Equal")];

fn is_f_key(k: &str) -> bool {
    k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))
}

fn is_named(k: &str) -> bool {
    k == "down" || NAMED.iter().any(|n| n.0 == k)
}

impl Chord {
    /// A key as the window reports it. Shift is part of a character that is no letter: `?`.
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: &str) -> Self {
        let key = key.to_lowercase();
        let shift = shift && (key.chars().count() > 1 || key.chars().any(char::is_alphabetic));
        Chord { ctrl, alt, shift, key }
    }

    /// A character typed where no field takes text.
    pub fn typed(c: char) -> Self {
        Self::new(false, false, c.is_uppercase(), &c.to_string())
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = |why: &str| Err(format!("`{}` is not a key: {}", text.trim(), why));
        let mut parts: Vec<&str> = text.trim().split('+').map(str::trim).collect();
        // `Ctrl++` ends in the key itself.
        if parts.len() > 1 && parts[parts.len() - 2..] == ["", ""] {
            parts.truncate(parts.len() - 2);
            parts.push("plus");
        }
        let Some(last) = parts.pop().filter(|l| !l.is_empty()) else { return bad("the key after the `+` is missing") };
        let mut c = Chord::default();
        for p in parts {
            match p.to_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "command" => c.ctrl = true,
                "alt" | "option" => c.alt = true,
                "shift" => c.shift = true,
                _ => return bad("before the key there can be Ctrl, Alt and Shift"),
            }
        }
        let low = last.to_lowercase();
        c.key = SIGNS.iter().find(|s| s.1.to_lowercase() == low).map(|s| s.0.to_string()).or_else(|| NAMED.iter().find(|n| n.1.to_lowercase() == low).map(|n| n.0.to_string())).unwrap_or(low);
        let one = c.key.chars().count() == 1;
        if !one && !is_named(&c.key) && !is_f_key(&c.key) {
            return bad("write a character, F1 to F24, or Up, Down, Left, Right, Home, End, PageUp, PageDown, Insert, Delete, Backspace, Enter, Tab, Space, Esc, Comma, Plus, Equal");
        }
        c.check().map_err(|e| format!("`{}` is not possible: {}", text.trim(), e))?;
        Ok(c)
    }

    /// Whether a command may have this key.
    pub fn check(&self) -> Result<(), String> {
        if is_named(&self.key) && !self.ctrl && !self.alt && !matches!(self.key.as_str(), "insert" | "pageup" | "pagedown") {
            return Err("the editor needs this key itself; add Ctrl or Alt".into());
        }
        if self.shift && self.key.chars().count() == 1 && !self.key.chars().any(char::is_alphabetic) {
            return Err("write the character that Shift gives, such as Ctrl+? and not Ctrl+Shift+/".into());
        }
        Ok(())
    }
}

impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        match SIGNS.iter().chain(&NAMED).find(|n| n.0 == self.key) {
            Some(n) => f.write_str(n.1),
            None if self.key == "down" => f.write_str("Down"),
            None => f.write_str(&self.key.to_uppercase()),
        }
    }
}

/// When a command listens to its key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum When {
    Any,
    /// In the Glyph Studio.
    Studio,
    /// There, with points selected.
    Selected,
    /// Anywhere but there.
    NotSelected,
}

impl When {
    fn meets(self, o: When) -> bool {
        !matches!((self, o), (When::Selected, When::NotSelected) | (When::NotSelected, When::Selected))
    }

    fn holds(self, studio: bool, selected: bool) -> bool {
        match self {
            When::Any => true,
            When::Studio => studio,
            When::Selected => studio && selected,
            When::NotSelected => !(studio && selected),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Run {
    /// Click of the button with this tag.
    Tag(u32),
    /// A step of the editor that has no button.
    Step(&'static str),
    Tool(ActiveTool),
    Compare(usize),
    /// Place in `ACTIONS`, and values if it has been given any.
    Action(usize, Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub when: When,
    pub run: Run,
}

use When::{Any, NotSelected, Selected, Studio};

/// Commands without a button: id, title, when.
const STEPS: [(&str, &str, When); 31] = [
    ("palette", "Command palette", Any),
    ("sidebar", "Show or hide the glyph sidebar", NotSelected),
    ("save_as", "Save as", Any),
    ("repeat_filter", "Repeat the last filter", Any),
    ("select_all", "Select all nodes", Studio),
    ("copy_contours", "Copy contours", Studio),
    ("cut_contours", "Cut contours", Studio),
    ("paste_contours", "Paste contours", Studio),
    ("duplicate_contours", "Duplicate contours", Studio),
    ("selection_flip_h", "Flip the selection horizontally", Studio),
    ("selection_flip_v", "Flip the selection vertically", Studio),
    ("selection_rotate", "Rotate the selection 90°", Studio),
    ("selection_grow", "Grow the selection by 5%", Studio),
    ("selection_shrink", "Shrink the selection by 5%", Selected),
    ("selection_slant", "Slant the selection 10°", Studio),
    ("reverse_contours", "Reverse contour direction", Studio),
    ("merge_overlaps", "Merge overlaps in this master", Studio),
    ("line_to_curve", "Straight segment to curve", Studio),
    ("break_path", "Break the path at the point", Studio),
    ("join_ends", "Join the two selected ends", Studio),
    ("set_start_point", "Start the contour at the point", Studio),
    ("align_left", "Align points left", Studio),
    ("align_center", "Align points to the centre", Studio),
    ("align_right", "Align points right", Studio),
    ("align_top", "Align points top", Studio),
    ("align_middle", "Align points to the middle", Studio),
    ("align_bottom", "Align points bottom", Studio),
    ("distribute_horizontally", "Space points evenly across", Studio),
    ("distribute_vertically", "Space points evenly up and down", Studio),
    ("previous_master", "Previous master", Any),
    ("next_master", "Next master", Any),
];

/// Steps for the shortcuts themselves; they have no key of their own.
const KEY_STEPS: [(&str, &str); 3] = [("import_shortcuts", "Import keyboard shortcuts"), ("export_shortcuts", "Export keyboard shortcuts"), ("reset_shortcuts", "Reset keyboard shortcuts")];

const DEFAULTS: [(&str, &str); 58] = [
    ("palette", "Ctrl+P, /"), ("sidebar", "Ctrl+B"), ("save_as", "Ctrl+Shift+S"), ("repeat_filter", "Ctrl+R"), ("select_all", "Ctrl+A"), ("copy_contours", "Ctrl+C"),
    ("cut_contours", "Ctrl+X"), ("paste_contours", "Ctrl+V"), ("duplicate_contours", "Ctrl+D"), ("selection_flip_h", "Ctrl+H"), ("selection_flip_v", "Ctrl+J"),
    ("selection_rotate", "Ctrl+L"), ("selection_grow", "Ctrl+G"), ("selection_shrink", "Ctrl+B"), ("selection_slant", "Ctrl+I"), ("reverse_contours", "Ctrl+K"),
    ("merge_overlaps", "Ctrl+M"), ("line_to_curve", "Ctrl+U"), ("previous_master", "["), ("next_master", "]"), ("new_font", "Ctrl+N"), ("open_font", "Ctrl+O"), ("save", "Ctrl+S"), ("undo", "Ctrl+Z"), ("redo", "Ctrl+Y, Ctrl+Shift+Z"),
    ("switch_theme_dark_light", "Ctrl+T"), ("export_variable_ttf", "Ctrl+E"), ("glyph_studio_page", "Ctrl+1"), ("variations_page", "Ctrl+2"), ("kerning_page", "Ctrl+3"),
    ("notepad_page", "Ctrl+4"), ("code_mode_page", "Ctrl+5"), ("font_map_page", "Ctrl+6"), ("features_page", "Ctrl+7"), ("actions_page", "Ctrl+8"),
    ("compare_1", "1"), ("compare_2", "2"), ("compare_3", "3"), ("compare_4", "4"), ("compare_5", "5"), ("compare_6", "6"), ("compare_7", "7"), ("compare_8", "8"),
    ("tool_contour", "V"), ("tool_pen_next_seg", "P"), ("tool_stem", "T"), ("tool_rapid", "R"), ("tool_power_brush", "B"), ("tool_metrics", "M"), ("tool_kerning", "N"),
    ("tool_knife", "K"), ("tool_quick_measure", "Q"), ("tool_hints", "H"), ("tool_colour_layers", "C"), ("tool_sketch", "S"), ("tool_rectangle", "U"), ("tool_ellipse", "O"),
    ("tool_instructions", "I"),
];

fn slug(title: &str) -> String {
    title.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("_")
}

pub fn tool_id(t: ActiveTool) -> String {
    format!("tool_{}", slug(t.full_name()).trim_end_matches("_tool"))
}

/// Id of a palette command, from its title.
pub fn command_id(title: &str) -> String {
    slug(title)
}

/// Every command but the actions.
pub fn commands() -> Vec<Command> {
    let step = |id: &'static str, title: &str, when| Command { id: id.into(), title: title.into(), when, run: Run::Step(id) };
    let buttons = shell::COMMANDS.iter().map(|(title, tag)| Command { id: slug(title), title: title.to_string(), when: Any, run: Run::Tag(*tag) });
    let tools = ActiveTool::ALL.into_iter().map(|t| {
        let name = t.full_name();
        Command { id: tool_id(t), title: format!("{}{}", name, if name.to_lowercase().contains("tool") { "" } else { " tool" }), when: Studio, run: Run::Tool(t) }
    });
    let compare = (1..=9).map(|n| Command { id: format!("compare_{}", n), title: if n == 1 { "Compare: show font 1 alone".into() } else { format!("Compare: lay font {} over yours", n) }, when: Studio, run: Run::Compare(n) });
    let steps = STEPS.iter().map(|s| step(s.0, s.1, s.2));
    steps.chain(buttons).chain(tools).chain(compare).chain(KEY_STEPS.iter().map(|s| step(s.0, s.1, Any))).collect()
}

/// The steps the palette offers beside its own commands.
pub fn steps() -> impl Iterator<Item = (&'static str, &'static str)> {
    STEPS.iter().map(|s| (s.0, s.1)).chain(KEY_STEPS).filter(|s| s.0 != "palette")
}

/// A command by its id. An action can have values after it: `rotate 45`.
pub fn command(text: &str) -> Result<Command, String> {
    let text = text.trim();
    if let Some(c) = commands().into_iter().find(|c| c.id == text) {
        return Ok(c);
    }
    let (id, values) = text.split_once(char::is_whitespace).map_or((text, None), |(i, v)| (i, Some(v.trim().to_string())));
    let i = ACTIONS.iter().position(|a| a.id == id).ok_or_else(|| format!("no command, tool or action `{}`", id))?;
    let a = &ACTIONS[i];
    if values.is_some() && a.params.is_empty() {
        return Err(format!("the action `{}` takes no values", id));
    }
    let title = values.as_ref().map_or(a.title.to_string(), |v| format!("{}: {}", a.title, v));
    Ok(Command { id: text.into(), title, when: Any, run: Run::Action(i, values) })
}

fn parse_keys(text: &str) -> Result<Vec<Chord>, String> {
    let mut out: Vec<Chord> = Vec::new();
    for k in text.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        let c = Chord::parse(k)?;
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

fn written(keys: &[Chord]) -> String {
    keys.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(", ")
}

/// All shortcuts: the defaults with the user's changes over them.
#[derive(Debug, Clone)]
pub struct Keymap {
    /// The changed commands; their list of keys replaces the default one.
    own: Vec<(Command, Vec<Chord>)>,
    /// Lines of the file that are kept as they are: remarks, and commands this version does not know.
    other: Vec<String>,
    table: Vec<(Chord, Command)>,
}

impl Default for Keymap {
    fn default() -> Self {
        let mut m = Keymap { own: Vec::new(), other: Vec::new(), table: Vec::new() };
        m.build();
        m
    }
}

impl Keymap {
    /// The keys in force. A key the user gave leaves the default command it had.
    fn build(&mut self) {
        let own: Vec<(Chord, Command)> = self.own.iter().flat_map(|(c, k)| k.iter().map(|k| (k.clone(), c.clone()))).collect();
        let mut table = own.clone();
        for c in commands() {
            if self.own.iter().any(|o| o.0.id == c.id) {
                continue;
            }
            let keys = DEFAULTS.iter().find(|d| d.0 == c.id).map_or(Vec::new(), |d| parse_keys(d.1).unwrap_or_default());
            table.extend(keys.into_iter().filter(|k| !own.iter().any(|(o, by)| o == k && by.when.meets(c.when))).map(|k| (k, c.clone())));
        }
        self.table = table;
    }

    /// The command of a key at this place.
    pub fn find(&self, key: &Chord, studio: bool, selected: bool) -> Option<&Command> {
        self.table.iter().find(|(k, c)| k == key && c.when.holds(studio, selected)).map(|t| &t.1)
    }

    /// The keys of a command, as text; for an action also those with values: `Ctrl+Alt+R (45)`.
    pub fn keys_of(&self, id: &str) -> String {
        let of = |c: &Command| match &c.run {
            _ if c.id == id => Some(String::new()),
            Run::Action(i, Some(v)) if ACTIONS[*i].id == id => Some(format!(" ({})", v)),
            _ => None,
        };
        self.table.iter().filter_map(|(k, c)| of(c).map(|v| format!("{}{}", k, v))).collect::<Vec<_>>().join(", ")
    }

    /// The other commands that listen to one of these keys at the same time.
    fn holders(&self, c: &Command, keys: &[Chord]) -> Vec<(Chord, Command)> {
        self.table.iter().filter(|(k, o)| keys.contains(k) && o.id != c.id && o.when.meets(c.when)).cloned().collect()
    }

    /// Give a command these keys in place of the ones it has. Keys of other commands are refused
    /// by name, unless `take` moves them. Returns what changed.
    pub fn set(&mut self, command_text: &str, keys: &str, take: bool) -> Result<String, String> {
        let c = command(command_text)?;
        self.set_chords(c, parse_keys(keys)?, take)
    }

    pub fn set_chords(&mut self, c: Command, keys: Vec<Chord>, take: bool) -> Result<String, String> {
        keys.iter().try_for_each(Chord::check)?;
        let held = self.holders(&c, &keys);
        if !held.is_empty() && !take {
            return Err(format!("{}; nothing was changed", held.iter().map(|(k, o)| format!("{} is already {} ({})", k, o.title, o.id)).collect::<Vec<_>>().join(", ")));
        }
        for (k, o) in &held {
            if let Some(own) = self.own.iter_mut().find(|w| w.0.id == o.id) {
                own.1.retain(|x| x != k);
            }
        }
        let same = DEFAULTS.iter().find(|d| d.0 == c.id).map_or(Vec::new(), |d| parse_keys(d.1).unwrap_or_default()) == keys;
        self.own.retain(|w| w.0.id != c.id);
        let mut msg = format!("{} ({}): {}", c.title, c.id, if keys.is_empty() { "no key".to_string() } else { written(&keys) });
        for (k, o) in &held {
            msg.push_str(&format!("; {} no longer has {}", o.title, k));
        }
        if !same || !held.is_empty() {
            self.own.push((c, keys));
        }
        self.build();
        Ok(msg)
    }

    /// Back to the keys a command came with; all commands without a name.
    pub fn reset(&mut self, command_text: Option<&str>) -> Result<String, String> {
        let Some(t) = command_text.map(str::trim).filter(|t| !t.is_empty()) else {
            let n = self.own.len();
            self.own.clear();
            self.build();
            return Ok(format!("All shortcuts are as they came; {} change(s) dropped", n));
        };
        let c = command(t)?;
        let before = self.own.len();
        self.own.retain(|w| w.0.id != c.id);
        self.build();
        let keys = self.keys_of(&c.id);
        Ok(format!("{}: {}{}", c.title, if keys.is_empty() { "no key" } else { &keys }, if before == self.own.len() { " (was not changed)" } else { "" }))
    }

    /// Read the text of a key file. The notes name every line that could not be taken.
    pub fn from_text(text: &str) -> (Self, Vec<String>) {
        let mut m = Keymap::default();
        let mut notes = Vec::new();
        for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                if !HEADER.lines().any(|h| h == l) && !l.is_empty() {
                    m.other.push(l.to_string());
                }
                continue;
            }
            let at = format!("line {}", i + 1);
            // The values of an action can have a `=` in them; the keys never do.
            let Some((id, keys)) = l.rsplit_once('=') else {
                notes.push(format!("{}: there is no `=` in `{}`", at, l));
                m.other.push(l.to_string());
                continue;
            };
            let (c, keys) = match command(id).and_then(|c| Ok((c, parse_keys(keys)?))) {
                Ok(v) => v,
                Err(e) => {
                    notes.push(format!("{}: {}", at, e));
                    m.other.push(l.to_string());
                    continue;
                }
            };
            if m.own.iter().any(|o| o.0.id == c.id) {
                notes.push(format!("{}: {} is listed twice, the first line counts", at, c.id));
                continue;
            }
            let (mut free, mut lost) = (Vec::new(), Vec::new());
            for k in keys {
                match m.own.iter().find(|(o, has)| has.contains(&k) && o.when.meets(c.when)) {
                    Some((o, _)) => lost.push(format!("{} is already {} ({})", k, o.title, o.id)),
                    None => free.push(k),
                }
            }
            if !lost.is_empty() {
                notes.push(format!("{}: {} does not get its key: {}", at, c.id, lost.join(", ")));
            }
            m.own.push((c, free));
        }
        m.build();
        (m, notes)
    }

    pub fn to_text(&self) -> String {
        let mut s = HEADER.to_string();
        for l in &self.other {
            s.push_str(&format!("{}\n", l));
        }
        for (c, keys) in &self.own {
            s.push_str(&format!("{} = {}\n", c.id, written(keys)));
        }
        s
    }

    /// A line for each command: id, keys, title. With `contains`, those that have the word; without
    /// it, actions are listed only when they have a key.
    pub fn list(&self, contains: &str) -> Vec<String> {
        let q = contains.trim().to_lowercase();
        let mut out: Vec<String> = Vec::new();
        let mut row = |id: &str, title: &str, when: When, always: bool| {
            let keys = self.table.iter().filter(|t| t.1.id == id).map(|t| t.0.to_string()).collect::<Vec<_>>().join(", ");
            let place = match when {
                Any => "",
                Studio => " (Glyph Studio)",
                Selected => " (Glyph Studio, points selected)",
                NotSelected => " (no points selected)",
            };
            let line = format!("{} = {}  # {}{}{}", id, keys, title, place, if self.own.iter().any(|o| o.0.id == id) { ", changed" } else { "" });
            if (always || !q.is_empty() || !keys.is_empty()) && line.to_lowercase().contains(&q) {
                out.push(line);
            }
        };
        commands().iter().for_each(|c| row(&c.id, &c.title, c.when, true));
        self.own.iter().filter(|o| matches!(o.0.run, Run::Action(_, Some(_)))).for_each(|o| row(&o.0.id, &o.0.title, Any, true));
        ACTIONS.iter().for_each(|a| row(a.id, a.title, Any, false));
        out
    }

    /// The user's keys. A missing file is no error.
    pub fn load(path: &Path) -> Result<(Self, Vec<String>), String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Ok(Self::from_text(&t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
            Err(e) => Err(format!("cannot read {}: {}", path.display(), e)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("cannot make {}: {}", d.display(), e))?;
        }
        crate::project_io::save_text(&self.to_text(), path).map(|_| ())
    }

    /// Take the shortcuts of another file in place of the present ones, which stay beside the
    /// user's file as `keys.old.txt`.
    pub fn import(from: &Path, own_file: &Path) -> Result<(Self, Vec<String>), String> {
        if !from.is_file() {
            return Err(format!("no file {}", from.display()));
        }
        let (m, notes) = Self::load(from)?;
        if own_file.exists() && from != own_file {
            let old = own_file.with_file_name("keys.old.txt");
            std::fs::copy(own_file, &old).map_err(|e| format!("cannot keep the present shortcuts as {}: {}", old.display(), e))?;
        }
        m.save(own_file)?;
        Ok((m, notes))
    }
}

const HEADER: &str = "\
# Keyboard shortcuts of GlyphForge: `command = keys`, with commas between several keys.
# A line here replaces all keys of its command; nothing after the `=` takes them away.
# `glyphforge-codemode -e 'shortcuts()'` lists the commands. An action can have values: `rotate 45 = Ctrl+Alt+R`.
";

/// The key file of the user: in `GLYPHFORGE_CONFIG_DIR`, else where the system keeps settings.
pub fn user_file() -> Result<PathBuf, String> {
    if cfg!(test) {
        return Ok(std::env::temp_dir().join(format!("gf-config-{}", std::process::id())).join("keys.txt"));
    }
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = var("GLYPHFORGE_CONFIG_DIR").or_else(|| {
        let base = if cfg!(windows) {
            var("APPDATA")
        } else if cfg!(target_os = "macos") {
            var("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            var("XDG_CONFIG_HOME").filter(|d| d.is_absolute()).or_else(|| var("HOME").map(|h| h.join(".config")))
        };
        base.map(|b| b.join("glyphforge"))
    });
    Ok(dir.ok_or("there is no config folder of the user; set GLYPHFORGE_CONFIG_DIR")?.join("keys.txt"))
}

/// The Code Mode commands of this file. Returns the lines to log.
pub fn script(name: &str, args: &[String]) -> Result<Vec<String>, String> {
    let file = user_file()?;
    let arg = |i: usize| args.get(i).map_or("", |s| s.trim());
    let need = |i: usize, what: &str| Some(arg(i)).filter(|a| !a.is_empty()).ok_or_else(|| format!("{} needs {}", name, what));
    if name == "import_shortcuts" {
        let from = need(0, "the path of a key file")?;
        let (_, notes) = Keymap::import(Path::new(from), &file)?;
        return Ok([format!("import_shortcuts({}) -> {}", from, file.display())].into_iter().chain(notes).collect());
    }
    let (mut m, notes) = Keymap::load(&file)?;
    let msg = match name {
        "shortcuts" => {
            let mut out = m.list(arg(0));
            if out.is_empty() {
                out.push(format!("no command has `{}` in it", arg(0)));
            }
            out.push(format!("file: {}{}", file.display(), if file.exists() { "" } else { " (not there yet: all keys are the usual ones)" }));
            return Ok(out.into_iter().chain(notes).collect());
        }
        "export_shortcuts" => {
            let to = need(0, "a path")?;
            crate::project_io::save_text(&m.to_text(), Path::new(to))?;
            return Ok(vec![format!("export_shortcuts -> {}, {} changed command(s)", to, m.own.len())]);
        }
        "set_shortcut" => {
            let take = match arg(2) {
                "" => false,
                "take" => true,
                o => return Err(format!("set_shortcut: `{}` is not known; `take` moves a key that another command has", o)),
            };
            m.set(need(0, "a command")?, arg(1), take).map_err(|e| format!("set_shortcut: {}{}", e, if e.contains("already") { "; add \"take\" to move the key" } else { "" }))?
        }
        _ => m.reset(Some(arg(0)))?,
    };
    m.save(&file)?;
    Ok([msg].into_iter().chain(notes).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t: &str) -> Chord {
        Chord::parse(t).unwrap()
    }

    #[test]
    fn keys_are_read_and_written() {
        for (t, want) in [("ctrl+shift+m", "Ctrl+Shift+M"), ("F5", "F5"), ("cmd + alt + up", "Ctrl+Alt+Up"), ("Ctrl++", "Ctrl+Plus"), ("ctrl+comma", "Ctrl+Comma"), ("/", "/"), ("alt+down", "Alt+Down"), ("shift+k", "Shift+K")] {
            assert_eq!(key(t).to_string(), want);
            assert_eq!(key(want), key(t));
        }
        for t in ["", "Ctrl+", "Hyper+A", "Ctrl+AB", "Enter", "Shift+Left", "Ctrl+Shift+1", "F99"] {
            assert!(Chord::parse(t).is_err(), "{t}");
        }
        assert_eq!((Chord::typed('K'), Chord::typed('?')), (key("Shift+K"), key("?")));
    }

    #[test]
    fn defaults_name_real_commands_and_do_not_clash() {
        let all = commands();
        for (i, c) in all.iter().enumerate() {
            assert!(!all[..i].iter().any(|o| o.id == c.id) && !ACTIONS.iter().any(|a| a.id == c.id), "{} is there twice", c.id);
        }
        for (id, keys) in DEFAULTS {
            assert!(all.iter().any(|c| c.id == id), "{id}");
            assert!(!parse_keys(keys).unwrap().is_empty(), "{id}");
        }
        let m = Keymap::default();
        for (i, (k, c)) in m.table.iter().enumerate() {
            assert!(!m.table[..i].iter().any(|(o, by)| o == k && by.when.meets(c.when)), "{k} {}", c.id);
        }
        assert_eq!(m.find(&key("Ctrl+B"), true, true).unwrap().id, "selection_shrink");
        assert_eq!(m.find(&key("Ctrl+B"), true, false).unwrap().id, "sidebar");
        assert!(m.find(&key("k"), false, false).is_none());
    }

    #[test]
    fn a_taken_key_is_named_and_moved_only_when_asked() {
        let mut m = Keymap::default();
        let e = m.set("rotate 45", "Ctrl+M", false).unwrap_err();
        assert!(e.contains("Merge overlaps") && e.contains("merge_overlaps"), "{e}");
        assert_eq!(m.find(&key("Ctrl+M"), true, false).unwrap().id, "merge_overlaps");
        assert!(m.set("rotate 45", "Ctrl+M, F6", true).unwrap().contains("no longer"));
        assert_eq!(m.find(&key("Ctrl+M"), true, false).unwrap().id, "rotate 45");
        assert_eq!((m.keys_of("merge_overlaps"), m.keys_of("rotate")), (String::new(), "Ctrl+M (45), F6 (45)".to_string()));
        // From one changed command to the next, and back to the start.
        m.set("tool_knife", "F6", true).unwrap();
        assert_eq!((m.keys_of("rotate 45"), m.keys_of("tool_knife")), ("Ctrl+M".to_string(), "F6".to_string()));
        m.reset(Some("rotate 45")).unwrap();
        assert_eq!(m.keys_of("merge_overlaps"), "Ctrl+M");
        m.reset(None).unwrap();
        assert_eq!(m.to_text(), Keymap::default().to_text());
        assert!(m.set("no_such_thing", "F1", false).is_err() && m.set("union 5", "F1", false).is_err());
    }

    #[test]
    fn a_file_keeps_what_it_says_and_names_what_is_wrong() {
        let text = "# mine\nmerge_overlaps = F5, Ctrl+Alt+M\nundo =\nlater_version_thing = F9\ntool_knife = F5\nrecipe union = a=b = F7\nsave: F8\n";
        let (m, notes) = Keymap::from_text(text);
        assert_eq!(m.keys_of("merge_overlaps"), "F5, Ctrl+Alt+M");
        assert_eq!((m.keys_of("undo"), m.keys_of("tool_knife")), (String::new(), String::new()));
        assert!(m.find(&key("Ctrl+Z"), true, false).is_none());
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(notes[0].contains("later_version_thing") && notes[1].contains("Merge overlaps") && notes[2].contains("line 7"), "{notes:?}");
        // What was not understood is still in the file that is written.
        let again = m.to_text();
        assert!(["# mine", "later_version_thing = F9", "save: F8", "recipe union = a=b = F7"].iter().all(|l| again.lines().any(|a| a == *l)), "{again}");
        assert_eq!(Keymap::from_text(&again).0.to_text(), again);
    }

    #[test]
    fn scripts_change_import_and_export_the_file() {
        let run = |n: &str, a: &[&str]| script(n, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let file = user_file().unwrap();
        let dir = file.parent().unwrap().to_path_buf();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(run("shortcuts", &["knife"]).unwrap()[0].starts_with("tool_knife = K"));
        assert!(run("set_shortcut", &["tool_knife", "ctrl+m"]).unwrap_err().contains("take"));
        assert!(!file.exists());
        run("set_shortcut", &["tool_knife", "ctrl+m", "take"]).unwrap();
        let copy = dir.join("copy.txt");
        run("export_shortcuts", &[copy.to_str().unwrap()]).unwrap();
        run("reset_shortcuts", &[]).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("tool_knife"));
        run("import_shortcuts", &[copy.to_str().unwrap()]).unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("tool_knife = Ctrl+M"));
        assert!(dir.join("keys.old.txt").exists());
        assert!(run("import_shortcuts", &["/no/such/file"]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
