//! « Rendre le texte modifiable » sur une page scannée, à la manière d'Acrobat Pro :
//! chaque phrase reconnue par l'OCR est recouverte d'un rectangle ajusté de la couleur du
//! fond (sans jamais traverser les bordures de tableau ni écraser les icônes/logos), puis
//! réécrite en **vrai texte** (police régulière ou grasse intégrée, couleur de l'encre,
//! y compris texte blanc sur bandeau sombre, taille et largeur d'origine).
//!
//! Garde-fou : les **pièces d'identité** (carte d'identité, passeport, permis, titre de
//! séjour, bande MRZ…) ne sont jamais réécrites. Seule la couche invisible (recherche,
//! copie) leur est ajoutée.
//!
//! Les mots que la police ne sait pas écrire (écriture arabe) restent dans la couche
//! invisible, sans toucher à leur image. Les faux positifs graphiques (hexagones, icônes
//! pleines) sont ignorés proprement.

use hayro::kurbo::{Affine, Point};
use unicode_normalization::UnicodeNormalization;

use crate::fonts::{EmbedPlan, FontRequest, find_system_font};
use crate::ocr::{OcrWord, PagePixels};
use crate::text::TextRect;

/// Noms des polices réelles (visibles) dans les ressources des pages.
pub(crate) const EDIT_FONT_RESOURCE: &str = "DawalScan";
pub(crate) const EDIT_FONT_BOLD_RESOURCE: &str = "DawalScanB";

/// Aspect d'un mot sur le scan.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WordStyle {
    /// Cadre de l'encre (points PDF, page affichée, origine en haut à gauche).
    pub ink: TextRect,
    /// Couleur du fond et de l'encre (0 à 1).
    pub bg: [f32; 3],
    pub fg: [f32; 3],
    /// Poids gras estimé d'après l'épaisseur des traits du mot.
    pub bold: bool,
    /// Vrai pour du texte clair sur fond sombre (ex. en-tête noir, bandeau TOTAL TTC).
    pub inverted: bool,
}

/// Résultat de l'analyse visuelle d'un mot OCR.
#[derive(Debug, Clone, Copy)]
pub(crate) enum WordAnalysis {
    /// Vrai texte analysé : prêt à être réécrit proprement en texte éditable.
    Editable(WordStyle),
    /// Texte réel non réécrit (ex. arabe ou contraste insuffisant) → couche invisible.
    FallbackInvisible,
    /// Faux positif graphique (hexagone, icône pleine, puce décorative) → ignorer totalement.
    GraphicNoise,
}

#[inline]
fn lum_u8(p: [u8; 3]) -> i64 {
    (p[0] as i64 * 299 + p[1] as i64 * 587 + p[2] as i64 * 114) / 1000
}

#[inline]
fn chroma_u8(p: [u8; 3]) -> i64 {
    let hi = p[0].max(p[1]).max(p[2]) as i64;
    let lo = p[0].min(p[1]).min(p[2]) as i64;
    hi - lo
}

#[inline]
fn color_dist_u8(a: [u8; 3], b: [u8; 3]) -> i64 {
    (a[0] as i64 - b[0] as i64)
        .abs()
        .max((a[1] as i64 - b[1] as i64).abs())
        .max((a[2] as i64 - b[2] as i64).abs())
}

/// Classe un pixel saturé dans l'un des 6 secteurs de teinte (rouge, jaune, vert, cyan, bleu, magenta).
fn hue_bucket(p: [u8; 3]) -> Option<usize> {
    let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d < 55.0 {
        return None;
    }
    let mut h = if (max - r).abs() < 1e-3 {
        60.0 * (((g - b) / d) % 6.0)
    } else if (max - g).abs() < 1e-3 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    // Décalage de +30° pour centrer les 6 couleurs primaires/secondaires (0°, 60°, …, 300°)
    // au milieu de leur secteur et éviter qu'un texte monochrome rouge/bleu bruité en JPEG
    // ne chevauche deux secteurs voisins.
    Some((((h + 30.0) / 60.0).floor() as usize) % 6)
}

/// Vrai si les pixels d'encre contiennent au moins 2 teintes saturées distinctes
/// (signature typique d'un logo multicolore, ex. « COM » jaune/magenta/bleu ou roue chromatique).
fn is_multicolor_ink(ink: &[[u8; 3]]) -> bool {
    if ink.len() < 20 {
        return false;
    }
    let mut buckets = [0usize; 6];
    for &p in ink {
        if let Some(b) = hue_bucket(p) {
            buckets[b] += 1;
        }
    }
    // Un logo multicolore a au moins 2 teintes bien présentes (>= 2% de l'encre et >= 12 px),
    // ou au moins 3 teintes présentes même en petite proportion (ex. icône CMJN dans une lettre).
    let strong_min = (ink.len() / 50).max(12);
    let strong = buckets.iter().filter(|&&c| c >= strong_min).count();
    let minor = buckets.iter().filter(|&&c| c >= 6).count();
    strong >= 2 || minor >= 3
}

