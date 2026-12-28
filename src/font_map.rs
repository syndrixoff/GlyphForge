//! **GlyphForge Font Map** — Smart Filters, live search, and pagination for large fonts (976+ glyphs).

use crate::geometry::{audit_glyph_layer, AuditSeverity};
use crate::model::{FontProject, Glyph};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontMapFilter {
    All,
    Latin,
    Tamil,
    Marks,
    Ligatures,
    Issues,
}

impl FontMapFilter {
    pub const ALL: [FontMapFilter; 6] = [
        FontMapFilter::All,
        FontMapFilter::Latin,
        FontMapFilter::Tamil,
        FontMapFilter::Marks,
        FontMapFilter::Ligatures,
        FontMapFilter::Issues,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Latin => "Latin",
            Self::Tamil => "Tamil",
            Self::Marks => "Marks",
            Self::Ligatures => "Ligatures",
            Self::Issues => "Issues",
        }
    }
}

/// Classify whether a glyph belongs to a given Smart Filter.
pub fn matches_filter(g: &Glyph, master: &str, filter: FontMapFilter) -> bool {
    let lower = g.name.to_ascii_lowercase();
    let uni = g.unicode;
    match filter {
        FontMapFilter::All => true,
        FontMapFilter::Latin => {
            if let Some(cp) = uni {
                (0x0021..=0x024F).contains(&cp)
            } else {
                g.name.len() == 1 && g.name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            }
        }
        FontMapFilter::Tamil => {
            if let Some(cp) = uni {
                (0x0B80..=0x0BFF).contains(&cp)
            } else {
                lower.starts_with("uni0b") || lower == "kssa" || lower.starts_with("shr")
            }
        }
        FontMapFilter::Marks => {
            if let Some(cp) = uni {
                (0x0300..=0x036F).contains(&cp)
                    || cp == 0x0B82
                    || (0x0BBE..=0x0BCD).contains(&cp)
                    || cp == 0x0BD7
            } else {
                lower.contains("comb") || lower.contains("virama") || lower.ends_with(".mark")
            }
        }
        FontMapFilter::Ligatures => {
            (lower.contains('_') && !lower.starts_with("digit_"))
                || lower == "fi"
                || lower == "fl"
                || lower == "kssa"
        }
        FontMapFilter::Issues => {
            let Some(layer) = g.layers.get(master).or_else(|| g.layers.values().next()) else {
                return true;
            };
            if crate::filters::is_blank(g, layer) {
                return true;
            }
            let audit = audit_glyph_layer(layer);
            audit
                .iter()
                .any(|item| matches!(item.severity, AuditSeverity::Warning | AuditSeverity::Error))
        }
    }
}

/// Filter and sort glyph names for the Font Map grid (Unicode order first, then unencoded alphabetically).
pub fn query_font_map(
    project: &FontProject,
    master: &str,
    filter: FontMapFilter,
    search: &str,
) -> Vec<String> {
    let q = crate::filters::Query::typed(project, search);
    let mut matched: Vec<(&String, Option<u32>)> = project
        .glyphs
        .iter()
        .filter(|(_, g)| matches_filter(g, master, filter) && q.holds(project, g, master))
        .map(|(name, g)| (name, g.unicode))
        .collect();

    matched.sort_by(|a, b| match (a.1, b.1) {
        (Some(ua), Some(ub)) => ua.cmp(&ub).then_with(|| a.0.cmp(b.0)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.0.cmp(b.0),
    });

    matched.into_iter().map(|(n, _)| n.clone()).collect()
}

/// Compute Smart Filter counts across the entire project in one pass.
pub fn filter_counts(project: &FontProject, master: &str) -> [(FontMapFilter, usize); 6] {
    let mut counts = [
        (FontMapFilter::All, 0usize),
        (FontMapFilter::Latin, 0),
        (FontMapFilter::Tamil, 0),
        (FontMapFilter::Marks, 0),
        (FontMapFilter::Ligatures, 0),
        (FontMapFilter::Issues, 0),
    ];
    for g in project.glyphs.values() {
        for (f, c) in &mut counts {
            if matches_filter(g, master, *f) {
                *c += 1;
            }
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_found_by_colour() {
        let mut p = crate::opentype::seed_demo_project();
        crate::actions::run(&mut p, "label", "red", &["A".into()]).unwrap();
        crate::actions::run(&mut p, "label", "blue", &["O".into()]).unwrap();
        let find = |p: &FontProject, q: &str| query_font_map(p, "Regular", FontMapFilter::All, q);
        assert_eq!(find(&p, "label:red"), ["A"]);
        assert_eq!(find(&p, "label:").len(), 2);
        crate::actions::run(&mut p, "label", "none", &["A".into()]).unwrap();
        assert!(find(&p, "label:red").is_empty());
        assert!(crate::actions::run(&mut p, "label", "pinkish", &["A".into()]).is_err());
    }
}
