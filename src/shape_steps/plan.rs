//! What a run needs before any rule is applied: its script and direction, its first glyphs, and
//! the lookups of its features in the order shapers apply them.

use super::*;
use super::syllabic;
use min_engine::text::shape_font_line;

/// Part of the text with one script and direction.
pub struct Piece {
    pub text: String,
    /// OpenType script tag of the older form (`taml`), empty when no letter tells.
    pub script: String,
    pub rtl: bool,
    /// The script was named by the user.
    pub forced: bool,
}

const RTL: [&str; 20] = ["arab", "hebr", "syrc", "thaa", "nko ", "samr", "mand", "adlm", "rohg", "mani", "phlp", "sogd", "sogo", "ougr", "chrs", "mend", "yezi", "phnx", "sarb", "avst"];
/// Newer script tags, tried first.
const NEW: [(&str, &str); 10] = [("beng", "bng"), ("deva", "dev"), ("gujr", "gjr"), ("guru", "gur"), ("knda", "knd"), ("mlym", "mlm"), ("orya", "ory"), ("taml", "tml"), ("telu", "tel"), ("mymr", "mym")];

/// Scripts by code point beyond those with sample texts.
const MORE: &[(u32, u32, &str)] = &[
    (0xAA, 0xAA, "latn"), (0xBA, 0xBA, "latn"), (0x250, 0x2B8, "latn"), (0x1D00, 0x1DBF, "latn"), (0x2C60, 0x2C7F, "latn"), (0xA722, 0xA7FF, "latn"),
    (0xAB30, 0xAB6F, "latn"), (0xFB00, 0xFB06, "latn"), (0xFF21, 0xFF5A, "latn"), (0x1C80, 0x1C8F, "cyrl"), (0x2DE0, 0x2DFF, "cyrl"),
    (0xA640, 0xA69F, "cyrl"), (0xFB13, 0xFB17, "armn"), (0xFB1D, 0xFB4F, "hebr"), (0xFB50, 0xFDFF, "arab"), (0xFE70, 0xFEFC, "arab"),
    (0x700, 0x74F, "syrc"), (0x800, 0x83F, "samr"), (0x860, 0x86F, "syrc"), (0x10D30, 0x10D39, "rohg"), (0x2D80, 0x2DDF, "ethi"), (0x3100, 0x312F, "bopo"),
    (0x3105, 0x312F, "bopo"), (0xF900, 0xFAFF, "hani"), (0x20000, 0x323AF, "hani"), (0x13A0, 0x13FF, "cher"), (0xA000, 0xA4CF, "yi  "),
    (0x1700, 0x171F, "tglg"), (0x1900, 0x194F, "limb"), (0x1950, 0x197F, "tale"), (0x1A00, 0x1A1F, "bugi"), (0x1A20, 0x1AAF, "lana"), (0x1B00, 0x1B7F, "bali"),
    (0x1B80, 0x1BBF, "sund"), (0x1BC0, 0x1BFF, "batk"), (0x1C00, 0x1C4F, "lepc"), (0x1C50, 0x1C7F, "olck"), (0x2D30, 0x2D7F, "tfng"),
    (0xA880, 0xA8DF, "saur"), (0xA930, 0xA95F, "rjng"), (0xA980, 0xA9DF, "java"), (0xAA00, 0xAA5F, "cham"), (0xAA80, 0xAADF, "tavt"),
    (0xABC0, 0xABFF, "mtei"), (0xAAE0, 0xAAFF, "mtei"), (0xA9E0, 0xA9FF, "mymr"), (0xAA60, 0xAA7F, "mymr"), (0xA900, 0xA92F, "kali"),
    (0xA800, 0xA82F, "sylo"), (0x1720, 0x173F, "hano"), (0x1740, 0x175F, "buhd"), (0x1760, 0x177F, "tagb"), (0x11000, 0x1107F, "brah"),
    (0x11080, 0x110CF, "kthi"), (0x11100, 0x1114F, "cakm"), (0x11180, 0x111DF, "shrd"), (0x11300, 0x1137F, "gran"), (0x11400, 0x1147F, "newa"),
    (0x11480, 0x114DF, "tirh"), (0xA840, 0xA877, "phag"), (0x10D00, 0x10D2F, "rohg"), (0x10AC0, 0x10AFF, "mani"),
    (0x10B80, 0x10BAF, "phlp"), (0x10F30, 0x10F6F, "sogd"), (0x11580, 0x115FF, "sidd"), (0x11600, 0x1165F, "modi"), (0x11680, 0x116CF, "takr"),
];

