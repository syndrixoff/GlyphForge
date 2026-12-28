use super::*;
use crate::model::{Contour, Element, Glyph, GlyphLayer};

/// A font of boxes with these features.
fn font(names: &[(&str, u32)], code: &str) -> FontProject {
    let mut p = FontProject::new("Steps");
    for (i, (n, u)) in names.iter().enumerate() {
        let mut g = Glyph::new(*n, (*u > 0).then_some(*u));
        g.layers.insert("Regular".into(), GlyphLayer::new("Regular", 500.0 + 10.0 * i as f32, vec![Element::outline("o", vec![Contour::rect(0.0, 0.0, 400.0, 500.0)])]));
        p.glyphs.insert(n.to_string(), g);
    }
    let mut script = codemode_text(code);
    script.insert_str(0, "set_features(\"");
    let rep = crate::codemode::execute_script(&mut p, &(script + "\")"));
    assert!(rep.ok, "{:?}", rep);
    p
}

fn codemode_text(code: &str) -> String {
    code.replace('\n', " ")
}

fn steps(p: &FontProject, text: &str, opt: &str) -> Vec<Run> {
    trace(&Shaping::new(p, "Regular"), p, text, &ShapeOptions::parse(opt).unwrap()).unwrap()
}

fn agree(runs: &[Run]) {
    assert!(runs.iter().all(|r| r.same == Some(true)), "{}", lines(runs).join("\n"));
}

const LATIN: [(&str, u32); 9] = [("space", 32), ("a", 0x61), ("b", 0x62), ("f", 0x66), ("i", 0x69), ("f_i", 0), ("a.alt", 0), ("acutecomb", 0x301), ("gravecomb", 0x300)];
const MARKS: &str = "table GDEF { GlyphClassDef [a b f i a.alt], [f_i], [acutecomb gravecomb], ; } GDEF; ";

#[test]
fn ligatures_skip_marks_and_say_so() {
    let p = font(&LATIN, &format!("{MARKS} feature liga {{ lookupflag IgnoreMarks; sub f i by f_i; }} liga; feature ss01 {{ sub a by a.alt; }} ss01;"));
    let r = steps(&p, "f\u{301}ia", "");
    agree(&r);
    let s = &r[0].steps[0];
    assert_eq!((s.lookup.map(|l| l.0), s.tags.as_slice(), s.matches[0].at), (Some(false), &["liga".to_string()][..], 0));
    assert_eq!(s.matches[0].skipped, ["acutecomb"]);
    assert_eq!(s.after.iter().map(|c| (c.name.as_str(), c.touched)).collect::<Vec<_>>(), [("f_i", true), ("acutecomb", false), ("a", false)]);
    // A feature that is off by default comes with the option, and `liga` goes.
    let r = steps(&p, "f\u{301}ia", "ss01 -liga");
    agree(&r);
    assert_eq!(r[0].steps.iter().filter(|s| s.lookup.is_some()).map(|s| s.tags.join(" ")).collect::<Vec<_>>(), ["ss01"]);
}

#[test]
fn rules_in_context_show_the_lookups_they_call() {
    let p = font(&LATIN, "lookup alt { sub a by a.alt; } alt; feature calt { sub b a' lookup alt i; } calt;");
    let r = steps(&p, "baiai", "");
    agree(&r);
    let s = &r[0].steps[0];
    assert_eq!(s.matches.len(), 2, "{:?}", s.matches);
    assert_eq!((s.matches[0].depth, s.matches[0].at, s.matches[1].depth, s.matches[1].at), (0, 1, 1, 1));
    assert_eq!(r[0].last.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["b", "a.alt", "i", "a", "i"]);
    // A lookup that finds nothing is listed.
    let r = steps(&p, "ab", "");
    assert!(r[0].steps.is_empty() && !r[0].idle.is_empty());
}

#[test]
fn kerning_and_marks_show_positions() {
    let code = format!("{MARKS} markClass acutecomb <anchor 100 500> @top; markClass gravecomb <anchor 100 500> @top; feature kern {{ pos a b -40; }} kern; feature mark {{ pos base a <anchor 200 520> mark @top; }} mark; feature mkmk {{ pos mark acutecomb <anchor 100 700> mark @top; }} mkmk;");
    let p = font(&LATIN, &code);
    let r = steps(&p, "a\u{301}\u{300}ab", "");
    agree(&r);
    let titles: Vec<&str> = r[0].steps.iter().map(|s| s.title.as_str()).collect();
    assert!(titles.contains(&"marks take no width"), "{titles:?}");
    let last = &r[0].last;
    assert_eq!((last[1].width, last[1].y, last[2].y), (0, 20, 220));
    assert_eq!(last[3].width, 510 - 40);
    let text = lines(&r).join("\n");
    assert!(text.contains("a+470") && text.contains("on acutecomb") && text.contains("check: the same"), "{text}");
}

