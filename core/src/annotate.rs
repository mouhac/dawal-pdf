//! Outils riches d'édition et de création PDF (façon Adobe Acrobat Pro) :
//! - zones de texte formaté (police, taille, gras, italique, souligné, barré, couleur, fond, alignement),
//! - surlignage transparent, soulignement, barré, formes (rectangle, ellipse, ligne, flèche) et
//!   coloriage / dessin à main levée (y compris signatures vectorielles multi-traits),
//! - tableaux complets (en-tête, couleurs, zébrage, bordures, retour à la ligne automatique par cellule),
//! - insertion d'images (PNG avec transparence, JPEG, WebP, BMP) et signatures image,
//! - ajout / suppression de pages sur un document ouvert.
//!
//! Toutes les coordonnées sont exprimées en **points PDF affichés** (origine en haut à gauche,
//! rotation de page déjà appliquée), comme [`crate::text::TextRect`] et [`crate::images::PageImage`].
//! Chaque opération produit une mise à jour incrémentale propre pour préserver l'intégrité du PDF
//! et s'intégrer directement à l'historique Annuler / Rétablir de [`crate::PdfDocument`].

use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point};
use image::ImageFormat;
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Encoding, IncrementalDocument, Object, ObjectId, Stream, StringFormat, dictionary};
use unicode_normalization::UnicodeNormalization;

use crate::create::{CreateOrientation, CreatePageFormat};
use crate::error::{DawalError, Result};
use crate::fonts::{EmbedPlan, FontRequest, find_system_font};
use crate::text::TextRect;

/// Alignement horizontal d'un bloc de texte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Zone de texte mise en forme à ajouter sur une page.
#[derive(Debug, Clone, PartialEq)]
pub struct RichTextBox {
    pub page: usize,
    /// Position et largeur (la hauteur minimale sert si un fond est demandé).
    pub rect: TextRect,
    pub text: String,
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// Couleur du texte (`0xRRGGBB`).
    pub color: u32,
    /// Couleur de fond optionnelle (`0xRRGGBB`).
    pub background_color: Option<u32>,
    pub align: TextAlign,
    /// Facteur d'interligne (ex. `1.32` par défaut, de `0.9` à `3.0`).
    pub line_spacing: f32,
    /// Espacement supplémentaire entre caractères en points PDF (`0.0` par défaut).
    pub char_spacing: f32,
}

/// Type de forme, d'annotation ou de tracé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    /// Surligneur semi-transparent (mode produit `/Multiply` : le texte dessous reste net).
    Highlight,
    /// Trait de soulignement coloré au bas du rectangle.
    Underline,
    /// Trait barré coloré au milieu du rectangle.
    Strikethrough,
    /// Rectangle (contour et/ou remplissage).
    Rectangle,
    /// Ellipse / cercle (contour et/ou remplissage).
    Ellipse,
    /// Segment de droite du coin (x, y) vers (x + width, y + height), ou premier/dernier point de `strokes[0]`.
    Line,
    /// Flèche (segment + pointe triangulaire).
    Arrow,
    /// Tracé à main levée (coloriage, pinceau, signature manuscrite multi-traits).
    Freehand,
}

/// Forme, surlignage, coloriage ou signature vectorielle à ajouter sur une page.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeSpec {
    pub page: usize,
    pub kind: ShapeKind,
    /// Rectangle englobant en points PDF affichés (origine en haut à gauche).
    pub rect: TextRect,
    /// Liste de tracés `(x, y)` pour `Freehand`, `Line` ou `Arrow`.
    pub strokes: Vec<Vec<(f32, f32)>>,
    /// Couleur de contour / trait (`0xRRGGBB`).
    pub stroke_color: Option<u32>,
    /// Couleur de remplissage (`0xRRGGBB`).
    pub fill_color: Option<u32>,
    /// Épaisseur du trait en points PDF.
    pub stroke_width: f32,
    /// Opacité (`0.05` à `1.0`).
    pub opacity: f32,
}

/// Tableau complet à insérer sur une page.
#[derive(Debug, Clone, PartialEq)]
pub struct TableSpec {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// Contenu des cellules : `rows[ligne][colonne]`.
    pub rows: Vec<Vec<String>>,
    /// Poids relatifs des colonnes (vide = colonnes égales).
    pub col_weights: Vec<f32>,
    /// La première ligne est mise en forme comme en-tête (gras + fond dédié).
    pub header_row: bool,
    pub header_bg: u32,
    pub header_text_color: u32,
    /// Fond des cellules normales (si `None`, transparent).
    pub cell_bg: Option<u32>,
    /// Fond alterné une ligne sur deux (zébrage).
    pub zebra_bg: Option<u32>,
    pub border_color: u32,
    pub border_width: f32,
    pub font_family: String,
    pub font_size: f32,
    pub text_color: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub cell_padding: f32,
}

// ---------------------------------------------------------------------------
// Polices & mesure de texte
// ---------------------------------------------------------------------------

enum RichFont {
    Embedded { plan: EmbedPlan, widths: HashMap<char, f64> },
    Standard { resource: Vec<u8>, base_name: &'static str, bold: bool },
}

impl RichFont {
    fn open(family: &str, bold: bool, italic: bool, resource: Vec<u8>) -> Self {
        let req = FontRequest::from_family_style(family, bold, italic);
        if let Some(sys) = find_system_font(&req) {
            return Self::Embedded { plan: EmbedPlan::new(sys, resource), widths: HashMap::new() };
        }
        let fam_low = family.to_ascii_lowercase();
        let base_name = if fam_low.contains("courier") || fam_low.contains("mono") || fam_low.contains("cousine") {
            match (bold, italic) {
                (true, true) => "Courier-BoldOblique",
                (true, false) => "Courier-Bold",
                (false, true) => "Courier-Oblique",
                (false, false) => "Courier",
            }
        } else if fam_low.contains("times")
            || fam_low.contains("serif")
            || fam_low.contains("georgia")
            || fam_low.contains("cambria")
            || fam_low.contains("palatino")
            || fam_low.contains("tinos")
        {
            match (bold, italic) {
                (true, true) => "Times-BoldItalic",
                (true, false) => "Times-Bold",
                (false, true) => "Times-Italic",
                (false, false) => "Times-Roman",
            }
        } else {
            match (bold, italic) {
                (true, true) => "Helvetica-BoldOblique",
                (true, false) => "Helvetica-Bold",
                (false, true) => "Helvetica-Oblique",
                (false, false) => "Helvetica",
            }
        };
        Self::Standard { resource, base_name, bold }
    }