/// Languages by their two-letter code and OpenType tag.
const LANGS: &str = "aaAFR abABK afAFK akAKA amAMH anARG arARA asASM avAVR ayAYM azAZE baBSH beBEL bgBGR biBIS biCPP bmBMB bnBEN boTIB brBRE bsBOS caCAT ceCHE chCHA coCOS crCRE csCSY cuCSL cvCHU cyWEL daDAN deDEU dvDIV dvDHV dzDZN eeEWE elELL enENG eoNTO esESP etETI euEUQ faFAR ffFUL fiFIN fjFJI foFOS frFRA fyFRI gaIRI gaIRT gdGAE glGAL gnGUA guGUJ gvMNX haHAU heIWR hiHIN hoHMO hoCPP hrHRV htHAI htCPP huHUN hyHYE0 hyHYE hzHER iaINA idIND idMLY ieILE igIBO iiYIM ikIPK inIND inMLY ioIDO isISL itITA iuINU iuINUK iwIWR jaJAN jiJII jvJAV jwJAV kaKAT kgKON0 kiKIK kjKUA kkKAZ klGRN kmKHM knKAN koKOR koKOH krKNR ksKSH kuKUR kvKOM kwCOR kyKIR laLAT lbLTZ lgLUG liLIM lnLIN loLAO ltLTH luLUB lvLVI mgMLG mhMAH miMRI mkMKD mlMAL mlMLR mnMNG moMOL moROM mrMAR msMLY mtMTS myBRM naNAU nbNOR ndNDB neNEP ngNDG nlNLD nnNYN noNOR nrNDB nvNAV nvATH nyCHI ocOCI ojOJB omORO orORI osOSS paPAN piPAL plPLK psPAS ptPTG quQUZ rmRMS rnRUN roROM ruRUS rwRUA saSAN scSRD sdSND seNSM sgSGO shBOS shHRV shSRB siSNH skSKY slSLV smSMO snSNA0 soSML sqSQI srSRB ssSWZ stSOT suSUN svSVE swSWK taTAM teTEL tgTAJ thTHA tiTGY tkTKM tlTGL tnTNA toTGN trTRK tsTSG ttTAT twTWI twAKA tyTHT ugUYG ukUKR urURD uzUZB veVEN viVIT voVOL waWLN woWLF xhXHS yiJII yoYBA zaZHA zhZHS zuZUL";

/// OpenType language tags for a BCP 47 language such as `ta` or `zh-Hant`.
fn lang_tags(lang: &str) -> Vec<String> {
    let l = lang.to_lowercase();
    let first = l.split('-').next().unwrap_or("");
    let pad = |t: &str| format!("{:<4}", t.to_uppercase());
    match l.as_str() {
        "zh-hant" | "zh-tw" => return vec!["ZHT ".into()],
        "zh-hk" | "zh-hant-hk" => return vec!["ZHH ".into()],
        _ => {}
    }
    match first.len() {
        2 => LANGS.split(' ').filter(|p| p.starts_with(first)).map(|p| pad(&p[2..])).collect(),
        3 => vec![pad(first)],
        _ => Vec::new(),
    }
}

pub fn script_of(cp: u32) -> Option<&'static str> {
    // Shared by several scripts, or marks that take the script of their letter.
    if matches!(cp, 0x60C | 0x61B | 0x61F | 0x640 | 0x64B..=0x655 | 0x670 | 0x6DD | 0x951..=0x954 | 0x964 | 0x965 | 0xD7 | 0xF7 | 0x30FB | 0x30FC | 0xE3F | 0x10FB) {
        return None;
    }
    crate::samples::script_of(cp).map(|c| match c { "nkoo" => "nko ", "laoo" => "lao ", o => o }).or_else(|| MORE.iter().find(|r| (r.0..=r.1).contains(&cp)).map(|r| r.2))
}

fn is_digit(c: char) -> bool {
    let u = c as u32;
    c.is_ascii_digit() || matches!(u, 0x660..=0x669 | 0x6F0..=0x6F9 | 0x7C0..=0x7C9) || ((0x900..0xD80).contains(&u) && (0x66..=0x6F).contains(&(u & 0x7F)))
}

