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

use crate::annotate::{
    DawalTextSpan, TextAlign, TextSpanRun, find_dawal_hf_spans, find_dawal_obj_spans, find_dawal_text_spans,
    page_rotation_deg, remove_op_range_from_page, replace_dawal_text_box,
};
use crate::error::{DawalError, Result};
use crate::replace::{Edit, NewText, ReplaceReport, Segment, Unit, apply_edits, apply_page_change, prepare_page};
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
pub(crate) struct RawLine {
    pub(crate) chars: Vec<char>,
    pub(crate) map: Vec<Option<(usize, usize)>>,
    pub(crate) corners: Vec<Point>,
    pub(crate) first_seg: usize,
    pub(crate) dir: Vec2,
    /// Origine du premier glyphe et fin du dernier glyphe visible (ligne de base).
    pub(crate) origin: Point,
    pub(crate) end: Point,
    /// Taille du texte (espace utilisateur).
    pub(crate) size: f64,
    pub(crate) mcid: Option<i64>,
}

impl RawLine {
    fn text(&self) -> String {
        self.chars.iter().collect::<String>().trim_end().to_string()
    }
    fn up(&self) -> Vec2 {
        Vec2::new(-self.dir.y, self.dir.x)
    }
}

/// Filet vertical (bordure de cellule, séparateur de colonnes), espace utilisateur PDF.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VRule {
    pub(crate) x: f64,
    pub(crate) y0: f64,
    pub(crate) y1: f64,
}

/// Filet horizontal (bordure de ligne de tableau, soulignement de séparation).
#[derive(Debug, Clone, Copy)]
pub(crate) struct HRule {
    pub(crate) y: f64,
    pub(crate) x0: f64,
    pub(crate) x1: f64,
}

/// Filets de la page.
#[derive(Default)]
pub(crate) struct Rules {
    pub(crate) v: Vec<VRule>,
    pub(crate) h: Vec<HRule>,
}

impl Rules {
    /// Un filet horizontal sépare-t-il les lignes de base `a` (au-dessus) et `b` ?
    /// On exclut la bande proche de chaque ligne de base (soulignement du texte, ~0,14 em).
    fn h_between(&self, a: Point, b: Point, x0: f64, x1: f64, size: f64) -> bool {
        let (lo, hi) = (a.y.min(b.y), a.y.max(b.y));
        let pad = (size * 0.25).max(0.5);
        self.h.iter().any(|r| r.y > lo + pad && r.y < hi - pad && r.x0 < x1 && r.x1 > x0)
    }
}

/// Filets verticaux tracés sur la page : traits (`m`/`l` puis `S`) et rectangles tracés
/// ou très fins (`re`). Ils séparent les cellules d'un tableau, même serrées.
/// Les formes pleines larges (fonds colorés, pilules de code arrondies, surlignages) sont
/// ignorées **sous-tracé par sous-tracé** : un tracé composé de plusieurs `re` fins
/// (bordures de tableau) reste reconnu comme filets, tandis qu'une pilule arrondie pleine
/// (> 2,5 pt × 2,5 pt) est ignorée.
pub(crate) fn page_rules(ops: &[lopdf::content::Operation]) -> Rules {
    let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));
    let mut ctm = Affine::IDENTITY;
    let mut stack = Vec::new();
    let mut pending: Vec<(Point, Point, bool)> = Vec::new(); // (a, b, sous-tracé large)
    let mut sub_segs: Vec<(Point, Point)> = Vec::new();
    let mut sub_pts: Vec<Point> = Vec::new();
    let mut current: Option<Point> = None;
    let mut out = Rules::default();

    let flush_subpath = |sub_segs: &mut Vec<(Point, Point)>, sub_pts: &mut Vec<Point>, pending: &mut Vec<(Point, Point, bool)>| {
        if sub_segs.is_empty() {
            sub_pts.clear();
            return;
        }
        let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        for p in sub_pts.drain(..) {
            x0 = x0.min(p.x);
            x1 = x1.max(p.x);
            y0 = y0.min(p.y);
            y1 = y1.max(p.y);
        }
        let wide = (x1 - x0) > 2.5 && (y1 - y0) > 2.5;
        for (a, b) in sub_segs.drain(..) {
            pending.push((a, b, wide));
        }
    };

    for op in ops {
        let n: Vec<f64> = op.operands.iter().filter_map(num).collect();
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or(Affine::IDENTITY),
            "cm" if n.len() == 6 => ctm *= Affine::new([n[0], n[1], n[2], n[3], n[4], n[5]]),
            "m" if n.len() == 2 => {
                flush_subpath(&mut sub_segs, &mut sub_pts, &mut pending);
                let p = ctm * Point::new(n[0], n[1]);
                sub_pts.push(p);
                current = Some(p);
            }
            "l" if n.len() == 2 => {
                let p = ctm * Point::new(n[0], n[1]);
                sub_pts.push(p);
                if let Some(c) = current {
                    sub_segs.push((c, p));
                }
                current = Some(p);
            }
            "c" if n.len() == 6 => {
                let p = ctm * Point::new(n[4], n[5]);
                sub_pts.push(ctm * Point::new(n[0], n[1]));
                sub_pts.push(ctm * Point::new(n[2], n[3]));
                sub_pts.push(p);
                current = Some(p);
            }
            "v" | "y" if n.len() == 4 => {
                let p = ctm * Point::new(n[2], n[3]);
                sub_pts.push(ctm * Point::new(n[0], n[1]));
                sub_pts.push(p);
                current = Some(p);
            }
            "re" if n.len() == 4 => {
                flush_subpath(&mut sub_segs, &mut sub_pts, &mut pending);
                let (x, y, w, h) = (n[0], n[1], n[2], n[3]);
                let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(a, b)| ctm * Point::new(a, b));
                let ux = (pts[1] - pts[0]).hypot();
                let uy = (pts[3] - pts[0]).hypot();
                let wide = ux > 2.5 && uy > 2.5;
                for i in 0..4 {
                    pending.push((pts[i], pts[(i + 1) % 4], wide));
                }
                current = None;
            }
            "S" | "s" | "B" | "B*" | "b" | "b*" | "f" | "F" | "f*" => {
                flush_subpath(&mut sub_segs, &mut sub_pts, &mut pending);
                let stroked = matches!(op.operator.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*");
                for (a, b, wide) in pending.drain(..) {
                    // Un rectangle ou une forme pleine large (fond arrondi, surlignage…) n'est pas un filet.
                    if wide && !stroked {
                        continue;
                    }
                    if (a.x - b.x).abs() < 1.0 && (a.y - b.y).abs() > 4.0 {
                        out.v.push(VRule { x: (a.x + b.x) / 2.0, y0: a.y.min(b.y), y1: a.y.max(b.y) });
                    } else if (a.y - b.y).abs() < 1.0 && (a.x - b.x).abs() > 4.0 {
                        out.h.push(HRule { y: (a.y + b.y) / 2.0, x0: a.x.min(b.x), x1: a.x.max(b.x) });
                    }
                }
                current = None;
            }
            "n" => {
                pending.clear();
                sub_segs.clear();
                sub_pts.clear();
                current = None;
            }
            _ => {}
        }
    }
    out
}