#[test]
fn arabic_letters_take_their_forms_in_order() {
    let names = [("space", 32), ("one", 0x31), ("beh", 0x628), ("beh.init", 0), ("beh.medi", 0), ("beh.fina", 0), ("lam", 0x644), ("lam.init", 0), ("alef", 0x627), ("alef.fina", 0), ("lam_alef", 0), ("fatha", 0x64E)];
    let code = "languagesystem arab dflt; table GDEF { GlyphClassDef [beh lam alef], [lam_alef], [fatha], ; } GDEF; feature init { sub beh by beh.init; sub lam by lam.init; } init; feature medi { sub beh by beh.medi; } medi; feature fina { sub beh by beh.fina; sub alef by alef.fina; } fina; feature rlig { lookupflag IgnoreMarks; sub lam.init alef.fina by lam_alef; } rlig;";
    let p = font(&names, code);
    let r = steps(&p, "ببب لَا 11", "");
    agree(&r);
    assert_eq!(r.len(), 2, "digits run the other way");
    assert_eq!(r[0].steps.iter().filter(|s| s.lookup.is_some()).map(|s| s.tags[0].as_str()).collect::<Vec<_>>(), ["fina", "medi", "init", "rlig"]);
    assert!(r[0].rtl && !r[1].rtl);
    // Joiners keep the form and leave no width.
    agree(&steps(&p, "ب\u{200d} ب\u{200c}ب", ""));
}

#[test]
fn tamil_signs_are_reordered() {
    let names = [("space", 32), ("ka", 0xB95), ("ssa", 0xBB7), ("virama", 0xBCD), ("e", 0xBC6), ("aa", 0xBBE), ("o", 0xBCA), ("kssa", 0), ("circle", 0x25CC)];
    let p = font(&names, "languagesystem taml dflt; languagesystem tml2 dflt; feature akhn { sub ka virama ssa by kssa; } akhn;");
    let r = steps(&p, "கொ க்ஷொ ெ", "");
    agree(&r);
    assert_eq!(r[0].last.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["e", "ka", "aa", "space", "e", "kssa", "aa", "space", "e", "circle"]);
    assert!(r[0].steps[0].lookup.is_none() && r[0].steps[1].tags == ["akhn"]);
    // A script given by hand is not compared, and says so.
    let r = steps(&p, "கொ", "script=latin");
    assert_eq!(r[0].same, None);
    assert!(lines(&r).join("\n").contains("not compared"));
}

