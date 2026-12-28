//! Sample text for proofs: pangrams and well-known sentences by script and language.

use crate::model::FontProject;
use crate::proof::ShapeOptions;
use std::collections::BTreeSet;

struct Script {
    /// ISO 15924 code, which is also most of its OpenType tag.
    code: &'static str,
    name: &'static str,
    ranges: &'static [(u32, u32)],
    /// Language and text; the first one stands for the script.
    texts: &'static [(&'static str, &'static str)],
}

const fn s(code: &'static str, name: &'static str, ranges: &'static [(u32, u32)], texts: &'static [(&'static str, &'static str)]) -> Script {
    Script { code, name, ranges, texts }
}

const SCRIPTS: &[Script] = &[
    s("latn", "latin", &[(0x41, 0x5A), (0x61, 0x7A), (0xC0, 0x24F), (0x1E00, 0x1EFF)], &[
        ("en", "The quick brown fox jumps over the lazy dog"),
        ("de", "Falsches Üben von Xylophonmusik quält jeden größeren Zwerg"),
        ("fr", "Portez ce vieux whisky au juge blond qui fume, là où l’été naît"),
        ("es", "El veloz murciélago hindú comía feliz cardillo y kiwi; ¿la cigüeña tocaba el saxofón?"),
        ("pt", "À noite, vovô Kowalsky vê o ímã cair no pé do pinguim"),
        ("it", "Pranzo d’acqua fa volti sghembi, perché è così"),
        ("nl", "Pa’s wijze lynx bezag vroom het fikse aquaduct"),
        ("sv", "Flygande bäckasiner söka hwila på mjuka tuvor"),
        ("da", "Quizdeltagerne spiste jordbær med fløde, mens cirkusklovnen Walther spillede på xylofon"),
        ("is", "Kæmi ný öxi hér ykist þjófum nú bæði víl og ádrepa"),
        ("pl", "Zażółć gęślą jaźń"),
        ("cs", "Příliš žluťoučký kůň úpěl ďábelské ódy"),
        ("hu", "Árvíztűrő tükörfúrógép"),
        ("ro", "Muzicologă în bej vând whisky și tequila, preț fix"),
        ("tr", "Pijamalı hasta yağız şoföre çabucak güvendi"),
        ("vi", "Tất cả mọi người sinh ra đều được tự do và bình đẳng về nhân phẩm và quyền lợi"),
    ]),
    s("grek", "greek", &[(0x370, 0x3FF), (0x1F00, 0x1FFF)], &[("el", "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία")]),
    s("cyrl", "cyrillic", &[(0x400, 0x52F)], &[
        ("ru", "Съешь же ещё этих мягких французских булок, да выпей чаю"),
        ("uk", "Жебракують філософи при ґанку церкви в Гадячі, ще й шатро їхнє п’яне знаємо"),
        ("bg", "Жълтата дюля беше щастлива, че пухът, който цъфна, замръзна като гьон"),
        ("sr", "Љубазни фењерџија чађавог лица хоће да ми покаже штос"),
    ]),
    s("armn", "armenian", &[(0x530, 0x58F)], &[("hy", "Բոլոր մարդիկ ծնվում են ազատ ու հավասար իրենց արժանապատվությամբ և իրավունքներով")]),
    s("geor", "georgian", &[(0x10A0, 0x10FF), (0x1C90, 0x1CBF)], &[("ka", "ყველა ადამიანი იბადება თავისუფალი და თანასწორი თავისი ღირსებითა და უფლებებით")]),
    s("hebr", "hebrew", &[(0x590, 0x5FF)], &[("he", "דג סקרן שט בים מאוכזב ולפתע מצא חברה")]),
    s("arab", "arabic", &[(0x600, 0x6FF), (0x750, 0x77F), (0x870, 0x8FF)], &[
        ("ar", "نص حكيم له سر قاطع وذو شأن عظيم مكتوب على ثوب أخضر ومغلف بجلد أزرق"),
        ("fa", "بر اثر چنین تلقین و شستشوی مغزی جامعی، سطح و پایه‌ی ذهن و فهم و نظر بعضی اشخاص واژگونه و معکوس می‌شود"),
        ("ur", "ٹھنڈ میں، ایک قحط زدہ گاؤں سے گذرتے وقت ایک چڑچڑے، باأثر و فارغ شخص کو بعض جل پری نما اشیاء نظر آئیں۔"),
    ]),
    s("syrc", "syriac", &[(0x700, 0x74F)], &[("syr", "ܟܠ ܒܪܢܫܐ ܒܪܝܠܗ ܚܐܪܐ ܘܒܪܒܪ ܓܘ ܐܝܩܪܐ ܘܙܕܩܐ")]),
    s("thaa", "thaana", &[(0x780, 0x7BF)], &[("dv", "ދިވެހިބަސް ދިވެހިރާއްޖެ")]),
    s("nkoo", "nko", &[(0x7C0, 0x7FF)], &[("nqo", "")]),
    s("deva", "devanagari", &[(0x900, 0x97F)], &[
        ("hi", "ऋषियों को सताने वाले दुष्ट राक्षसों के राजा रावण का सर्वनाश करने वाले विष्णुवतार भगवान श्रीराम"),
        ("mr", "सर्व मनुष्यजात जन्मतःच स्वतंत्र आहे"),
    ]),
    s("beng", "bengali", &[(0x980, 0x9FF)], &[("bn", "সমস্ত মানুষ স্বাধীনভাবে সমান মর্যাদা এবং অধিকার নিয়ে জন্মগ্রহণ করে")]),
    s("guru", "gurmukhi", &[(0xA00, 0xA7F)], &[("pa", "ਸਾਰਾ ਮਨੁੱਖੀ ਪਰਿਵਾਰ ਆਪਣੀ ਮਹਿਮਾ, ਸ਼ਾਨ ਅਤੇ ਹੱਕਾਂ ਦੇ ਪੱਖੋਂ ਜਨਮ ਤੋਂ ਹੀ ਆਜ਼ਾਦ ਹੈ")]),
    s("gujr", "gujarati", &[(0xA80, 0xAFF)], &[("gu", "પ્રતિષ્ઠા અને અધિકારોની દૃષ્ટિએ સર્વ માનવો જન્મથી સ્વતંત્ર અને સમાન હોય છે")]),
    s("orya", "odia", &[(0xB00, 0xB7F)], &[("or", "ସମସ୍ତ ମନୁଷ୍ୟ ଜନ୍ମକାଳରୁ ସ୍ୱାଧୀନ ଏବଂ ମର୍ଯ୍ୟାଦା ଓ ଅଧିକାରରେ ସମାନ")]),
    s("taml", "tamil", &[(0xB80, 0xBFF)], &[("ta", "மனிதப் பிறவியினர் சகலரும் சுதந்திரமாகவே பிறக்கின்றனர்; மதிப்பிலும் உரிமைகளிலும் சமமானவர்கள் ஸ்ரீ க்ஷ கௌ")]),
    s("telu", "telugu", &[(0xC00, 0xC7F)], &[("te", "ప్రతిపత్తిస్వత్వముల విషయమున మానవులెల్లరును జన్మతః స్వతంత్రులును సమానులును నగుదురు")]),
    s("knda", "kannada", &[(0xC80, 0xCFF)], &[("kn", "ಎಲ್ಲಾ ಮಾನವರೂ ಸ್ವತಂತ್ರರಾಗಿಯೇ ಜನಿಸಿದ್ದಾರೆ. ಹಾಗೂ ಘನತೆ ಮತ್ತು ಹಕ್ಕುಗಳಲ್ಲಿ ಸಮಾನರಾಗಿದ್ದಾರೆ")]),
    s("mlym", "malayalam", &[(0xD00, 0xD7F)], &[("ml", "മനുഷ്യരെല്ലാവരും തുല്യാവകാശങ്ങളോടും അന്തസ്സോടും സ്വാതന്ത്ര്യത്തോടുംകൂടി ജനിച്ചിട്ടുള്ളവരാണ്")]),
    s("sinh", "sinhala", &[(0xD80, 0xDFF)], &[("si", "සියලු මනුෂ්‍යයෝ නිදහස්ව උපත ලබා ඇත. ගරුත්වයෙන් හා අයිතිවාසිකම්වලින් සමාන වෙති")]),
    s("thai", "thai", &[(0xE00, 0xE7F)], &[("th", "มนุษย์ทั้งหลาย เกิดมามีอิสระและเสมอภาคกัน ในเกียรติศักดิ์และสิทธิ")]),
    s("laoo", "lao", &[(0xE80, 0xEFF)], &[("lo", "ມະນຸດທຸກຄົນ ເກີດມາມີກຽດສັກສີ ສິດທິ ເສລີພາບ ແລະ ຄວາມສະເໝີພາບ ເທົ່າທຽມກັນ")]),
    s("tibt", "tibetan", &[(0xF00, 0xFFF)], &[("bo", "བོད་སྐད་ བོད་ཡིག་ ཨོཾ་མ་ཎི་པདྨེ་ཧཱུྃ")]),
    s("mymr", "myanmar", &[(0x1000, 0x109F)], &[("my", "လူတိုင်းသည် တူညီ လွတ်လပ်သော ဂုဏ်သိက္ခာဖြင့် လည်းကောင်း၊ မွေးဖွားလာသူများ ဖြစ်သည်")]),
    s("ethi", "ethiopic", &[(0x1200, 0x139F)], &[("am", "የሰው ልጅ ሁሉ ሲወለድ ነጻና በክብርና በመብትም እኩልነት ያለው ነው")]),
    s("khmr", "khmer", &[(0x1780, 0x17FF)], &[("km", "មនុស្សទាំងអស់ កើតមកមានសេរីភាព និងសមភាព ក្នុងផ្នែកសេចក្ដីថ្លៃថ្នូរ និងសិទ្ធិ")]),
    s("mong", "mongolian", &[(0x1800, 0x18AF)], &[("mvf", "ᠮᠣᠩᠭᠣᠯ ᠪᠢᠴᠢᠭ")]),
    s("hang", "hangul", &[(0x1100, 0x11FF), (0x3130, 0x318F), (0xAC00, 0xD7AF)], &[("ko", "모든 인간은 태어날 때부터 자유로우며 그 존엄과 권리에 있어 동등하다")]),
    s("kana", "kana", &[(0x3040, 0x30FF)], &[("ja", "いろはにほへと ちりぬるを わかよたれそ つねならむ カタカナ 東京")]),
    s("hani", "han", &[(0x3400, 0x4DBF), (0x4E00, 0x9FFF)], &[("zh", "人人生而自由 在尊严和权利上一律平等"), ("zh-hant", "人人生而自由 在尊嚴和權利上一律平等")]),
    s("mand", "mandaic", &[(0x840, 0x85F)], &[("mid", "")]),
    s("adlm", "adlam", &[(0x1E900, 0x1E95F)], &[("ff-adlm", "")]),
];