    fn resource(&self) -> &[u8] {
        match self {
            Self::Embedded { plan, .. } => &plan.resource,
            Self::Standard { resource, .. } => resource,
        }
    }

    fn char_width_em(&mut self, c: char) -> f64 {
        match self {
            Self::Embedded { plan, widths } => *widths.entry(c).or_insert_with(|| {
                let mut buf = [0u8; 4];
                let s = c.encode_utf8(&mut buf);
                plan.font()
                    .glyphs(s)
                    .and_then(|g| g.first().map(|(_, _, w)| *w as f64 / 1000.0))
                    .unwrap_or(0.55)
            }),
            Self::Standard { bold, .. } => fallback_char_width_em(c, *bold),
        }
    }

    fn text_width(&mut self, s: &str, size: f64) -> f64 {
        s.chars().map(|c| self.char_width_em(c) * size).sum()
    }

    fn encode_object(&mut self, text: &str) -> Object {
        let normalized: String = text.nfc().collect();
        match self {
            Self::Embedded { plan, .. } => {
                if let Some(enc) = plan.encode(&normalized) {
                    return Object::String(enc.codes, StringFormat::Hexadecimal);
                }
                let mut clean = String::with_capacity(normalized.len());
                let mut buf = [0u8; 4];
                for ch in normalized.chars() {
                    let s = ch.encode_utf8(&mut buf);
                    if plan.font().glyphs(s).is_some() {
                        clean.push(ch);
                    } else {
                        clean.push('?');
                    }
                }
                let codes = plan.encode(&clean).map(|e| e.codes).unwrap_or_default();
                Object::String(codes, StringFormat::Hexadecimal)
            }
            Self::Standard { .. } => {
                let win = Encoding::SimpleEncoding(b"WinAnsiEncoding");
                let mut bytes = Vec::with_capacity(normalized.len());
                let mut buf = [0u8; 4];
                for ch in normalized.chars() {
                    let enc = win.string_to_bytes(ch.encode_utf8(&mut buf));
                    if enc.is_empty() {
                        bytes.push(b'?');
                    } else {
                        bytes.extend_from_slice(&enc);
                    }
                }
                Object::String(bytes, StringFormat::Literal)
            }
        }
    }