/// Vrai si le fond autour/dans le cadre est trop hétérogène (photo, dégradé, tampon complexe)
/// pour être recouvert proprement par un rectangle de couleur unie.
fn has_non_uniform_background(
    px: &PagePixels,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    bg_pixels: &[[u8; 3]],
    inverted: bool,
    thresh: i64,
) -> bool {
    if bg_pixels.len() < 12 {
        return false;
    }
    let spread = |ch: usize| -> i64 {
        let mut vals: Vec<u8> = bg_pixels.iter().map(|p| p[ch]).collect();
        vals.sort_unstable();
        let lo = vals[vals.len() * 15 / 100] as i64;
        let hi = vals[(vals.len() * 85 / 100).min(vals.len() - 1)] as i64;
        hi - lo
    };
    if spread(0).max(spread(1)).max(spread(2)) > 42 {
        return true;
    }
    // Détection de dégradé doux (gauche vs droite ou haut vs bas) sur fond coloré :
    // un bandeau uni (blanc, noir, gris, bleu plat) a une différence ~0 ; un dégradé dépasse ~18.
    let (w, h) = (px.width as i64, px.height as i64);
    let is_bg = |p: [u8; 3]| -> bool {
        let l = lum_u8(p);
        if inverted { l < thresh } else { l >= thresh }
    };
    let med_region = |rx0: i64, ry0: i64, rx1: i64, ry1: i64| -> Option<[u8; 3]> {
        let mut samples: Vec<[u8; 3]> = Vec::new();
        for y in ry0.clamp(0, h)..ry1.clamp(0, h) {
            for x in rx0.clamp(0, w)..rx1.clamp(0, w) {
                let i = ((y * w + x) * 4) as usize;
                let p = [px.rgba[i], px.rgba[i + 1], px.rgba[i + 2]];
                if is_bg(p) {
                    samples.push(p);
                }
            }
        }
        if samples.len() < 6 {
            return None;
        }
        let mut med = [0u8; 3];
        for ch in 0..3 {
            let mut v: Vec<u8> = samples.iter().map(|p| p[ch]).collect();
            v.sort_unstable();
            med[ch] = v[v.len() / 2];
        }
        Some(med)
    };
    let mid_x = (x0 + x1) / 2;
    let mid_y = (y0 + y1) / 2;
    if let (Some(left), Some(right)) = (med_region(x0, y0, mid_x, y1), med_region(mid_x, y0, x1, y1)) {
        if (chroma_u8(left) > 25 || chroma_u8(right) > 25) && color_dist_u8(left, right) > 16 {
            return true;
        }
    }
    if let (Some(top), Some(bot)) = (med_region(x0, y0, x1, mid_y), med_region(x0, mid_y, x1, y1)) {
        if (chroma_u8(top) > 25 || chroma_u8(bot) > 25) && color_dist_u8(top, bot) > 16 {
            return true;
        }
    }
    false
}

/// Vrai si un mot d'affichage (grande taille) est collé à un emblème graphique coloré
/// d'une couleur différente de son encre et de son fond (ex. pétales colorés d'un logo).
fn touches_colored_logo_emblem(
    px: &PagePixels,
    ix0: i64,
    iy0: i64,
    ix1: i64,
    iy1: i64,
    fg: [u8; 3],
    bg: [u8; 3],
) -> bool {
    let (w, h) = (px.width as i64, px.height as i64);
    let ink_h = (iy1 - iy0).max(1);
    let pad = (ink_h as f32 * 0.55).round() as i64;
    let sx0 = (ix0 - pad).clamp(0, w.saturating_sub(1));
    let sy0 = (iy0 - pad).clamp(0, h.saturating_sub(1));
    let sx1 = (ix1 + pad).clamp(sx0, w);
    let sy1 = (iy1 + pad).clamp(sy0, h);
    let mut colored = 0usize;
    let mut buckets = [0usize; 6];
    let step = (ink_h / 24).max(1);
    let mut y = sy0;
    while y < sy1 {
        let mut x = sx0;
        while x < sx1 {
            // Uniquement dans la couronne autour du mot (pas à l'intérieur du mot lui-même).
            if !(x >= ix0 && x < ix1 && y >= iy0 && y < iy1) {
                let i = ((y * w + x) * 4) as usize;
                let p = [px.rgba[i], px.rgba[i + 1], px.rgba[i + 2]];
                if chroma_u8(p) > 65 && color_dist_u8(p, bg) > 60 && color_dist_u8(p, fg) > 60 {
                    colored += 1;
                    if let Some(b) = hue_bucket(p) {
                        buckets[b] += 1;
                    }
                }
            }
            x += step;
        }
        y += step;
    }
    let distinct_hues = buckets.iter().filter(|&&c| c >= 6).count();
    colored >= 35 || distinct_hues >= 2
}

