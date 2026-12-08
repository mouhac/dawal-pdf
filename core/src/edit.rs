//! Outil « Modifier le texte » (étape 1 du plan : édition ligne par ligne, en place).
//!
//! Comme dans Acrobat Pro, on clique sur une ligne de texte de la page et on la réécrit
//! directement. Le cœur :
//! 1. découpe la page en **lignes éditables** à partir des opérateurs de texte du flux
//!    (même interprétation que le remplacement, donc les positions et le lien glyphe ↔
//!    opérateur sont exacts) ; un grand blanc (colonne, cellule de tableau, tabulation)
//!    sépare deux lignes, comme deux boîtes distinctes chez Acrobat ;
//! 2. compare l'ancien et le nouveau texte de la ligne et ne réécrit **que la partie
//!    changée** : le début et la fin de la ligne gardent leurs glyphes, leur police et
//!    leur style d'origine (un libellé en gras reste en gras) ;
//! 3. écrit la partie changée avec la police d'origine si elle a les glyphes, sinon la
//!    même police installée sur l'ordinateur, sinon une police compatible livrée avec
//!    Dawal, et en dernier recours une police standard (voir [`crate::replace`]) ; la
//!    suite de la ligne est recalée ;
//! 4. enregistre en **mise à jour incrémentale** : les octets d'origine (et donc une
//!    révision signée) restent intacts.

use std::collections::HashMap;
use std::sync::Arc;

use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point, Rect, Vec2};
use lopdf::{Document, IncrementalDocument, Object};

use crate::error::{DawalError, Result};
use crate::replace::{Edit, ReplaceReport, Segment, Unit, apply_edits, apply_page_change, prepare_page};
use crate::text::TextRect;

/// Écart (en tailles de police) au-delà duquel deux morceaux de texte alignés sont
/// considérés comme deux lignes distinctes (colonnes, cellules, tabulations).
const COLUMN_GAP: f64 = 1.6;

/// Une ligne de texte éditable d'une page.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// Page (à partir de 0).
    pub page: usize,
    /// Numéro de la ligne dans la page (ordre du flux de contenu).
    pub index: usize,
    /// Texte actuel de la ligne.
    pub text: String,
    /// Rectangle de la ligne (points PDF, origine en haut à gauche de la page affichée).
    pub rect: TextRect,
    /// Taille du texte en points (telle qu'affichée).
    pub font_size: f32,
    /// Nom de la police d'origine, sans préfixe de sous-ensemble (« Calibri-Bold »).
    pub font_name: String,
    pub bold: bool,
    pub italic: bool,
    /// Famille de repli pour l'affichage pendant la saisie : 0 sans empattement,
    /// 1 avec empattement, 2 chasse fixe.
    pub family: u8,
    /// Couleur de remplissage du texte (0xRRGGBB), si elle est connue.
    pub color: u32,
    /// Angle de la ligne de base sur la page affichée, en degrés (0 = horizontale).
    pub angle: f32,
}

/// Ligne en cours de construction (espace utilisateur PDF).
struct RawLine {
    chars: Vec<char>,
    map: Vec<Option<(usize, usize)>>,
    corners: Vec<Point>,
    first_seg: usize,
    dir: Vec2,
}

/// Filet vertical (bordure de cellule, séparateur de colonnes), espace utilisateur PDF.
#[derive(Debug, Clone, Copy)]
struct VRule {
    x: f64,
    y0: f64,
    y1: f64,
}

/// Filets verticaux tracés sur la page : traits (`m`/`l` puis `S`) et rectangles tracés
/// ou très fins (`re`). Ils séparent les cellules d'un tableau, même serrées.
fn vertical_rules(ops: &[lopdf::content::Operation]) -> Vec<VRule> {
    let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));
    let mut ctm = Affine::IDENTITY;
    let mut stack = Vec::new();
    let mut pending: Vec<(Point, Point, bool)> = Vec::new(); // (a, b, vient d'un rectangle large)
    let mut current: Option<Point> = None;
    let mut out = Vec::new();
    for op in ops {
        let n: Vec<f64> = op.operands.iter().filter_map(num).collect();
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or(Affine::IDENTITY),
            "cm" if n.len() == 6 => ctm *= Affine::new([n[0], n[1], n[2], n[3], n[4], n[5]]),
            "m" if n.len() == 2 => current = Some(ctm * Point::new(n[0], n[1])),
            "l" if n.len() == 2 => {
                let p = ctm * Point::new(n[0], n[1]);
                if let Some(c) = current {
                    pending.push((c, p, false));
                }
                current = Some(p);
            }
            "re" if n.len() == 4 => {
                let (x, y, w, h) = (n[0], n[1], n[2], n[3]);
                let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(a, b)| ctm * Point::new(a, b));
                let wide = w.abs() > 2.0 && h.abs() > 2.0;
                for i in 0..4 {
                    pending.push((pts[i], pts[(i + 1) % 4], wide));
                }
                current = None;
            }
            "S" | "s" | "B" | "B*" | "b" | "b*" | "f" | "F" | "f*" => {
                let stroked = matches!(op.operator.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*");
                for (a, b, wide) in pending.drain(..) {
                    // Un rectangle plein et large est un fond (surlignage…), pas un filet.
                    if wide && !stroked {
                        continue;
                    }
                    if (a.x - b.x).abs() < 1.0 && (a.y - b.y).abs() > 4.0 {
                        out.push(VRule { x: (a.x + b.x) / 2.0, y0: a.y.min(b.y), y1: a.y.max(b.y) });
                    }
                }
                current = None;
            }
            "n" => {
                pending.clear();
                current = None;
            }
            _ => {}
        }
    }
    out
}