    fn build_object(&self, doc: &mut Document) -> Result<Option<ObjectId>> {
        match self {
            Self::Embedded { plan, .. } => {
                if plan.is_empty() {
                    return Ok(None);
                }
                let id = plan
                    .build(doc)
                    .map_err(|e| DawalError::Edit(format!("intégration de police impossible : {e}")))?;
                Ok(Some(id))
            }
            Self::Standard { base_name, .. } => Ok(Some(doc.add_object(dictionary! {
                "Type" => "Font",
                "Subtype" => "Type1",
                "BaseFont" => *base_name,
                "Encoding" => "WinAnsiEncoding",
            }))),
        }
    }
}

fn fallback_char_width_em(c: char, bold: bool) -> f64 {
    let base = std::iter::once(c).nfd().next().unwrap_or(c);
    let w = match base {
        ' ' | '!' | ',' | '.' | '/' | ':' | ';' | 'I' | '[' | '\\' | ']' | 'f' | 't' => 278.0,
        '"' => 355.0,
        '\'' => 191.0,
        '(' | ')' | '-' | '`' | 'r' => 333.0,
        '*' => 389.0,
        '+' | '<' | '=' | '>' | '~' => 584.0,
        '%' => 889.0,
        '&' | 'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' => 667.0,
        '@' => 1015.0,
        'C' | 'D' | 'H' | 'N' | 'R' | 'U' | 'w' => 722.0,
        'F' | 'T' | 'Z' => 611.0,
        'G' | 'O' | 'Q' => 778.0,
        'J' | 'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' => 500.0,
        'L' => 556.0,
        'M' | 'm' => 833.0,
        'W' => 944.0,
        'i' | 'j' | 'l' => 222.0,
        _ => 556.0,
    };
    (w * if bold { 1.06 } else { 1.0 }) / 1000.0
}

fn sanitize(s: &str) -> String {
    s.trim_start_matches('\u{FEFF}')
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ")
        .nfc()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect()
}

fn wrap_lines(text: &str, font: &mut RichFont, size: f64, max_w: f64, char_spacing: f64) -> Vec<String> {
    let clean = sanitize(text);
    let max_w = max_w.max(size * 1.5);
    let cs = char_spacing;
    let measure = |s: &str, f: &mut RichFont| -> f64 {
        let count = s.chars().count();
        f.text_width(s, size) + cs * (count.saturating_sub(1) as f64)
    };
    let space_w = font.char_width_em(' ') * size + cs;
    let mut out = Vec::new();
    for para in clean.split('\n') {
        if para.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0.0;
        for word in para.split(' ') {
            if word.is_empty() {
                if cur_w + space_w <= max_w {
                    cur.push(' ');
                    cur_w += space_w;
                }
                continue;
            }
            let word_w = measure(word, font);
            let need_space = !cur.is_empty() && !cur.ends_with(' ');
            let add_w = word_w + if need_space { space_w } else if !cur.is_empty() { cs } else { 0.0 };
            if cur_w + add_w <= max_w {
                if need_space {
                    cur.push(' ');
                }
                cur.push_str(word);
                cur_w += add_w;
                continue;
            }
            if !cur.trim().is_empty() {
                out.push(std::mem::take(&mut cur));
                cur_w = 0.0;
            } else {
                cur.clear();
                cur_w = 0.0;
            }
            if word_w <= max_w {
                cur.push_str(word);
                cur_w = word_w;
            } else {
                for ch in word.chars() {
                    let cw = font.char_width_em(ch) * size + if cur.is_empty() { 0.0 } else { cs };
                    if !cur.is_empty() && cur_w + cw > max_w {
                        out.push(std::mem::take(&mut cur));
                        cur_w = 0.0;
                    }
                    cur.push(ch);
                    cur_w += cw;
                }
            }
        }
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

// ---------------------------------------------------------------------------
// Opérations PDF & helpers de transformation
// ---------------------------------------------------------------------------

fn rgb(color: u32) -> (f64, f64, f64) {
    let r = ((color >> 16) & 0xFF) as f64 / 255.0;
    let g = ((color >> 8) & 0xFF) as f64 / 255.0;
    let b = (color & 0xFF) as f64 / 255.0;
    (r, g, b)
}

fn fill_rgb_op(color: u32) -> Operation {
    let (r, g, b) = rgb(color);
    Operation::new("rg", vec![Object::Real(r), Object::Real(g), Object::Real(b)])
}

fn stroke_rgb_op(color: u32) -> Operation {
    let (r, g, b) = rgb(color);
    Operation::new("RG", vec![Object::Real(r), Object::Real(g), Object::Real(b)])
}

fn push_rect_path(ops: &mut Vec<Operation>, to_user: Affine, x: f64, y: f64, w: f64, h: f64) {
    let pts = [
        to_user * Point::new(x, y),
        to_user * Point::new(x + w, y),
        to_user * Point::new(x + w, y + h),
        to_user * Point::new(x, y + h),
    ];
    ops.push(Operation::new("m", vec![Object::Real(pts[0].x), Object::Real(pts[0].y)]));
    for p in &pts[1..] {
        ops.push(Operation::new("l", vec![Object::Real(p.x), Object::Real(p.y)]));
    }
    ops.push(Operation::new("h", vec![]));
}

fn push_ellipse_path(ops: &mut Vec<Operation>, to_user: Affine, x: f64, y: f64, w: f64, h: f64) {
    const K: f64 = 0.5522847498;
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let rx = w / 2.0;
    let ry = h / 2.0;
    let ox = rx * K;
    let oy = ry * K;
    let pt = |px: f64, py: f64| to_user * Point::new(px, py);
    let p0 = pt(cx + rx, cy);
    ops.push(Operation::new("m", vec![Object::Real(p0.x), Object::Real(p0.y)]));
    let segs = [
        (pt(cx + rx, cy + oy), pt(cx + ox, cy + ry), pt(cx, cy + ry)),
        (pt(cx - ox, cy + ry), pt(cx - rx, cy + oy), pt(cx - rx, cy)),
        (pt(cx - rx, cy - oy), pt(cx - ox, cy - ry), pt(cx, cy - ry)),
        (pt(cx + ox, cy - ry), pt(cx + rx, cy - oy), pt(cx + rx, cy)),
    ];
    for (c1, c2, end) in segs {
        ops.push(Operation::new(
            "c",
            vec![
                Object::Real(c1.x),
                Object::Real(c1.y),
                Object::Real(c2.x),
                Object::Real(c2.y),
                Object::Real(end.x),
                Object::Real(end.y),
            ],
        ));
    }
    ops.push(Operation::new("h", vec![]));
}

fn push_line(ops: &mut Vec<Operation>, to_user: Affine, x0: f64, y0: f64, x1: f64, y1: f64) {
    let a = to_user * Point::new(x0, y0);
    let b = to_user * Point::new(x1, y1);
    ops.push(Operation::new("m", vec![Object::Real(a.x), Object::Real(a.y)]));
    ops.push(Operation::new("l", vec![Object::Real(b.x), Object::Real(b.y)]));
    ops.push(Operation::new("S", vec![]));
}

fn push_text_line(
    ops: &mut Vec<Operation>,
    to_user: Affine,
    x: f64,
    baseline_y: f64,
    font_res: &[u8],
    font_size: f64,
    encoded: Object,
) {
    let origin = to_user * Point::new(x, baseline_y);
    let right = (to_user * Point::new(x + 1.0, baseline_y)) - origin;
    // Dans l'espace affiché, Y descend ; l'axe vertical ascendant du texte correspond donc à -Y.
    let up = (to_user * Point::new(x, baseline_y - 1.0)) - origin;
    ops.push(Operation::new("BT", vec![]));
    ops.push(Operation::new("Tf", vec![Object::Name(font_res.to_vec()), Object::Real(font_size)]));
    ops.push(Operation::new(
        "Tm",
        vec![
            Object::Real(right.x),
            Object::Real(right.y),
            Object::Real(up.x),
            Object::Real(up.y),
            Object::Real(origin.x),
            Object::Real(origin.y),
        ],
    ));
    ops.push(Operation::new("Tj", vec![encoded]));
    ops.push(Operation::new("ET", vec![]));
}

// ---------------------------------------------------------------------------
// Intégration propre dans une page existante (IncrementalDocument)
// ---------------------------------------------------------------------------

struct PageOverlayContext {
    inc: IncrementalDocument,
    page_id: ObjectId,
    to_user: Affine,
    resources: Dictionary,
}

impl PageOverlayContext {
    fn open(data: &[u8], page: usize) -> Result<Self> {
        let doc = Document::load_mem(data)?;
        if doc.is_encrypted() {
            return Err(DawalError::Encrypted);
        }
        let page_id = doc
            .get_pages()
            .into_values()
            .nth(page)
            .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))?;
        let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
        let to_display: Affine = pdf.pages().get(page).map(|p| p.initial_transform(true).to_kurbo()).unwrap_or_default();
        let to_user = to_display.inverse();
        let resources = merged_page_resources(&doc, page_id);
        let inc = IncrementalDocument::create_from(data.to_vec(), doc);
        Ok(Self { inc, page_id, to_user, resources })
    }

    fn alloc_name(&self, category: &[u8], prefix: &str) -> Vec<u8> {
        let existing = self.resources.get(category).and_then(Object::as_dict).ok();
        let mut n = 1usize;
        loop {
            let cand = format!("{prefix}{n}").into_bytes();
            if existing.is_none_or(|d| !d.has(&cand)) {
                return cand;
            }
            n += 1;
        }
    }

    fn add_resource(&mut self, category: &[u8], name: Vec<u8>, id: ObjectId) {
        let mut sub = self.resources.get(category).and_then(Object::as_dict).cloned().unwrap_or_default();
        sub.set(name, Object::Reference(id));
        self.resources.set(category.to_vec(), Object::Dictionary(sub));
    }

    fn add_ext_gstate(&mut self, opacity: f32, multiply: bool) -> Vec<u8> {
        let alpha = (opacity.clamp(0.02, 1.0)) as f64;
        let mut dict = dictionary! {
            "Type" => "ExtGState",
            "ca" => Object::Real(alpha),
            "CA" => Object::Real(alpha),
        };
        if multiply {
            dict.set("BM", Object::Name(b"Multiply".to_vec()));
        }
        let gs_id = self.inc.new_document.add_object(dict);
        let name = self.alloc_name(b"ExtGState", "DawalGS");
        self.add_resource(b"ExtGState", name.clone(), gs_id);
        name
    }

    fn finish(mut self, overlay_ops: Vec<Operation>) -> Result<Vec<u8>> {
        let mut wrapped = Vec::with_capacity(overlay_ops.len() + 2);
        wrapped.push(Operation::new("q", vec![]));
        wrapped.extend(overlay_ops);
        wrapped.push(Operation::new("Q", vec![]));

        let mut overlay_stream = Stream::new(Dictionary::new(), Content { operations: wrapped }.encode()?);
        let _ = overlay_stream.compress();
        let overlay_id = self.inc.new_document.add_object(overlay_stream);

        // Récupère les flux /Contents existants sans les modifier.
        // Pour éviter d'empiler indéfiniment des paires q/Q (limite ISO 32000 = 28 niveaux),
        // on n'enveloppe le flux d'origine qu'une seule fois (marqué `%dawal-q`) puis on
        // ajoute simplement chaque nouveau flux autonome `q … Q` à la suite.
        let prev_doc = self.inc.get_prev_documents();
        let existing_refs = existing_content_refs(prev_doc, self.page_id);
        let already_wrapped = existing_refs.first().is_some_and(|id| {
            prev_doc
                .get_object(*id)
                .and_then(Object::as_stream)
                .is_ok_and(|s| s.content.starts_with(b"%dawal-q"))
        });
        let new_contents = if existing_refs.is_empty() {
            Object::Reference(overlay_id)
        } else if already_wrapped {
            let mut arr: Vec<Object> = existing_refs.into_iter().map(Object::Reference).collect();
            arr.push(Object::Reference(overlay_id));
            Object::Array(arr)
        } else {
            let q_id = self.inc.new_document.add_object(Stream::new(Dictionary::new(), b"%dawal-q\nq\n".to_vec()));
            let big_q_id = self.inc.new_document.add_object(Stream::new(Dictionary::new(), b"\nQ\n".to_vec()));
            let mut arr = Vec::with_capacity(existing_refs.len() + 3);
            arr.push(Object::Reference(q_id));
            for id in existing_refs {
                arr.push(Object::Reference(id));
            }
            arr.push(Object::Reference(big_q_id));
            arr.push(Object::Reference(overlay_id));
            Object::Array(arr)
        };

        self.inc.opt_clone_object_to_new_document(self.page_id)?;
        let res_id = self.inc.new_document.add_object(self.resources);
        let page_dict = self.inc.new_document.get_object_mut(self.page_id).and_then(Object::as_dict_mut)?;
        page_dict.set("Resources", Object::Reference(res_id));
        page_dict.set("Contents", new_contents);

        let mut out = Vec::with_capacity(self.inc.get_prev_documents_bytes().len() + 8192);
        self.inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
        Ok(out)
    }
}

/// Fusionne le dictionnaire `/Resources` propre de la page et ceux hérités des parents,
/// en déréférençant les sous-dictionnaires (`/Font`, `/XObject`, `/ExtGState`…) pour qu'on
/// puisse y ajouter des entrées sans toucher aux ressources partagées.
fn merged_page_resources(doc: &Document, page_id: ObjectId) -> Dictionary {
    let mut merged = Dictionary::new();
    let Ok((own, inherited)) = doc.get_page_resources(page_id) else {
        return merged;
    };
    let mut sources: Vec<&Dictionary> = inherited.iter().rev().filter_map(|id| doc.get_dictionary(*id).ok()).collect();
    if let Some(o) = own {
        sources.push(o);
    }
    for src in sources {
        for (k, v) in src.iter() {
            if matches!(k.as_slice(), b"Font" | b"XObject" | b"ExtGState" | b"ColorSpace" | b"Pattern" | b"Shading") {
                let mut target = merged.get(k).and_then(Object::as_dict).cloned().unwrap_or_default();
                let resolved = match v {
                    Object::Reference(id) => doc.get_dictionary(*id).ok(),
                    Object::Dictionary(d) => Some(d),
                    _ => None,
                };
                if let Some(sub) = resolved {
                    for (sk, sv) in sub.iter() {
                        target.set(sk.clone(), sv.clone());
                    }
                }
                merged.set(k.clone(), Object::Dictionary(target));
            } else {
                merged.set(k.clone(), v.clone());
            }
        }
    }
    merged
}

fn existing_content_refs(doc: &Document, page_id: ObjectId) -> Vec<ObjectId> {
    let Ok(page) = doc.get_dictionary(page_id) else { return Vec::new() };
    let Ok(contents) = page.get(b"Contents") else { return Vec::new() };
    match contents {
        Object::Reference(id) => match doc.get_object(*id) {
            Ok(Object::Array(arr)) => arr.iter().filter_map(|o| o.as_reference().ok()).collect(),
            Ok(Object::Stream(_)) => vec![*id],
            _ => Vec::new(),
        },
        Object::Array(arr) => arr.iter().filter_map(|o| o.as_reference().ok()).collect(),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 1. Zone de texte riche
// ---------------------------------------------------------------------------

/// Ajoute une zone de texte formaté sur une page (police, taille, gras, italique,
/// souligné, barré, couleur, fond et alignement).
pub fn add_text_box(data: &[u8], spec: &RichTextBox) -> Result<Vec<u8>> {
    if spec.text.trim().is_empty() {
        return Err(DawalError::NothingToDo);
    }
    if !spec.font_size.is_finite() || !(4.0..=200.0).contains(&spec.font_size) {
        return Err(DawalError::Edit("taille de police invalide (4 à 200 pt)".into()));
    }
    let mut ctx = PageOverlayContext::open(data, spec.page)?;
    let font_res = ctx.alloc_name(b"Font", "DawalF");
    let mut font = RichFont::open(&spec.font_family, spec.bold, spec.italic, font_res.clone());

    let size = spec.font_size as f64;
    let line_spacing = if spec.line_spacing.is_finite() && spec.line_spacing >= 0.85 {
        (spec.line_spacing as f64).clamp(0.85, 3.5)
    } else {
        1.32
    };
    let char_spacing = if spec.char_spacing.is_finite() {
        (spec.char_spacing as f64).clamp(-2.0, 20.0)
    } else {
        0.0
    };
    let leading = size * line_spacing;
    let pad = if spec.background_color.is_some() { 4.0 } else { 0.0 };
    let box_w = (spec.rect.width as f64).max(size * 3.0);
    let avail_w = (box_w - 2.0 * pad).max(size * 2.0);
    let lines = wrap_lines(&spec.text, &mut font, size, avail_w, char_spacing);
    let content_h = lines.len() as f64 * leading + 2.0 * pad;
    let box_h = (spec.rect.height as f64).max(content_h);

    let mut ops = Vec::new();
    let x0 = spec.rect.x as f64;
    let y0 = spec.rect.y as f64;

    if let Some(bg) = spec.background_color {
        ops.push(fill_rgb_op(bg));
        push_rect_path(&mut ops, ctx.to_user, x0, y0, box_w, box_h);
        ops.push(Operation::new("f", vec![]));
    }

    ops.push(fill_rgb_op(spec.color));
    ops.push(stroke_rgb_op(spec.color));
    if char_spacing.abs() > 0.001 {
        ops.push(Operation::new("Tc", vec![Object::Real(char_spacing)]));
    }
    let rule_w = (size * 0.065).clamp(0.5, 4.0);
    ops.push(Operation::new("w", vec![Object::Real(rule_w)]));

    for (idx, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let extra_cs = char_spacing * (line.chars().count().saturating_sub(1) as f64);
        let line_w = (font.text_width(line, size) + extra_cs).max(0.0);
        let dx = match spec.align {
            TextAlign::Left => x0 + pad,
            TextAlign::Center => x0 + pad + ((avail_w - line_w) / 2.0).max(0.0),
            TextAlign::Right => x0 + pad + (avail_w - line_w).max(0.0),
        };
        let baseline_y = y0 + pad + size * 0.88 + idx as f64 * leading;
        let encoded = font.encode_object(line);
        push_text_line(&mut ops, ctx.to_user, dx, baseline_y, font.resource(), size, encoded);
        if spec.underline {
            let uy = baseline_y + size * 0.14;
            push_line(&mut ops, ctx.to_user, dx, uy, dx + line_w, uy);
        }
        if spec.strikethrough {
            let sy = baseline_y - size * 0.28;
            push_line(&mut ops, ctx.to_user, dx, sy, dx + line_w, sy);
        }
    }

    if let Some(font_id) = font.build_object(&mut ctx.inc.new_document)? {
        ctx.add_resource(b"Font", font_res, font_id);
    }
    ctx.finish(ops)
}

// ---------------------------------------------------------------------------
// 2. Formes, surlignage, soulignement, coloriage & signatures vectorielles
// ---------------------------------------------------------------------------

/// Ajoute une annotation graphique (surligneur, souligné, barré, rectangle, ellipse,
/// ligne, flèche ou dessin à main levée / signature manuscrite).
pub fn add_shape(data: &[u8], spec: &ShapeSpec) -> Result<Vec<u8>> {
    let mut ctx = PageOverlayContext::open(data, spec.page)?;
    let mut ops = Vec::new();
    let opacity = spec.opacity.clamp(0.05, 1.0);
    let multiply = spec.kind == ShapeKind::Highlight;
    if opacity < 0.999 || multiply {
        let gs = ctx.add_ext_gstate(opacity, multiply);
        ops.push(Operation::new("gs", vec![Object::Name(gs)]));
    }

    let stroke_w = spec.stroke_width.clamp(0.4, 48.0) as f64;
    ops.push(Operation::new("w", vec![Object::Real(stroke_w)]));
    ops.push(Operation::new("J", vec![Object::Integer(1)])); // bouts arrondis
    ops.push(Operation::new("j", vec![Object::Integer(1)])); // jointures arrondies

    let x = spec.rect.x as f64;
    let y = spec.rect.y as f64;
    let w = spec.rect.width as f64;
    let h = spec.rect.height as f64;

    match spec.kind {
        ShapeKind::Highlight => {
            if w.abs() < 0.5 || h.abs() < 0.5 {
                return Err(DawalError::NothingToDo);
            }
            let color = spec.fill_color.or(spec.stroke_color).unwrap_or(0xFFE63B);
            ops.push(fill_rgb_op(color));
            push_rect_path(&mut ops, ctx.to_user, x, y, w, h);
            ops.push(Operation::new("f", vec![]));
        }
        ShapeKind::Underline => {
            if w.abs() < 0.5 {
                return Err(DawalError::NothingToDo);
            }
            let color = spec.stroke_color.or(spec.fill_color).unwrap_or(0xE5483B);
            ops.push(stroke_rgb_op(color));
            let ly = y + h.max(0.0);
            push_line(&mut ops, ctx.to_user, x, ly, x + w, ly);
        }
        ShapeKind::Strikethrough => {
            if w.abs() < 0.5 {
                return Err(DawalError::NothingToDo);
            }
            let color = spec.stroke_color.or(spec.fill_color).unwrap_or(0xE5483B);
            ops.push(stroke_rgb_op(color));
            let ly = y + h / 2.0;
            push_line(&mut ops, ctx.to_user, x, ly, x + w, ly);
        }
        ShapeKind::Rectangle | ShapeKind::Ellipse => {
            if w.abs() < 0.5 || h.abs() < 0.5 {
                return Err(DawalError::NothingToDo);
            }
            if let Some(fc) = spec.fill_color {
                ops.push(fill_rgb_op(fc));
            }
            if let Some(sc) = spec.stroke_color {
                ops.push(stroke_rgb_op(sc));
            }
            if spec.kind == ShapeKind::Rectangle {
                push_rect_path(&mut ops, ctx.to_user, x, y, w, h);
            } else {
                push_ellipse_path(&mut ops, ctx.to_user, x, y, w, h);
            }
            let paint = match (spec.fill_color.is_some(), spec.stroke_color.is_some()) {
                (true, true) => "B",
                (true, false) => "f",
                (false, true) => "S",
                (false, false) => return Err(DawalError::NothingToDo),
            };
            ops.push(Operation::new(paint, vec![]));
        }
        ShapeKind::Line | ShapeKind::Arrow => {
            let (x0, y0, x1, y1) = if let Some(first) = spec.strokes.first()
                && first.len() >= 2
            {
                let a = first[0];
                let b = first[first.len() - 1];
                (a.0 as f64, a.1 as f64, b.0 as f64, b.1 as f64)
            } else {
                (x, y, x + w, y + h)
            };
            let len = (x1 - x0).hypot(y1 - y0);
            if len < 0.5 {
                return Err(DawalError::NothingToDo);
            }
            let color = spec.stroke_color.or(spec.fill_color).unwrap_or(0xE5483B);
            ops.push(stroke_rgb_op(color));
            ops.push(fill_rgb_op(color));
            push_line(&mut ops, ctx.to_user, x0, y0, x1, y1);
            if spec.kind == ShapeKind::Arrow {
                let ux = (x1 - x0) / len;
                let uy = (y1 - y0) / len;
                let head = (stroke_w * 4.2).clamp(8.0, 24.0).min(len * 0.45);
                let wing = head * 0.55;
                let base_x = x1 - ux * head;
                let base_y = y1 - uy * head;
                let left = ctx.to_user * Point::new(base_x - uy * wing, base_y + ux * wing);
                let right = ctx.to_user * Point::new(base_x + uy * wing, base_y - ux * wing);
                let tip = ctx.to_user * Point::new(x1, y1);
                ops.push(Operation::new("m", vec![Object::Real(tip.x), Object::Real(tip.y)]));
                ops.push(Operation::new("l", vec![Object::Real(left.x), Object::Real(left.y)]));
                ops.push(Operation::new("l", vec![Object::Real(right.x), Object::Real(right.y)]));
                ops.push(Operation::new("h", vec![]));
                ops.push(Operation::new("f", vec![]));
            }
        }
        ShapeKind::Freehand => {
            let color = spec.stroke_color.or(spec.fill_color).unwrap_or(0x111827);
            ops.push(stroke_rgb_op(color));
            ops.push(fill_rgb_op(color));
            let mut drew = false;
            for stroke in &spec.strokes {
                if stroke.is_empty() {
                    continue;
                }
                drew = true;
                if stroke.len() == 1 {
                    let (px, py) = (stroke[0].0 as f64, stroke[0].1 as f64);
                    let r = (stroke_w / 2.0).max(0.5);
                    push_ellipse_path(&mut ops, ctx.to_user, px - r, py - r, r * 2.0, r * 2.0);
                    ops.push(Operation::new("f", vec![]));
                } else {
                    let p0 = ctx.to_user * Point::new(stroke[0].0 as f64, stroke[0].1 as f64);
                    ops.push(Operation::new("m", vec![Object::Real(p0.x), Object::Real(p0.y)]));
                    for &(sx, sy) in &stroke[1..] {
                        let p = ctx.to_user * Point::new(sx as f64, sy as f64);
                        ops.push(Operation::new("l", vec![Object::Real(p.x), Object::Real(p.y)]));
                    }
                    ops.push(Operation::new("S", vec![]));
                }
            }
            if !drew {
                return Err(DawalError::NothingToDo);
            }
        }
    }

    ctx.finish(ops)
}

// ---------------------------------------------------------------------------
// 3. Tableau
// ---------------------------------------------------------------------------

/// Insère un tableau mis en forme sur une page : en-tête stylisé, zébrage optionnel,
/// bordures nettes et retour à la ligne automatique dans chaque cellule.
pub fn add_table(data: &[u8], spec: &TableSpec) -> Result<Vec<u8>> {
    let row_count = spec.rows.len();
    let col_count = spec.rows.iter().map(Vec::len).max().unwrap_or(0);
    if row_count == 0 || col_count == 0 {
        return Err(DawalError::NothingToDo);
    }
    if !spec.font_size.is_finite() || !(6.0..=48.0).contains(&spec.font_size) {
        return Err(DawalError::Edit("taille de police de tableau invalide (6 à 48 pt)".into()));
    }
    let total_w = (spec.width as f64).max(col_count as f64 * 24.0);
    let col_widths: Vec<f64> = if spec.col_weights.len() == col_count {
        let sum: f64 = spec.col_weights.iter().map(|&w| (w as f64).max(0.05)).sum();
        spec.col_weights.iter().map(|&w| total_w * (w as f64).max(0.05) / sum).collect()
    } else {
        vec![total_w / col_count as f64; col_count]
    };

    let mut ctx = PageOverlayContext::open(data, spec.page)?;
    let body_res = ctx.alloc_name(b"Font", "DawalTF");
    let mut body_font = RichFont::open(&spec.font_family, spec.bold, spec.italic, body_res.clone());
    // Pré-réserve le nom de la police d'en-tête pour éviter toute collision avec `body_res`.
    let head_res = {
        let mut n = 1usize;
        let existing = ctx.resources.get(b"Font").and_then(Object::as_dict).ok();
        loop {
            let cand = format!("DawalTHF{n}").into_bytes();
            if cand != body_res && existing.is_none_or(|d| !d.has(&cand)) {
                break cand;
            }
            n += 1;
        }
    };
    let mut head_font = RichFont::open(&spec.font_family, true, spec.italic, head_res.clone());

    let size = spec.font_size as f64;
    let leading = size * 1.32;
    let pad = (spec.cell_padding as f64).clamp(2.0, 20.0);

    // Mesure et découpe chaque cellule pour calculer la hauteur exacte de chaque ligne.
    let mut wrapped_grid: Vec<Vec<Vec<String>>> = Vec::with_capacity(row_count);
    let mut row_heights: Vec<f64> = Vec::with_capacity(row_count);

    for (r, row) in spec.rows.iter().enumerate() {
        let is_header = spec.header_row && r == 0;
        let mut cells = Vec::with_capacity(col_count);
        let mut max_lines = 1usize;
        for (c, &cw) in col_widths.iter().enumerate() {
            let raw = row.get(c).map(String::as_str).unwrap_or("");
            let avail = (cw - 2.0 * pad).max(size * 1.5);
            let lines = if raw.trim().is_empty() {
                vec![String::new()]
            } else if is_header {
                wrap_lines(raw, &mut head_font, size, avail, 0.0)
            } else {
                wrap_lines(raw, &mut body_font, size, avail, 0.0)
            };
            max_lines = max_lines.max(lines.len());
            cells.push(lines);
        }
        wrapped_grid.push(cells);
        row_heights.push(max_lines as f64 * leading + 2.0 * pad);
    }

    let mut ops = Vec::new();
    let x0 = spec.x as f64;
    let y0 = spec.y as f64;
    let total_h: f64 = row_heights.iter().sum();

    // 1. Fonds de cellules.
    let mut cur_y = y0;
    for (r, &rh) in row_heights.iter().enumerate() {
        let is_header = spec.header_row && r == 0;
        let bg = if is_header {
            Some(spec.header_bg)
        } else if r % 2 == 0 {
            spec.zebra_bg.or(spec.cell_bg)
        } else {
            spec.cell_bg
        };
        if let Some(fill) = bg {
            ops.push(fill_rgb_op(fill));
            push_rect_path(&mut ops, ctx.to_user, x0, cur_y, total_w, rh);
            ops.push(Operation::new("f", vec![]));
        }
        cur_y += rh;
    }

    // 2. Textes des cellules.
    let rule_w = (size * 0.06).clamp(0.45, 2.5);
    let mut cur_y = y0;
    for (r, cells) in wrapped_grid.iter().enumerate() {
        let is_header = spec.header_row && r == 0;
        let txt_color = if is_header { spec.header_text_color } else { spec.text_color };
        ops.push(fill_rgb_op(txt_color));
        ops.push(stroke_rgb_op(txt_color));
        ops.push(Operation::new("w", vec![Object::Real(rule_w)]));

        let mut cur_x = x0;
        for (c, lines) in cells.iter().enumerate() {
            for (li, line) in lines.iter().enumerate() {
                if line.is_empty() {
                    continue;
                }
                let tx = cur_x + pad;
                let baseline_y = cur_y + pad + size * 0.88 + li as f64 * leading;
                let (res, encoded, lw) = if is_header {
                    let lw = head_font.text_width(line, size);
                    (head_font.resource().to_vec(), head_font.encode_object(line), lw)
                } else {
                    let lw = body_font.text_width(line, size);
                    (body_font.resource().to_vec(), body_font.encode_object(line), lw)
                };
                push_text_line(&mut ops, ctx.to_user, tx, baseline_y, &res, size, encoded);
                if spec.underline {
                    let uy = baseline_y + size * 0.14;
                    push_line(&mut ops, ctx.to_user, tx, uy, tx + lw, uy);
                }
            }
            cur_x += col_widths[c];
        }
        cur_y += row_heights[r];
    }

    // 3. Bordures (cadre extérieur + filets internes).
    let bw = (spec.border_width as f64).clamp(0.25, 6.0);
    if bw > 0.0 {
        ops.push(stroke_rgb_op(spec.border_color));
        ops.push(Operation::new("w", vec![Object::Real(bw)]));
        push_rect_path(&mut ops, ctx.to_user, x0, y0, total_w, total_h);
        ops.push(Operation::new("S", vec![]));

        let mut gy = y0;
        for &rh in &row_heights[..row_heights.len().saturating_sub(1)] {
            gy += rh;
            push_line(&mut ops, ctx.to_user, x0, gy, x0 + total_w, gy);
        }
        let mut gx = x0;
        for &cw in &col_widths[..col_widths.len().saturating_sub(1)] {
            gx += cw;
            push_line(&mut ops, ctx.to_user, gx, y0, gx, y0 + total_h);
        }
    }

    if let Some(id) = body_font.build_object(&mut ctx.inc.new_document)? {
        ctx.add_resource(b"Font", body_res, id);
    }
    if let Some(id) = head_font.build_object(&mut ctx.inc.new_document)? {
        ctx.add_resource(b"Font", head_res, id);
    }
    ctx.finish(ops)
}

// ---------------------------------------------------------------------------
// 4. Insertion d'image / signature image sur une page
// ---------------------------------------------------------------------------

/// Insère une image (PNG avec transparence, JPEG, WebP ou BMP) à la position `rect`
/// sur la page `page`. Utilisé pour les images, logos et signatures importées.
pub fn add_image_on_page(data: &[u8], page: usize, rect: TextRect, image_bytes: &[u8]) -> Result<Vec<u8>> {
    if rect.width <= 1.0 || rect.height <= 1.0 {
        return Err(DawalError::Edit("taille d'image invalide".into()));
    }
    let mut ctx = PageOverlayContext::open(data, page)?;
    let img_id = embed_image_xobject(&mut ctx.inc.new_document, image_bytes)?;
    let im_name = ctx.alloc_name(b"XObject", "DawalIm");
    ctx.add_resource(b"XObject", im_name.clone(), img_id);

    // En PDF, l'image XObject occupe le carré unité (0,0)-(1,1) avec (0,0) en bas à gauche.
    // On mappe (0,0) → coin bas-gauche affiché (x, y+h), (1,0) → bas-droit (x+w, y+h),
    // (0,1) → haut-gauche (x, y) pour que l'image soit toujours à l'endroit.
    let x = rect.x as f64;
    let y = rect.y as f64;
    let w = rect.width as f64;
    let h = rect.height as f64;
    let bl = ctx.to_user * Point::new(x, y + h);
    let br = ctx.to_user * Point::new(x + w, y + h);
    let tl = ctx.to_user * Point::new(x, y);
    let vx = br - bl;
    let vy = tl - bl;

    let ops = vec![
        Operation::new(
            "cm",
            vec![
                Object::Real(vx.x),
                Object::Real(vx.y),
                Object::Real(vy.x),
                Object::Real(vy.y),
                Object::Real(bl.x),
                Object::Real(bl.y),
            ],
        ),
        Operation::new("Do", vec![Object::Name(im_name)]),
    ];
    ctx.finish(ops)
}

fn embed_image_xobject(doc: &mut Document, raw: &[u8]) -> Result<ObjectId> {
    let format = image::guess_format(raw)
        .map_err(|_| DawalError::Edit("format d'image non reconnu (utilisez PNG, JPEG, WebP ou BMP)".into()))?;
    let decoded = image::load_from_memory(raw).map_err(|e| DawalError::Edit(format!("image illisible : {e}")))?;
    let (pw, ph) = (decoded.width(), decoded.height());
    if pw == 0 || ph == 0 {
        return Err(DawalError::Edit("image vide".into()));
    }
    if format == ImageFormat::Jpeg && let Some(cs) = raw_jpeg_colorspace(raw) {
        return Ok(doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => pw as i64,
                "Height" => ph as i64,
                "ColorSpace" => cs,
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            raw.to_vec(),
        )));
    }
    let rgba = decoded.to_rgba8();
    let px_count = (pw as usize).saturating_mul(ph as usize);
    let mut rgb = Vec::with_capacity(px_count * 3);
    let mut alpha = Vec::with_capacity(px_count);
    let mut has_alpha = false;
    for p in rgba.pixels() {
        rgb.extend_from_slice(&p.0[..3]);
        alpha.push(p.0[3]);
        if p.0[3] < 255 {
            has_alpha = true;
        }
    }
    let mut dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => pw as i64,
        "Height" => ph as i64,
        "ColorSpace" => "DeviceRGB",
        "BitsPerComponent" => 8,
        "Filter" => "FlateDecode",
    };
    if has_alpha {
        let mask_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => pw as i64,
                "Height" => ph as i64,
                "ColorSpace" => "DeviceGray",
                "BitsPerComponent" => 8,
                "Filter" => "FlateDecode",
            },
            deflate_best(&alpha)?,
        ));
        dict.set("SMask", Object::Reference(mask_id));
    }
    Ok(doc.add_object(Stream::new(dict, deflate_best(&rgb)?)))
}