/// Vrai si de l'encre non reconnue par l'OCR continue immédiatement le mot à gauche ou à droite
/// (fragment partiel de mot, ex. « NICATION » alors que « COMMU » touche juste à gauche).
fn has_adjacent_unclaimed_word_ink(
    px: &PagePixels,
    words: &[OcrWord],
    word_idx: usize,
    ix0: i64,
    iy0: i64,
    ix1: i64,
    iy1: i64,
    bg: [u8; 3],
    inverted: bool,
    thresh: i64,
) -> bool {
    let (w, _h) = (px.width as i64, px.height as i64);
    let ink_h = (iy1 - iy0).max(4);
    let strip_w = ((ink_h as f32 * 0.90).round() as i64).clamp(6, 36);
    let check_side = |sx0: i64, sx1: i64, is_left: bool| -> bool {
        let sx0 = sx0.clamp(0, w);
        let sx1 = sx1.clamp(sx0, w);
        if sx1 - sx0 < 3 {
            return false;
        }
        // Si un autre mot OCR couvre déjà ce côté sur la même ligne, ce n'est pas un fragment orphelin.
        let fx0 = sx0 as f32;
        let fx1 = sx1 as f32;
        let fy0 = iy0 as f32;
        let fy1 = iy1 as f32;
        let covered_by_other = words.iter().enumerate().any(|(j, o)| {
            if j == word_idx {
                return false;
            }
            let ox1 = o.rect.x + o.rect.width;
            let oy1 = o.rect.y + o.rect.height;
            o.rect.x < fx1 && ox1 > fx0 && o.rect.y < fy1 && oy1 > fy0
        });
        if covered_by_other {
            return false;
        }
        // Compte les colonnes et pixels contenant de l'encre dans la bande verticale du mot,
        // en excluant les filets verticaux pleins (bordures de tableau) et les taches isolées.
        let mut ink_cols = 0usize;
        let mut ink_pixels = 0usize;
        let mut touching_edge = false;
        let y_mid_0 = iy0 + ink_h / 6;
        let y_mid_1 = (iy1 - ink_h / 6).max(y_mid_0 + 1);
        let edge_tol = ((ink_h as f32 * 0.45).round() as i64).clamp(4, 14);
        for x in sx0..sx1 {
            let mut hits = 0usize;
            for y in y_mid_0..y_mid_1 {
                let i = ((y * w + x) * 4) as usize;
                let p = [px.rgba[i], px.rgba[i + 1], px.rgba[i + 2]];
                let l = lum_u8(p);
                let is_ink = if inverted {
                    l > thresh
                } else {
                    l < thresh || color_dist_u8(p, bg) > 95
                };
                if is_ink {
                    hits += 1;
                }
            }
            // Une vraie lettre occupe 1 à 90% de la hauteur (pas un filet vertical plein de bordure).
            let span = (y_mid_1 - y_mid_0) as usize;
            if hits > 0 && hits * 100 < span * 95 {
                ink_cols += 1;
                ink_pixels += hits;
                let near_word = if is_left { (sx1 - x) <= edge_tol } else { (x - sx0) <= edge_tol };
                if near_word {
                    touching_edge = true;
                }
            }
        }
        // Lettre(s) non reconnue(s) (même à traits fins comme « U » dans « COMMU ») collée(s) au mot.
        touching_edge && ink_cols >= 3 && ink_pixels >= (ink_h as usize / 2).max(6)
    };

    check_side(ix0 - strip_w - 1, ix0 - 1, true) || check_side(ix1 + 1, ix1 + strip_w + 1, false)
}

#[inline]
fn rgb_close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol && (a[2] - b[2]).abs() <= tol
}