/// Numéro de contenu balisé (`/MCID`) actif pour chaque opérateur de texte. Dans un PDF
/// balisé (Word, LibreOffice), chaque cellule de tableau a le sien.
fn marked_ids(ops: &[lopdf::content::Operation]) -> HashMap<usize, i64> {
    let mut stack: Vec<Option<i64>> = Vec::new();
    let mut out = HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BMC" => stack.push(None),
            "BDC" => {
                let id = op.operands.get(1).and_then(|o| o.as_dict().ok()).and_then(|d| d.get(b"MCID").ok()).and_then(|o| o.as_i64().ok());
                stack.push(id);
            }
            "EMC" => {
                stack.pop();
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if let Some(id) = stack.iter().rev().find_map(|x| *x) {
                    out.insert(i, id);
                }
            }
            _ => {}
        }
    }
    out
}

/// Un filet vertical passe-t-il entre `a` et `b` (ligne de base horizontale) ?
fn rule_between(rules: &[VRule], a: Point, b: Point, size: f64) -> bool {
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let y = (a.y + b.y) / 2.0 + size * 0.3;
    rules.iter().any(|r| r.x > x0 - 0.5 && r.x < x1 + 0.5 && r.y0 <= y && r.y1 >= y)
}

/// Découpe les segments de texte de la page en lignes.
fn group_lines(segs: &[Segment], rules: &[VRule], mcids: &HashMap<usize, i64>) -> Vec<RawLine> {
    let mut lines: Vec<RawLine> = Vec::new();
    let mut prev: Option<(Point, Vec2, f64)> = None;
    let mut prev_mcid: Option<i64> = None;
    for (si, s) in segs.iter().enumerate() {
        let up = Vec2::new(-s.dir.y, s.dir.x) * s.size_dev;
        for (ui, u) in s.units.iter().enumerate() {
            let Unit::Code { text, .. } = u else { continue };
            let Some((o, e)) = s.geo[ui] else { continue };
            if text.is_empty() {
                continue;
            }
            let mut new_line = true;
            if let Some((pend, pdir, psize)) = prev {
                let delta = o - pend;
                let along = delta.dot(pdir);
                let across = delta.cross(pdir).abs();
                let size = psize.max(s.size_dev);
                let line = lines.last_mut().expect("ligne en cours");
                let horizontal = pdir.y.abs() < 1e-3 && pdir.x > 0.0;
                let mcid = mcids.get(&s.op_index).copied();
                // Autre élément balisé (cellule voisine) séparé par un blanc net.
                let other_cell = mcid.is_some() && prev_mcid.is_some() && mcid != prev_mcid && along > size * 0.3;
                let split = other_cell || (horizontal && rule_between(rules, pend, o, size));
                if !split && across <= size * 0.6 && along >= -size * 0.5 && along <= size * COLUMN_GAP {
                    new_line = false;
                    let last_space = line.chars.last().is_some_and(|c| c.is_whitespace());
                    if along > size * 0.18 && !last_space && !text.starts_with(char::is_whitespace) {
                        line.chars.push(' ');
                        line.map.push(None);
                    }
                }
            }
            if new_line {
                lines.push(RawLine { chars: Vec::new(), map: Vec::new(), corners: Vec::new(), first_seg: si, dir: s.dir });
            }
            let line = lines.last_mut().expect("ligne en cours");
            for c in text.chars() {
                line.chars.push(if c == '\u{0}' { ' ' } else { c });
                line.map.push(Some((si, ui)));
            }
            if !text.chars().all(char::is_whitespace) {
                line.corners.extend([o - up * 0.21, e - up * 0.21, o + up * 0.79, e + up * 0.79]);
            }
            prev = Some((e, s.dir, s.size_dev));
            prev_mcid = mcids.get(&s.op_index).copied();
        }
    }
    lines.retain(|l| !l.corners.is_empty() && l.chars.iter().any(|c| !c.is_whitespace()));
    lines
}