/// Characters that run left to right inside right-to-left text, signs around numbers too.
fn numeric(c: char) -> bool {
    is_digit(c) || matches!(c as u32, 0x600..=0x605 | 0x66B | 0x66C | 0x6DD | 0x8E2)
}

/// Text with `/name` replaced by the characters of those glyphs.
pub fn typed(project: &FontProject, text: &str) -> Result<String, String> {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(c) = rest.chars().next() {
        if c == '/' {
            let end = rest[1..].find([' ', '/']).map_or(rest.len(), |i| i + 1);
            if let Some(g) = project.glyphs.get(&rest[1..end]) {
                let c = g.unicode.and_then(char::from_u32).ok_or_else(|| format!("{} has no code point, so no text leads to it directly: type the characters it is made from", g.name))?;
                out.push(c);
                rest = rest[end..].strip_prefix(' ').unwrap_or(&rest[end..]);
                continue;
            }
        }
        out.push(if c == '\n' || c == '|' { ' ' } else { c });
        rest = &rest[c.len_utf8()..];
    }
    Ok(out)
}

/// Cut a text where its script or direction changes.
pub fn pieces(text: &str, script: Option<&str>) -> Result<Vec<Piece>, String> {
    let forced = match script.map(|s| s.trim().to_lowercase()) {
        Some(s) => {
            let tag = match crate::samples::code_of(&s).unwrap_or(&s) { "nkoo" => "nko".into(), "laoo" => "lao".into(), "dflt" => String::new(), o => o.to_string() };
            if tag.len() > 4 || !tag.is_ascii() {
                return Err(format!("`{s}` is not a script: use a name such as arabic or a tag such as arab"));
            }
            Some(if tag.is_empty() { tag } else { format!("{tag:<4}") })
        }
        None => None,
    };
    let mut out: Vec<Piece> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let any_rtl = chars.iter().any(|c| script_of(*c as u32).is_some_and(|s| RTL.contains(&s)) && !numeric(*c));
    let mut own = false; // the last piece has a script of its own
    for (i, &c) in chars.iter().enumerate() {
        let digit = any_rtl && (numeric(c) || (matches!(c, '.' | ',' | ':') && i > 0 && is_digit(chars[i - 1]) && chars.get(i + 1).is_some_and(|c| is_digit(*c))));
        let tag = script_of(c as u32).unwrap_or("");
        let was_digits = out.last().is_some_and(|p| any_rtl && !p.rtl && p.text.chars().all(|c| numeric(c) || ".,:".contains(c)));
        let new = match out.last() {
            None => true,
            Some(_) if digit => !was_digits,
            Some(_) if was_digits => true,
            Some(p) => own && !tag.is_empty() && p.script != tag,
        };
        if new {
            // Spaces and punctuation after digits go on in the direction of the text around them.
            let before = out.iter().rev().find(|p| p.rtl).map(|p| p.script.clone());
            let tag = if tag.is_empty() && !digit { before.unwrap_or_default() } else { tag.to_string() };
            own = !tag.is_empty();
            out.push(Piece { text: String::new(), rtl: !digit && RTL.contains(&tag.as_str()), script: tag, forced: false });
        }
        if let Some(p) = out.last_mut() {
            p.text.push(c);
            if !own && !tag.is_empty() {
                p.script = tag.into();
                p.rtl = !digit && RTL.contains(&tag);
                own = true;
            }
        }
    }
    if let Some(f) = forced {
        for p in &mut out {
            if p.script != f {
                p.forced = true;
                p.script = f.clone();
            }
        }
    }
    Ok(out)
}

// How a feature is applied.
const GLOBAL: u8 = 1;
const ZWNJ: u8 = 2;
const ZWJ: u8 = 4;
const JOINERS: u8 = ZWNJ | ZWJ;
const RANDOM: u8 = 8;
const SYLLABLE: u8 = 16;