/// Analyse les pixels autour de chaque mot : polarité (sombre sur clair ou clair sur
/// sombre), cadre exact de l'encre, couleur du fond/encre, graisse (gras/normal), et
/// filtrage des faux positifs graphiques. `words` en pixels.
pub(crate) fn word_styles(px: &PagePixels, words: &[OcrWord]) -> Vec<WordAnalysis> {
    let (w, h) = (px.width as i64, px.height as i64);
    let get = |x: i64, y: i64| -> [u8; 3] {
        let i = ((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) * 4) as usize;
        [px.rgba[i], px.rgba[i + 1], px.rgba[i + 2]]
    };

    // Nombre de mots dans la même boîte/ligne proche : aide à distinguer une lettre isolée
    // au milieu d'un logo/hexagone d'un vrai mot d'une lettre (« à », « 4 », « - »).
    let mut line_counts: std::collections::HashMap<usize, usize> = Default::default();
    for wd in words {
        *line_counts.entry(wd.line).or_default() += 1;
    }

    let mut results: Vec<WordAnalysis> = words
        .iter()
        .enumerate()
        .map(|(idx, word)| {
            let r = word.rect;
            let x0 = (r.x.floor() as i64).clamp(0, w.saturating_sub(1));
            let mut y0 = (r.y.floor() as i64).clamp(0, h.saturating_sub(1));
            let x1 = ((r.x + r.width).ceil() as i64).clamp(x0, w);
            let mut y1 = ((r.y + r.height).ceil() as i64).clamp(y0, h);

            // Recadre verticalement uniquement lorsque deux lignes serrées se chevauchent
            // réellement, en utilisant une frontière pondérée par les hauteurs (évite de
            // rogner un grand titre placé au-dessus d'un petit sous-titre).
            let cy = r.y + r.height * 0.5;
            for (j, other) in words.iter().enumerate() {
                if j == idx || other.line == word.line {
                    continue;
                }
                let ox0 = other.rect.x;
                let ox1 = other.rect.x + other.rect.width;
                if ox1 <= r.x || ox0 >= r.x + r.width {
                    continue;
                }
                let overlaps_y = r.y < other.rect.y + other.rect.height + 1.0 && other.rect.y < r.y + r.height + 1.0;
                if !overlaps_y {
                    continue;
                }
                let ocy = other.rect.y + other.rect.height * 0.5;
                let denom = (r.height + other.rect.height).max(1.0);
                let mid = ((cy * other.rect.height + ocy * r.height) / denom).round() as i64;
                if ocy < cy {
                    y0 = y0.max(mid);
                } else if ocy > cy {
                    y1 = y1.min(mid);
                }
            }

            let bw = x1 - x0;
            let bh = y1 - y0;
            if bw < 2 || bh < 2 {
                return WordAnalysis::GraphicNoise;
            }

            // Mot d'un seul caractère isolé (aucun voisin proche sur la même ligne).
            let char_count = word.text.chars().count();
            let has_close_neighbor = words.iter().enumerate().any(|(j, other)| {
                if j == idx || other.line != word.line {
                    return false;
                }
                let gap = (other.rect.x - (r.x + r.width)).max(r.x - (other.rect.x + other.rect.width));
                gap < r.height.max(other.rect.height) * 2.5
            });
            let isolated_single = char_count <= 1 && (!has_close_neighbor || line_counts.get(&word.line).copied().unwrap_or(0) <= 1);
            if isolated_single && word.confidence < 0.85 {
                return WordAnalysis::GraphicNoise;
            }

            // Distribution de luminance à l'intérieur du cadre.
            let mut inside = Vec::with_capacity((bw * bh) as usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    inside.push(get(x, y));
                }
            }
            inside.sort_by_key(|p| lum_u8(*p));
            let p5 = inside[inside.len() / 20];
            let p95 = inside[(inside.len() * 19 / 20).min(inside.len() - 1)];
            let darkest = lum_u8(p5);
            let lightest = lum_u8(p95);
            if lightest - darkest < 38 {
                return if isolated_single { WordAnalysis::GraphicNoise } else { WordAnalysis::FallbackInvisible };
            }
            let thresh = (darkest + lightest) / 2;

            // Polarité : texte sombre sur fond clair, ou texte clair sur fond sombre (bandeaux noirs/colorés).
            let dark_in = inside.iter().filter(|p| lum_u8(**p) < thresh).count();
            let light_in = inside.len() - dark_in;

            let edge_median_lum = |pts: &mut Vec<i64>| -> i64 {
                if pts.is_empty() {
                    return 255;
                }
                pts.sort_unstable();
                pts[pts.len() / 2]
            };
            let mut top_l: Vec<i64> = (x0..x1).map(|x| lum_u8(get(x, y0))).collect();
            let mut bot_l: Vec<i64> = (x0..x1).map(|x| lum_u8(get(x, y1 - 1))).collect();
            let mut left_l: Vec<i64> = (y0..y1).map(|y| lum_u8(get(x0, y))).collect();
            let mut right_l: Vec<i64> = (y0..y1).map(|y| lum_u8(get(x1 - 1, y))).collect();
            let dark_edges = [
                edge_median_lum(&mut top_l),
                edge_median_lum(&mut bot_l),
                edge_median_lum(&mut left_l),
                edge_median_lum(&mut right_l),
            ]
            .into_iter()
            .filter(|&l| l < thresh)
            .count();

            let mut outer_border = Vec::with_capacity(((bw + bh) * 2 + 4) as usize);
            for x in (x0 - 1)..=(x1 + 1) {
                outer_border.push(get(x, y0 - 1));
                outer_border.push(get(x, y1 + 1));
            }
            for y in y0..=y1 {
                outer_border.push(get(x0 - 1, y));
                outer_border.push(get(x1 + 1, y));
            }
            outer_border.sort_by_key(|p| lum_u8(*p));
            let outer_med = outer_border[outer_border.len() / 2];
            let outer_l = lum_u8(outer_med);

            let inverted = (dark_edges >= 2 && dark_in > light_in)
                || (outer_l < thresh && dark_in * 100 >= inside.len() * 52);

            // Couleur du fond et vérification d'uniformité (ne pas repeindre sur photo/dégradé).
            let (bg, bg_pixels) = if inverted {
                let mut darks: Vec<[u8; 3]> = inside.iter().copied().filter(|p| lum_u8(*p) < thresh).collect();
                if darks.is_empty() {
                    return WordAnalysis::FallbackInvisible;
                }
                darks.sort_by_key(|p| lum_u8(*p));
                let med = darks[darks.len() / 2];
                (med, darks)
            } else {
                let mut lights: Vec<[u8; 3]> = outer_border.iter().copied().filter(|p| lum_u8(*p) >= thresh).collect();
                if lights.is_empty() {
                    lights = inside.iter().copied().filter(|p| lum_u8(*p) >= thresh).collect();
                }
                if lights.is_empty() {
                    return WordAnalysis::FallbackInvisible;
                }
                lights.sort_by_key(|p| lum_u8(*p));
                let med = lights[lights.len() / 2];
                (med, lights)
            };
            if has_non_uniform_background(px, x0, y0, x1, y1, &bg_pixels, inverted, thresh) {
                return if isolated_single { WordAnalysis::GraphicNoise } else { WordAnalysis::FallbackInvisible };
            }

            let is_ink_px = |p: [u8; 3]| -> bool {
                let l = lum_u8(p);
                if inverted {
                    l > thresh
                } else {
                    // Sur fond clair, inclut aussi les lettres très saturées (ex. jaune/cyan dans un logo).
                    l < thresh || color_dist_u8(p, bg) > 95
                }
            };

            // Pour un texte clair sur bandeau sombre (ex. « 250.000 FCFA »), la boîte OCR
            // peut déborder de quelques pixels sur la marge blanche extérieure : on retire
            // les lignes/colonnes de bordure qui sont > 85 % claires (marge papier).
            let (mut rx0, mut ry0, mut rx1, mut ry1) = (x0, y0, x1, y1);
            if inverted {
                while ry0 + 2 < ry1 {
                    let c = (rx0..rx1).filter(|&x| is_ink_px(get(x, ry0))).count();
                    if c * 100 >= (rx1 - rx0) as usize * 82 {
                        ry0 += 1;
                    } else {
                        break;
                    }
                }
                while ry1 > ry0 + 2 {
                    let c = (rx0..rx1).filter(|&x| is_ink_px(get(x, ry1 - 1))).count();
                    if c * 100 >= (rx1 - rx0) as usize * 82 {
                        ry1 -= 1;
                    } else {
                        break;
                    }
                }
                while rx0 + 2 < rx1 {
                    let c = (ry0..ry1).filter(|&y| is_ink_px(get(rx0, y))).count();
                    if c * 100 >= (ry1 - ry0) as usize * 82 {
                        rx0 += 1;
                    } else {
                        break;
                    }
                }
                while rx1 > rx0 + 2 {
                    let c = (ry0..ry1).filter(|&y| is_ink_px(get(rx1 - 1, y))).count();
                    if c * 100 >= (ry1 - ry0) as usize * 82 {
                        rx1 -= 1;
                    } else {
                        break;
                    }
                }
            }
            if rx1 - rx0 < 2 || ry1 - ry0 < 2 {
                return if isolated_single { WordAnalysis::GraphicNoise } else { WordAnalysis::FallbackInvisible };
            }

            // Bande verticale de la ligne d'encre.
            let rows: Vec<usize> = (ry0..ry1).map(|y| (rx0..rx1).filter(|&x| is_ink_px(get(x, y))).count()).collect();
            let n = rows.len();
            let (c0, c1) = (n / 4, (3 * n / 4).max(n / 4 + 1).min(n));
            let Some(peak) = (c0..c1).max_by_key(|&i| rows[i]).filter(|&i| rows[i] > 0) else {
                return if isolated_single { WordAnalysis::GraphicNoise } else { WordAnalysis::FallbackInvisible };
            };
            let mut core = (peak, peak);
            while core.0 > 0 && rows[core.0 - 1] > 0 {
                core.0 -= 1;
            }
            while core.1 + 1 < n && rows[core.1 + 1] > 0 {
                core.1 += 1;
            }
            let max_gap = ((core.1 - core.0 + 1) as f32 * 0.16).ceil().max(1.0) as usize;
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
                            if (core.0 as i64 - edge as i64).abs().max(edge as i64 - core.1 as i64) as f32
                                > 0.35 * (core.1 - core.0 + 1) as f32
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
            let (by0, by1) = (ry0 + top as i64, ry0 + bottom as i64 + 1);
            let (mut ix0, mut iy0, mut ix1, mut iy1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
            let mut ink = Vec::new();
            for y in by0..by1 {
                for x in rx0..rx1 {
                    let p = get(x, y);
                    if is_ink_px(p) {
                        ix0 = ix0.min(x);
                        iy0 = iy0.min(y);
                        ix1 = ix1.max(x + 1);
                        iy1 = iy1.max(y + 1);
                        ink.push(p);
                    }
                }
            }
            if ink.len() < 4 || ix1 <= ix0 || iy1 <= iy0 {
                return if isolated_single { WordAnalysis::GraphicNoise } else { WordAnalysis::FallbackInvisible };
            }
            ink.sort_by_key(|p| lum_u8(*p));
            let fg = if inverted { ink[ink.len() * 3 / 4] } else { ink[ink.len() / 4] };

            let ink_w_px = (ix1 - ix0) as f32;
            let ink_h_px = (iy1 - iy0) as f32;
            let fill_density = ink.len() as f32 / (ink_w_px * ink_h_px).max(1.0);
            let lum_diff = (lum_u8(bg) - lum_u8(fg)).abs();

            // Rejet des formes géométriques pleines et icônes colorées prises pour 1 lettre (« O », « X », « C »).
            if isolated_single {
                let ch = word.text.chars().next().unwrap_or(' ');
                let thin_glyph = matches!(ch, 'I' | 'l' | '1' | '|' | '-' | '.' | ',' | ':' | ';' | '\'' | '!' | '/');
                let common_single = ch.is_ascii_digit()
                    || matches!(ch, 'a' | 'à' | 'A' | 'À' | 'y' | 'Y' | 'I' | '-' | '–' | '—' | '•');
                if !thin_glyph && fill_density > 0.56 {
                    return WordAnalysis::GraphicNoise;
                }
                if chroma_u8(fg) > 75 && lum_diff < 105 {
                    return WordAnalysis::GraphicNoise;
                }
                // Icône colorée isolée (ex. pictogramme téléphone bleu lu « C »).
                if !common_single && chroma_u8(fg) > 55 {
                    return WordAnalysis::GraphicNoise;
                }
            }

            // Protection des logos / wordmarks et fragments partiels :
            // 1. Mot multicolore (ex. « COM » jaune/magenta/bleu ou roue CMJN dans « LIANE ») → garder intact dans l'image.
            if !inverted && is_multicolor_ink(&ink) {
                return WordAnalysis::FallbackInvisible;
            }
            // 2. Mot d'affichage (>= 20 pt) collé à un emblème graphique coloré (ex. pétales d'un logo) → garder intact.
            let est_pt = estimate_size(&word.text, ink_h_px / px.scale);
            if !inverted && est_pt >= 20.0 && touches_colored_logo_emblem(px, ix0, iy0, ix1, iy1, fg, bg) {
                return WordAnalysis::FallbackInvisible;
            }
            // 3. Fragment partiel d'un mot dont l'autre moitié non détectée touche directement
            //    (ex. « NICATION » collé à « COMMU » sous un logo) → ne pas écraser la moitié du mot.
            if has_adjacent_unclaimed_word_ink(px, words, idx, ix0, iy0, ix1, iy1, bg, inverted, thresh) {
                return WordAnalysis::FallbackInvisible;
            }

            // Estimation de la graisse (gras vs normal) via l'épaisseur médiane des traits
            // verticaux rapportée à la hauteur de capitale estimée.
            let mut runs: Vec<f32> = Vec::new();
            let max_stroke = (ink_h_px * 0.42).max(3.0);
            for y in iy0..iy1 {
                let mut run = 0u32;
                for x in ix0..ix1 {
                    if is_ink_px(get(x, y)) {
                        run += 1;
                    } else if run > 0 {
                        let rf = run as f32;
                        if rf <= max_stroke {
                            runs.push(rf);
                        }
                        run = 0;
                    }
                }
                if run > 0 {
                    let rf = run as f32;
                    if rf <= max_stroke {
                        runs.push(rf);
                    }
                }
            }
            let bold = if runs.len() >= 6 {
                runs.sort_by(f32::total_cmp);
                let med_stroke = runs[runs.len() / 2];
                let est_em_px = estimate_size(&word.text, ink_h_px);
                let cap_h_px = (est_em_px * ASCENT).max(4.0);
                (med_stroke / cap_h_px) >= 0.145
            } else {
                false
            };

            let k = px.scale;
            let c = |p: [u8; 3]| p.map(|v| v as f32 / 255.0);
            WordAnalysis::Editable(WordStyle {
                ink: TextRect {
                    x: ix0 as f32 / k,
                    y: iy0 as f32 / k,
                    width: ink_w_px / k,
                    height: ink_h_px / k,
                },
                bg: c(bg),
                fg: c(fg),
                bold,
                inverted,
            })
        })
        .collect();

    // Propagation sur les lignes de logo :
    // 1. Si un grand mot (>= 18 pt) sur une ligne a été reconnu comme logo/wordmark, protéger
    //    tous les grands mots voisins de la même ligne (ex. « LIANE » + « COM »).
    // 2. Si deux grands mots voisins (>= 18 pt) sur la même ligne ont des couleurs d'encre
    //    nettement différentes dont au moins une couleur vive (ex. « NOVA » noir + « LAB » bleu),
    //    c'est un logo bicolore → protéger toute cette ligne de logo.
    let mut logo_lines: std::collections::HashSet<usize> = Default::default();
    for (w, a) in words.iter().zip(&results) {
        if matches!(a, WordAnalysis::FallbackInvisible) && (w.rect.height / px.scale) >= 18.0 {
            logo_lines.insert(w.line);
        }
    }
    for i in 0..words.len() {
        let WordAnalysis::Editable(sa) = results[i] else { continue };
        let est_a = estimate_size(&words[i].text, sa.ink.height);
        if sa.inverted || est_a < 18.0 {
            continue;
        }
        let fg_a = sa.fg.map(|v| (v * 255.0).round() as u8);
        for j in (i + 1)..words.len() {
            if words[j].line != words[i].line {
                continue;
            }
            let WordAnalysis::Editable(sb) = results[j] else { continue };
            let est_b = estimate_size(&words[j].text, sb.ink.height);
            if sb.inverted || est_b < 18.0 {
                continue;
            }
            let gap = (sb.ink.x - (sa.ink.x + sa.ink.width)).max(sa.ink.x - (sb.ink.x + sb.ink.width));
            if gap > est_a.max(est_b) * 2.2 {
                continue;
            }
            let fg_b = sb.fg.map(|v| (v * 255.0).round() as u8);
            if (chroma_u8(fg_a) > 65 || chroma_u8(fg_b) > 65) && color_dist_u8(fg_a, fg_b) > 70 {
                logo_lines.insert(words[i].line);
            }
        }
    }
    if !logo_lines.is_empty() {
        for (w, a) in words.iter().zip(&mut results) {
            if logo_lines.contains(&w.line)
                && matches!(a, WordAnalysis::Editable(s) if estimate_size(&w.text, s.ink.height) >= 18.0)
            {
                *a = WordAnalysis::FallbackInvisible;
            }
        }
    }
    results
}