/// Numéro de contenu balisé (`/MCID`) actif pour chaque opérateur de texte. Dans un PDF
/// balisé (Word, LibreOffice), chaque cellule de tableau a le sien.
pub(crate) fn marked_ids(ops: &[lopdf::content::Operation]) -> HashMap<usize, i64> {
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

fn dawal_span_of_op(op_index: usize, spans: &[DawalTextSpan]) -> Option<usize> {
    spans.iter().position(|s| op_index >= s.start_op && op_index <= s.end_op)
}

fn dawal_span_of_line(line: &RawLine, segs: &[Segment], spans: &[DawalTextSpan]) -> Option<usize> {
    dawal_span_of_op(segs[line.first_seg].op_index, spans)
}

fn dawal_span_of_block(block: &[usize], lines: &[RawLine], segs: &[Segment], spans: &[DawalTextSpan]) -> Option<usize> {
    let first = *block.first()?;
    dawal_span_of_line(&lines[first], segs, spans)
}

fn effective_block_text(
    lines: &[RawLine],
    block: &[usize],
    segs: &[Segment],
    spans: &[DawalTextSpan],
) -> String {
    if let Some(si) = dawal_span_of_block(block, lines, segs, spans) {
        return spans[si].spec.text.clone();
    }
    block_text(lines, block)
}

fn active_dawal_spans(doc: &Document, page_id: lopdf::ObjectId, ops: &[lopdf::content::Operation], page: usize) -> Vec<DawalTextSpan> {
    let cur_rot = page_rotation_deg(doc, page_id);
    find_dawal_text_spans(ops, page).into_iter().filter(|s| s.rot == cur_rot).collect()
}

fn dawal_obj_ranges(ops: &[lopdf::content::Operation], page: usize) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = find_dawal_obj_spans(ops, page).into_iter().map(|(s, e, _)| (s, e)).collect();
    ranges.extend(find_dawal_hf_spans(ops).into_iter().map(|(s, e, _)| (s, e)));
    ranges
}

fn op_inside_ranges(op_index: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(s, e)| op_index >= s && op_index <= e)
}

/// Découpe les segments de texte de la page en lignes.
pub(crate) fn group_lines(
    segs: &[Segment],
    rules: &[VRule],
    mcids: &HashMap<usize, i64>,
    parents: &HashMap<i64, lopdf::ObjectId>,
) -> Vec<RawLine> {
    group_lines_with_spans(segs, rules, mcids, parents, &[], &[])
}

fn group_lines_with_spans(
    segs: &[Segment],
    rules: &[VRule],
    mcids: &HashMap<usize, i64>,
    parents: &HashMap<i64, lopdf::ObjectId>,
    dawal_spans: &[DawalTextSpan],
    skip_ranges: &[(usize, usize)],
) -> Vec<RawLine> {
    let mut lines: Vec<RawLine> = Vec::new();
    let mut prev: Option<(Point, Point, Vec2, f64)> = None;
    let mut prev_mcid: Option<i64> = None;
    let mut prev_span: Option<usize> = None;
    for (si, s) in segs.iter().enumerate() {
        // Ne jamais exposer le texte invisible (`3 Tr`, couche OCR consultable) ni le texte
        // interne d'un objet composite `/DawalObj` (ex. tableau Dawal atomique).
        if s.invisible || op_inside_ranges(s.op_index, skip_ranges) {
            prev = None;
            prev_mcid = None;
            prev_span = None;
            continue;
        }
        let cur_span = dawal_span_of_op(s.op_index, dawal_spans);
        let up = Vec2::new(-s.dir.y, s.dir.x) * s.size_dev;
        for (ui, u) in s.units.iter().enumerate() {
            let Unit::Code { text, .. } = u else { continue };
            let Some((o, e)) = s.geo[ui] else { continue };
            if text.is_empty() {
                continue;
            }
            let mut new_line = true;
            if let Some((po, pend, pdir, psize)) = prev {
                let delta = o - pend;
                let along = delta.dot(pdir);
                let step = (o - po).dot(pdir);
                let across = delta.cross(pdir).abs();
                let size = psize.max(s.size_dev);
                let line = lines.last_mut().expect("ligne en cours");
                let horizontal = pdir.y.abs() < 1e-3 && pdir.x > 0.0;
                let mcid = mcids.get(&s.op_index).copied();
                // Autre élément balisé (cellule voisine) séparé par un blanc net.
                // Si l'arbre de structure indique que deux MCID appartiennent au même bloc
                // (ex. lien ou code inline dans un paragraphe), on ne coupe pas la ligne.
                let other_block = match (mcid, prev_mcid) {
                    (Some(a), Some(b)) if a != b => match (parents.get(&a), parents.get(&b)) {
                        (Some(pa), Some(pb)) => pa != pb,
                        _ => true,
                    },
                    _ => false,
                };
                let other_cell = other_block && along > size * 0.3;
                let other_dawal = cur_span != prev_span;
                let split = other_dawal || other_cell || (horizontal && rule_between(rules, pend, o, size));
                let forward_ok = along >= -size * 0.5 || (step > 0.0 && step <= size * COLUMN_GAP);
                if !split && across <= size * 0.6 && forward_ok && along <= size * COLUMN_GAP {
                    new_line = false;
                    let last_space = line.chars.last().is_some_and(|c| c.is_whitespace());
                    if along > size * 0.18 && !last_space && !text.starts_with(char::is_whitespace) {
                        line.chars.push(' ');
                        line.map.push(None);
                    }
                }
            }
            if new_line {
                // Un espace isolé en tout début de ligne ou de cellule est ignoré sans
                // rattacher la suite à la ligne précédente.
                if text.chars().all(char::is_whitespace) {
                    prev = None;
                    prev_mcid = None;
                    prev_span = None;
                    continue;
                }
                lines.push(RawLine {
                    chars: Vec::new(),
                    map: Vec::new(),
                    corners: Vec::new(),
                    first_seg: si,
                    dir: s.dir,
                    origin: o,
                    end: e,
                    size: s.size_dev,
                    mcid: mcids.get(&s.op_index).copied(),
                });
            }
            let line = lines.last_mut().expect("ligne en cours");
            for c in text.chars() {
                line.chars.push(if c == '\u{0}' { ' ' } else { c });
                line.map.push(Some((si, ui)));
            }
            if !text.chars().all(char::is_whitespace) {
                line.corners.extend([o - up * 0.21, e - up * 0.21, o + up * 0.79, e + up * 0.79]);
                line.end = e;
            }
            prev = Some((o, e, s.dir, s.size_dev));
            prev_mcid = mcids.get(&s.op_index).copied();
            prev_span = cur_span;
        }
    }
    lines.retain(|l| !l.corners.is_empty() && l.chars.iter().any(|c| !c.is_whitespace()));
    lines
}

/// Segment représentatif d'une ligne : celui qui porte le plus de lettres/chiffres (évite
/// qu'un emoji, une puce ou un symbole en début de ligne impose sa police à tout le bloc).
fn dominant_seg(line: &RawLine, segs: &[Segment]) -> usize {
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for (c, m) in line.chars.iter().zip(&line.map) {
        if c.is_alphanumeric()
            && let Some((si, _)) = m
        {
            *counts.entry(*si).or_default() += 1;
        }
    }
    // Regroupe par nom de police de ressource pour élire la police majoritaire, puis prend
    // le premier segment de cette police dans la ligne.
    let mut by_font: HashMap<&[u8], (usize, usize)> = HashMap::new();
    for (&si, &n) in &counts {
        let entry = by_font.entry(segs[si].font.name.as_slice()).or_insert((0, si));
        entry.0 += n;
        entry.1 = entry.1.min(si);
    }
    by_font.into_values().max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1))).map(|(_, si)| si).unwrap_or(line.first_seg)
}

