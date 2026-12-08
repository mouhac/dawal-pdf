//! « Rendre le texte modifiable » sur une page scannée, à la manière d'Acrobat :
//! chaque mot reconnu par l'OCR est recouvert d'un rectangle de la couleur du fond, puis
//! réécrit en **vrai texte** (police intégrée, couleur de l'encre, taille et largeur
//! d'origine). La page devient éditable avec l'outil « Modifier le texte ».
//!
//! Garde-fou : les **pièces d'identité** (carte d'identité, passeport, permis, titre de
//! séjour, bande MRZ…) ne sont jamais réécrites. Seule la couche invisible (recherche,
//! copie) leur est ajoutée.
//!
//! Les mots que la police ne sait pas écrire (écriture arabe, qui demande une mise en forme
//! contextuelle) restent dans la couche invisible, sans toucher à leur image.

use hayro::kurbo::{Affine, Point};
use unicode_normalization::UnicodeNormalization;

use crate::fonts::{EmbedPlan, FontRequest, find_system_font};
use crate::ocr::{OcrWord, PagePixels};
use crate::text::TextRect;

/// Nom de la police réelle (visible) dans les ressources des pages.
pub(crate) const EDIT_FONT_RESOURCE: &str = "DawalScan";

/// Aspect d'un mot sur le scan.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WordStyle {
    /// Cadre de l'encre (points PDF, page affichée, origine en haut à gauche).
    pub ink: TextRect,
    /// Couleur du fond et de l'encre (0 à 1).
    pub bg: [f32; 3],
    pub fg: [f32; 3],
}

/// Analyse les pixels autour de chaque mot : cadre de l'encre, couleur du fond (bord du
/// cadre), couleur de l'encre (pixels les plus sombres). `words` en pixels.
pub(crate) fn word_styles(px: &PagePixels, words: &[OcrWord]) -> Vec<Option<WordStyle>> {
    let (w, h) = (px.width as i64, px.height as i64);
    let get = |x: i64, y: i64| -> [u8; 3] {
        let i = ((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) * 4) as usize;
        [px.rgba[i], px.rgba[i + 1], px.rgba[i + 2]]
    };
    let lum = |p: [u8; 3]| (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
    words
        .iter()
        .map(|word| {
            let r = word.rect;
            let (x0, y0) = (r.x.floor() as i64, r.y.floor() as i64);
            let (x1, y1) = ((r.x + r.width).ceil() as i64, (r.y + r.height).ceil() as i64);
            if x1 - x0 < 2 || y1 - y0 < 2 {
                return None;
            }
            // Fond : médiane du pourtour (un pixel plus large que le cadre).
            let mut border = Vec::new();
            for x in (x0 - 1)..=(x1 + 1) {
                border.push(get(x, y0 - 1));
                border.push(get(x, y1 + 1));
            }
            for y in y0..=y1 {
                border.push(get(x0 - 1, y));
                border.push(get(x1 + 1, y));
            }
            border.sort_by_key(|p| lum(*p));
            let bg = border[border.len() / 2];
            let bg_l = lum(bg) as i64;
            // Encre : pixels nettement plus sombres que le fond.
            let mut inside = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    inside.push(get(x, y));
                }
            }
            inside.sort_by_key(|p| lum(*p));
            let darkest = lum(inside[inside.len() / 20]) as i64;
            if bg_l - darkest < 40 {
                return None; // Pas de contraste : texte clair sur fond sombre, ou vide.
            }
            let thresh = (bg_l + darkest) / 2;
            let dark = |x: i64, y: i64| (lum(get(x, y)) as i64) < thresh;
            // Bande de la ligne : le cadre OCR déborde sur les lignes voisines. On part de la
            // rangée la plus encrée près du centre et on s'étend tant qu'il y a de l'encre,
            // en tolérant de petits vides (accents au-dessus des lettres).
            let rows: Vec<usize> = (y0..y1).map(|y| (x0..x1).filter(|&x| dark(x, y)).count()).collect();
            let n = rows.len();
            let (c0, c1) = (n / 4, (3 * n / 4).max(n / 4 + 1).min(n));
            let Some(peak) = (c0..c1).max_by_key(|&i| rows[i]).filter(|&i| rows[i] > 0) else {
                return None;
            };
            let mut core = (peak, peak);
            while core.0 > 0 && rows[core.0 - 1] > 0 {
                core.0 -= 1;
            }
            while core.1 + 1 < n && rows[core.1 + 1] > 0 {
                core.1 += 1;
            }
            let max_gap = ((core.1 - core.0 + 1) as f32 * 0.2).ceil().max(2.0) as usize;
            let extend = |mut edge: usize, up: bool| {
                loop {
                    let mut gap = 0;
                    let mut next = None;
                    let mut i = edge;
                    while gap <= max_gap {
                        if (up && i == 0) || (!up && i + 1 >= n) {
                            break;
                        }
                        i = if up { i - 1 } else { i + 1 };
                        if rows[i] > 0 {
                            next = Some(i);
                            break;
                        }
                        gap += 1;
                    }
                    match next {
                        Some(i) => {
                            edge = i;
                            while (up && edge > 0 && rows[edge - 1] > 0) || (!up && edge + 1 < n && rows[edge + 1] > 0) {
                                edge = if up { edge - 1 } else { edge + 1 };
                            }
                            // Pas plus d'un tiers de hauteur en plus de chaque côté.
                            if (core.0 as i64 - edge as i64).abs().max(edge as i64 - core.1 as i64) as f32
                                > 0.45 * (core.1 - core.0 + 1) as f32
                            {
                                return if up { core.0 } else { core.1 };
                            }
                        }
                        None => return edge,
                    }
                }
            };
            let top = extend(core.0, true);
            let bottom = extend(core.1, false);
            let (by0, by1) = (y0 + top as i64, y0 + bottom as i64 + 1);
            let (mut ix0, mut iy0, mut ix1, mut iy1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
            let mut ink = Vec::new();
            for y in by0..by1 {
                for x in x0..x1 {
                    let p = get(x, y);
                    if (lum(p) as i64) < thresh {
                        ix0 = ix0.min(x);
                        iy0 = iy0.min(y);
                        ix1 = ix1.max(x + 1);
                        iy1 = iy1.max(y + 1);
                        ink.push(p);
                    }
                }
            }
            if ink.len() < 4 {
                return None;
            }
            ink.sort_by_key(|p| lum(*p));
            let fg = ink[ink.len() / 4];
            let k = px.scale;
            let c = |p: [u8; 3]| p.map(|v| v as f32 / 255.0);
            Some(WordStyle {
                ink: TextRect {
                    x: ix0 as f32 / k,
                    y: iy0 as f32 / k,
                    width: (ix1 - ix0) as f32 / k,
                    height: (iy1 - iy0) as f32 / k,
                },
                bg: c(bg),
                fg: c(fg),
            })
        })
        .collect()
}