/// Couleur de remplissage active au moment de chaque opérateur de texte.
fn fill_colors(ops: &[lopdf::content::Operation]) -> HashMap<usize, u32> {
    let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));
    let to_byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let mut color = 0u32;
    let mut stack = Vec::new();
    let mut out = HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        let n: Vec<f64> = op.operands.iter().filter_map(num).collect();
        match op.operator.as_str() {
            "q" => stack.push(color),
            "Q" => color = stack.pop().unwrap_or(0),
            "g" if n.len() == 1 => color = to_byte(n[0]) * 0x010101,
            "rg" if n.len() == 3 => color = (to_byte(n[0]) << 16) | (to_byte(n[1]) << 8) | to_byte(n[2]),
            "k" if n.len() == 4 => {
                let k = 1.0 - n[3];
                color = (to_byte((1.0 - n[0]) * k) << 16) | (to_byte((1.0 - n[1]) * k) << 8) | to_byte((1.0 - n[2]) * k);
            }
            "sc" | "scn" if n.len() == 1 => color = to_byte(n[0]) * 0x010101,
            "sc" | "scn" if n.len() == 3 => color = (to_byte(n[0]) << 16) | (to_byte(n[1]) << 8) | to_byte(n[2]),
            "Tj" | "TJ" | "'" | "\"" => {
                out.insert(i, color);
            }
            _ => {}
        }
    }
    out
}

