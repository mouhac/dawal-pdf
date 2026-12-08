//! Moteur de correspondance partagé par la recherche et le remplacement.
//!
//! Le texte est d'abord « normalisé » (casse, accents, espaces multiples, apostrophes
//! typographiques…) tout en gardant, pour chaque caractère normalisé, l'indice du
//! caractère d'origine. Une correspondance trouvée dans le texte normalisé peut donc
//! toujours être ramenée à une plage exacte du texte réel.

use regex::{Regex, RegexBuilder};
use unicode_normalization::UnicodeNormalization;

use crate::error::{DawalError, Result};

/// Options de recherche, identiques à celles d'Acrobat Pro (et un peu plus).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Respecter majuscules / minuscules (« Dakar » ≠ « dakar »).
    pub case_sensitive: bool,
    /// Mots entiers uniquement (« art » ne trouve pas « partie »).
    pub whole_word: bool,
    /// Distinguer les accents (« ecole » ≠ « école »). Désactivé par défaut : la
    /// recherche ignore les accents, ce qui est le comportement attendu en français.
    pub match_accents: bool,
    /// Interpréter la requête comme une expression régulière.
    pub regex: bool,
    /// Au remplacement, reprendre la casse de chaque occurrence (« CISSE » → « DIOP »).
    pub preserve_case: bool,
}

/// Plage de caractères `[start, end)` dans le texte d'origine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharRange {
    pub start: usize,
    pub end: usize,
}

/// Requête compilée, réutilisable sur de nombreux textes (toutes les pages).
pub struct Matcher {
    regex: Regex,
    options: SearchOptions,
}

impl Matcher {
    pub fn new(query: &str, options: &SearchOptions) -> Result<Self> {
        let pattern = if options.regex {
            query.to_string()
        } else {
            let normalized: String = normalize(query, options).into_iter().map(|(c, _)| c).collect();
            let normalized = normalized.trim();
            if normalized.is_empty() {
                return Err(DawalError::InvalidQuery("la recherche est vide".into()));
            }
            regex::escape(normalized)
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(options.regex && !options.case_sensitive)
            .size_limit(1 << 22)
            .build()
            .map_err(|e| DawalError::InvalidQuery(e.to_string()))?;
        Ok(Self { regex, options: options.clone() })
    }

    pub fn options(&self) -> &SearchOptions {
        &self.options
    }

    /// Toutes les occurrences dans `text`, en indices de caractères du texte d'origine.
    pub fn find_all(&self, text: &str) -> Vec<CharRange> {
        let norm = normalize(text, &self.options);
        if norm.is_empty() {
            return Vec::new();
        }
        let haystack: String = norm.iter().map(|(c, _)| *c).collect();
        // Index octet -> index dans `norm`.
        let mut byte_to_idx = vec![0usize; haystack.len() + 1];
        for (idx, (b, c)) in haystack.char_indices().enumerate() {
            for slot in byte_to_idx.iter_mut().skip(b).take(c.len_utf8()) {
                *slot = idx;
            }
        }
        byte_to_idx[haystack.len()] = norm.len();

        let orig: Vec<char> = text.chars().collect();
        let mut out = Vec::new();
        for m in self.regex.find_iter(&haystack) {
            if m.start() == m.end() {
                continue;
            }
            let (ns, ne) = (byte_to_idx[m.start()], byte_to_idx[m.end()]);
            let start = norm[ns].1;
            let end = norm[ne - 1].1 + 1;
            if self.options.whole_word && !is_whole_word(&orig, start, end) {
                continue;
            }
            out.push(CharRange { start, end });
        }
        out
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_whole_word(chars: &[char], start: usize, end: usize) -> bool {
    let before = start == 0 || !is_word_char(chars[start - 1]) || !is_word_char(chars[start]);
    let after = end >= chars.len() || !is_word_char(chars[end]) || !is_word_char(chars[end - 1]);
    before && after
}

/// Normalise `text` et renvoie chaque caractère obtenu avec l'indice du caractère source.
fn normalize(text: &str, options: &SearchOptions) -> Vec<(char, usize)> {
    let mut out: Vec<(char, usize)> = Vec::with_capacity(text.len());
    let mut last_space = false;
    for (i, c) in text.chars().enumerate() {
        let c = fold_punctuation(c);
        if c.is_whitespace() {
            if !last_space {
                out.push((' ', i));
                last_space = true;
            }
            continue;
        }
        last_space = false;
        // Ligatures (ﬁ, ﬂ…) et formes de compatibilité : NFKD les éclate.
        for d in std::iter::once(c).nfkd() {
            if !options.match_accents && is_combining(d) {
                continue;
            }
            if options.case_sensitive {
                out.push((d, i));
            } else {
                for l in d.to_lowercase() {
                    out.push((l, i));
                }
            }
        }
    }
    out
}

fn is_combining(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Rend équivalents les signes typographiques souvent produits par Word.
fn fold_punctuation(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{02BC}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{00AB}' | '\u{00BB}' => '"',
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
        '\u{00A0}' | '\u{202F}' | '\u{2009}' => ' ',
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, q: &str, o: SearchOptions) -> Vec<(usize, usize)> {
        Matcher::new(q, &o).unwrap().find_all(text).into_iter().map(|r| (r.start, r.end)).collect()
    }

    #[test]
    fn insensible_casse_et_accents() {
        let t = "L'École de Dakar, l'ecole DAKAR.";
        assert_eq!(find(t, "ecole", SearchOptions::default()), vec![(2, 7), (20, 25)]);
        assert_eq!(find(t, "dakar", SearchOptions::default()).len(), 2);
        let strict = SearchOptions { case_sensitive: true, match_accents: true, ..Default::default() };
        assert_eq!(find(t, "École", strict), vec![(2, 7)]);
    }

    #[test]
    fn mots_entiers() {
        let o = SearchOptions { whole_word: true, ..Default::default() };
        assert_eq!(find("art partie art.", "art", o).len(), 2);
        assert_eq!(find("art partie art.", "art", SearchOptions::default()).len(), 3);
    }

    #[test]
    fn espaces_ligatures_apostrophes() {
        assert_eq!(find("Mouhamed   Cisse", "mouhamed cisse", SearchOptions::default()), vec![(0, 16)]);
        assert_eq!(find("la ﬁnance", "finance", SearchOptions::default()), vec![(3, 9)]);
        assert_eq!(find("aujourd’hui", "aujourd'hui", SearchOptions::default()).len(), 1);
    }

    #[test]
    fn regex() {
        let o = SearchOptions { regex: true, ..Default::default() };
        assert_eq!(find("Tel 77 123 45 67 ou 78 000 11 22", r"7\d( \d+){3}", o).len(), 2);
        assert!(Matcher::new("(", &SearchOptions { regex: true, ..Default::default() }).is_err());
    }
}