/// Couleur de remplissage active au moment de chaque opérateur de texte.
pub(crate) fn fill_colors(ops: &[lopdf::content::Operation]) -> HashMap<usize, u32> {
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

pub(crate) fn base_font_names(doc: &Document, page_id: lopdf::ObjectId) -> HashMap<Vec<u8>, String> {
    doc.get_page_fonts(page_id)
        .map(|fonts| {
            fonts
                .into_iter()
                .map(|(res, font)| {
                    let base = font.get(b"BaseFont").and_then(Object::as_name).ok().filter(|n| !n.is_empty());
                    let desc_name = font
                        .get_deref(b"FontDescriptor", doc)
                        .and_then(Object::as_dict)
                        .ok()
                        .and_then(|d| {
                            d.get(b"FontName")
                                .and_then(Object::as_name)
                                .ok()
                                .map(|n| String::from_utf8_lossy(n).into_owned())
                                .or_else(|| match d.get(b"FontFamily") {
                                    Ok(Object::String(s, _)) => Some(if s.starts_with(&[0xFE, 0xFF]) {
                                        let units: Vec<u16> =
                                            s[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                                        String::from_utf16_lossy(&units)
                                    } else {
                                        String::from_utf8_lossy(s).into_owned()
                                    }),
                                    Ok(Object::Name(n)) => Some(String::from_utf8_lossy(n).into_owned()),
                                    _ => None,
                                })
                        });
                    let base = base
                        .map(|n| String::from_utf8_lossy(n).into_owned())
                        .or(desc_name)
                        .unwrap_or_default();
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
    let rules = page_rules(&prep.operations);
    let parents = mcid_parents(&doc, page_id);
    for (index, line) in group_lines(&prep.segs, &rules.v, &marked_ids(&prep.operations), &parents).into_iter().enumerate() {
        let seg = &prep.segs[dominant_seg(&line, &prep.segs)];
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
    let parents = mcid_parents(&doc, page_id);
    let lines = group_lines(&prep.segs, &page_rules(&prep.operations).v, &marked_ids(&prep.operations), &parents);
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
    let change = apply_edits(prep, &[Edit { from, to, text }], Some(&scope), &[])?;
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

// ---------------------------------------------------------------------------
// Paragraphes (étape 2 du plan) : plusieurs lignes éditées comme un seul bloc, avec
// retour à la ligne automatique dans la largeur d'origine.
// ---------------------------------------------------------------------------

/// Un paragraphe éditable : une ou plusieurs lignes consécutives de même style.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    pub page: usize,
    /// Numéro du paragraphe dans la page.
    pub index: usize,
    /// Texte du paragraphe, lignes jointes par des espaces (coupures de mots recollées).
    pub text: String,
    /// Cadre du paragraphe (points PDF, origine en haut à gauche de la page affichée).
    pub rect: TextRect,
    /// Nombre de lignes.
    pub line_count: usize,
    /// Interligne en points (distance entre deux lignes de base).
    pub leading: f32,
    pub font_size: f32,
    pub font_name: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub family: u8,
    pub color: u32,
    pub background_color: Option<u32>,
    pub align: TextAlign,
    pub line_spacing: f32,
    pub char_spacing: f32,
    /// `true` si la zone a été créée ou restylée par Dawal (`/DawalText`), donc rééditable sans perte.
    pub is_dawal_box: bool,
    pub angle: f32,
    /// Fragments riches individuels si le bloc utilise une mise en forme partielle.
    pub spans: Vec<TextSpanRun>,
}

/// Remonte les balises inline (`Span`, `Link`, `Code`…) jusqu'à l'élément bloc parent,
/// afin que les liens ou morceaux de code dans un même paragraphe partagent le même bloc.
fn block_ancestor(doc: &Document, mut id: lopdf::ObjectId) -> lopdf::ObjectId {
    const INLINE: &[&[u8]] = &[b"Span", b"Link", b"Code", b"Quote", b"Reference", b"Sub", b"Sup", b"Em", b"Strong", b"Annot"];
    for _ in 0..8 {
        let Ok(dict) = doc.get_dictionary(id) else { break };
        let is_inline = dict.get(b"S").and_then(Object::as_name).is_ok_and(|s| INLINE.contains(&s));
        if !is_inline {
            break;
        }
        let Ok(Object::Reference(parent)) = dict.get(b"P") else { break };
        id = *parent;
    }
    id
}

/// Élément de structure (paragraphe, cellule…) de chaque MCID de la page, d'après
/// l'arbre de structure d'un PDF balisé (`/StructParents` → `/ParentTree`).
pub(crate) fn mcid_parents(doc: &Document, page_id: lopdf::ObjectId) -> HashMap<i64, lopdf::ObjectId> {
    let mut out = HashMap::new();
    let deref = |o: &Object| -> Option<Object> {
        match o {
            Object::Reference(id) => doc.get_object(*id).ok().cloned(),
            other => Some(other.clone()),
        }
    };
    let Some(key) = doc.get_dictionary(page_id).ok().and_then(|p| p.get(b"StructParents").ok()).and_then(|o| o.as_i64().ok())
    else {
        return out;
    };
    let Some(tree) = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"StructTreeRoot").ok())
        .and_then(deref)
        .and_then(|r| r.as_dict().ok().and_then(|d| d.get(b"ParentTree").ok().cloned()))
        .and_then(|t| deref(&t))
    else {
        return out;
    };
    // Parcours de l'arbre de nombres (/Nums, /Kids) jusqu'à la clé de la page.
    let mut stack = vec![tree];
    let mut guard = 0;
    while let Some(node) = stack.pop() {
        guard += 1;
        if guard > 10_000 {
            break;
        }
        let Ok(dict) = node.as_dict() else { continue };
        if let Some(nums) = dict.get(b"Nums").ok().and_then(|n| deref(n)).and_then(|n| n.as_array().ok().cloned()) {
            for pair in nums.chunks(2) {
                if pair.len() == 2 && pair[0].as_i64().ok() == Some(key) {
                    if let Some(arr) = deref(&pair[1]).and_then(|a| a.as_array().ok().cloned()) {
                        for (mcid, elem) in arr.iter().enumerate() {
                            if let Object::Reference(id) = elem {
                                out.insert(mcid as i64, block_ancestor(doc, *id));
                            }
                        }
                    }
                    return out;
                }
            }
        }
        if let Some(kids) = dict.get(b"Kids").ok().and_then(|k| deref(k)).and_then(|k| k.as_array().ok().cloned()) {
            stack.extend(kids.iter().filter_map(|k| deref(k)));
        }
    }
    out
}

fn same_rgb(a: u32, b: u32) -> bool {
    let dr = ((a >> 16) & 0xFF).abs_diff((b >> 16) & 0xFF);
    let dg = ((a >> 8) & 0xFF).abs_diff((b >> 8) & 0xFF);
    let db = (a & 0xFF).abs_diff(b & 0xFF);
    dr <= 36 && dg <= 36 && db <= 36
}

/// Regroupe les lignes (dans l'ordre du flux) en paragraphes. Dans un PDF balisé, deux
/// lignes de deux éléments de structure différents ne sont jamais réunies.
/// Les lignes appartenant à une même zone `/DawalText` forment toujours un bloc unique.
fn group_blocks(
    lines: &[RawLine],
    segs: &[Segment],
    fonts: &std::collections::BTreeMap<Vec<u8>, crate::replace::FontInfo<'_>>,
    colors: &HashMap<usize, u32>,
    parents: &HashMap<i64, lopdf::ObjectId>,
    rules: &Rules,
    dawal_spans: &[DawalTextSpan],
) -> Vec<Vec<usize>> {
    let style_of = |l: &RawLine| -> (bool, bool, u32) {
        let seg = &segs[dominant_seg(l, segs)];
        let fb = fonts.get(&seg.font.name).map(|f| f.fallback);
        let bold = fb.is_some_and(|f| f.bold);
        let italic = fb.is_some_and(|f| f.italic);
        let color = colors.get(&seg.op_index).copied().unwrap_or(0);
        (bold, italic, color)
    };
    let styles: Vec<(bool, bool, u32)> = lines.iter().map(style_of).collect();
    let line_spans: Vec<Option<usize>> = lines.iter().map(|l| dawal_span_of_line(l, segs, dawal_spans)).collect();
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for (i, cur) in lines.iter().enumerate() {
        let cur_span = line_spans[i];
        if let Some(si) = cur_span {
            if let Some(k) = (0..blocks.len()).rev().find(|&k| line_spans[blocks[k][0]] == Some(si)) {
                blocks[k].push(i);
            } else {
                blocks.push(vec![i]);
            }
            continue;
        }
        let (cur_bold, cur_italic, cur_color) = styles[i];
        // Le bloc précédent d'abord, puis les autres (une ligne ajoutée par Dawal est écrite
        // à la fin du flux, loin de son paragraphe).
        let fits = |block: &Vec<usize>| {
            let prev_idx = *block.last().expect("bloc non vide");
            if line_spans[prev_idx].is_some() {
                return false;
            }
            let prev = &lines[prev_idx];
            let (prev_bold, prev_italic, prev_color) = styles[prev_idx];
            let same_style = prev_bold == cur_bold && prev_italic == cur_italic && same_rgb(prev_color, cur_color);
            let same_dir = (prev.dir - cur.dir).hypot() < 1e-3;
            let size = prev.size.max(cur.size);
            let same_size = (prev.size - cur.size).abs() <= size * 0.12;
            let down = (prev.origin - cur.origin).dot(prev.up());
            let step_ok = down >= size * 0.9 && down <= size * 2.15;
            // Interligne régulier dans le paragraphe.
            let regular = block.len() < 2 || {
                let a = &lines[block[block.len() - 2]];
                let first = (a.origin - prev.origin).dot(prev.up());
                (first - down).abs() <= first * 0.15 + 0.5
            };
            let (a0, a1) = (prev.origin.to_vec2().dot(prev.dir), prev.end.to_vec2().dot(prev.dir));
            let (b0, b1) = (cur.origin.to_vec2().dot(prev.dir), cur.end.to_vec2().dot(prev.dir));
            let center_a = (a0 + a1) * 0.5;
            let center_b = (b0 + b1) * 0.5;
            let aligned = (a0 - b0).abs() < size * 1.5
                || (center_a - center_b).abs() < size * 1.2
                || (a1 - b1).abs() < size * 1.2;
            let elem = |l: &RawLine| l.mcid.and_then(|m| parents.get(&m));
            let same_tag = !(elem(prev).is_some() && elem(cur).is_some() && elem(prev) != elem(cur));
            // Lignes d'un tableau : séparées par un filet horizontal.
            let ruled = rules.h_between(prev.origin, cur.origin, a0.min(b0), a1.max(b1), size);
            same_style && same_dir && same_size && step_ok && regular && aligned && same_tag && !ruled
        };
        if let Some(k) = (0..blocks.len()).rev().find(|&k| fits(&blocks[k])) {
            blocks[k].push(i);
        } else {
            blocks.push(vec![i]);
        }
    }
    blocks
}

/// Détermine si le passage de `prev` à `cur` dans un paragraphe est un retour automatique
/// de texte courant (à joindre par une espace) plutôt qu'un saut de ligne volontaire
/// (champ « Clé: valeur », titre, fin de phrase, ligne courte).
fn is_soft_wrap(prev: &RawLine, prev_text: &str, cur_text: &str, max_right: f64) -> bool {
    let pt = prev_text.trim_end();
    let ct = cur_text.trim_start();
    if pt.is_empty() || ct.is_empty() {
        return false;
    }
    if pt.ends_with(':') || pt.ends_with(';') {
        return false;
    }
    // Lignes structurées « Clé: valeur » (ex. Impression: numérique / Format: Standard / Papier: Autocollant)
    // gardent toujours leur saut de ligne pour éviter tout saut visuel à l'ouverture.
    let cur_looks_like_label = ct.split_once(':').is_some_and(|(lhs, _)| lhs.chars().count() <= 24);
    if cur_looks_like_label {
        return false;
    }
    let prev_right = prev.end.to_vec2().dot(prev.dir);
    let prev_left = prev.origin.to_vec2().dot(prev.dir);
    let block_w = (max_right - prev_left).max(1.0);
    let prev_w = (prev_right - prev_left).max(0.0);
    if prev_w < block_w * 0.80 {
        return false;
    }
    if ct.chars().next().is_some_and(char::is_lowercase) {
        return true;
    }
    let all_caps = |s: &str| {
        let mut letters = 0usize;
        let mut upper = 0usize;
        for c in s.chars().filter(|c| c.is_alphabetic()) {
            letters += 1;
            if c.is_uppercase() {
                upper += 1;
            }
        }
        letters >= 3 && upper == letters
    };
    if all_caps(pt) && all_caps(ct) {
        return false;
    }
    let ends_sentence = pt.ends_with('.') || pt.ends_with('!') || pt.ends_with('?');
    !ends_sentence && block_w >= prev.size * 18.0
}

/// Texte d'un paragraphe : joint par une espace uniquement les retours automatiques de
/// texte courant (et recolle les traits d'union de coupure), tout en préservant les sauts
/// de ligne volontaires (`\n`) des listes, fiches « Clé: valeur » et titres.
fn block_text(lines: &[RawLine], block: &[usize]) -> String {
    let max_right = block
        .iter()
        .map(|&i| lines[i].end.to_vec2().dot(lines[i].dir))
        .fold(f64::MIN, f64::max);
    let mut out = String::new();
    let mut prev_idx: Option<usize> = None;
    let mut prev_text = String::new();
    for &i in block {
        let t = lines[i].text();
        if out.is_empty() {
            out = t.clone();
        } else if out.ends_with('-') && t.starts_with(char::is_lowercase) && out.len() > 1 {
            let last_tok = out.rsplit(char::is_whitespace).next().unwrap_or("");
            if last_tok.contains("://") || last_tok.contains("www.") || last_tok.contains('/') {
                out.push_str(&t);
            } else {
                out.pop();
                out.push_str(&t);
            }
        } else if prev_idx.is_some_and(|p| is_soft_wrap(&lines[p], &prev_text, &t, max_right)) {
            out.push(' ');
            out.push_str(&t);
        } else {
            out.push('\n');
            out.push_str(&t);
        }
        prev_idx = Some(i);
        prev_text = t;
    }
    out
}

fn display_rect(to_display: Affine, corners: impl IntoIterator<Item = Point>) -> TextRect {
    let mut it = corners.into_iter().map(|c| to_display * c);
    let first = it.next().unwrap_or_default();
    let r = it.fold(Rect::from_points(first, first), |r, p| r.union_pt(p));
    TextRect { x: r.x0 as f32, y: r.y0 as f32, width: r.width() as f32, height: r.height() as f32 }
}

fn family_code_from_name(name: &str) -> u8 {
    let low = name.to_ascii_lowercase();
    if low.contains("courier") || low.contains("mono") || low.contains("consolas") || low.contains("cousine") {
        2
    } else if (low.contains("times")
        || low.contains("serif")
        || low.contains("georgia")
        || low.contains("cambria")
        || low.contains("garamond")
        || low.contains("palatino")
        || low.contains("tinos"))
        && !low.contains("sans")
    {
        1
    } else {
        0
    }
}

/// Paragraphes éditables de la page `page` (à partir de 0).
pub fn text_blocks(data: &[u8], page: usize) -> Result<Vec<TextBlock>> {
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
    let rules = page_rules(&prep.operations);
    let parents = mcid_parents(&doc, page_id);
    let dawal_spans = active_dawal_spans(&doc, page_id, &prep.operations, page);
    let obj_ranges = dawal_obj_ranges(&prep.operations, page);
    let lines = group_lines_with_spans(&prep.segs, &rules.v, &marked_ids(&prep.operations), &parents, &dawal_spans, &obj_ranges);
    let scale = (to_display * Point::new(0.0, 1.0) - to_display * Point::ORIGIN).hypot();
    let mut out = Vec::new();
    for (index, block) in
        group_blocks(&lines, &prep.segs, &prep.fonts, &colors, &parents, &rules, &dawal_spans).into_iter().enumerate()
    {
        let first = &lines[block[0]];
        let d = to_display * Point::new(first.dir.x, first.dir.y) - to_display * Point::ORIGIN;
        let angle = d.y.atan2(d.x).to_degrees() as f32;
        if let Some(si) = dawal_span_of_block(&block, &lines, &prep.segs, &dawal_spans) {
            let spec = &dawal_spans[si].spec;
            let ls = if spec.line_spacing.is_finite() && spec.line_spacing >= 0.85 {
                spec.line_spacing
            } else {
                1.32
            };
            out.push(TextBlock {
                page,
                index,
                text: spec.text.clone(),
                rect: spec.rect,
                line_count: block.len().max(spec.text.split('\n').count()),
                leading: spec.font_size * ls,
                font_size: spec.font_size,
                font_name: spec.font_family.clone(),
                bold: spec.bold,
                italic: spec.italic,
                underline: spec.underline,
                strikethrough: spec.strikethrough,
                family: family_code_from_name(&spec.font_family),
                color: spec.color,
                background_color: spec.background_color,
                align: spec.align,
                line_spacing: ls,
                char_spacing: spec.char_spacing,
                is_dawal_box: true,
                angle,
                spans: spec.spans.clone(),
            });
            continue;
        }
        let seg = &prep.segs[dominant_seg(first, &prep.segs)];
        let info = &prep.fonts[&seg.font.name];
        let leading = if block.len() > 1 {
            (first.origin - lines[block[1]].origin).dot(first.up())
        } else {
            first.size * 1.2
        };
        let font_size_disp = (seg.size_dev * scale) as f32;
        let leading_disp = (leading * scale) as f32;
        let line_spacing = if font_size_disp > 0.5 {
            (leading_disp / font_size_disp).clamp(0.9, 3.0)
        } else {
            1.32
        };
        out.push(TextBlock {
            page,
            index,
            text: block_text(&lines, &block),
            rect: display_rect(to_display, block.iter().flat_map(|&i| lines[i].corners.iter().copied())),
            line_count: block.len(),
            leading: leading_disp,
            font_size: font_size_disp,
            font_name: names.get(&seg.font.name).cloned().unwrap_or_default(),
            bold: info.fallback.bold,
            italic: info.fallback.italic,
            underline: false,
            strikethrough: false,
            family: info.fallback.family,
            color: colors.get(&seg.op_index).copied().unwrap_or(0),
            background_color: None,
            align: TextAlign::Left,
            line_spacing,
            char_spacing: (seg.tc * scale) as f32,
            is_dawal_box: false,
            angle,
            spans: Vec::new(),
        });
    }
    Ok(out)
}

/// Largeur (en em) de chaque caractère dans chaque police, mesurée sur les glyphes
/// fournis (plus petite valeur vue : l'espacement des mots des lignes justifiées est exclu).
fn measured_widths<'a>(segs: impl IntoIterator<Item = &'a Segment>) -> HashMap<(Vec<u8>, char), f64> {
    let mut out: HashMap<(Vec<u8>, char), f64> = HashMap::new();
    for s in segs {
        for (u, g) in s.units.iter().zip(&s.geo) {
            let (Unit::Code { text, .. }, Some((o, e))) = (u, g) else { continue };
            let mut chars = text.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { continue };
            let w = (*e - *o).dot(s.dir) / s.size_dev.max(1e-6);
            if w > 0.0 {
                let entry = out.entry((s.font.name.clone(), c)).or_insert(w);
                *entry = entry.min(w);
            }
        }
    }
    out
}

/// Coupe `text` en lignes : chaque ligne `i` dispose de `avail(i)` unités de largeur.
/// Les retours à la ligne explicites (`\n`) sont respectés.
fn wrap(text: &str, width_of: impl Fn(&str) -> f64, avail: impl Fn(usize) -> f64) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && width_of(&candidate) > avail(out.len()) {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        out.push(line);
    }
    out
}

/// Remplace le texte du paragraphe `index` de la page `page` par `new_text`, avec retour à
/// la ligne automatique dans la largeur du paragraphe d'origine (un paragraphe d'une seule
/// ligne ne revient à la ligne que sur un `\n` explicite).
pub fn replace_block(
    data: &[u8],
    page: usize,
    index: usize,
    expected: &str,
    new_text: &str,
) -> Result<(Vec<u8>, ReplaceReport)> {
    replace_block_in_box(data, page, index, expected, new_text, None, 0.0)
}

/// Variante de [`replace_block`] acceptant une largeur de cadre personnalisée (`max_width_pt`,
/// en points PDF affichés) et/ou un décalage horizontal du bord gauche (`dx_pt`, lorsque
/// l'utilisateur étire la poignée gauche du délimiteur de texte).
pub fn replace_block_in_box(
    data: &[u8],
    page: usize,
    index: usize,
    expected: &str,
    new_text: &str,
    max_width_pt: Option<f32>,
    dx_pt: f32,
) -> Result<(Vec<u8>, ReplaceReport)> {
    if !dx_pt.is_finite() || max_width_pt.is_some_and(|w| !w.is_finite() || w <= 0.0) {
        return Err(DawalError::Edit("dimensions de bloc invalides".into()));
    }
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = page_id_at(&doc, page)?;
    let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
    let to_display: Affine = pdf.pages().get(page).map(|p| p.initial_transform(true).to_kurbo()).unwrap_or_default();
    let display_scale = (to_display * Point::new(0.0, 1.0) - to_display * Point::ORIGIN).hypot().max(1e-6);

    let Some(prep) = prepare_page(&doc, page_id)? else {
        return Err(DawalError::Edit("contenu de la page illisible".into()));
    };
    let rules = page_rules(&prep.operations);
    let parents = mcid_parents(&doc, page_id);
    let colors = fill_colors(&prep.operations);
    let dawal_spans = active_dawal_spans(&doc, page_id, &prep.operations, page);
    let obj_ranges = dawal_obj_ranges(&prep.operations, page);
    let lines = group_lines_with_spans(&prep.segs, &rules.v, &marked_ids(&prep.operations), &parents, &dawal_spans, &obj_ranges);
    let blocks = group_blocks(&lines, &prep.segs, &prep.fonts, &colors, &parents, &rules, &dawal_spans);
    let block = blocks
        .get(index)
        .filter(|b| {
            effective_block_text(&lines, b, &prep.segs, &dawal_spans) == expected
                || block_text(&lines, b) == expected
        })
        .ok_or_else(|| DawalError::Edit("le paragraphe a changé depuis la sélection : réessayez".into()))?
        .clone();
    let new_text = new_text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
    let shifted_left = dx_pt.abs() >= 0.5;
    if let Some(si) = dawal_span_of_block(&block, &lines, &prep.segs, &dawal_spans) {
        let span = &dawal_spans[si];
        let width_changed = max_width_pt.is_some_and(|w| (w - span.spec.rect.width).abs() >= 0.5);
        if new_text == span.spec.text && !width_changed && !shifted_left {
            return Ok((data.to_vec(), ReplaceReport::default()));
        }
        let mut updated = span.spec.clone();
        if new_text != span.spec.text && !updated.spans.is_empty() {
            remap_spans_text(&mut updated.spans, &span.spec.text, &new_text);
        }
        updated.text = new_text;
        if shifted_left {
            updated.rect.x += dx_pt;
        }
        if let Some(w) = max_width_pt {
            updated.rect.width = w.max(updated.font_size * 2.5);
        }
        updated.rect.height = 0.0;
        let out = replace_dawal_text_box(data, page, span.start_op, span.end_op, &updated)?;
        return Ok((out, ReplaceReport { replaced: 1, pages: vec![page], ..ReplaceReport::default() }));
    }
    if new_text == expected && max_width_pt.is_none() && !shifted_left {
        return Ok((data.to_vec(), ReplaceReport::default()));
    }

    let first = &lines[block[0]];
    let last = &lines[*block.last().expect("bloc")];
    let seg = &prep.segs[dominant_seg(first, &prep.segs)];
    let info = &prep.fonts[&seg.font.name];
    let block_seg_indices: std::collections::HashSet<usize> =
        block.iter().flat_map(|&li| lines[li].map.iter().flatten().map(|(s, _)| *s)).collect();
    let block_widths = measured_widths(block_seg_indices.iter().map(|&si| &prep.segs[si]));
    let page_widths = measured_widths(prep.segs.iter());
    let size = first.size;
    let th_est = if (0.70..=1.30).contains(&seg.th) { seg.th } else { 1.0 };
    let raw_width_of = |t: &str| -> f64 {
        t.chars()
            .map(|c| {
                let key = (seg.font.name.clone(), c);
                block_widths
                    .get(&key)
                    .copied()
                    .or_else(|| page_widths.get(&key).copied().map(|w| w.max(info.fallback.width(c) as f64 / 1000.0 * th_est)))
                    .unwrap_or(info.fallback.width(c) as f64 / 1000.0 * th_est)
                    * size
            })
            .sum()
    };
    // Calibre sur la largeur réelle mesurée de la première ligne (inclut l'espacement entre mots).
    let first_real_w = (first.end - first.origin).dot(first.dir);
    let first_raw_w = raw_width_of(&first.text());
    let width_scale = if first_raw_w > 1.0 && first_real_w > 1.0 {
        (first_real_w / first_raw_w).clamp(0.95, 1.12)
    } else {
        1.0
    };
    let width_of = |t: &str| -> f64 { raw_width_of(t) * width_scale };
    // Largeur disponible : cadre personnalisé si redimensionné, sinon bord droit d'origine.
    let right = block.iter().map(|&i| lines[i].end.to_vec2().dot(first.dir)).fold(f64::MIN, f64::max);
    let start_of = |k: usize| lines[block[k]].origin.to_vec2().dot(first.dir);
    let body_start = lines[block[1.min(block.len() - 1)]].origin.to_vec2().dot(first.dir);
    let wrapped: Vec<String> = if let Some(custom_w_pt) = max_width_pt {
        let custom_w = ((custom_w_pt as f64) / display_scale).max(size * 2.0);
        wrap(&new_text, &width_of, |_| custom_w + size * 0.05)
    } else if block.len() == 1 {
        new_text.split('\n').map(str::to_string).collect()
    } else {
        // Petite tolérance : la ligne la plus large d'origine doit tenir.
        wrap(&new_text, &width_of, |k| {
            let start = if k < block.len() { start_of(k) } else { body_start };
            right - start + size * 0.05
        })
    };

    let leading = if block.len() > 1 { (first.origin - lines[block[1]].origin).dot(first.up()) } else { size * 1.2 };
    let last_seg = &prep.segs[dominant_seg(last, &prep.segs)];
    let color = colors.get(&last_seg.op_index).copied().unwrap_or(0);
    let safe_th = |th: f64| if (0.70..=1.30).contains(&th) { th } else { 1.0 };

    let mut edits = Vec::new();
    let mut extra = Vec::new();

    if shifted_left {
        // Poignée gauche déplacée : on efface les anciennes lignes et on réécrit le bloc
        // aligné sur la nouvelle marge gauche en une seule étape atomique.
        let to_user = to_display.inverse();
        let delta_user = (to_user * Point::new(dx_pt as f64, 0.0)) - (to_user * Point::ORIGIN);
        for &li in &block {
            let line = &lines[li];
            let first_m = line.map.iter().flatten().next().copied();
            let last_m = line.map.iter().rev().flatten().next().copied();
            if let (Some(from), Some(to)) = (first_m, last_m) {
                edits.push(Edit { from, to, text: String::new() });
            }
        }
        let linear = {
            let c = seg.matrix.as_coeffs();
            Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
        };
        let th = safe_th(seg.th);
        for (k, text) in wrapped.iter().enumerate() {
            if text.is_empty() {
                continue;
            }
            let p = first.origin + delta_user - first.up() * (leading * k as f64);
            extra.push(NewText {
                font: seg.font.clone(),
                matrix: Affine::translate(p.to_vec2()) * linear,
                th,
                tc: seg.tc,
                color,
                text: text.clone(),
            });
        }
    } else {
        // Lignes existantes : réécrites (partie changée seulement) ou effacées.
        for (k, &li) in block.iter().enumerate() {
            let line = &lines[li];
            let shown = line.text().chars().count();
            let mut new: Vec<char> = wrapped.get(k).map(|t| t.chars().collect()).unwrap_or_default();
            if k < wrapped.len() {
                new.extend_from_slice(&line.chars[shown..]);
            }
            if let Some((a, b, text)) = changed_span(&line.chars, &line.map, &new)
                && let (Some(from), Some(to)) = (line.map[a], line.map[b - 1])
            {
                edits.push(Edit { from, to, text });
            }
        }
        // Lignes supplémentaires, sous la dernière, alignées sur le corps du paragraphe.
        let linear = {
            let c = last_seg.matrix.as_coeffs();
            Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
        };
        let th = safe_th(last_seg.th);
        for (n, text) in wrapped.iter().enumerate().skip(block.len()) {
            let down = leading * (n + 1 - block.len()) as f64;
            let along = body_start - last.origin.to_vec2().dot(first.dir);
            let p = last.origin - last.up() * down + last.dir * along;
            extra.push(NewText {
                font: last_seg.font.clone(),
                matrix: Affine::translate(p.to_vec2()) * linear,
                th,
                tc: last_seg.tc,
                color,
                text: text.clone(),
            });
        }
    }

    if edits.is_empty() && extra.is_empty() {
        return Ok((data.to_vec(), ReplaceReport::default()));
    }
    edits.sort_by_key(|e| e.from);

    let scope: std::collections::HashSet<usize> =
        block.iter().flat_map(|&i| lines[i].map.iter().flatten().map(|(s, _)| *s)).collect();
    let change = apply_edits(prep, &edits, Some(&scope), &extra)?;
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

/// Supprime entièrement un paragraphe (`index`) de la page `page`.
pub fn delete_block(data: &[u8], page: usize, index: usize, expected: &str) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = page_id_at(&doc, page)?;
    let Some(prep) = prepare_page(&doc, page_id)? else {
        return Err(DawalError::Edit("contenu de la page illisible".into()));
    };
    let rules = page_rules(&prep.operations);
    let parents = mcid_parents(&doc, page_id);
    let colors = fill_colors(&prep.operations);
    let dawal_spans = active_dawal_spans(&doc, page_id, &prep.operations, page);
    let obj_ranges = dawal_obj_ranges(&prep.operations, page);
    let lines = group_lines_with_spans(&prep.segs, &rules.v, &marked_ids(&prep.operations), &parents, &dawal_spans, &obj_ranges);
    let blocks = group_blocks(&lines, &prep.segs, &prep.fonts, &colors, &parents, &rules, &dawal_spans);
    let block = blocks
        .get(index)
        .filter(|b| {
            effective_block_text(&lines, b, &prep.segs, &dawal_spans) == expected
                || block_text(&lines, b) == expected
        })
        .ok_or_else(|| DawalError::Edit("le paragraphe a changé depuis la sélection : réessayez".into()))?
        .clone();

    if let Some(si) = dawal_span_of_block(&block, &lines, &prep.segs, &dawal_spans) {
        let span = &dawal_spans[si];
        return remove_op_range_from_page(data, page, span.start_op, span.end_op);
    }

    let mut edits = Vec::new();
    for &li in &block {
        let line = &lines[li];
        let first_m = line.map.iter().flatten().next().copied();
        let last_m = line.map.iter().rev().flatten().next().copied();
        if let (Some(from), Some(to)) = (first_m, last_m) {
            edits.push(Edit { from, to, text: String::new() });
        }
    }
    if edits.is_empty() {
        return Ok(data.to_vec());
    }
    edits.sort_by_key(|e| e.from);
    let scope: std::collections::HashSet<usize> =
        block.iter().flat_map(|&i| lines[i].map.iter().flatten().map(|(s, _)| *s)).collect();
    let change = apply_edits(prep, &edits, Some(&scope), &[])?;
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    apply_page_change(&mut inc, page_id, change)?;
    let mut out = Vec::with_capacity(data.len() + 4096);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

/// Déplace un paragraphe (`index`) de `(dx_pt, dy_pt)` en coordonnées affichées (points PDF,
/// origine en haut à gauche), en conservant sa police, sa taille et sa couleur d'origine.
pub fn move_block(
    data: &[u8],
    page: usize,
    index: usize,
    expected: &str,
    dx_pt: f32,
    dy_pt: f32,
) -> Result<Vec<u8>> {
    if !dx_pt.is_finite() || !dy_pt.is_finite() {
        return Err(DawalError::Edit("déplacement invalide (coordonnées non finies)".into()));
    }
    if dx_pt.abs() < 0.25 && dy_pt.abs() < 0.25 {
        return Ok(data.to_vec());
    }
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = page_id_at(&doc, page)?;
    let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
    let to_display: Affine = pdf.pages().get(page).map(|p| p.initial_transform(true).to_kurbo()).unwrap_or_default();
    let to_user = to_display.inverse();
    let delta_user = (to_user * Point::new(dx_pt as f64, dy_pt as f64)) - (to_user * Point::ORIGIN);

    let Some(prep) = prepare_page(&doc, page_id)? else {
        return Err(DawalError::Edit("contenu de la page illisible".into()));
    };
    let rules = page_rules(&prep.operations);
    let parents = mcid_parents(&doc, page_id);
    let colors = fill_colors(&prep.operations);
    let dawal_spans = active_dawal_spans(&doc, page_id, &prep.operations, page);
    let obj_ranges = dawal_obj_ranges(&prep.operations, page);
    let lines = group_lines_with_spans(&prep.segs, &rules.v, &marked_ids(&prep.operations), &parents, &dawal_spans, &obj_ranges);
    let blocks = group_blocks(&lines, &prep.segs, &prep.fonts, &colors, &parents, &rules, &dawal_spans);
    let block = blocks
        .get(index)
        .filter(|b| {
            effective_block_text(&lines, b, &prep.segs, &dawal_spans) == expected
                || block_text(&lines, b) == expected
        })
        .ok_or_else(|| DawalError::Edit("le paragraphe a changé depuis la sélection : réessayez".into()))?
        .clone();

    if let Some(si) = dawal_span_of_block(&block, &lines, &prep.segs, &dawal_spans) {
        let span = &dawal_spans[si];
        let mut updated = span.spec.clone();
        updated.rect.x += dx_pt;
        updated.rect.y += dy_pt;
        return replace_dawal_text_box(data, page, span.start_op, span.end_op, &updated);
    }

    let safe_th = |th: f64| if (0.70..=1.30).contains(&th) { th } else { 1.0 };
    let mut edits = Vec::new();
    let mut extra = Vec::new();
    for &li in &block {
        let line = &lines[li];
        let first_m = line.map.iter().flatten().next().copied();
        let last_m = line.map.iter().rev().flatten().next().copied();
        if let (Some(from), Some(to)) = (first_m, last_m) {
            edits.push(Edit { from, to, text: String::new() });
        }
        let seg = &prep.segs[dominant_seg(line, &prep.segs)];
        let color = colors.get(&seg.op_index).copied().unwrap_or(0);
        let linear = {
            let c = seg.matrix.as_coeffs();
            Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0])
        };
        let p = line.origin + delta_user;
        let text = line.text();
        if !text.is_empty() {
            extra.push(NewText {
                font: seg.font.clone(),
                matrix: Affine::translate(p.to_vec2()) * linear,
                th: safe_th(seg.th),
                tc: seg.tc,
                color,
                text,
            });
        }
    }
    if edits.is_empty() {
        return Ok(data.to_vec());
    }
    edits.sort_by_key(|e| e.from);
    let scope: std::collections::HashSet<usize> =
        block.iter().flat_map(|&i| lines[i].map.iter().flatten().map(|(s, _)| *s)).collect();
    let change = apply_edits(prep, &edits, Some(&scope), &extra)?;
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    apply_page_change(&mut inc, page_id, change)?;
    let mut out = Vec::with_capacity(data.len() + 4096);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

/// Remplace le texte ET le style (police, taille, gras, italique, souligné, barré, couleur…)
/// d'un paragraphe existant `index` à son emplacement exact.
pub fn restyle_block(
    data: &[u8],
    page: usize,
    index: usize,
    expected: &str,
    spec: &crate::annotate::RichTextBox,
) -> Result<Vec<u8>> {
    let mut normalized = spec.clone();
    normalized.page = page;
    // Si le bloc est une zone `/DawalText`, on la remplace atomiquement à sa position dans
    // le flux (conserve le Z-order et supprime fond/souligné/barré sans laisser de résidu).
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = page_id_at(&doc, page)?;
    if let Some(prep) = prepare_page(&doc, page_id)? {
        let rules = page_rules(&prep.operations);
        let parents = mcid_parents(&doc, page_id);
        let colors = fill_colors(&prep.operations);
        let dawal_spans = active_dawal_spans(&doc, page_id, &prep.operations, page);
        let obj_ranges = dawal_obj_ranges(&prep.operations, page);
        let lines = group_lines_with_spans(&prep.segs, &rules.v, &marked_ids(&prep.operations), &parents, &dawal_spans, &obj_ranges);
        let blocks = group_blocks(&lines, &prep.segs, &prep.fonts, &colors, &parents, &rules, &dawal_spans);
        if let Some(block) = blocks.get(index).filter(|b| {
            effective_block_text(&lines, b, &prep.segs, &dawal_spans) == expected
                || block_text(&lines, b) == expected
        }) && let Some(si) = dawal_span_of_block(block, &lines, &prep.segs, &dawal_spans)
        {
            let span = &dawal_spans[si];
            if is_noop_restyle(&span.spec, &normalized) {
                return Ok(data.to_vec());
            }
            return replace_dawal_text_box(data, page, span.start_op, span.end_op, &normalized);
        }
    }
    let erased = delete_block(data, page, index, expected)?;
    if normalized.text.trim().is_empty() && normalized.spans.iter().all(|s| s.text.trim().is_empty()) {
        return Ok(erased);
    }
    crate::annotate::add_text_box(&erased, &normalized)
}

fn effective_spans_for_compare(spec: &crate::annotate::RichTextBox) -> Vec<TextSpanRun> {
    if !spec.spans.is_empty() {
        spec.spans.iter().filter(|s| !s.text.is_empty()).cloned().collect()
    } else if !spec.text.is_empty() {
        vec![TextSpanRun {
            text: spec.text.clone(),
            font_family: spec.font_family.clone(),
            font_size: spec.font_size,
            bold: spec.bold,
            italic: spec.italic,
            underline: spec.underline,
            strikethrough: spec.strikethrough,
            color: spec.color,
            background_color: None,
            char_spacing: spec.char_spacing,
        }]
    } else {
        Vec::new()
    }
}

fn spans_approx_eq(a: &[TextSpanRun], b: &[TextSpanRun]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).all(|(x, y)| {
        x.text == y.text
            && x.font_family == y.font_family
            && (x.font_size - y.font_size).abs() < 0.01
            && x.bold == y.bold
            && x.italic == y.italic
            && x.underline == y.underline
            && x.strikethrough == y.strikethrough
            && x.color == y.color
            && x.background_color == y.background_color
            && (x.char_spacing - y.char_spacing).abs() < 0.01
    })
}

fn is_noop_restyle(old: &crate::annotate::RichTextBox, new: &crate::annotate::RichTextBox) -> bool {
    let old_spans = effective_spans_for_compare(old);
    let new_spans = effective_spans_for_compare(new);
    old.text == new.text
        && old.font_family == new.font_family
        && (old.font_size - new.font_size).abs() < 0.01
        && old.bold == new.bold
        && old.italic == new.italic
        && old.underline == new.underline
        && old.strikethrough == new.strikethrough
        && old.color == new.color
        && old.background_color == new.background_color
        && old.align == new.align
        && (old.line_spacing - new.line_spacing).abs() < 0.01
        && (old.char_spacing - new.char_spacing).abs() < 0.01
        && (old.rect.x - new.rect.x).abs() < 0.25
        && (old.rect.y - new.rect.y).abs() < 0.25
        && (old.rect.width - new.rect.width).abs() < 0.5
        && spans_approx_eq(&old_spans, &new_spans)
}

/// Adapte `spans` après une modification de texte brut (préfixe/suffixe commun),
/// en conservant le style de chaque caractère inchangé.
fn remap_spans_text(spans: &mut Vec<TextSpanRun>, old_text: &str, new_text: &str) {
    let old_chars: Vec<char> = old_text.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();
    let span_chars_total: usize = spans.iter().map(|s| s.text.chars().count()).sum();
    if span_chars_total != old_chars.len() {
        spans.clear();
        return;
    }
    let prefix = old_chars.iter().zip(&new_chars).take_while(|(a, b)| a == b).count();
    let max_suffix = old_chars.len().min(new_chars.len()) - prefix;
    let suffix = old_chars
        .iter()
        .rev()
        .zip(new_chars.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    let del_start = prefix;
    let del_end = old_chars.len() - suffix;
    let ins_text: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();

    // Déroule caractère par caractère avec son style d'origine.
    let mut styled: Vec<(char, usize)> = Vec::with_capacity(old_chars.len());
    for (si, s) in spans.iter().enumerate() {
        for ch in s.text.chars() {
            styled.push((ch, si));
        }
    }
    if spans.is_empty() || styled.is_empty() {
        spans.clear();
        return;
    }
    let ins_style = if del_start < styled.len() {
        styled[del_start].1
    } else if del_start > 0 {
        styled[del_start - 1].1
    } else {
        0
    };
    let mut rebuilt: Vec<(char, usize)> = Vec::with_capacity(new_chars.len());
    rebuilt.extend_from_slice(&styled[..del_start]);
    for ch in ins_text.chars() {
        rebuilt.push((ch, ins_style));
    }
    rebuilt.extend_from_slice(&styled[del_end..]);

    let templates = spans.clone();
    spans.clear();
    for (ch, si) in rebuilt {
        if let Some(last) = spans.last_mut()
            && last.font_family == templates[si].font_family
            && (last.font_size - templates[si].font_size).abs() < 0.01
            && last.bold == templates[si].bold
            && last.italic == templates[si].italic
            && last.underline == templates[si].underline
            && last.strikethrough == templates[si].strikethrough
            && last.color == templates[si].color
            && last.background_color == templates[si].background_color
            && (last.char_spacing - templates[si].char_spacing).abs() < 0.01
        {
            last.text.push(ch);
        } else {
            let mut run = templates[si].clone();
            run.text = ch.to_string();
            spans.push(run);
        }
    }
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