fn order(r: &[Run]) -> Vec<&str> {
    r[0].last.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn khmer_coeng_ro_and_left_vowels_move() {
    let names = [("space", 32), ("ka", 0x1780), ("ro", 0x179A), ("coeng", 0x17D2), ("e", 0x17C1), ("oe", 0x17BE), ("aa", 0x17B6), ("coeng_ro", 0), ("circle", 0x25CC)];
    let p = font(&names, "languagesystem khmr dflt; feature pref { sub coeng ro by coeng_ro; } pref;");
    // Coeng and ro go before the base, a left vowel before that; a sign of two parts is split.
    let r = steps(&p, "ក្រេ", "");
    agree(&r);
    assert_eq!(order(&r), ["e", "coeng_ro", "ka"]);
    let r = steps(&p, "កើ េ", "");
    agree(&r);
    assert_eq!(order(&r), ["e", "ka", "oe", "space", "e", "circle"]);
}

#[test]
fn myanmar_medial_ra_and_e_move() {
    let names = [("space", 32), ("ka", 0x1000), ("medial_ra", 0x103C), ("e", 0x1031), ("nga", 0x1004), ("asat", 0x103A), ("virama", 0x1039), ("kinzi", 0), ("circle", 0x25CC)];
    let p = font(&names, "languagesystem mym2 dflt; feature rphf { sub nga asat virama by kinzi; } rphf;");
    let r = steps(&p, "ကြေ", "");
    agree(&r);
    assert_eq!(order(&r), ["e", "medial_ra", "ka"]);
    // Kinzi goes after the base.
    let r = steps(&p, "င်္က", "");
    agree(&r);
    assert_eq!(order(&r), ["ka", "kinzi"]);
}

#[test]
fn universal_scripts_split_move_and_mark_repha() {
    let names = [("space", 32), ("ka", 0xD9A), ("al", 0xDCA), ("e", 0xDD9), ("aa", 0xDCF), ("oo", 0xDDD), ("kunddaliya", 0xDF4), ("circle", 0x25CC)];
    let p = font(&names, "languagesystem sinh dflt; feature akhn { sub ka al ka by ka; } akhn;");
    let r = steps(&p, "කෝ", "");
    agree(&r);
    assert_eq!(order(&r), ["e", "ka", "aa", "al"]);
    // Javanese: the layar is drawn over the letter, taling moves to the front.
    let names = [("space", 32), ("ka", 0xA98F), ("taling", 0xA9BA), ("tarung", 0xA9B4), ("pangkon", 0xA9C0), ("circle", 0x25CC)];
    let p = font(&names, "languagesystem java dflt; feature liga { sub ka pangkon by ka; } liga;");
    let r = steps(&p, "ꦏꦺꦴ", "");
    agree(&r);
    assert_eq!(order(&r), ["taling", "ka", "tarung"]);
    assert!(r[0].steps.iter().any(|s| s.title.starts_with("syllables are put")));
}

#[test]
fn odd_input_is_answered() {
    let p = font(&LATIN, "feature liga { sub f i by f_i; } liga;");
    let s = Shaping::new(&p, "Regular");
    assert!(trace(&s, &p, "/f_i ", &ShapeOptions::default()).unwrap_err().contains("no code point"));
    assert!(trace(&s, &p, "a", &ShapeOptions::parse("script=klingonish").unwrap()).is_err());
    agree(&steps(&p, "/f /i x", ""));
    // A rule that calls itself ends.
    let mut p = font(&LATIN, "lookup x { sub a by a.alt; } x; feature calt { sub b' lookup x a; } calt;");
    for l in &mut p.layout.lookups {
        for t in &mut l.subtables {
            if let Subtable::Chain(r) = t {
                r.actions.iter_mut().for_each(|c| c.1 = 1);
            }
        }
    }
    steps(&p, "bababa", "");
}

/// Holds the steps against the app's shaper over made-up words of a font file.
/// `SHAPE_FONT=font.ttf SHAPE_RANGE=1780-17FF [SHAPE_N=2000] cargo test fuzz_steps -- --ignored --nocapture`
#[test]
#[ignore]
fn fuzz_steps() {
    let env = |n: &str| std::env::var(n).unwrap_or_default();
    let path = env("SHAPE_FONT");
    if path.is_empty() {
        println!("Skipped fuzz_steps: set SHAPE_FONT=<font.ttf> SHAPE_RANGE=<hex-hex> to run");
        return;
    }
    let mut p = FontProject::new("x");
    let rep = crate::codemode::execute_script(&mut p, &format!("open(\"{path}\")"));
    assert!(rep.ok, "{rep:?}");
    let master = p.masters.first().map_or_else(|| "Regular".to_string(), |m| m.name.clone());
    let s = Shaping::new(&p, &master);
    let has: std::collections::HashSet<u32> = p.glyphs.values().filter_map(|g| g.unicode).collect();
    let mut chars: Vec<char> = env("SHAPE_RANGE")
        .split(',')
        .filter_map(|r| r.split_once('-'))
        .flat_map(|(a, b)| u32::from_str_radix(a, 16).unwrap()..=u32::from_str_radix(b, 16).unwrap())
        .filter(|u| has.contains(u))
        .filter_map(char::from_u32)
        .collect();
    // Letters come up more often than the rest, joiners now and then.
    let letters: Vec<char> = chars.iter().copied().filter(|c| c.is_alphabetic()).collect();
    let marks: Vec<char> = chars.iter().copied().filter(|c| super::plan::is_mark(*c as u32) || !c.is_alphanumeric()).collect();
    chars.extend(['\u{200c}', '\u{200d}']);
    let mut seed = 12345u64;
    let mut rand = |n: usize| {
        seed = seed * 48271 % 2147483647;
        seed as usize % n.max(1)
    };
    let (mut bad, mut shown, total) = (0, 0, env("SHAPE_N").parse().unwrap_or(2000));
    let dump = env("SHAPE_DUMP");
    let mut dumped = String::new();
    for _ in 0..total {
        let word: String = (0..2 + rand(6))
            .map(|_| match rand(10) {
                0..=3 if !letters.is_empty() => letters[rand(letters.len())],
                4..=7 if !marks.is_empty() => marks[rand(marks.len())],
                _ => chars[rand(chars.len())],
            })
            .collect();
        let Ok(runs) = trace(&s, &p, &word, &ShapeOptions::default()) else { continue };
        if !dump.is_empty() {
            let code: Vec<String> = word.chars().map(|c| format!("{:04X}", c as u32)).collect();
            let glyphs: Vec<String> = runs.iter().flat_map(|r| &r.last).map(|c| format!("{}:{}:{}:{}", c.name, c.width, c.x, c.y)).collect();
            dumped += &format!("{}\t{}\n", code.join(" "), glyphs.join(" "));
        }
        if runs.iter().any(|r| r.same == Some(false)) {
            bad += 1;
            if shown < 4 {
                shown += 1;
                let code: Vec<String> = word.chars().map(|c| format!("{:04X}", c as u32)).collect();
                let l = lines(&runs);
                println!("{}: {}", code.join(" "), l.iter().filter(|l| l.starts_with("result") || l.starts_with("note")).cloned().collect::<Vec<_>>().join(" | "));
            }
        }
    }
    println!("{path}: {bad} of {total} differ");
    if !dump.is_empty() {
        std::fs::write(format!("{dump}.tsv"), dumped).unwrap();
        std::fs::write(format!("{dump}.ttf"), crate::ttf_compiler::compile_static_ttf(&p, &master)).unwrap();
    }
}