/// Le texte reconnu ressemble-t-il à une pièce d'identité ?
pub(crate) fn looks_like_identity_document(text: &str) -> bool {
    // Bande MRZ (passeport, carte d'identité biométrique, titre de séjour).
    if text.lines().any(|l| {
        let l: String = l.chars().filter(|c| !c.is_whitespace()).collect();
        l.contains("<<<") && l.chars().filter(|&c| c == '<').count() >= 5
    }) {
        return true;
    }
    let norm: String = text
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect::<String>()
        .to_lowercase()
        .replace(['\u{2019}', '`'], "'");
    let norm = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    const KEYS: [&str; 16] = [
        "carte nationale d'identite",
        "carte d'identite",
        "carte nationale d identite",
        "national identity card",
        "identity card",
        "passeport",
        "passport",
        "permis de conduire",
        "driving licence",
        "driver's license",
        "titre de sejour",
        "residence permit",
        "carte d'electeur",
        "carte consulaire",
        "بطاقة التعريف",
        "جواز السفر",
    ];
    let titled = KEYS.iter().any(|k| norm.contains(k)) || (norm.contains("cedeao") && norm.contains("identite"));
    // Un titre seul ne suffit pas (une facture d'agence de voyage parle de « passeport ») :
    // il faut aussi des champs d'état civil.
    const FIELDS: [&str; 12] = [
        "nom", "prenom", "ne le", "nee le", "date de naissance", "lieu de naissance", "sexe", "nationalite",
        "surname", "given name", "date of birth", "date d'expiration",
    ];
    let fields = FIELDS.iter().filter(|f| norm.contains(*f)).count();
    titled && fields >= 2
}

/// Proportions de la police par rapport à sa taille (approximation latine).
const ASCENT: f32 = 0.72;
const X_HEIGHT: f32 = 0.52;
const DESCENT: f32 = 0.21;

fn has_descender(text: &str) -> bool {
    text.chars().any(|c| "gjpqyQ,;()[]{}|ç".contains(c))
}