pub(crate) fn raw_jpeg_colorspace(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 3 < bytes.len() {
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0x00 || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            break;
        }
        if matches!(marker, 0xC0..=0xC2) {
            if seg_len < 8 || bytes[i + 2] != 8 {
                return None;
            }
            return match bytes[i + 7] {
                1 => Some("DeviceGray"),
                3 => Some("DeviceRGB"),
                _ => None,
            };
        }
        if matches!(marker, 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xDA) {
            return None;
        }
        i += seg_len;
    }
    None
}

fn deflate_best(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(bytes).and_then(|_| enc.finish()).map_err(|e| DawalError::Edit(e.to_string()))
}

// ---------------------------------------------------------------------------
// 5. Ajout & suppression de pages dans l'éditeur visuel
// ---------------------------------------------------------------------------

/// Insère une page vierge après `after_page` (ou à la fin si `None`).
pub fn insert_blank_page(
    data: &[u8],
    after_page: Option<usize>,
    format: CreatePageFormat,
    landscape: bool,
) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_count = doc.get_pages().len();
    let (base_w, base_h) = format.portrait_pt();
    let (w, h) = if landscape { (base_h as f32, base_w as f32) } else { (base_w as f32, base_h as f32) };

    let mut plan: Vec<crate::organize::PageSpec> = (0..page_count)
        .map(|i| crate::organize::PageSpec {
            source: crate::organize::PageSource::Existing { source_index: 0, page_index: i },
            rotate_delta: 0,
        })
        .collect();
    let blank = crate::organize::PageSpec {
        source: crate::organize::PageSource::Blank { width: w, height: h },
        rotate_delta: 0,
    };
    let pos = match after_page {
        Some(idx) => (idx + 1).min(plan.len()),
        None => plan.len(),
    };
    plan.insert(pos, blank);
    crate::organize::organize_pages_bytes(&[data.to_vec()], &plan)
}