/// ISO 15924 code of the script of a character, where it belongs to one.
pub(crate) fn script_of(cp: u32) -> Option<&'static str> {
    SCRIPTS.iter().find(|s| s.ranges.iter().any(|r| (r.0..=r.1).contains(&cp))).map(|s| s.code)
}

/// The code of a script given by name.
pub(crate) fn code_of(name: &str) -> Option<&'static str> {
    SCRIPTS.iter().find(|s| s.name == name).map(|s| s.code)
}

/// The code of a script, by its name or code.
pub(crate) fn script(name: &str) -> Option<&'static str> {
    SCRIPTS.iter().find(|s| s.name == name || s.code == name).map(|s| s.code)
}

pub(crate) fn script_names() -> Vec<&'static str> {
    SCRIPTS.iter().map(|s| s.name).collect()
}

/// Text for a proof without any, and a note on what could not be shown.
///
/// With `lang=` or `script=` it is the sample of that language or script, otherwise one for
/// every script the font has. Words the font cannot write are left out; when none is left, the
/// characters the font does have in that script are shown.
pub fn pick(project: &FontProject, opt: &ShapeOptions) -> Result<(String, String), String> {
    let has: BTreeSet<u32> = project.glyphs.values().flat_map(|g| g.all_unicodes()).collect();
    let wanted = opt.script.as_deref().map(str::to_lowercase);
    let script = match &wanted {
        Some(w) => {
            let w = w.trim();
            let alias = match w { "nko" => "nkoo", "lao" => "laoo", "jpan" => "kana", "kore" => "hang", "hans" | "hant" => "hani", o => o };
            let found = SCRIPTS.iter().find(|s| s.name == alias || s.code == alias);
            Some(found.ok_or_else(|| format!("no sample text for script `{}`; there is: {}", w, SCRIPTS.iter().map(|s| s.name).collect::<Vec<_>>().join(" ")))?)
        }
        None => None,
    };
    if let Some(l) = opt.language.as_deref().map(str::to_lowercase) {
        let of = |tag: &str| SCRIPTS.iter().filter(|s| script.is_none_or(|w| w.code == s.code)).find_map(|s| s.texts.iter().find(|t| t.0 == tag).map(|t| (s, t.1)));
        // `ar-EG` is Arabic, too.
        match (of(&l).or_else(|| of(l.split('-').next().unwrap_or(""))), script) {
            (Some((s, text)), _) => return written(s, text, &has),
            (None, None) => {
                let all: Vec<&str> = SCRIPTS.iter().flat_map(|s| s.texts).map(|t| t.0).collect();
                return Err(format!("no sample text for language `{}`: type a text, name a script, or use one of {}", l, all.join(" ")));
            }
            _ => {}
        }
    }
    if let Some(s) = script {
        return written(s, s.texts[0].1, &has);
    }
    let count = |s: &Script| s.ranges.iter().map(|r| has.range(r.0..=r.1).count()).sum::<usize>();
    let all: Vec<(String, String)> = SCRIPTS.iter().filter(|s| count(s) >= 8).filter_map(|s| written(s, s.texts[0].1, &has).ok()).collect();
    if all.is_empty() {
        return Err("the font has too few characters for a sample: type a text".into());
    }
    let notes: Vec<String> = all.iter().filter(|a| !a.1.is_empty()).map(|a| a.1.clone()).collect();
    Ok((all.into_iter().map(|a| a.0).collect::<Vec<_>>().join("\n"), notes.join("; ")))
}