/// Détecte un filet vertical (bordure de tableau, séparateur de pied de page) entre deux mots
/// sur un même fond `bg` (compare par contraste avec `bg`, donc fiable sur fond clair comme sombre).
fn has_vertical_rule_between(px: &PagePixels, left: TextRect, right: TextRect, bg: [f32; 3]) -> bool {
    let k = px.scale;
    let x0 = ((left.x + left.width) * k).ceil() as i64 + 2;
    let x1 = (right.x * k).floor() as i64 - 2;
    if x1 <= x0 + 1 {
        return false;
    }
    let y0 = (left.y.min(right.y) * k).floor() as i64 - 2;
    let y1 = ((left.y + left.height).max(right.y + right.height) * k).ceil() as i64 + 2;
    let (w, h) = (px.width as i64, px.height as i64);
    let y0 = y0.clamp(0, h.saturating_sub(1));
    let y1 = y1.clamp(y0 + 1, h);
    let x0 = x0.clamp(0, w.saturating_sub(1));
    let x1 = x1.clamp(x0, w);
    let span_y = (y1 - y0) as usize;
    if span_y < 4 {
        return false;
    }
    let bg_u8 = bg.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    for x in x0..x1 {
        let mut contrasting = 0usize;
        for y in y0..y1 {
            let i = ((y * w + x) * 4) as usize;
            let p = [px.rgba[i], px.rgba[i + 1], px.rgba[i + 2]];
            if color_dist_u8(p, bg_u8) > 55 {
                contrasting += 1;
            }
        }
        if contrasting * 100 >= span_y * 72 {
            return true;
        }
    }
    false
}