/// Supprime la page `page` (0-indexée). Refuse si le document n'a qu'une seule page.
pub fn delete_page_at(data: &[u8], page: usize) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_count = doc.get_pages().len();
    if page_count <= 1 {
        return Err(DawalError::Edit("impossible de supprimer la dernière page du document".into()));
    }
    if page >= page_count {
        return Err(DawalError::PageOutOfRange { page: page + 1, count: page_count });
    }
    let plan: Vec<crate::organize::PageSpec> = (0..page_count)
        .filter(|&i| i != page)
        .map(|i| crate::organize::PageSpec {
            source: crate::organize::PageSource::Existing { source_index: 0, page_index: i },
            rotate_delta: 0,
        })
        .collect();
    crate::organize::organize_pages_bytes(&[data.to_vec()], &plan)
}

/// Ajoute une page contenant une image à la fin du document (ou après `after_page`).
pub fn append_image_page(
    data: &[u8],
    image_bytes: &[u8],
    after_page: Option<usize>,
    format: CreatePageFormat,
    orientation: CreateOrientation,
    margin_pt: f32,
) -> Result<Vec<u8>> {
    let img_pdf = crate::create::create_pdf_from_images_bytes(
        &[image_bytes.to_vec()],
        &crate::create::CreateFromImagesOptions { format, orientation, margin_pt },
    )?;
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_count = doc.get_pages().len();
    let mut plan: Vec<crate::organize::PageSpec> = (0..page_count)
        .map(|i| crate::organize::PageSpec {
            source: crate::organize::PageSource::Existing { source_index: 0, page_index: i },
            rotate_delta: 0,
        })
        .collect();
    let new_page = crate::organize::PageSpec {
        source: crate::organize::PageSource::Existing { source_index: 1, page_index: 0 },
        rotate_delta: 0,
    };
    let pos = match after_page {
        Some(idx) => (idx + 1).min(plan.len()),
        None => plan.len(),
    };
    plan.insert(pos, new_page);
    crate::organize::organize_pages_bytes(&[data.to_vec(), img_pdf], &plan)
}