fn written(s: &Script, text: &str, has: &BTreeSet<u32>) -> Result<(String, String), String> {
    let hidden = |c: char| matches!(c, '\u{200C}' | '\u{200D}');
    let lacks = |w: &str| w.chars().any(|c| !hidden(c) && !has.contains(&(c as u32)));
    let (out, kept): (Vec<&str>, Vec<&str>) = text.split_whitespace().partition(|w| lacks(w));
    if !kept.is_empty() {
        let missing: BTreeSet<char> = out.iter().flat_map(|w| w.chars()).filter(|c| !hidden(*c) && !has.contains(&(*c as u32))).collect();
        let note = if out.is_empty() { String::new() } else { format!("{} words of the {} sample left out, the font lacks {}", out.len(), s.name, missing.iter().take(12).map(|c| c.to_string()).collect::<Vec<_>>().join(" ")) };
        return Ok((kept.join(" "), note));
    }
    let own: Vec<char> = s.ranges.iter().flat_map(|r| has.range(r.0..=r.1)).filter_map(|c| char::from_u32(*c)).filter(|c| c.is_alphabetic()).take(48).collect();
    if own.is_empty() {
        return Err(format!("the font has no {} letters", s.name));
    }
    let words: Vec<String> = own.chunks(8).map(|c| c.iter().collect()).collect();
    let note = if text.is_empty() { format!("no sample text for {}, so its characters are shown", s.name) } else { format!("the font cannot write a word of the {} sample, so its own characters are shown", s.name) };
    Ok((words.join(" "), note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Glyph;

    fn font(chars: &str) -> FontProject {
        let mut p = FontProject::new("S");
        for c in chars.chars() {
            let n = format!("u{:05X}", c as u32);
            p.glyphs.insert(n.clone(), Glyph::new(n, Some(c as u32)));
        }
        p
    }

    fn of(p: &FontProject, options: &str) -> Result<(String, String), String> {
        pick(p, &ShapeOptions::parse(options).unwrap())
    }

    #[test]
    fn the_language_or_script_picks_the_text() {
        let p = font("abcdefghijklmnopqrstuvwxyzTدجنصحكيملهسرقاطعوذشأن");
        assert_eq!(of(&p, "lang=en").unwrap(), ("The quick brown fox jumps over the lazy dog".into(), String::new()));
        assert!(of(&p, "lang=ar-EG").unwrap().0.starts_with("نص حكيم"));
        let (text, note) = of(&p, "script=arabic").unwrap();
        assert!(text.starts_with("نص حكيم") && note.contains("left out"), "{} {}", text, note);
        // A language without a text of its own still gets the one of the script.
        assert_eq!(of(&p, "script=Arab lang=ug").unwrap().0, text);
    }

    #[test]
    fn fonts_without_the_words_show_their_own_letters() {
        let p = font("жzyx");
        assert_eq!(of(&p, "script=cyrl").unwrap().0, "ж");
        assert!(of(&p, "script=greek").unwrap_err().contains("no greek letters"));
        assert!(of(&p, "script=klingon").unwrap_err().contains("arabic"));
        assert!(of(&p, "lang=qq").unwrap_err().contains("no sample text"));
        assert!(of(&p, "").is_err());
        assert_eq!(of(&font("abcdefghijklmnopqrstuvwxyz"), "").unwrap().0, "quick brown fox jumps over the lazy dog");
    }
}