fn base_font_names(doc: &Document, page_id: lopdf::ObjectId) -> HashMap<Vec<u8>, String> {
    doc.get_page_fonts(page_id)
        .map(|fonts| {
            fonts
                .into_iter()
                .map(|(res, font)| {
                    let base = font.get(b"BaseFont").and_then(Object::as_name).unwrap_or(b"");
                    let base = String::from_utf8_lossy(base).into_owned();
                    let base = match base.split_once('+') {
                        Some((tag, rest)) if tag.len() == 6 => rest.to_string(),
                        _ => base,
                    };
                    (res, base)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn page_id_at(doc: &Document, page: usize) -> Result<lopdf::ObjectId> {
    doc.get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))
}

/// Lignes de texte éditables de la page `page` (à partir de 0).
pub fn text_lines(data: &[u8], page: usize) -> Result<Vec<TextLine>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = page_id_at(&doc, page)?;
    let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
    let to_display: Affine = pdf.pages().get(page).map(|p| p.initial_transform(true).to_kurbo()).unwrap_or_default();
    let Some(prep) = prepare_page(&doc, page_id)? else { return Ok(Vec::new()) };
    let names = base_font_names(&doc, page_id);
    let colors = fill_colors(&prep.operations);

    let mut out = Vec::new();
    let rules = vertical_rules(&prep.operations);
    for (index, line) in group_lines(&prep.segs, &rules, &marked_ids(&prep.operations)).into_iter().enumerate() {
        let seg = &prep.segs[line.first_seg];
        let info = &prep.fonts[&seg.font.name];
        let mut rect = Rect::from_points(to_display * line.corners[0], to_display * line.corners[1]);
        for c in &line.corners[2..] {
            rect = rect.union_pt(to_display * *c);
        }
        let d = to_display * Point::new(line.dir.x, line.dir.y) - to_display * Point::ORIGIN;
        let scale = (to_display * Point::new(0.0, 1.0) - to_display * Point::ORIGIN).hypot();
        out.push(TextLine {
            page,
            index,
            text: line.chars.iter().collect::<String>().trim_end().to_string(),
            rect: TextRect { x: rect.x0 as f32, y: rect.y0 as f32, width: rect.width() as f32, height: rect.height() as f32 },
            font_size: (seg.size_dev * scale) as f32,
            font_name: names.get(&seg.font.name).cloned().unwrap_or_default(),
            bold: info.fallback.bold,
            italic: info.fallback.italic,
            family: info.fallback.family,
            color: colors.get(&seg.op_index).copied().unwrap_or(0),
            angle: d.y.atan2(d.x).to_degrees() as f32,
        });
    }
    Ok(out)
}

/// Partie à réécrire pour passer de `old` à `new` : (début, fin) dans `old` et texte de
/// remplacement. Les bornes tombent sur des glyphes entiers (pas au milieu d'une
/// ligature ni sur un espace déduit de la mise en page).
fn changed_span(old: &[char], map: &[Option<(usize, usize)>], new: &[char]) -> Option<(usize, usize, String)> {
    if old == new {
        return None;
    }
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix = old.iter().rev().zip(new.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
    let (mut a, mut b) = (prefix, old.len() - suffix);
    let boundary_start = |a: usize| map[a].is_some() && (a == 0 || map[a - 1] != map[a]);
    let boundary_end = |b: usize| map[b - 1].is_some() && (b == old.len() || map[b] != map[b - 1]);
    // Insertion pure : on s'appuie sur le glyphe voisin.
    if a == b {
        if a > 0 {
            a -= 1;
        } else {
            b += 1;
        }
    }
    while a > 0 && (a >= old.len() || !boundary_start(a)) {
        a -= 1;
    }
    while b < old.len() && !boundary_end(b) {
        b += 1;
    }
    if !boundary_start(a) || !boundary_end(b) {
        // Ligne faite uniquement d'espaces déduits autour : on prend toute la ligne.
        a = (0..old.len()).find(|&i| map[i].is_some())?;
        b = (0..old.len()).rev().find(|&i| map[i].is_some())? + 1;
    }
    let tail = old.len() - b;
    let text: String = new[a.min(new.len())..new.len().saturating_sub(tail).max(a.min(new.len()))].iter().collect();
    Some((a, b, text))
}

/// Remplace le texte de la ligne `index` de la page `page` par `new_text`.
///
/// `expected` est le texte de la ligne tel que l'utilisateur l'a vu : si la page a changé
/// entre-temps, la modification est refusée plutôt que d'écrire au mauvais endroit.
/// Renvoie le nouveau PDF (mise à jour incrémentale) et le bilan des polices utilisées.
pub fn replace_line(
    data: &[u8],
    page: usize,
    index: usize,
    expected: &str,
    new_text: &str,
) -> Result<(Vec<u8>, ReplaceReport)> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = page_id_at(&doc, page)?;
    let Some(prep) = prepare_page(&doc, page_id)? else {
        return Err(DawalError::Edit("contenu de la page illisible".into()));
    };
    let lines = group_lines(&prep.segs, &vertical_rules(&prep.operations), &marked_ids(&prep.operations));
    let line = lines
        .get(index)
        .filter(|l| l.chars.iter().collect::<String>().trim_end() == expected)
        .ok_or_else(|| DawalError::Edit("la ligne a changé depuis la sélection : réessayez".into()))?;

    // Les espaces de fin (invisibles, non montrés à l'utilisateur) sont conservés.
    let shown = expected.chars().count();
    let mut new: Vec<char> = new_text.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).collect();
    new.extend_from_slice(&line.chars[shown..]);
    let Some((a, b, text)) = changed_span(&line.chars, &line.map, &new) else {
        return Ok((data.to_vec(), ReplaceReport::default()));
    };
    let (Some(from), Some(to)) = (line.map[a], line.map[b - 1]) else {
        return Err(DawalError::Edit("position du texte introuvable".into()));
    };
    let scope: std::collections::HashSet<usize> = line.map.iter().flatten().map(|(s, _)| *s).collect();
    let change = apply_edits(prep, &[Edit { from, to, text }], Some(&scope))?;
    let report = ReplaceReport {
        replaced: 1,
        system_font: change.system_font,
        compatible_font: change.compatible_font,
        substituted: change.substituted,
        pages: vec![page],
    };
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    apply_page_change(&mut inc, page_id, change)?;
    let mut out = Vec::with_capacity(data.len() + 4096);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok((out, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(old: &str, mapped: &[bool], new: &str) -> Option<(usize, usize, String)> {
        let old: Vec<char> = old.chars().collect();
        let map: Vec<_> = mapped.iter().enumerate().map(|(i, m)| m.then_some((0, i))).collect();
        changed_span(&old, &map, &new.chars().collect::<Vec<_>>())
    }

    #[test]
    fn seule_la_partie_changee_est_reecrite() {
        let all = [true; 9];
        assert_eq!(span("Bonjour X", &all, "Bonjour Y"), Some((8, 9, "Y".into())));
        assert_eq!(span("Bonjour X", &all, "Bonjour X"), None);
        // Insertion pure en fin de ligne : on s'appuie sur le dernier glyphe.
        assert_eq!(span("abc", &[true; 3], "abcd"), Some((2, 3, "cd".into())));
        // Insertion au début.
        assert_eq!(span("abc", &[true; 3], "zabc"), Some((0, 1, "za".into())));
        // Suppression.
        assert_eq!(span("abcd", &[true; 4], "abd"), Some((2, 3, String::new())));
        // Espace déduit (non mappé) à la frontière : on l'englobe.
        assert_eq!(span("ab cd", &[true, true, false, true, true], "ab Xd"), Some((3, 4, "X".into())));
        assert_eq!(span("ab cd", &[true, true, false, true, true], "abXcd"), Some((1, 4, "bXc".into())));
    }
}