/// Le texte reconnu ressemble-t-il à une pièce d'identité ?
pub(crate) fn looks_like_identity_document(text: &str) -> bool {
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
    text.nfd().any(|c| {
        c.is_uppercase()
            || c.is_ascii_digit()
            || "bdfhiklt'\"!?/\\#%&@".contains(c)
            || ('\u{0300}'..='\u{036f}').contains(&c)
    })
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
    /// Indices des mots réels non réécrits (ex. arabe) à placer en couche invisible.
    pub leftovers: Vec<usize>,
    pub uses_regular: bool,
    pub uses_bold: bool,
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

/// Paire de polices réelles (normale + grasse) utilisées pour réécrire les scans.
pub(crate) struct ScanFontPlans {
    pub regular: EmbedPlan,
    pub bold: EmbedPlan,
}

pub(crate) fn scan_font_plans() -> Option<ScanFontPlans> {
    let regular_font = ["ArialMT", "Arimo", "LiberationSans", "DejaVuSans"]
        .iter()
        .find_map(|name| FontRequest::from_name(name).and_then(|r| find_system_font(&r)))?;
    let bold_font = ["Arial-BoldMT", "Arimo-Bold", "LiberationSans-Bold", "DejaVuSans-Bold"]
        .iter()
        .find_map(|name| FontRequest::from_name(name).and_then(|r| find_system_font(&r)))
        .unwrap_or_else(|| regular_font.clone());
    Some(ScanFontPlans {
        regular: EmbedPlan::new(regular_font, EDIT_FONT_RESOURCE.as_bytes().to_vec()),
        bold: EmbedPlan::new(bold_font, EDIT_FONT_BOLD_RESOURCE.as_bytes().to_vec()),
    })
}

/// Construit le contenu « texte modifiable » d'une page en groupant par **phrases contiguës**
/// (même ligne, faible espace horizontal, même fond, même taille, sans filet vertical entre
/// les mots) afin de ne jamais écraser les bordures de tableau ni les graphiques voisins.
pub(crate) fn editable_layer(
    px: &PagePixels,
    words: &[OcrWord],
    analyses: &[WordAnalysis],
    to_user: Affine,
    plans: &mut ScanFontPlans,
) -> EditableLayer {
    let mut leftovers = Vec::new();
    // Liste ordonnée des mots éditables : (index_word, WordStyle, taille_estimée).
    let mut editable_items: Vec<(usize, WordStyle, f32)> = Vec::new();
    for (i, (w, a)) in words.iter().zip(analyses).enumerate() {
        match *a {
            WordAnalysis::GraphicNoise => {
                // Faux positif graphique : ignoré totalement (ni repeint ni couche invisible).
            }
            WordAnalysis::FallbackInvisible => {
                leftovers.push(i);
            }
            WordAnalysis::Editable(s) => {
                if crate::paddle::has_arabic(&w.text) {
                    leftovers.push(i);
                } else {
                    let est = estimate_size(&w.text, s.ink.height);
                    editable_items.push((i, s, est));
                }
            }
        }
    }

    // Découpage en phrases contiguës (une colonne de tableau ou un bloc de pied de page = 1 phrase).
    let mut phrases: Vec<Vec<(usize, WordStyle, f32)>> = Vec::new();
    for item in editable_items {
        let (idx, s, est) = item;
        let w = &words[idx];
        let mut attach = false;
        if let Some(last_phrase) = phrases.last() {
            let &(pidx, ps, pest) = last_phrase.last().unwrap();
            let pw = &words[pidx];
            if pw.line == w.line {
                let ref_size = est.max(pest).max(4.0);
                let gap = s.ink.x - (ps.ink.x + ps.ink.width);
                let size_ratio = est.max(pest) / est.min(pest).max(1.0);
                let same_bg = ps.inverted == s.inverted && rgb_close(ps.bg, s.bg, 0.14);
                let same_fg = rgb_close(ps.fg, s.fg, 0.25);
                let no_rule = (ps.inverted && s.inverted) || !has_vertical_rule_between(px, ps.ink, s.ink, ps.bg);
                // Ne pas coller deux mots séparés par un grand blanc (colonnes de tableau) ou
                // deux tailles nettement différentes (ex. « 250.000 » et « FCFA »).
                if gap >= -ref_size * 0.35
                    && gap <= ref_size * 1.35
                    && size_ratio <= 1.38
                    && same_bg
                    && same_fg
                    && no_rule
                {
                    attach = true;
                }
            }
        }
        if attach {
            phrases.last_mut().unwrap().push(item);
        } else {
            phrases.push(vec![item]);
        }
    }

    let user_rect = |r: &TextRect| {
        let a = to_user * Point::new(r.x as f64, r.y as f64);
        let b = to_user * Point::new((r.x + r.width) as f64, (r.y + r.height) as f64);
        (a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
    };

    let mut covers = String::new();
    let mut texts = String::new();
    let mut uses_regular = false;
    let mut uses_bold = false;

    for phrase in &phrases {
        // Taille médiane de la phrase.
        let mut szs: Vec<f32> = phrase.iter().map(|(_, _, e)| *e).collect();
        szs.sort_by(f32::total_cmp);
        let size = szs[szs.len() / 2].clamp(4.0, 120.0);

        // Graisse majoritaire de la phrase (pondérée par le nombre de caractères alphanumériques).
        let (mut bold_chars, mut reg_chars) = (0usize, 0usize);
        for &(idx, s, _) in phrase {
            let n = words[idx].text.chars().filter(|c| c.is_alphanumeric()).count().max(1);
            if s.bold {
                bold_chars += n;
            } else {
                reg_chars += n;
            }
        }
        let phrase_bold = bold_chars > reg_chars;
        let font_res = if phrase_bold { EDIT_FONT_BOLD_RESOURCE } else { EDIT_FONT_RESOURCE };

        // Fond médian de la phrase.
        let bg = phrase[phrase.len() / 2].1.bg;
        let inverted_phrase = phrase[phrase.len() / 2].1.inverted;
        let m_pad_x = if inverted_phrase { (0.14 * size).clamp(0.8, 2.2) } else { (0.07 * size).clamp(0.45, 1.5) };
        let m_pad_y = (0.06 * size).clamp(0.4, 1.4);

        // Découpe en sous-séquences contiguës de recouvrement si un mot au milieu échoue
        // à l'encodage (évite d'effacer un mot resté en couche invisible au milieu d'une phrase).
        let mut cover_runs: Vec<TextRect> = Vec::new();
        let mut cur_cover: Option<TextRect> = None;
        let mut encoded_words = Vec::new();
        for &(idx, s, _) in phrase {
            let plan = if phrase_bold { &mut plans.bold } else { &mut plans.regular };
            let Some(enc) = plan.encode(&words[idx].text) else {
                leftovers.push(idx);
                if let Some(cr) = cur_cover.take() {
                    cover_runs.push(cr);
                }
                continue;
            };
            let natural = enc.widths.iter().sum::<f32>() / 1000.0 * size;
            if natural <= 0.0 {
                leftovers.push(idx);
                if let Some(cr) = cur_cover.take() {
                    cover_runs.push(cr);
                }
                continue;
            }
            let cover = TextRect {
                x: s.ink.x - m_pad_x,
                y: s.ink.y - m_pad_y,
                width: s.ink.width + 2.0 * m_pad_x,
                height: s.ink.height + 2.0 * m_pad_y,
            };
            cur_cover = Some(match cur_cover {
                None => cover,
                Some(r) => {
                    let (x0, y0) = (r.x.min(cover.x), r.y.min(cover.y));
                    let x1 = (r.x + r.width).max(cover.x + cover.width);
                    let y1 = (r.y + r.height).max(cover.y + cover.height);
                    TextRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
                }
            });
            encoded_words.push((idx, s, enc));
        }
        if let Some(cr) = cur_cover.take() {
            cover_runs.push(cr);
        }

        if encoded_words.is_empty() {
            continue;
        }
        if phrase_bold {
            uses_bold = true;
        } else {
            uses_regular = true;
        }

        for cr in &cover_runs {
            let (x, y, cw, ch) = user_rect(cr);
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

        // Ligne de base commune de la phrase (médiane) pour éviter les sauts entre mots.
        let mut baselines: Vec<f32> = encoded_words
            .iter()
            .map(|(idx, s, _)| s.ink.y + s.ink.height - if has_descender(&words[*idx].text) { DESCENT * size } else { 0.0 })
            .collect();
        baselines.sort_by(f32::total_cmp);
        let phrase_baseline = baselines[baselines.len() / 2];

        for (wi, (_idx, s, enc)) in encoded_words.iter().enumerate() {
            let natural: f32 = enc.widths.iter().sum::<f32>() / 1000.0 * size;
            let tz = (100.0 * s.ink.width / natural).clamp(65.0, 145.0);
            let baseline = phrase_baseline;
            let display = Affine::new([1.0, 0.0, 0.0, -1.0, s.ink.x as f64, baseline as f64]);
            let m = (to_user * display).as_coeffs();
            texts.push_str(&format!(
                "{} {} {} rg\n/{font_res} {} Tf\n{} Tz\n{} {} {} {} {} {} Tm\n{} Tj\n",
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

            // Espace réelle uniquement vers le mot suivant DANS LA MÊME PHRASE.
            if let Some((_, ns, _)) = encoded_words.get(wi + 1) {
                let plan = if phrase_bold { &mut plans.bold } else { &mut plans.regular };
                if let Some(space) = plan.encode(" ") {
                    let gap = (ns.ink.x - (s.ink.x + s.ink.width)).max(0.05 * size);
                    let sp_natural = space.widths[0] / 1000.0 * size;
                    if sp_natural > 0.0 {
                        let sp_tz = (100.0 * gap / sp_natural).clamp(15.0, 350.0);
                        texts.push_str(&format!("{} Tz\n{} Tj\n", fmt(sp_tz as f64), hex(&space.codes)));
                    }
                }
            }
        }
    }

    let mut content = String::new();
    if uses_regular || uses_bold {
        content.push_str("q\n");
        content.push_str(&covers);
        content.push_str("BT\n0 Tr\n");
        content.push_str(&texts);
        content.push_str("ET\nQ\n");
    }
    EditableLayer { content: content.into_bytes(), leftovers, uses_regular, uses_bold }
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
        assert!((estimate_size("bonjour", 10.0) - 10.0 / (ASCENT + DESCENT)).abs() < 0.01);
        assert!((estimate_size("BONJOUR", 10.0) - 10.0 / ASCENT).abs() < 0.01);
        assert!((estimate_size("aura", 10.0) - 10.0 / X_HEIGHT).abs() < 0.01);
    }
}