fn has_ascender(text: &str) -> bool {
    text.nfd().any(|c| c.is_uppercase() || c.is_ascii_digit() || "bdfhiklt'\"!?/\\#%&@".contains(c) || ('\u{0300}'..='\u{036f}').contains(&c))
}

/// Taille de police estimée d'après la hauteur de l'encre et les lettres du mot.
fn estimate_size(text: &str, ink_h: f32) -> f32 {
    let top = if has_ascender(text) { ASCENT } else { X_HEIGHT };
    let bottom = if has_descender(text) { DESCENT } else { 0.0 };
    ink_h / (top + bottom)
}

/// Résultat pour une page : contenu à ajouter et mots restés en couche invisible.
pub(crate) struct EditableLayer {
    pub content: Vec<u8>,
    /// Indices des mots non réécrits (police sans ces caractères, pas d'analyse possible).
    pub leftovers: Vec<usize>,
    pub uses_font: bool,
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn hex(codes: &[u8]) -> String {
    let mut s = String::with_capacity(codes.len() * 2 + 2);
    s.push('<');
    for b in codes {
        s.push_str(&format!("{b:02X}"));
    }
    s.push('>');
    s
}

/// Police réelle utilisée pour réécrire les scans : une linéale courante (Arial, ou Arimo,
/// compatible et livrée avec Dawal).
pub(crate) fn scan_font_plan() -> Option<EmbedPlan> {
    let font = ["ArialMT", "Arimo", "LiberationSans", "DejaVuSans"]
        .iter()
        .find_map(|name| FontRequest::from_name(name).and_then(|r| find_system_font(&r)))?;
    Some(EmbedPlan::new(font, EDIT_FONT_RESOURCE.as_bytes().to_vec()))
}

/// Construit le contenu « texte modifiable » d'une page. `words` et `styles` en points
/// (page affichée) ; `to_user` passe de la page affichée à l'espace utilisateur PDF.
pub(crate) fn editable_layer(words: &[OcrWord], styles: &[Option<WordStyle>], to_user: Affine, plan: &mut EmbedPlan) -> EditableLayer {
    // Taille commune par ligne : médiane des estimations de ses mots.
    let mut sizes: std::collections::HashMap<usize, Vec<f32>> = Default::default();
    for (w, s) in words.iter().zip(styles) {
        if let Some(s) = s
            && !crate::paddle::has_arabic(&w.text)
        {
            sizes.entry(w.line).or_default().push(estimate_size(&w.text, s.ink.height));
        }
    }
    let line_size = |line: usize| -> Option<f32> {
        let mut v = sizes.get(&line)?.clone();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied()
    };

    let mut covers = String::new();
    let mut texts = String::new();
    let mut leftovers = Vec::new();
    // Zone de fond à recouvrir par ligne (union des mots réécrits) : pas de reste de lettre
    // entre deux mots.
    let mut line_cover: std::collections::BTreeMap<usize, (TextRect, [f32; 3], f32)> = Default::default();
    let mut word_covers: Vec<(usize, TextRect, [f32; 3])> = Vec::new();
    let user_rect = |r: &TextRect| {
        let a = to_user * Point::new(r.x as f64, r.y as f64);
        let b = to_user * Point::new((r.x + r.width) as f64, (r.y + r.height) as f64);
        (a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
    };
    for (i, (w, s)) in words.iter().zip(styles).enumerate() {
        let (Some(s), Some(size)) = (s, line_size(w.line)) else {
            leftovers.push(i);
            continue;
        };
        if crate::paddle::has_arabic(&w.text) {
            leftovers.push(i);
            continue;
        }
        let Some(enc) = plan.encode(&w.text) else {
            leftovers.push(i);
            continue;
        };
        let natural = enc.widths.iter().sum::<f32>() / 1000.0 * size;
        if natural <= 0.0 {
            leftovers.push(i);
            continue;
        }
        let tz = (100.0 * s.ink.width / natural).clamp(50.0, 200.0);
        let baseline = s.ink.y + s.ink.height - if has_descender(&w.text) { DESCENT * size } else { 0.0 };
        // Rectangle de fond : l'encre plus une petite marge (anticrénelage du scan).
        let m = (0.08 * size).max(0.6);
        let cover = TextRect { x: s.ink.x - m, y: s.ink.y - m, width: s.ink.width + 2.0 * m, height: s.ink.height + 2.0 * m };
        word_covers.push((w.line, cover, s.bg));
        line_cover
            .entry(w.line)
            .and_modify(|(r, _, _)| {
                let (x0, y0) = (r.x.min(cover.x), r.y.min(cover.y));
                let x1 = (r.x + r.width).max(cover.x + cover.width);
                let y1 = (r.y + r.height).max(cover.y + cover.height);
                *r = TextRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
            })
            .or_insert((cover, s.bg, size));
        let display = Affine::new([1.0, 0.0, 0.0, -1.0, s.ink.x as f64, baseline as f64]);
        let m = (to_user * display).as_coeffs();
        texts.push_str(&format!(
            "{} {} {} rg\n/{EDIT_FONT_RESOURCE} {} Tf\n{} Tz\n{} {} {} {} {} {} Tm\n{} Tj\n",
            fmt(s.fg[0] as f64),
            fmt(s.fg[1] as f64),
            fmt(s.fg[2] as f64),
            fmt(size as f64),
            fmt(tz as f64),
            fmt(m[0]),
            fmt(m[1]),
            fmt(m[2]),
            fmt(m[3]),
            fmt(m[4]),
            fmt(m[5]),
            hex(&enc.codes)
        ));
        // Espace réelle jusqu'au mot suivant de la ligne : l'extraction et « Modifier le
        // texte » retrouvent les mots séparés.
        if let Some((next, Some(ns))) = words.get(i + 1).zip(styles.get(i + 1)).filter(|(n, _)| n.line == w.line)
            && !crate::paddle::has_arabic(&next.text)
            && let Some(space) = plan.encode(" ")
        {
            let gap = (ns.ink.x - (s.ink.x + s.ink.width)).max(0.01 * size);
            let natural = space.widths[0] / 1000.0 * size;
            if natural > 0.0 {
                texts.push_str(&format!("{} Tz\n{} Tj\n", fmt((100.0 * gap / natural).clamp(1.0, 1000.0) as f64), hex(&space.codes)));
            }
        }
    }
    // Une ligne qui garde des mots non réécrits (arabe…) : on ne recouvre que les mots
    // réécrits, un par un.
    let mixed: std::collections::HashSet<usize> = leftovers.iter().map(|&i| words[i].line).collect();
    let mut rects: Vec<(TextRect, [f32; 3])> =
        line_cover.iter().filter(|(l, _)| !mixed.contains(l)).map(|(_, (r, bg, _))| (*r, *bg)).collect();
    rects.extend(word_covers.iter().filter(|(l, _, _)| mixed.contains(l)).map(|(_, r, bg)| (*r, *bg)));
    for (r, bg) in &rects {
        let (x, y, cw, ch) = user_rect(r);
        covers.push_str(&format!(
            "{} {} {} rg\n{} {} {} {} re f\n",
            fmt(bg[0] as f64),
            fmt(bg[1] as f64),
            fmt(bg[2] as f64),
            fmt(x),
            fmt(y),
            fmt(cw),
            fmt(ch)
        ));
    }
    let uses_font = !texts.is_empty();
    let mut content = String::new();
    if uses_font {
        content.push_str("Q\nq\n");
        content.push_str(&covers);
        content.push_str("BT\n0 Tr\n");
        content.push_str(&texts);
        content.push_str("ET\nQ\n");
    }
    EditableLayer { content: content.into_bytes(), leftovers, uses_font }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_d_identite_reconnues() {
        assert!(looks_like_identity_document("RÉPUBLIQUE DU SÉNÉGAL\nCARTE D'IDENTITÉ CEDEAO\nNom : DIOP\nPrénom : Awa"));
        assert!(looks_like_identity_document("PASSEPORT / PASSPORT\nType P\nSurname DIOP\nDate of birth 01 JAN 90"));
        assert!(!looks_like_identity_document("Agence 2G Travel : billet Dakar-Paris, passeport valide exigé. Total 450 000 FCFA"));
        assert!(looks_like_identity_document("P<SENDIOP<<AMADOU<<<<<<<<<<<<<<<<<<<<<<<<<<<"));
        assert!(looks_like_identity_document("Permis de conduire\nNom DIOP Prénom Awa"));
        assert!(!looks_like_identity_document("Facture n° 12 — Dakar\nMontant : 25 000 FCFA"));
        assert!(!looks_like_identity_document("Contrat de prestation de services"));
    }

    #[test]
    fn taille_estimee() {
        // « Dakar » : majuscule + pas de jambage → hauteur d'encre = 0,72 em.
        assert!((estimate_size("Dakar", 7.2) - 10.0).abs() < 0.01);
        // « page » : ni hampe ni majuscule, mais un jambage.
        assert!((estimate_size("page", 7.3) - 10.0).abs() < 0.01);
    }
}