/// Features in the order they are asked for, with pauses between the stages.
#[derive(Default)]
struct Wanted {
    list: Vec<(String, u8, u32, usize)>,
    pauses: Vec<Pause>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pause {
    None,
    Syllables,
    Reorder,
    LastReorder,
    Clear,
    Circles,
    ClearSubst,
    RecordRphf,
    RecordPref,
}

impl Wanted {
    fn add(&mut self, tag: &str, flags: u8, value: u32) {
        self.list.push((tag.into(), flags, value, self.pauses.len()));
    }
    fn on(&mut self, tags: &str, flags: u8) {
        tags.split(' ').for_each(|t| self.add(t, flags | GLOBAL, 1));
    }
    fn pause(&mut self, p: Pause) {
        self.pauses.push(p);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Plain,
    Arabic,
    Indic,
    Khmer,
    Myanmar,
    Universal,
    Hangul,
}

/// A lookup to run, with the features that ask for it.
pub struct Planned {
    pub tags: Vec<String>,
    pub index: u16,
    pub mask: u64,
    pub alt: u32,
    pub flags: u8,
}

pub struct Plan {
    pub kind: Kind,
    /// Script tags found in the font for substitution and positioning.
    pub script: [Option<String>; 2],
    pub lang: [String; 2],
    pub stages: Vec<(Vec<Planned>, Pause)>,
    pub pos: Vec<Planned>,
    /// Mask of a feature that is not on everywhere, 0 when the font does not have it.
    pub bits: HashMap<String, u64>,
    /// Mask all glyphs start with.
    pub start: u64,
    /// The font has positioning that applies to this script.
    pub has_pos: bool,
    pub old_indic: bool,
}

impl Plan {
    pub fn bit(&self, tag: &str) -> u64 {
        self.bits.get(tag).copied().unwrap_or(0)
    }

    pub fn how(&self, s: &Shaping, pos: bool, rtl: bool, p: &Planned) -> Option<How> {
        let (flag, mark_set) = s.flags(pos, p.index)?;
        Some(How {
            pos,
            mask: p.mask,
            alt: p.alt,
            zwnj: p.flags & ZWNJ == 0,
            zwj: p.flags & ZWJ == 0,
            per_syllable: p.flags & SYLLABLE != 0,
            random: p.flags & RANDOM != 0,
            rtl,
            lookup: p.index,
            flag,
            mark_set,
            depth: 0,
        })
    }