/// Fait pivoter la page `page` (0-indexée) de `delta_degrees` (multiple de 90 : 90, -90, 180…)
/// en **mise à jour incrémentale** : préserve les signets, métadonnées, formulaires et signatures.
pub fn rotate_page_at(data: &[u8], page: usize, delta_degrees: i32) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = doc
        .get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::PageOutOfRange { page: page + 1, count: doc.get_pages().len() })?;

    // Lit l'angle /Rotate actuel (propre à la page ou hérité d'un parent /Pages).
    let mut cur_rotate = 0i64;
    let mut cur_id = Some(page_id);
    let mut guard = 0;
    while let Some(id) = cur_id {
        guard += 1;
        if guard > 64 {
            break;
        }
        let Ok(d) = doc.get_dictionary(id) else { break };
        if let Ok(r) = d.get(b"Rotate").and_then(Object::as_i64) {
            cur_rotate = r;
            break;
        }
        cur_id = d.get(b"Parent").and_then(Object::as_reference).ok();
    }
    let next_rotate = (cur_rotate + delta_degrees as i64).rem_euclid(360);

    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    inc.opt_clone_object_to_new_document(page_id)?;
    inc.new_document
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)?
        .set("Rotate", Object::Integer(next_rotate));
    let mut out = Vec::with_capacity(data.len() + 2048);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}