    /// Whether a feature would change exactly these glyphs.
    pub fn would(&self, s: &Shaping, tag: &str, glyphs: &[u16], no_context: bool) -> bool {
        self.stages.iter().flat_map(|s| &s.0).any(|p| p.tags.iter().any(|t| t == tag) && s.would(p.index, glyphs, no_context))
    }
}

pub(super) const FORMS: [&str; 7] = ["isol", "fina", "fin2", "fin3", "medi", "med2", "init"];
const INDIC: [&str; 11] = ["nukt", "akhn", "rphf", "rkrf", "pref", "blwf", "abvf", "half", "pstf", "vatu", "cjct"];

pub fn plan(s: &Shaping, piece: &Piece, opt: &ShapeOptions) -> Plan {
    let script = piece.script.as_str();
    let mut tags: Vec<String> = Vec::new();
    if let Some((_, new)) = NEW.iter().find(|n| n.0 == script) {
        if *new != "mym" {
            tags.push(format!("{new}3"));
        }
        tags.push(format!("{new}2"));
    }
    if !script.is_empty() {
        tags.push(script.into());
    }
    let langs = opt.language.as_deref().map(lang_tags).unwrap_or_default();
    let systems = [&s.m.langsys, &s.m.pos_langsys];
    let chosen = systems.map(|sys| {
        let has = |t: &&str| sys.iter().any(|l| l.script == **t);
        tags.iter().map(String::as_str).chain(["DFLT", "dflt", "latn"]).find(has).map(str::to_string)
    });
    let system: [Option<&crate::gsub::LangSys>; 2] = [0, 1].map(|i| {
        let of: Vec<_> = systems[i].iter().filter(|l| Some(&l.script) == chosen[i].as_ref()).collect();
        langs.iter().find_map(|t| of.iter().find(|l| l.lang == *t)).or_else(|| of.iter().find(|l| l.lang == "dflt")).copied()
    });
    let feats = [&s.m.features, &s.m.pos_features];
    let find = |i: usize, tag: &str| -> Option<&Vec<u16>> { system[i]?.features.iter().filter_map(|f| feats[i].get(*f as usize)).find(|f| f.0 == tag).map(|f| &f.1) };
    let has = |tag: &str| find(0, tag).is_some() || find(1, tag).is_some();

    let sub = chosen[0].as_deref();
    let shared = matches!(sub, Some("DFLT" | "latn"));
    let kind = match script {
        "arab" => Kind::Arabic,
        "syrc" if sub != Some("DFLT") => Kind::Arabic,
        "hang" => Kind::Hangul,
        "khmr" => Kind::Khmer,
        _ if shared => Kind::Plain,
        "mymr" => if sub == Some("mymr") { Kind::Plain } else { Kind::Myanmar },
        "beng" | "deva" | "gujr" | "guru" | "knda" | "mlym" | "orya" | "taml" | "telu" => if sub.is_some_and(|t| t.ends_with('3')) { Kind::Universal } else { Kind::Indic },
        "tibt" | "mong" | "sinh" | "nko " | "mand" | "adlm" | "phag" | "rohg" | "mani" | "phlp" | "sogd" | "ougr" | "chrs" | "tglg" | "limb" | "tale" | "bugi" | "lana" | "bali" | "sund" | "batk" | "lepc" | "tfng" | "saur" | "rjng" | "java" | "cham" | "tavt" | "mtei" | "kali" | "sylo" | "hano" | "buhd" | "tagb" | "brah" | "kthi" | "cakm" | "shrd" | "gran" | "newa" | "tirh" | "sidd" | "modi" | "takr" => Kind::Universal,
        _ => Kind::Plain,
    };

    let mut w = Wanted::default();
    w.on("rvrn", 0);
    w.pause(Pause::None);
    w.on(if piece.rtl { "rtla" } else { "ltra ltrm" }, 0);
    if piece.rtl {
        w.add("rtlm", 0, 1);
    }
    ["frac", "numr", "dnom"].iter().for_each(|t| w.add(t, 0, 1));
    w.add("rand", RANDOM | GLOBAL, 255);
    match kind {
        Kind::Arabic => {
            w.on("stch", 0);
            w.pause(Pause::None);
            w.on("ccmp locl", ZWJ);
            w.pause(Pause::None);
            for f in FORMS {
                w.add(f, ZWJ, 1);
                w.pause(Pause::None);
            }
            w.on("rlig", ZWJ);
            if script == "arab" {
                w.pause(Pause::None);
            }
            w.on("calt", ZWJ);
            if !has("rclt") {
                w.pause(Pause::None);
            }
            w.on("liga clig mset", ZWJ);
        }
        Kind::Indic => {
            w.pause(Pause::Syllables);
            w.on("locl ccmp", SYLLABLE);
            w.pause(Pause::Reorder);
            for f in INDIC {
                let everywhere = matches!(f, "nukt" | "akhn" | "rkrf" | "vatu" | "cjct");
                w.add(f, JOINERS | SYLLABLE | if everywhere { GLOBAL } else { 0 }, 1);
                w.pause(Pause::None);
            }
            w.pause(Pause::LastReorder);
            w.add("init", JOINERS | SYLLABLE, 1);
            w.on("pres abvs blws psts haln", JOINERS | SYLLABLE);
        }
        Kind::Khmer => {
            w.pause(Pause::Syllables);
            w.pause(Pause::Reorder);
            w.on("locl ccmp", SYLLABLE);
            ["pref", "blwf", "abvf", "pstf", "cfar"].iter().for_each(|t| w.add(t, JOINERS | SYLLABLE, 1));
            w.pause(Pause::Clear);
            w.on("pres abvs blws psts", JOINERS);
        }
        Kind::Myanmar => {
            w.pause(Pause::Syllables);
            w.on("locl ccmp", SYLLABLE);
            w.pause(Pause::Reorder);
            for f in ["rphf", "pref", "blwf", "pstf"] {
                w.on(f, ZWJ | SYLLABLE);
                w.pause(Pause::None);
            }
            w.pause(Pause::Clear);
            w.on("pres abvs blws psts", ZWJ);
        }
        Kind::Universal => {
            w.pause(Pause::Syllables);
            w.on("locl ccmp nukt", SYLLABLE);
            w.on("akhn", ZWJ | SYLLABLE);
            w.pause(Pause::Circles);
            w.add("rphf", ZWJ | SYLLABLE, 1);
            w.pause(Pause::RecordRphf);
            w.pause(Pause::ClearSubst);
            w.on("pref", ZWJ | SYLLABLE);
            w.pause(Pause::RecordPref);
            w.on("rkrf abvf blwf half pstf vatu cjct", ZWJ | SYLLABLE);
            w.pause(Pause::Reorder);
            ["isol", "init", "medi", "fina"].iter().for_each(|t| w.add(t, 0, 1));
            w.pause(Pause::None);
            w.on("abvs blws haln pres psts", ZWJ);
        }
        Kind::Hangul => ["ljmo", "vjmo", "tjmo"].iter().for_each(|t| w.add(t, 0, 1)),
        Kind::Plain => {}
    }
    w.on("abvm blwm ccmp locl", 0);
    w.on("mark mkmk", JOINERS);
    w.on("rlig calt clig curs dist kern liga rclt", 0);
    for (tag, v) in &opt.features {
        w.add(&String::from_utf8_lossy(tag), GLOBAL, *v);
    }
    match kind {
        Kind::Indic => {
            w.add("liga", GLOBAL, 0);
            w.pause(Pause::Clear);
        }
        Kind::Khmer => {
            w.on("clig", 0);
            w.add("liga", GLOBAL, 0);
        }
        Kind::Hangul => w.add("calt", GLOBAL, 0),
        _ => {}
    }
    w.pause(Pause::None);

    // Features asked for twice become one: the earliest stage, the last value.
    let mut one: BTreeMap<String, (u8, u32, usize)> = BTreeMap::new();
    for (tag, flags, value, stage) in w.list {
        match one.get_mut(&tag) {
            None => {
                one.insert(tag, (flags, value, stage));
            }
            Some(o) => {
                if flags & GLOBAL != 0 {
                    (o.0, o.1) = (o.0 | GLOBAL, value);
                } else {
                    (o.0, o.1) = (o.0 & !GLOBAL, o.1.max(value));
                }
                o.2 = o.2.min(stage);
            }
        }
    }

    let mut stages: Vec<(Vec<Planned>, Pause)> = w.pauses.iter().map(|p| (Vec::new(), *p)).collect();
    let mut pos = Vec::new();
    let (mut bits, mut start, mut next) = (HashMap::new(), 1u64, 1u32);
    let put = |to: &mut Vec<Planned>, tag: &str, lookups: &[u16], mask: u64, alt: u32, flags: u8| {
        for &index in lookups {
            match to.iter_mut().find(|p| p.index == index) {
                Some(p) => {
                    p.tags.push(tag.into());
                    // The value of a feature with one of its own wins over plain "on".
                    if p.mask == 1 {
                        p.alt = alt;
                    }
                    p.mask |= mask;
                    p.flags |= flags & JOINERS;
                }
                None => to.push(Planned { tags: vec![tag.into()], index, mask, alt, flags }),
            }
        }
    };
    for (i, sys) in system.iter().enumerate() {
        if let Some((tag, lookups)) = sys.and_then(|s| s.required).and_then(|r| feats[i].get(r as usize)) {
            let stage = one.get(tag).map_or(0, |o| o.2);
            put(if i == 0 { &mut stages[stage].0 } else { &mut pos }, tag, lookups, 1, 1, 0);
        }
    }
    for (tag, (flags, value, stage)) in &one {
        if *value == 0 || !has(tag) || next > 60 {
            continue;
        }
        let mask = if flags & GLOBAL != 0 && *value == 1 {
            1
        } else {
            next += 1;
            1 << (next - 1)
        };
        if flags & GLOBAL != 0 {
            start |= mask;
        } else {
            bits.insert(tag.clone(), mask);
        }
        if let Some(l) = find(0, tag) {
            put(&mut stages[*stage].0, tag, l, mask, (*value).min(255), *flags);
        }
        if let Some(l) = find(1, tag) {
            put(&mut pos, tag, l, mask, (*value).min(255), *flags);
        }
    }
    stages.iter_mut().for_each(|s| s.0.sort_by_key(|p| p.index));
    pos.sort_by_key(|p| p.index);
    let has_pos = !s.m.pos_langsys.is_empty() && (script != "hebr" || chosen[1].as_deref() == Some("hebr"));
    if !has_pos {
        pos.clear();
    }
    let old_indic = kind == Kind::Indic && !sub.is_some_and(|t| t.ends_with('2'));
    Plan { kind, script: chosen, lang: system.map(|l| l.map_or("none".into(), |l| l.lang.trim().to_string())), stages, pos, bits, start, has_pos, old_indic }
}

/// Characters that take no space and are hidden after shaping.
fn ignorable(u: u32) -> bool {
    matches!(u, 0xAD | 0x34F | 0x61C | 0x17B4 | 0x17B5 | 0x180B..=0x180E | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF | 0xFFF0..=0xFFF8 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

pub fn is_mark(u: u32) -> bool {
    matches!(u, 0x300..=0x36F | 0x483..=0x489 | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20F0 | 0xFE20..=0xFE2F | 0xE31 | 0xE34..=0xE3A | 0xE47..=0xE4E | 0xEB1 | 0xEB4..=0xEBC | 0xEC8..=0xECE | 0x302A..=0x302F | 0x3099 | 0x309A) || crate::joining::is_mark(u) || indic::is_mark(u) || syllabic::nonspacing(u)
}

impl Shaping {
    pub(super) fn glyph(&self, u: u32, gid: u16, start: u64) -> G {
        let mut g = G { gid, ch: u, mask: start, ignorable: ignorable(u), hidden: matches!(u, 0x180B..=0x180D | 0x180F | 0xE0020..=0xE007F), ..G::default() };
        self.set_class(&mut g, if is_mark(u) && !ignorable(u) { MARK } else { BASE });
        g
    }

    /// The glyphs of a run before any rule, in reading order: decomposed or composed as the font
    /// can show them, marks sorted, brackets turned in right-to-left text.
    pub(super) fn first(&self, p: &Piece, plan: &Plan) -> Vec<G> {
        match plan.kind {
            Kind::Indic => return indic::first(self, &p.text, plan.start),
            Kind::Khmer | Kind::Myanmar | Kind::Universal => return syllabic::first(self, &p.text, plan),
            _ => {}
        }
        let mut got = shape_font_line(&self.bare, &p.text, &[], None).unwrap_or_default();
        if p.rtl {
            got.reverse();
        }
        let space = self.cmap.get(&0x20).copied();
        let mut out = Vec::new();
        let mut i = 0;
        while i < got.len() {
            let from = got[i].cluster;
            let end = got[i..].iter().position(|g| g.cluster != from).map_or(got.len(), |n| i + n);
            let to = got.iter().map(|g| g.cluster).filter(|c| *c > from).min().unwrap_or(p.text.len());
            let mut chars: Vec<u32> = p.text.get(from..to).unwrap_or("").chars().map(|c| c as u32).collect();
            for g in &got[i..end] {
                // Which character is it? Its own, a hidden one, or the one it was composed to.
                let k = chars.iter().position(|u| self.cmap.get(u) == Some(&g.gid));
                let k = k.or_else(|| chars.iter().position(|u| Some(g.gid) == space && ignorable(*u)));
                let turned = k.is_none() && p.rtl && chars.len() == 1 && end - i == 1;
                let composed = || self.cmap.iter().filter(|(_, id)| **id == g.gid).map(|(u, _)| *u).min();
                let u = match k {
                    Some(k) => chars.remove(k),
                    None if turned || g.gid == 0 => composed().unwrap_or_else(|| chars.first().copied().unwrap_or(0)),
                    None => composed().unwrap_or(0),
                };
                if g.gid == 0 && chars.first() == Some(&u) {
                    chars.remove(0);
                }
                let gid = if ignorable(u) { self.cmap.get(&u).copied().unwrap_or(0) } else { g.gid };
                let mut cell = self.glyph(u, gid, plan.start);
                // Spaces the font lacks are made from the plain one, with their own width.
                let made_up = char::from_u32(p.text[from..].chars().next().map_or(0, |c| c as u32)).is_some_and(|c| c.is_whitespace()) && Some(g.gid) == space;
                if made_up && g.advance != self.widths.get(g.gid as usize).copied().unwrap_or(0) {
                    cell.width = Some(g.advance);
                }
                out.push(cell);
            }
            i = end;
        }
        out
    }
}

/// Mark the glyphs of fractions, and the joining form of each letter.
pub fn masks(g: &mut [G], p: &Piece, plan: &Plan) {
    let (frac, numr, dnom) = (plan.bit("frac"), plan.bit("numr"), plan.bit("dnom"));
    if frac != 0 || (numr != 0 && dnom != 0) {
        let digit = |g: &G| char::from_u32(g.ch).is_some_and(is_digit);
        for i in 0..g.len() {
            if g[i].ch != 0x2044 {
                continue;
            }
            let start = i - g[..i].iter().rev().take_while(|g| digit(g)).count();
            let end = i + 1 + g[i + 1..].iter().take_while(|g| digit(g)).count();
            if start == i || end == i + 1 {
                continue;
            }
            let (a, b) = if p.rtl { (dnom, numr) } else { (numr, dnom) };
            g[start..i].iter_mut().for_each(|g| g.mask |= frac | a);
            g[i].mask |= frac;
            g[i + 1..end].iter_mut().for_each(|g| g.mask |= frac | b);
        }
    }
    let joins = plan.kind == Kind::Arabic || (plan.kind == Kind::Universal && matches!(p.script.as_str(), "mong" | "nko " | "mand" | "adlm" | "phag" | "rohg" | "mani" | "phlp" | "sogd" | "ougr" | "chrs" | "syrc"));
    if joins {
        for (i, f) in forms(g).into_iter().enumerate() {
            if let Some(f) = f {
                g[i].mask |= plan.bit(f);
            }
        }
        // Mongolian variation selectors take the form of the letter before.
        for i in 1..g.len() {
            if matches!(g[i].ch, 0x180B..=0x180D | 0x180F) {
                g[i].mask = g[i - 1].mask;
            }
        }
    }
}

/// The joining form of each letter; `None` where none is asked for.
fn forms(g: &[G]) -> Vec<Option<&'static str>> {
    // Each state holds, by type of the next letter (U, L, R, D, Alaph, Dalath), the form of the
    // letter before, its own form, and the next state.
    const NO: usize = 7;
    const STATES: [[(usize, usize, usize); 6]; 7] = [
        [(NO, NO, 0), (NO, 0, 2), (NO, 0, 1), (NO, 0, 2), (NO, 0, 1), (NO, 0, 6)],
        [(NO, NO, 0), (NO, 0, 2), (NO, 0, 1), (NO, 0, 2), (NO, 2, 5), (NO, 0, 6)],
        [(NO, NO, 0), (NO, 0, 2), (6, 1, 1), (6, 1, 3), (6, 1, 4), (6, 1, 6)],
        [(NO, NO, 0), (NO, 0, 2), (4, 1, 1), (4, 1, 3), (4, 1, 4), (4, 1, 6)],
        [(NO, NO, 0), (NO, 0, 2), (5, 0, 1), (5, 0, 2), (5, 2, 5), (5, 0, 6)],
        [(NO, NO, 0), (NO, 0, 2), (0, 0, 1), (0, 0, 2), (0, 2, 5), (0, 0, 6)],
        [(NO, NO, 0), (NO, 0, 2), (NO, 0, 1), (NO, 0, 2), (NO, 3, 5), (NO, 0, 6)],
    ];
    let mut out = vec![NO; g.len()];
    let (mut state, mut last) = (0, None);
    for (i, g) in g.iter().enumerate() {
        let kind = match (g.ch, crate::joining::joining_type(g.ch)) {
            (0x710, _) => 4,
            (0x715 | 0x716 | 0x72A | 0x72F, _) => 5,
            (_, Some('L')) => 1,
            (_, Some('R')) => 2,
            (_, Some('D' | 'C')) => 3,
            (_, Some('T')) => continue,
            (0x200D, _) => 3,
            (0x200C, _) => 0,
            (0x200E | 0x200F | 0x61C | 0x34F | 0xAD, _) => continue,
            (u, _) if is_mark(u) || (ignorable(u) && !(0x2066..=0x2069).contains(&u)) => continue,
            _ => 0,
        };
        let (before, own, next) = STATES[state][kind];
        if let (Some(k), true) = (last, before != NO) {
            let k: usize = k;
            out[k] = before;
        }
        out[i] = own;
        (state, last) = (next, Some(i));
    }
    out.into_iter().map(|f| FORMS.get(f).copied()).collect()
}
