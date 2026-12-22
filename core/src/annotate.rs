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
use serde::{Deserialize, Serialize};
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
    Justify,
}

impl TextAlign {
    fn to_code(self) -> i64 {
        match self {
            Self::Left => 0,
            Self::Center => 1,
            Self::Right => 2,
            Self::Justify => 3,
        }
    }

    fn from_code(code: i64) -> Self {
        match code {
            1 => Self::Center,
            2 => Self::Right,
            3 => Self::Justify,
            _ => Self::Left,
        }
    }
}

/// Annotation graphique ou tableau ajouté dans l'éditeur (sélectionnable, déplaçable, supprimable).
#[derive(Debug, Clone, PartialEq)]
pub struct PageAnnotation {
    pub page: usize,
    pub index: usize,
    /// Type d'objet (`"highlight"`, `"underline"`, `"strikethrough"`, `"rectangle"`,
    /// `"ellipse"`, `"line"`, `"arrow"`, `"freehand"`, `"table"`).
    pub kind: String,
    /// Cadre englobant en points PDF affichés (origine en haut à gauche).
    pub rect: TextRect,
}

/// Métadonnées d'une zone de texte créée par Dawal (`/DawalText << … >> BDC … EMC`).
#[derive(Debug, Clone)]
pub(crate) struct DawalTextSpan {
    pub(crate) start_op: usize,
    pub(crate) end_op: usize,
    /// Rotation `/Rotate` de la page (en degrés, 0/90/180/270) au moment de la création.
    pub(crate) rot: i64,
    pub(crate) spec: RichTextBox,
}

/// Fragment de texte doté de son propre style au sein d'un paragraphe riche
/// (permet de mettre en gras, souligner, colorer ou changer la police de quelques mots
/// seulement dans un bloc de texte).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSpanRun {
    pub text: String,
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// Couleur du texte (`0xRRGGBB`).
    pub color: u32,
    /// Surlignage / fond de texte optionnel pour ce morceau (`0xRRGGBB`).
    pub background_color: Option<u32>,
    /// Espacement supplémentaire entre caractères en points PDF (`0.0` par défaut).
    pub char_spacing: f32,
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
    /// Fragments riches optionnels (si vide, tout `text` utilise le style racine du bloc).
    pub spans: Vec<TextSpanRun>,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// Configuration d'en-tête et de pied de page appliquée à un document (normes PDF).
/// Prend en charge les variables `{page}`, `{total}` et `{date}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeaderFooterSpec {
    pub header_left: String,
    pub header_center: String,
    pub header_right: String,
    pub footer_left: String,
    pub footer_center: String,
    pub footer_right: String,
    pub font_family: String,
    pub font_size: f32,
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    /// Distance depuis le haut de la page (en points PDF) pour la zone d'en-tête.
    pub margin_top_pt: f32,
    /// Distance depuis le bas de la page (en points PDF) pour la zone de pied de page.
    pub margin_bottom_pt: f32,
    /// Marges latérales gauche/droite (en points PDF).
    pub margin_x_pt: f32,
    /// Filet de séparation fin sous l'en-tête.
    pub header_rule: bool,
    /// Filet de séparation fin au-dessus du pied de page.
    pub footer_rule: bool,
    /// Masquer l'en-tête et le pied de page sur la première page (page de couverture).
    pub skip_first_page: bool,
    /// Numéro affiché pour la première page (par défaut `1`).
    pub start_page_number: u32,
    /// Date personnalisée optionnelle pour `{date}` (vide = date formatée fournie par l'UI).
    pub date_text: String,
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

fn wrap_lines_meta(text: &str, font: &mut RichFont, size: f64, max_w: f64, char_spacing: f64) -> Vec<(String, bool)> {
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
            out.push((String::new(), true));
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
                out.push((std::mem::take(&mut cur), false));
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
                        out.push((std::mem::take(&mut cur), false));
                        cur_w = 0.0;
                    }
                    cur.push(ch);
                    cur_w += cw;
                }
            }
        }
        out.push((cur, true));
    }
    if out.is_empty() {
        out.push((String::new(), true));
    }
    out
}

fn wrap_lines(text: &str, font: &mut RichFont, size: f64, max_w: f64, char_spacing: f64) -> Vec<String> {
    wrap_lines_meta(text, font, size, max_w, char_spacing).into_iter().map(|(l, _)| l).collect()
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
    page_rot: i64,
    to_user: Affine,
    resources: Dictionary,
}

/// Lit l'angle `/Rotate` effectif d'une page (propre ou hérité d'un parent `/Pages`), normalisé dans `{0, 90, 180, 270}`.
pub(crate) fn page_rotation_deg(doc: &Document, page_id: ObjectId) -> i64 {
    let mut cur_id = Some(page_id);
    let mut guard = 0;
    while let Some(id) = cur_id {
        guard += 1;
        if guard > 64 {
            break;
        }
        let Ok(d) = doc.get_dictionary(id) else { break };
        if let Ok(r) = d.get(b"Rotate").and_then(Object::as_i64) {
            return r.rem_euclid(360);
        }
        cur_id = d.get(b"Parent").and_then(Object::as_reference).ok();
    }
    0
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
        let page_rot = page_rotation_deg(&doc, page_id);
        let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
        let to_display: Affine = pdf.pages().get(page).map(|p| p.initial_transform(true).to_kurbo()).unwrap_or_default();
        let to_user = to_display.inverse();
        let resources = merged_page_resources(&doc, page_id);
        let inc = IncrementalDocument::create_from(data.to_vec(), doc);
        Ok(Self { inc, page_id, page_rot, to_user, resources })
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
        let wrapped = if ops_need_q_wrap(&overlay_ops) {
            let mut w = Vec::with_capacity(overlay_ops.len() + 2);
            w.push(Operation::new("q", vec![]));
            w.extend(overlay_ops);
            w.push(Operation::new("Q", vec![]));
            w
        } else {
            overlay_ops
        };

        let mut overlay_stream = Stream::new(Dictionary::new(), Content { operations: wrapped }.encode()?);
        let _ = overlay_stream.compress();
        let overlay_id = self.inc.new_document.add_object(overlay_stream);

        // Récupère les flux /Contents existants sans les modifier.
        // Pour éviter d'empiler indéfiniment des paires q/Q (limite ISO 32000 = 28 niveaux),
        // on n'enveloppe le flux d'origine que s'il laisse réellement un état graphique ouvert
        // ou non isolé au niveau racine (ce qui évite les empilements même après une réécriture
        // du flux par `replace.rs` qui retire les commentaires `%dawal-q`).
        let prev_doc = self.inc.get_prev_documents();
        let existing_refs = existing_content_refs(prev_doc, self.page_id);
        let (existing_needs_wrap, existing_unclosed_q) = if existing_refs.is_empty() {
            (false, 0)
        } else {
            streams_q_stats(prev_doc, &existing_refs)
        };
        let already_wrapped = existing_refs.first().is_some_and(|id| {
            prev_doc
                .get_object(*id)
                .and_then(Object::as_stream)
                .is_ok_and(|s| s.content.starts_with(b"%dawal-q"))
        }) || (!existing_refs.is_empty() && !existing_needs_wrap);
        let new_contents = if existing_refs.is_empty() {
            Object::Reference(overlay_id)
        } else if already_wrapped {
            let mut arr: Vec<Object> = existing_refs.into_iter().map(Object::Reference).collect();
            arr.push(Object::Reference(overlay_id));
            Object::Array(arr)
        } else {
            let q_id = self.inc.new_document.add_object(Stream::new(Dictionary::new(), b"%dawal-q\nq\n".to_vec()));
            let mut close_bytes = Vec::with_capacity((existing_unclosed_q + 1) * 2 + 2);
            close_bytes.push(b'\n');
            for _ in 0..=existing_unclosed_q {
                close_bytes.extend_from_slice(b"Q\n");
            }
            let big_q_id = self.inc.new_document.add_object(Stream::new(Dictionary::new(), close_bytes));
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

/// Analyse l'état `q/Q` d'une suite d'opérateurs : renvoie `(needs_wrap, unclosed_q)`.
/// `needs_wrap` vaut `true` si un `q` reste ouvert, si un `Q` est en trop ou si un opérateur
/// d'état graphique est exécuté au niveau racine (`depth == 0`).
pub(crate) fn ops_q_stats(ops: &[Operation]) -> (bool, usize) {
    let mut depth = 0i32;
    let mut dirty = false;
    for op in ops {
        match op.operator.as_str() {
            "q" => depth += 1,
            "Q" => {
                if depth == 0 {
                    dirty = true;
                } else {
                    depth -= 1;
                }
            }
            "cm" | "w" | "J" | "j" | "M" | "d" | "ri" | "i" | "gs" | "CS" | "cs" | "SC" | "SCN" | "sc" | "scn"
            | "G" | "g" | "RG" | "rg" | "K" | "k" | "Tc" | "Tw" | "Tz" | "TL" | "Tf" | "Tr" | "Ts" | "W" | "W*"
                if depth == 0 =>
            {
                dirty = true;
            }
            _ => {}
        }
    }
    let unclosed = depth.max(0) as usize;
    (dirty || unclosed > 0, unclosed)
}

/// `true` si la suite d'opérateurs laisse un `q` non fermé ou modifie l'état graphique
/// (matrice, couleur, épaisseur, police, découpe…) au niveau racine (`depth == 0`).
pub(crate) fn ops_need_q_wrap(ops: &[Operation]) -> bool {
    ops_q_stats(ops).0
}

fn streams_q_stats(doc: &Document, refs: &[ObjectId]) -> (bool, usize) {
    let mut raw = Vec::new();
    for &id in refs {
        let Ok(s) = doc.get_object(id).and_then(Object::as_stream) else {
            return (true, 0);
        };
        if let Ok(dec) = s.decompressed_content() {
            raw.extend_from_slice(&dec);
            raw.push(b'\n');
        } else {
            return (true, 0);
        }
    }
    let Ok(content) = Content::decode(&raw) else {
        return (true, 0);
    };
    ops_q_stats(&content.operations)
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
// 1. Zone de texte riche (balisée `/DawalText` pour réédition sans perte)
// ---------------------------------------------------------------------------

fn finite_rect(r: TextRect) -> Result<()> {
    if r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite() {
        Ok(())
    } else {
        Err(DawalError::Edit("coordonnées invalides (non finies)".into()))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SpanStyleKey {
    font_family: String,
    font_size: f64,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    color: u32,
    background_color: Option<u32>,
    char_spacing: f64,
}

impl SpanStyleKey {
    fn font_key(&self) -> (String, bool, bool) {
        (self.font_family.clone(), self.bold, self.italic)
    }
}

#[derive(Debug, Clone)]
struct StyledPiece {
    text: String,
    style: SpanStyleKey,
    width: f64,
    is_space: bool,
}

#[derive(Debug, Clone)]
struct RichVisualLine {
    pieces: Vec<StyledPiece>,
    total_width: f64,
    max_size: f64,
    is_para_end: bool,
}

fn measure_piece(text: &str, style: &SpanStyleKey, font: &mut RichFont) -> f64 {
    let count = text.chars().count();
    if count == 0 {
        return 0.0;
    }
    let cs = style.char_spacing;
    (font.text_width(text, style.font_size) + cs * (count.saturating_sub(1) as f64)).max(0.0)
}

fn normalized_spans(spec: &RichTextBox) -> Result<(String, Vec<TextSpanRun>)> {
    if spec.spans.is_empty() {
        let clean = sanitize(&spec.text);
        let run = TextSpanRun {
            text: clean.clone(),
            font_family: spec.font_family.clone(),
            font_size: spec.font_size,
            bold: spec.bold,
            italic: spec.italic,
            underline: spec.underline,
            strikethrough: spec.strikethrough,
            color: spec.color,
            background_color: None,
            char_spacing: spec.char_spacing,
        };
        return Ok((clean, vec![run]));
    }
    let mut out: Vec<TextSpanRun> = Vec::with_capacity(spec.spans.len());
    let mut full = String::new();
    for s in &spec.spans {
        if !s.font_size.is_finite() || !(4.0..=200.0).contains(&s.font_size) {
            return Err(DawalError::Edit("taille de police invalide dans un fragment (4 à 200 pt)".into()));
        }
        let clean = sanitize(&s.text);
        if clean.is_empty() {
            continue;
        }
        full.push_str(&clean);
        let cs = if s.char_spacing.is_finite() { s.char_spacing.clamp(-2.0, 20.0) } else { 0.0 };
        let fam = if s.font_family.trim().is_empty() { spec.font_family.clone() } else { s.font_family.clone() };
        if let Some(last) = out.last_mut()
            && last.font_family == fam
            && (last.font_size - s.font_size).abs() < 0.01
            && last.bold == s.bold
            && last.italic == s.italic
            && last.underline == s.underline
            && last.strikethrough == s.strikethrough
            && last.color == s.color
            && last.background_color == s.background_color
            && (last.char_spacing - cs).abs() < 0.01
        {
            last.text.push_str(&clean);
        } else {
            out.push(TextSpanRun {
                text: clean,
                font_family: fam,
                font_size: s.font_size,
                bold: s.bold,
                italic: s.italic,
                underline: s.underline,
                strikethrough: s.strikethrough,
                color: s.color,
                background_color: s.background_color,
                char_spacing: cs,
            });
        }
    }
    Ok((full, out))
}

fn push_piece_merged(pieces: &mut Vec<StyledPiece>, piece: StyledPiece) {
    if piece.text.is_empty() {
        return;
    }
    if let Some(last) = pieces.last_mut()
        && last.is_space == piece.is_space
        && last.style == piece.style
    {
        last.text.push_str(&piece.text);
        last.width += piece.width;
    } else {
        pieces.push(piece);
    }
}

fn finalize_rich_line(
    mut pieces: Vec<StyledPiece>,
    fonts: &mut HashMap<(String, bool, bool), RichFont>,
    root_size: f64,
    is_para_end: bool,
) -> RichVisualLine {
    // Retire les espaces de fin sur les retours automatiques pour un alignement propre.
    if !is_para_end {
        while pieces.last().is_some_and(|p| p.is_space) {
            pieces.pop();
        }
    }
    let mut total_width = 0.0;
    let mut max_size = 0.0f64;
    for p in &mut pieces {
        if let Some(f) = fonts.get_mut(&p.style.font_key()) {
            p.width = measure_piece(&p.text, &p.style, f);
        }
        total_width += p.width;
        max_size = max_size.max(p.style.font_size);
    }
    if max_size < 1.0 {
        max_size = root_size;
    }
    RichVisualLine { pieces, total_width, max_size, is_para_end }
}

fn wrap_rich_spans(
    runs: &[TextSpanRun],
    fonts: &mut HashMap<(String, bool, bool), RichFont>,
    root_size: f64,
    max_w: f64,
) -> Vec<RichVisualLine> {
    let max_w = max_w.max(root_size * 1.5);
    // 1. Découpe en paragraphes explicites (`\n`), chaque paragraphe étant une liste de
    //    jetons : soit un bloc d'espaces (StyledPiece), soit un mot atomique pouvant
    //    contenir plusieurs styles consécutifs (ex. « bon » noir + « jour » rouge).
    enum Token {
        Space(StyledPiece),
        Word(Vec<StyledPiece>),
    }
    let mut paragraphs: Vec<Vec<Token>> = vec![Vec::new()];
    for run in runs {
        let style = SpanStyleKey {
            font_family: run.font_family.clone(),
            font_size: run.font_size as f64,
            bold: run.bold,
            italic: run.italic,
            underline: run.underline,
            strikethrough: run.strikethrough,
            color: run.color,
            background_color: run.background_color,
            char_spacing: run.char_spacing as f64,
        };
        let parts: Vec<&str> = run.text.split('\n').collect();
        for (pi, part) in parts.iter().enumerate() {
            if pi > 0 {
                paragraphs.push(Vec::new());
            }
            let cur_para = paragraphs.last_mut().expect("paragraphe");
            let mut chars = part.chars().peekable();
            while let Some(&ch) = chars.peek() {
                let is_sp = ch == ' ';
                let mut seg = String::new();
                while let Some(&c) = chars.peek() {
                    if (c == ' ') != is_sp {
                        break;
                    }
                    seg.push(c);
                    chars.next();
                }
                let w = fonts
                    .get_mut(&style.font_key())
                    .map(|f| measure_piece(&seg, &style, f))
                    .unwrap_or(0.0);
                let piece = StyledPiece { text: seg, style: style.clone(), width: w, is_space: is_sp };
                if is_sp {
                    cur_para.push(Token::Space(piece));
                } else if let Some(Token::Word(prev)) = cur_para.last_mut() {
                    push_piece_merged(prev, piece);
                } else {
                    cur_para.push(Token::Word(vec![piece]));
                }
            }
        }
    }

    let mut out = Vec::new();
    for para in paragraphs {
        if para.is_empty() {
            out.push(RichVisualLine { pieces: Vec::new(), total_width: 0.0, max_size: root_size, is_para_end: true });
            continue;
        }
        let mut cur: Vec<StyledPiece> = Vec::new();
        let mut cur_w = 0.0f64;
        for tok in para {
            match tok {
                Token::Space(sp) => {
                    if cur.is_empty() {
                        // Préserve l'indentation en début de paragraphe dans la limite de la ligne.
                        if sp.width <= max_w {
                            cur_w += sp.width;
                            push_piece_merged(&mut cur, sp);
                        }
                    } else if cur_w + sp.width <= max_w {
                        cur_w += sp.width;
                        push_piece_merged(&mut cur, sp);
                    } else {
                        out.push(finalize_rich_line(std::mem::take(&mut cur), fonts, root_size, false));
                        cur_w = 0.0;
                    }
                }
                Token::Word(word_pieces) => {
                    let word_w: f64 = word_pieces.iter().map(|p| p.width).sum();
                    if cur_w + word_w <= max_w {
                        for p in word_pieces {
                            cur_w += p.width;
                            push_piece_merged(&mut cur, p);
                        }
                        continue;
                    }
                    if cur.iter().any(|p| !p.is_space) {
                        out.push(finalize_rich_line(std::mem::take(&mut cur), fonts, root_size, false));
                        cur_w = 0.0;
                    } else {
                        cur.clear();
                        cur_w = 0.0;
                    }
                    if word_w <= max_w {
                        for p in word_pieces {
                            cur_w += p.width;
                            push_piece_merged(&mut cur, p);
                        }
                    } else {
                        // Mot seul plus large que la boîte : découpe caractère par caractère en conservant chaque style.
                        for p in word_pieces {
                            for ch in p.text.chars() {
                                let s = ch.to_string();
                                let cw = fonts
                                    .get_mut(&p.style.font_key())
                                    .map(|f| (f.char_width_em(ch) * p.style.font_size + p.style.char_spacing).max(0.0))
                                    .unwrap_or((p.style.font_size * 0.55).max(0.0));
                                if !cur.is_empty() && cur_w + cw > max_w {
                                    out.push(finalize_rich_line(std::mem::take(&mut cur), fonts, root_size, false));
                                    cur_w = 0.0;
                                }
                                cur_w += cw;
                                push_piece_merged(
                                    &mut cur,
                                    StyledPiece { text: s, style: p.style.clone(), width: cw, is_space: false },
                                );
                            }
                        }
                    }
                }
            }
        }
        out.push(finalize_rich_line(cur, fonts, root_size, true));
    }
    if out.is_empty() {
        out.push(RichVisualLine { pieces: Vec::new(), total_width: 0.0, max_size: root_size, is_para_end: true });
    }
    out
}

fn build_text_box_ops(
    spec: &RichTextBox,
    to_user: Affine,
    page_rot: i64,
    alloc_font: &mut impl FnMut() -> Vec<u8>,
    doc: &mut Document,
) -> Result<(Vec<Operation>, Vec<(Vec<u8>, ObjectId)>)> {
    finite_rect(spec.rect)?;
    if !spec.font_size.is_finite() || !(4.0..=200.0).contains(&spec.font_size) {
        return Err(DawalError::Edit("taille de police invalide (4 à 200 pt)".into()));
    }
    let (clean_text, runs) = normalized_spans(spec)?;
    if clean_text.trim().is_empty() {
        return Err(DawalError::NothingToDo);
    }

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
    let pad = if spec.background_color.is_some() { 4.0 } else { 0.0 };
    let max_run_size = runs.iter().map(|r| r.font_size as f64).fold(size, f64::max);
    let box_w = (spec.rect.width as f64).max(max_run_size * 2.5);
    let avail_w = (box_w - 2.0 * pad).max(max_run_size * 1.5);

    // Prépare toutes les polices nécessaires aux différents fragments (gras, italique, familles).
    let mut fonts: HashMap<(String, bool, bool), RichFont> = HashMap::new();
    let mut font_order: Vec<(String, bool, bool)> = Vec::new();
    for r in &runs {
        let key = (r.font_family.clone(), r.bold, r.italic);
        if !fonts.contains_key(&key) {
            let res = alloc_font();
            fonts.insert(key.clone(), RichFont::open(&r.font_family, r.bold, r.italic, res));
            font_order.push(key);
        }
    }

    let lines = wrap_rich_spans(&runs, &mut fonts, size, avail_w);

    // Calcule les lignes de base exactes (ancrées en haut sans demi-interligne fantôme,
    // avec garde anti-chevauchement quand une ligne contient un mot plus grand, et garde
    // de jambages / soulignements en bas pour ne JAMAIS découper la dernière ligne).
    let x0 = spec.rect.x as f64;
    let y0 = spec.rect.y as f64;
    let mut baselines: Vec<f64> = Vec::with_capacity(lines.len());
    let mut prev_base = 0.0f64;
    let mut prev_line_h = 0.0f64;
    let mut prev_desc = 0.0f64;
    for (idx, line) in lines.iter().enumerate() {
        let ascent = line.max_size * 0.85;
        let descent = line.max_size * 0.25;
        let line_h = line.max_size * line_spacing;
        let base = if idx == 0 {
            y0 + pad + ascent
        } else {
            prev_base + prev_line_h.max(prev_desc + ascent + 1.0)
        };
        baselines.push(base);
        prev_base = base;
        prev_line_h = line_h;
        prev_desc = descent;
    }
    let last_base = *baselines.last().unwrap_or(&(y0 + pad + size * 0.85));
    let last_max = lines.last().map(|l| l.max_size).unwrap_or(size);
    // Garantit la place complète des jambages (`g, p, q, y`) et du trait de soulignement (+0.28 em).
    let min_visual_h = (last_base + last_max * 0.28 - y0) + pad;
    let nominal_h = lines.len() as f64 * (size * line_spacing) + 2.0 * pad;
    let content_h = min_visual_h.max(nominal_h);
    let box_h = (spec.rect.height as f64).max(content_h);

    let mut meta = dictionary! {
        "V" => 2i64,
        "Rot" => page_rot,
        "X" => Object::Real(x0),
        "Y" => Object::Real(y0),
        "W" => Object::Real(box_w),
        "H" => Object::Real(box_h),
        "Font" => Object::String(spec.font_family.as_bytes().to_vec(), StringFormat::Hexadecimal),
        "Size" => Object::Real(size),
        "B" => i64::from(spec.bold),
        "I" => i64::from(spec.italic),
        "U" => i64::from(spec.underline),
        "S" => i64::from(spec.strikethrough),
        "Col" => spec.color as i64,
        "Align" => spec.align.to_code(),
        "LS" => Object::Real(line_spacing),
        "CS" => Object::Real(char_spacing),
        "Text" => Object::String(clean_text.into_bytes(), StringFormat::Hexadecimal),
    };
    if let Some(bg) = spec.background_color {
        meta.set("Bg", Object::Integer(bg as i64));
    }
    let has_rich_spans = !spec.spans.is_empty()
        && (runs.len() > 1
            || runs.first().is_some_and(|r| {
                r.background_color.is_some()
                    || r.font_family != spec.font_family
                    || (r.font_size - spec.font_size).abs() > 0.01
                    || r.bold != spec.bold
                    || r.italic != spec.italic
                    || r.underline != spec.underline
                    || r.strikethrough != spec.strikethrough
                    || r.color != spec.color
                    || (r.char_spacing - spec.char_spacing).abs() > 0.01
            }));
    if has_rich_spans
        && let Ok(encoded_spans) = serde_json::to_vec(&runs)
    {
        meta.set("Spans", Object::String(encoded_spans, StringFormat::Hexadecimal));
    }

    let mut ops = Vec::new();
    ops.push(Operation::new("BDC", vec![Object::Name(b"DawalText".to_vec()), Object::Dictionary(meta)]));
    ops.push(Operation::new("q", vec![]));

    if let Some(bg) = spec.background_color {
        ops.push(fill_rgb_op(bg));
        push_rect_path(&mut ops, to_user, x0, y0, box_w, box_h);
        ops.push(Operation::new("f", vec![]));
    }

    let mut active_tc = 0.0f64;
    for (line, &baseline_y) in lines.iter().zip(&baselines) {
        if line.pieces.is_empty() {
            continue;
        }
        // Calcule la position X de chaque morceau sur la ligne (Gauche / Centre / Droite / Justifié).
        let space_count = line.pieces.iter().filter(|p| p.is_space).count();
        let do_justify = spec.align == TextAlign::Justify
            && !line.is_para_end
            && space_count >= 1
            && line.pieces.iter().filter(|p| !p.is_space).count() >= 2
            && avail_w > line.total_width + 0.5;
        let extra_gap = if do_justify {
            ((avail_w - line.total_width) / space_count as f64).clamp(0.0, line.max_size * 1.15)
        } else {
            0.0
        };
        let line_start_x = match spec.align {
            TextAlign::Left | TextAlign::Justify => x0 + pad,
            TextAlign::Center => x0 + pad + ((avail_w - line.total_width) / 2.0).max(0.0),
            TextAlign::Right => x0 + pad + (avail_w - line.total_width).max(0.0),
        };

        let mut placements: Vec<(f64, f64, &StyledPiece)> = Vec::with_capacity(line.pieces.len());
        let mut cur_x = line_start_x;
        for piece in &line.pieces {
            let draw_w = piece.width + if do_justify && piece.is_space { extra_gap } else { 0.0 };
            placements.push((cur_x, draw_w, piece));
            cur_x += draw_w;
        }

        // 1er passage sur la ligne : fonds de surlignage individuels de chaque fragment (sous le texte).
        for &(px, draw_w, piece) in &placements {
            if let Some(bg) = piece.style.background_color
                && draw_w > 0.1
            {
                let h = piece.style.font_size * 1.14;
                let top = baseline_y - piece.style.font_size * 0.86;
                ops.push(fill_rgb_op(bg));
                push_rect_path(&mut ops, to_user, px, top, draw_w, h);
                ops.push(Operation::new("f", vec![]));
            }
        }

        // 2e passage : texte + soulignement + barré propres à chaque fragment.
        for &(px, draw_w, piece) in &placements {
            let st = &piece.style;
            if (st.char_spacing - active_tc).abs() > 0.001 {
                ops.push(Operation::new("Tc", vec![Object::Real(st.char_spacing)]));
                active_tc = st.char_spacing;
            }
            ops.push(fill_rgb_op(st.color));
            ops.push(stroke_rgb_op(st.color));
            if let Some(font) = fonts.get_mut(&st.font_key()) {
                let encoded = font.encode_object(&piece.text);
                push_text_line(&mut ops, to_user, px, baseline_y, font.resource(), st.font_size, encoded);
            }
            if (st.underline || st.strikethrough) && draw_w > 0.1 {
                let rule_w = (st.font_size * 0.065).clamp(0.5, 4.0);
                ops.push(Operation::new("w", vec![Object::Real(rule_w)]));
                if st.underline {
                    let uy = baseline_y + st.font_size * 0.14;
                    push_line(&mut ops, to_user, px, uy, px + draw_w, uy);
                }
                if st.strikethrough {
                    let sy = baseline_y - st.font_size * 0.28;
                    push_line(&mut ops, to_user, px, sy, px + draw_w, sy);
                }
            }
        }
    }

    ops.push(Operation::new("Q", vec![]));
    ops.push(Operation::new("EMC", vec![]));

    let mut built_fonts: Vec<(Vec<u8>, ObjectId)> = Vec::new();
    for key in font_order {
        if let Some(font) = fonts.get(&key)
            && let Some(id) = font.build_object(doc)?
        {
            built_fonts.push((font.resource().to_vec(), id));
        }
    }
    Ok((ops, built_fonts))
}

/// Ajoute une zone de texte formaté sur une page (police, taille, gras, italique,
/// souligné, barré, couleur, fond, alignement et fragments multi-styles).
pub fn add_text_box(data: &[u8], spec: &RichTextBox) -> Result<Vec<u8>> {
    let mut ctx = PageOverlayContext::open(data, spec.page)?;
    let existing = ctx.resources.get(b"Font").and_then(Object::as_dict).cloned().unwrap_or_default();
    let mut next_idx = 1usize;
    let mut alloc_font = || loop {
        let cand = format!("DawalF{next_idx}").into_bytes();
        next_idx += 1;
        if !existing.has(&cand) {
            return cand;
        }
    };
    let (ops, built_fonts) =
        build_text_box_ops(spec, ctx.to_user, ctx.page_rot, &mut alloc_font, &mut ctx.inc.new_document)?;
    for (res, id) in built_fonts {
        ctx.add_resource(b"Font", res, id);
    }
    ctx.finish(ops)
}

// ---------------------------------------------------------------------------
// 2. Formes, surlignage, soulignement, coloriage & signatures vectorielles
// ---------------------------------------------------------------------------

/// Ajoute une annotation graphique (surligneur, souligné, barré, rectangle, ellipse,
/// ligne, flèche ou dessin à main levée / signature manuscrite).
pub fn add_shape(data: &[u8], spec: &ShapeSpec) -> Result<Vec<u8>> {
    finite_rect(spec.rect)?;
    for stroke in &spec.strokes {
        for &(px, py) in stroke {
            if !px.is_finite() || !py.is_finite() {
                return Err(DawalError::Edit("point de tracé invalide".into()));
            }
        }
    }
    let mut ctx = PageOverlayContext::open(data, spec.page)?;
    let mut ops = Vec::new();
    let opacity = if spec.opacity.is_finite() { spec.opacity.clamp(0.05, 1.0) } else { 1.0 };
    let multiply = spec.kind == ShapeKind::Highlight;
    if opacity < 0.999 || multiply {
        let gs = ctx.add_ext_gstate(opacity, multiply);
        ops.push(Operation::new("gs", vec![Object::Name(gs)]));
    }

    let stroke_w = if spec.stroke_width.is_finite() { spec.stroke_width.clamp(0.4, 48.0) as f64 } else { 2.0 };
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

    let kind_name = match spec.kind {
        ShapeKind::Highlight => "highlight",
        ShapeKind::Underline => "underline",
        ShapeKind::Strikethrough => "strikethrough",
        ShapeKind::Rectangle => "rectangle",
        ShapeKind::Ellipse => "ellipse",
        ShapeKind::Line => "line",
        ShapeKind::Arrow => "arrow",
        ShapeKind::Freehand => "freehand",
    };
    let (bx, by, bw, bh) = shape_display_bounds(spec, stroke_w);
    let wrapped = wrap_dawal_obj(kind_name, bx, by, bw, bh, ops);
    ctx.finish(wrapped)
}

fn shape_display_bounds(spec: &ShapeSpec, stroke_w: f64) -> (f64, f64, f64, f64) {
    let pad = (stroke_w / 2.0).max(3.0);
    match spec.kind {
        ShapeKind::Freehand => {
            let mut x0 = f64::INFINITY;
            let mut y0 = f64::INFINITY;
            let mut x1 = f64::NEG_INFINITY;
            let mut y1 = f64::NEG_INFINITY;
            for stroke in &spec.strokes {
                for &(px, py) in stroke {
                    x0 = x0.min(px as f64);
                    y0 = y0.min(py as f64);
                    x1 = x1.max(px as f64);
                    y1 = y1.max(py as f64);
                }
            }
            if x0.is_finite() {
                (x0 - pad, y0 - pad, (x1 - x0 + 2.0 * pad).max(8.0), (y1 - y0 + 2.0 * pad).max(8.0))
            } else {
                (spec.rect.x as f64, spec.rect.y as f64, (spec.rect.width as f64).max(8.0), (spec.rect.height as f64).max(8.0))
            }
        }
        ShapeKind::Line | ShapeKind::Arrow => {
            let (x0, y0, x1, y1) = if let Some(first) = spec.strokes.first()
                && first.len() >= 2
            {
                let a = first[0];
                let b = first[first.len() - 1];
                (a.0 as f64, a.1 as f64, b.0 as f64, b.1 as f64)
            } else {
                let x = spec.rect.x as f64;
                let y = spec.rect.y as f64;
                (x, y, x + spec.rect.width as f64, y + spec.rect.height as f64)
            };
            let min_x = x0.min(x1) - pad;
            let min_y = y0.min(y1) - pad;
            let max_x = x0.max(x1) + pad;
            let max_y = y0.max(y1) + pad;
            (min_x, min_y, (max_x - min_x).max(8.0), (max_y - min_y).max(8.0))
        }
        ShapeKind::Underline => {
            let x = spec.rect.x as f64;
            let y = spec.rect.y as f64;
            let w = spec.rect.width as f64;
            let h = spec.rect.height as f64;
            let ly = y + h.max(0.0);
            (x.min(x + w), ly - pad, w.abs().max(8.0), (2.0 * pad).max(8.0))
        }
        ShapeKind::Strikethrough => {
            let x = spec.rect.x as f64;
            let y = spec.rect.y as f64;
            let w = spec.rect.width as f64;
            let h = spec.rect.height as f64;
            let ly = y + h / 2.0;
            (x.min(x + w), ly - pad, w.abs().max(8.0), (2.0 * pad).max(8.0))
        }
        ShapeKind::Highlight | ShapeKind::Rectangle | ShapeKind::Ellipse => {
            let x = spec.rect.x as f64;
            let y = spec.rect.y as f64;
            let w = spec.rect.width as f64;
            let h = spec.rect.height as f64;
            (x.min(x + w), y.min(y + h), w.abs().max(8.0), h.abs().max(8.0))
        }
    }
}

fn wrap_dawal_obj(kind: &str, x: f64, y: f64, w: f64, h: f64, inner: Vec<Operation>) -> Vec<Operation> {
    wrap_dawal_obj_with_spec(kind, x, y, w, h, None, inner)
}

fn wrap_dawal_obj_with_spec(
    kind: &str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    spec_json: Option<Vec<u8>>,
    inner: Vec<Operation>,
) -> Vec<Operation> {
    let mut meta = dictionary! {
        "V" => 1i64,
        "Kind" => Object::String(kind.as_bytes().to_vec(), StringFormat::Hexadecimal),
        "X" => Object::Real(x),
        "Y" => Object::Real(y),
        "W" => Object::Real(w),
        "H" => Object::Real(h),
    };
    if let Some(bytes) = spec_json {
        meta.set("Spec", Object::String(bytes, StringFormat::Hexadecimal));
    }
    let mut out = Vec::with_capacity(inner.len() + 4);
    out.push(Operation::new("BDC", vec![Object::Name(b"DawalObj".to_vec()), Object::Dictionary(meta)]));
    out.push(Operation::new("q", vec![]));
    out.extend(inner);
    out.push(Operation::new("Q", vec![]));
    out.push(Operation::new("EMC", vec![]));
    out
}

// ---------------------------------------------------------------------------
// 3. Tableau (avec métadonnées sérialisées pour réédition en place)
// ---------------------------------------------------------------------------

fn build_table_ops(
    spec: &TableSpec,
    to_user: Affine,
    body_res: Vec<u8>,
    head_res: Vec<u8>,
    doc: &mut Document,
) -> Result<(Vec<Operation>, Option<ObjectId>, Option<ObjectId>)> {
    if !spec.x.is_finite() || !spec.y.is_finite() || !spec.width.is_finite() {
        return Err(DawalError::Edit("position ou largeur de tableau invalide".into()));
    }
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
        let sum: f64 = spec.col_weights.iter().map(|&w| if w.is_finite() { (w as f64).max(0.05) } else { 1.0 }).sum();
        spec.col_weights
            .iter()
            .map(|&w| total_w * (if w.is_finite() { (w as f64).max(0.05) } else { 1.0 }) / sum)
            .collect()
    } else {
        vec![total_w / col_count as f64; col_count]
    };

    let mut body_font = RichFont::open(&spec.font_family, spec.bold, spec.italic, body_res);
    let mut head_font = RichFont::open(&spec.font_family, true, spec.italic, head_res);

    let size = spec.font_size as f64;
    let leading = size * 1.32;
    let pad = if spec.cell_padding.is_finite() { (spec.cell_padding as f64).clamp(2.0, 20.0) } else { 6.0 };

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
            push_rect_path(&mut ops, to_user, x0, cur_y, total_w, rh);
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
                push_text_line(&mut ops, to_user, tx, baseline_y, &res, size, encoded);
                if spec.underline {
                    let uy = baseline_y + size * 0.14;
                    push_line(&mut ops, to_user, tx, uy, tx + lw, uy);
                }
            }
            cur_x += col_widths[c];
        }
        cur_y += row_heights[r];
    }

    // 3. Bordures (cadre extérieur + filets internes).
    let bw = if spec.border_width.is_finite() { (spec.border_width as f64).clamp(0.25, 6.0) } else { 0.75 };
    if bw > 0.0 {
        ops.push(stroke_rgb_op(spec.border_color));
        ops.push(Operation::new("w", vec![Object::Real(bw)]));
        push_rect_path(&mut ops, to_user, x0, y0, total_w, total_h);
        ops.push(Operation::new("S", vec![]));

        let mut gy = y0;
        for &rh in &row_heights[..row_heights.len().saturating_sub(1)] {
            gy += rh;
            push_line(&mut ops, to_user, x0, gy, x0 + total_w, gy);
        }
        let mut gx = x0;
        for &cw in &col_widths[..col_widths.len().saturating_sub(1)] {
            gx += cw;
            push_line(&mut ops, to_user, gx, y0, gx, y0 + total_h);
        }
    }

    let body_id = body_font.build_object(doc)?;
    let head_id = head_font.build_object(doc)?;
    let spec_json = serde_json::to_vec(spec).ok();
    let wrapped = wrap_dawal_obj_with_spec("table", x0, y0, total_w, total_h, spec_json, ops);
    Ok((wrapped, body_id, head_id))
}

/// Insère un tableau mis en forme sur une page : en-tête stylisé, zébrage optionnel,
/// bordures nettes et retour à la ligne automatique dans chaque cellule.
pub fn add_table(data: &[u8], spec: &TableSpec) -> Result<Vec<u8>> {
    let mut ctx = PageOverlayContext::open(data, spec.page)?;
    let body_res = ctx.alloc_name(b"Font", "DawalTF");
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
    let (wrapped, body_id, head_id) =
        build_table_ops(spec, ctx.to_user, body_res.clone(), head_res.clone(), &mut ctx.inc.new_document)?;
    if let Some(id) = body_id {
        ctx.add_resource(b"Font", body_res, id);
    }
    if let Some(id) = head_id {
        ctx.add_resource(b"Font", head_res, id);
    }
    ctx.finish(wrapped)
}

// ---------------------------------------------------------------------------
// 4. Insertion d'image / signature image sur une page
// ---------------------------------------------------------------------------

/// Insère une image (PNG avec transparence, JPEG, WebP ou BMP) à la position `rect`
/// sur la page `page`. Utilisé pour les images, logos et signatures importées.
pub fn add_image_on_page(data: &[u8], page: usize, rect: TextRect, image_bytes: &[u8]) -> Result<Vec<u8>> {
    finite_rect(rect)?;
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

    let cur_rotate = page_rotation_deg(&doc, page_id);
    let step = delta_degrees.rem_euclid(360);
    let next_rotate = (cur_rotate + step as i64).rem_euclid(360);

    // Met à jour les cadres `/X /Y /W /H` des objets `/DawalObj` afin que les formes et tableaux
    // restent sélectionnables à leur nouvelle position après rotation de la page.
    let updated_ops: Option<Vec<Operation>> = if step != 0 {
        let raw = doc.get_page_content(page_id);
        if !raw.is_empty()
            && let Ok(mut content) = Content::decode(&raw)
        {
            let pdf = Pdf::new(Arc::new(data.to_vec())).ok();
            let (pw, ph) = pdf
                .as_ref()
                .and_then(|p| p.pages().get(page))
                .map(|p| {
                    let (w, h) = p.render_dimensions();
                    (w as f64, h as f64)
                })
                .unwrap_or((595.28, 841.89));
            let mut touched = false;
            for op in &mut content.operations {
                if op.operator == "BDC"
                    && op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"DawalObj".as_slice())
                    && let Some(Object::Dictionary(meta)) = op.operands.get_mut(1)
                    && let (Some(x), Some(y), Some(w), Some(h)) = (
                        dict_f64(meta, b"X"),
                        dict_f64(meta, b"Y"),
                        dict_f64(meta, b"W"),
                        dict_f64(meta, b"H"),
                    )
                {
                    let (nx, ny, nw, nh) = match step {
                        90 => (ph - (y + h), x, h, w),
                        180 => (pw - (x + w), ph - (y + h), w, h),
                        270 => (y, pw - (x + w), h, w),
                        _ => (x, y, w, h),
                    };
                    meta.set("X", Object::Real(nx));
                    meta.set("Y", Object::Real(ny));
                    meta.set("W", Object::Real(nw));
                    meta.set("H", Object::Real(nh));
                    if let Some(raw_spec) = dict_str(meta, b"Spec")
                        && let Ok(mut tbl) = serde_json::from_str::<TableSpec>(&raw_spec)
                    {
                        tbl.x = nx as f32;
                        tbl.y = ny as f32;
                        if let Ok(encoded) = serde_json::to_vec(&tbl) {
                            meta.set("Spec", Object::String(encoded, StringFormat::Hexadecimal));
                        }
                    }
                    touched = true;
                }
            }
            if touched { Some(content.operations) } else { None }
        } else {
            None
        }
    } else {
        None
    };

    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let new_stream_id = if let Some(ops) = updated_ops {
        let mut s = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
        let _ = s.compress();
        Some(inc.new_document.add_object(s))
    } else {
        None
    };
    inc.opt_clone_object_to_new_document(page_id)?;
    let page_dict = inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?;
    page_dict.set("Rotate", Object::Integer(next_rotate));
    if let Some(sid) = new_stream_id {
        page_dict.set("Contents", Object::Reference(sid));
    }
    let mut out = Vec::with_capacity(data.len() + 2048);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 6. Lecture, déplacement, remplacement et suppression des objets Dawal
//    (`/DawalText` et `/DawalObj`)
// ---------------------------------------------------------------------------

fn dict_f64(d: &Dictionary, key: &[u8]) -> Option<f64> {
    match d.get(key).ok()? {
        Object::Real(v) => Some(*v as f64),
        Object::Integer(v) => Some(*v as f64),
        _ => None,
    }
}

fn dict_i64(d: &Dictionary, key: &[u8]) -> Option<i64> {
    d.get(key).ok()?.as_i64().ok()
}

fn dict_str(d: &Dictionary, key: &[u8]) -> Option<String> {
    match d.get(key).ok()? {
        Object::String(bytes, _) => String::from_utf8(bytes.clone()).ok(),
        Object::Name(bytes) => String::from_utf8(bytes.clone()).ok(),
        _ => None,
    }
}

/// Retrouve toutes les zones de texte créées par Dawal (`/DawalText << … >> BDC … EMC`)
/// dans la liste d'opérateurs de la page.
pub(crate) fn find_dawal_text_spans(ops: &[Operation], page: usize) -> Vec<DawalTextSpan> {
    let mut out = Vec::new();
    let mut mc_depth = 0usize;
    let mut active: Option<(usize, usize, i64, RichTextBox)> = None;

    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BMC" => {
                mc_depth += 1;
            }
            "BDC" => {
                let is_dawal_text = active.is_none()
                    && op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"DawalText".as_slice());
                if is_dawal_text
                    && let Some(Object::Dictionary(meta)) = op.operands.get(1)
                    && let Some((rot, spec)) = parse_dawal_text_meta(meta, page)
                {
                    active = Some((i, mc_depth, rot, spec));
                }
                mc_depth += 1;
            }
            "EMC" => {
                mc_depth = mc_depth.saturating_sub(1);
                if let Some((start_op, target_depth, rot, spec)) = active.as_ref()
                    && mc_depth == *target_depth
                {
                    out.push(DawalTextSpan { start_op: *start_op, end_op: i, rot: *rot, spec: spec.clone() });
                    active = None;
                }
            }
            _ => {}
        }
    }
    out
}

fn parse_dawal_text_meta(meta: &Dictionary, page: usize) -> Option<(i64, RichTextBox)> {
    let rot = dict_i64(meta, b"Rot").unwrap_or(0).rem_euclid(360);
    let x = dict_f64(meta, b"X")? as f32;
    let y = dict_f64(meta, b"Y")? as f32;
    let width = dict_f64(meta, b"W")? as f32;
    let height = dict_f64(meta, b"H")? as f32;
    let font_family = dict_str(meta, b"Font").unwrap_or_else(|| "Arial".to_string());
    let font_size = dict_f64(meta, b"Size").unwrap_or(14.0) as f32;
    let bold = dict_i64(meta, b"B").unwrap_or(0) != 0;
    let italic = dict_i64(meta, b"I").unwrap_or(0) != 0;
    let underline = dict_i64(meta, b"U").unwrap_or(0) != 0;
    let strikethrough = dict_i64(meta, b"S").unwrap_or(0) != 0;
    let color = dict_i64(meta, b"Col").unwrap_or(0) as u32;
    let background_color = dict_i64(meta, b"Bg").map(|v| v as u32);
    let align = TextAlign::from_code(dict_i64(meta, b"Align").unwrap_or(0));
    let line_spacing = dict_f64(meta, b"LS").unwrap_or(1.32) as f32;
    let char_spacing = dict_f64(meta, b"CS").unwrap_or(0.0) as f32;
    let text = dict_str(meta, b"Text")?;
    let spans = dict_str(meta, b"Spans")
        .and_then(|raw| serde_json::from_str::<Vec<TextSpanRun>>(&raw).ok())
        .unwrap_or_default();
    Some((
        rot,
        RichTextBox {
            page,
            rect: TextRect { x, y, width, height },
            text,
            font_family,
            font_size,
            bold,
            italic,
            underline,
            strikethrough,
            color,
            background_color,
            align,
            line_spacing,
            char_spacing,
            spans,
        },
    ))
}

pub(crate) fn find_dawal_obj_spans(ops: &[Operation], page: usize) -> Vec<(usize, usize, PageAnnotation)> {
    let mut out = Vec::new();
    let mut mc_depth = 0usize;
    let mut active: Option<(usize, usize, String, TextRect)> = None;

    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BMC" => {
                mc_depth += 1;
            }
            "BDC" => {
                let is_obj = active.is_none()
                    && op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"DawalObj".as_slice());
                if is_obj
                    && let Some(Object::Dictionary(meta)) = op.operands.get(1)
                    && let (Some(kind), Some(x), Some(y), Some(w), Some(h)) = (
                        dict_str(meta, b"Kind"),
                        dict_f64(meta, b"X"),
                        dict_f64(meta, b"Y"),
                        dict_f64(meta, b"W"),
                        dict_f64(meta, b"H"),
                    )
                {
                    active = Some((
                        i,
                        mc_depth,
                        kind,
                        TextRect { x: x as f32, y: y as f32, width: w as f32, height: h as f32 },
                    ));
                }
                mc_depth += 1;
            }
            "EMC" => {
                mc_depth = mc_depth.saturating_sub(1);
                if let Some((start_op, target_depth, kind, rect)) = active.as_ref()
                    && mc_depth == *target_depth
                {
                    let index = out.len();
                    out.push((
                        *start_op,
                        i,
                        PageAnnotation { page, index, kind: kind.clone(), rect: *rect },
                    ));
                    active = None;
                }
            }
            _ => {}
        }
    }
    out
}

fn write_replaced_page_ops(
    data: &[u8],
    doc: Document,
    page_id: ObjectId,
    ops: Vec<Operation>,
    resources: Option<Dictionary>,
) -> Result<Vec<u8>> {
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let mut stream = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
    let _ = stream.compress();
    let stream_id = inc.new_document.add_object(stream);
    inc.opt_clone_object_to_new_document(page_id)?;
    if let Some(res) = resources {
        let res_id = inc.new_document.add_object(res);
        let page_dict = inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?;
        page_dict.set("Resources", Object::Reference(res_id));
        page_dict.set("Contents", Object::Reference(stream_id));
    } else {
        let page_dict = inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?;
        page_dict.set("Contents", Object::Reference(stream_id));
    }
    let mut out = Vec::with_capacity(data.len() + 8192);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

/// Supprime la plage d'opérateurs `[start_op..=end_op]` d'une page en une mise à jour incrémentale.
pub(crate) fn remove_op_range_from_page(
    data: &[u8],
    page: usize,
    start_op: usize,
    end_op: usize,
) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = doc
        .get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))?;
    let raw = doc.get_page_content(page_id);
    let mut content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    if end_op >= content.operations.len() || start_op > end_op {
        return Err(DawalError::Edit("plage d'opérateurs invalide".into()));
    }
    content.operations.drain(start_op..=end_op);
    write_replaced_page_ops(data, doc, page_id, content.operations, None)
}

/// Remplace atomiquement une zone `/DawalText` (`[start_op..=end_op]`) en conservant son
/// ordre d'empilement (Z-order) et sans laisser aucun résidu (fond, souligné, barré).
pub(crate) fn replace_dawal_text_box(
    data: &[u8],
    page: usize,
    start_op: usize,
    end_op: usize,
    spec: &RichTextBox,
) -> Result<Vec<u8>> {
    if spec.text.trim().is_empty() && spec.spans.iter().all(|s| s.text.trim().is_empty()) {
        return remove_op_range_from_page(data, page, start_op, end_op);
    }
    let mut ctx = PageOverlayContext::open(data, page)?;
    let raw = ctx.inc.get_prev_documents().get_page_content(ctx.page_id);
    let mut content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    if end_op >= content.operations.len() || start_op > end_op {
        return Err(DawalError::Edit("zone de texte introuvable".into()));
    }
    let existing = ctx.resources.get(b"Font").and_then(Object::as_dict).cloned().unwrap_or_default();
    let mut next_idx = 1usize;
    let mut alloc_font = || loop {
        let cand = format!("DawalF{next_idx}").into_bytes();
        next_idx += 1;
        if !existing.has(&cand) {
            return cand;
        }
    };
    let (new_ops, built_fonts) =
        build_text_box_ops(spec, ctx.to_user, ctx.page_rot, &mut alloc_font, &mut ctx.inc.new_document)?;
    for (res, id) in built_fonts {
        ctx.add_resource(b"Font", res, id);
    }
    content.operations.splice(start_op..=end_op, new_ops);

    let mut stream = Stream::new(Dictionary::new(), Content { operations: content.operations }.encode()?);
    let _ = stream.compress();
    let stream_id = ctx.inc.new_document.add_object(stream);
    ctx.inc.opt_clone_object_to_new_document(ctx.page_id)?;
    let res_id = ctx.inc.new_document.add_object(ctx.resources);
    let page_dict = ctx.inc.new_document.get_object_mut(ctx.page_id).and_then(Object::as_dict_mut)?;
    page_dict.set("Resources", Object::Reference(res_id));
    page_dict.set("Contents", Object::Reference(stream_id));

    let mut out = Vec::with_capacity(data.len() + 8192);
    ctx.inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

/// Liste toutes les annotations graphiques et tableaux ajoutés sur une page (`/DawalObj`).
pub fn page_annotations(data: &[u8], page: usize) -> Result<Vec<PageAnnotation>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = doc
        .get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))?;
    let raw = doc.get_page_content(page_id);
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let Ok(content) = Content::decode(&raw) else {
        return Ok(Vec::new());
    };
    Ok(find_dawal_obj_spans(&content.operations, page).into_iter().map(|(_, _, a)| a).collect())
}

/// Déplace l'annotation `/DawalObj` d'indice `index` de `(dx_pt, dy_pt)` (en points PDF affichés).
pub fn move_annotation(data: &[u8], page: usize, index: usize, dx_pt: f32, dy_pt: f32) -> Result<Vec<u8>> {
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
    let page_id = doc
        .get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))?;
    let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
    let to_display: Affine = pdf.pages().get(page).map(|p| p.initial_transform(true).to_kurbo()).unwrap_or_default();
    let to_user = to_display.inverse();
    let delta_user = (to_user * Point::new(dx_pt as f64, dy_pt as f64)) - (to_user * Point::ORIGIN);

    let raw = doc.get_page_content(page_id);
    let mut content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    let spans = find_dawal_obj_spans(&content.operations, page);
    let (start_op, end_op, annot) = spans
        .get(index)
        .ok_or_else(|| DawalError::Edit("annotation introuvable".into()))?
        .clone();

    if let Some(Object::Dictionary(meta)) = content.operations[start_op].operands.get_mut(1) {
        let new_x = annot.rect.x as f64 + dx_pt as f64;
        let new_y = annot.rect.y as f64 + dy_pt as f64;
        meta.set("X", Object::Real(new_x));
        meta.set("Y", Object::Real(new_y));
        // Si l'objet est un tableau sérialisé (`/Spec`), met aussi à jour ses coordonnées (x, y)
        // afin qu'une réédition ultérieure remplace le tableau exactement à sa nouvelle position.
        if let Some(raw_spec) = dict_str(meta, b"Spec")
            && let Ok(mut tbl) = serde_json::from_str::<TableSpec>(&raw_spec)
        {
            tbl.x = new_x as f32;
            tbl.y = new_y as f32;
            if let Ok(encoded) = serde_json::to_vec(&tbl) {
                meta.set("Spec", Object::String(encoded, StringFormat::Hexadecimal));
            }
        }
    }

    // Si une translation `cm [1 0 0 1 tx ty]` est déjà en place juste après le `q` d'ouverture,
    // on la cumule directement pour éviter de multiplier les opérateurs sur des déplacements répétés.
    let mut merged_cm = false;
    if start_op + 2 < end_op
        && content.operations[start_op + 1].operator == "q"
        && content.operations[start_op + 2].operator == "cm"
        && content.operations[start_op + 2].operands.len() == 6
    {
        let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));
        let ops_cm = &content.operations[start_op + 2].operands;
        if let (Some(a), Some(b), Some(c), Some(d), Some(tx), Some(ty)) =
            (num(&ops_cm[0]), num(&ops_cm[1]), num(&ops_cm[2]), num(&ops_cm[3]), num(&ops_cm[4]), num(&ops_cm[5]))
            && (a - 1.0).abs() < 1e-5
            && b.abs() < 1e-5
            && c.abs() < 1e-5
            && (d - 1.0).abs() < 1e-5
        {
            content.operations[start_op + 2].operands[4] = Object::Real(tx + delta_user.x);
            content.operations[start_op + 2].operands[5] = Object::Real(ty + delta_user.y);
            merged_cm = true;
        }
    }

    if !merged_cm {
        let cm_op = Operation::new(
            "cm",
            vec![
                Object::Real(1.0),
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(1.0),
                Object::Real(delta_user.x),
                Object::Real(delta_user.y),
            ],
        );
        if start_op + 1 < end_op && content.operations[start_op + 1].operator == "q" {
            content.operations.insert(start_op + 2, cm_op);
        } else {
            content.operations.insert(end_op, Operation::new("Q", vec![]));
            content.operations.insert(start_op + 1, cm_op);
            content.operations.insert(start_op + 1, Operation::new("q", vec![]));
        }
    }

    write_replaced_page_ops(data, doc, page_id, content.operations, None)
}

/// Supprime l'annotation `/DawalObj` d'indice `index` sur la page `page`.
pub fn delete_annotation(data: &[u8], page: usize, index: usize) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = doc
        .get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))?;
    let raw = doc.get_page_content(page_id);
    let content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    let spans = find_dawal_obj_spans(&content.operations, page);
    let (start_op, end_op, _) = spans
        .get(index)
        .ok_or_else(|| DawalError::Edit("annotation introuvable".into()))?;
    remove_op_range_from_page(data, page, *start_op, *end_op)
}

/// Duplique l'annotation `/DawalObj` (tableau, forme, surlignage, dessin, signature…)
/// d'indice `index` sur la page `page`, décalée de `(dx_pt, dy_pt)` en points PDF affichés.
pub fn duplicate_annotation(data: &[u8], page: usize, index: usize, dx_pt: f32, dy_pt: f32) -> Result<Vec<u8>> {
    if !dx_pt.is_finite() || !dy_pt.is_finite() {
        return Err(DawalError::Edit("décalage de duplication invalide".into()));
    }
    let ctx = PageOverlayContext::open(data, page)?;
    let raw = ctx.inc.get_prev_documents().get_page_content(ctx.page_id);
    let content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    let spans = find_dawal_obj_spans(&content.operations, page);
    let (start_op, end_op, annot) = spans
        .get(index)
        .ok_or_else(|| DawalError::Edit("annotation introuvable".into()))?
        .clone();

    let delta_user = (ctx.to_user * Point::new(dx_pt as f64, dy_pt as f64)) - (ctx.to_user * Point::ORIGIN);
    let mut cloned: Vec<Operation> = content.operations[start_op..=end_op].to_vec();
    if let Some(Object::Dictionary(meta)) = cloned[0].operands.get_mut(1) {
        let new_x = annot.rect.x as f64 + dx_pt as f64;
        let new_y = annot.rect.y as f64 + dy_pt as f64;
        meta.set("X", Object::Real(new_x));
        meta.set("Y", Object::Real(new_y));
        if let Some(raw_spec) = dict_str(meta, b"Spec")
            && let Ok(mut tbl) = serde_json::from_str::<TableSpec>(&raw_spec)
        {
            tbl.x = new_x as f32;
            tbl.y = new_y as f32;
            if let Ok(encoded) = serde_json::to_vec(&tbl) {
                meta.set("Spec", Object::String(encoded, StringFormat::Hexadecimal));
            }
        }
    }

    let end_local = cloned.len() - 1;
    let mut merged_cm = false;
    if 2 < end_local
        && cloned[1].operator == "q"
        && cloned[2].operator == "cm"
        && cloned[2].operands.len() == 6
    {
        let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));
        let ops_cm = &cloned[2].operands;
        if let (Some(a), Some(b), Some(c), Some(d), Some(tx), Some(ty)) =
            (num(&ops_cm[0]), num(&ops_cm[1]), num(&ops_cm[2]), num(&ops_cm[3]), num(&ops_cm[4]), num(&ops_cm[5]))
            && (a - 1.0).abs() < 1e-5
            && b.abs() < 1e-5
            && c.abs() < 1e-5
            && (d - 1.0).abs() < 1e-5
        {
            cloned[2].operands[4] = Object::Real(tx + delta_user.x);
            cloned[2].operands[5] = Object::Real(ty + delta_user.y);
            merged_cm = true;
        }
    }
    if !merged_cm {
        let cm_op = Operation::new(
            "cm",
            vec![
                Object::Real(1.0),
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(1.0),
                Object::Real(delta_user.x),
                Object::Real(delta_user.y),
            ],
        );
        if 1 < end_local && cloned[1].operator == "q" {
            cloned.insert(2, cm_op);
        } else {
            cloned.insert(end_local, Operation::new("Q", vec![]));
            cloned.insert(1, cm_op);
            cloned.insert(1, Operation::new("q", vec![]));
        }
    }
    ctx.finish(cloned)
}

/// Lit la configuration complète d'un tableau (`/DawalObj` de type `"table"`) pour le modifier en place.
pub fn get_table_spec(data: &[u8], page: usize, index: usize) -> Result<TableSpec> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_id = doc
        .get_pages()
        .into_values()
        .nth(page)
        .ok_or_else(|| DawalError::Edit(format!("la page {} n'existe pas", page + 1)))?;
    let raw = doc.get_page_content(page_id);
    let content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    let spans = find_dawal_obj_spans(&content.operations, page);
    let (start_op, _, annot) = spans
        .get(index)
        .ok_or_else(|| DawalError::Edit("tableau introuvable".into()))?;
    if annot.kind != "table" {
        return Err(DawalError::Edit("l'annotation sélectionnée n'est pas un tableau".into()));
    }
    let meta = content.operations[*start_op]
        .operands
        .get(1)
        .and_then(|o| o.as_dict().ok())
        .ok_or_else(|| DawalError::Edit("métadonnées de tableau absentes".into()))?;
    let raw_spec = dict_str(meta, b"Spec")
        .ok_or_else(|| DawalError::Edit("ce tableau a été créé avec une ancienne version et ne peut pas être réédité".into()))?;
    let mut spec: TableSpec = serde_json::from_str(&raw_spec)
        .map_err(|e| DawalError::Edit(format!("métadonnées de tableau invalides : {e}")))?;
    spec.page = page;
    spec.x = annot.rect.x;
    spec.y = annot.rect.y;
    Ok(spec)
}

/// Remplace atomiquement un tableau existant (`/DawalObj` de type `"table"`) à son emplacement
/// exact (conserve le Z-order, sans jamais créer de doublon).
pub fn replace_table(data: &[u8], page: usize, index: usize, spec: &TableSpec) -> Result<Vec<u8>> {
    let mut ctx = PageOverlayContext::open(data, page)?;
    let raw = ctx.inc.get_prev_documents().get_page_content(ctx.page_id);
    let mut content = Content::decode(&raw).map_err(|e| DawalError::Edit(e.to_string()))?;
    let spans = find_dawal_obj_spans(&content.operations, page);
    let (start_op, end_op, annot) = spans
        .get(index)
        .ok_or_else(|| DawalError::Edit("tableau introuvable".into()))?
        .clone();
    if annot.kind != "table" {
        return Err(DawalError::Edit("l'annotation sélectionnée n'est pas un tableau".into()));
    }

    let mut normalized = spec.clone();
    normalized.page = page;
    // Garantit que le tableau mis à jour reste dans les limites visibles de la page
    // (ex. après rotation de la page ou élargissement près du bord droit).
    if let Ok(pdf) = Pdf::new(Arc::new(data.to_vec()))
        && let Some(hpage) = pdf.pages().get(page)
    {
        let (pw, ph) = hpage.render_dimensions();
        if pw > 32.0 && ph > 32.0 {
            normalized.width = normalized.width.clamp(24.0, (pw - 16.0).max(24.0));
            normalized.x = normalized.x.clamp(8.0, (pw - normalized.width - 8.0).max(8.0));
            normalized.y = normalized.y.clamp(8.0, (ph - 24.0).max(8.0));
        }
    }

    let body_res = ctx.alloc_name(b"Font", "DawalTF");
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
    let (new_ops, body_id, head_id) =
        build_table_ops(&normalized, ctx.to_user, body_res.clone(), head_res.clone(), &mut ctx.inc.new_document)?;
    if let Some(id) = body_id {
        ctx.add_resource(b"Font", body_res, id);
    }
    if let Some(id) = head_id {
        ctx.add_resource(b"Font", head_res, id);
    }

    content.operations.splice(start_op..=end_op, new_ops);
    let mut stream = Stream::new(Dictionary::new(), Content { operations: content.operations }.encode()?);
    let _ = stream.compress();
    let stream_id = ctx.inc.new_document.add_object(stream);
    ctx.inc.opt_clone_object_to_new_document(ctx.page_id)?;
    let res_id = ctx.inc.new_document.add_object(ctx.resources);
    let page_dict = ctx.inc.new_document.get_object_mut(ctx.page_id).and_then(Object::as_dict_mut)?;
    page_dict.set("Resources", Object::Reference(res_id));
    page_dict.set("Contents", Object::Reference(stream_id));

    let mut out = Vec::with_capacity(data.len() + 8192);
    ctx.inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// 7. En-têtes et pieds de page normalisés (`/DawalHF`)
// ---------------------------------------------------------------------------

pub(crate) fn find_dawal_hf_spans(ops: &[Operation]) -> Vec<(usize, usize, Option<HeaderFooterSpec>)> {
    let mut out = Vec::new();
    let mut mc_depth = 0usize;
    let mut active: Option<(usize, usize, Option<HeaderFooterSpec>)> = None;

    for (i, op) in ops.iter().enumerate() {
        match op.operator.as_str() {
            "BMC" => mc_depth += 1,
            "BDC" => {
                let is_hf = active.is_none()
                    && op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"DawalHF".as_slice());
                if is_hf {
                    let parsed = op
                        .operands
                        .get(1)
                        .and_then(|o| o.as_dict().ok())
                        .and_then(|d| dict_str(d, b"Spec"))
                        .and_then(|s| serde_json::from_str::<HeaderFooterSpec>(&s).ok());
                    active = Some((i, mc_depth, parsed));
                }
                mc_depth += 1;
            }
            "EMC" => {
                mc_depth = mc_depth.saturating_sub(1);
                if let Some((start_op, target_depth, spec)) = active.as_ref()
                    && mc_depth == *target_depth
                {
                    out.push((*start_op, i, spec.clone()));
                    active = None;
                }
            }
            _ => {}
        }
    }
    out
}

fn expand_hf_tokens(template: &str, page_num: u32, total_pages: u32, date_text: &str) -> String {
    template
        .replace("{page}", &page_num.to_string())
        .replace("{total}", &total_pages.to_string())
        .replace("{date}", date_text)
}

/// Lit la configuration d'en-tête / pied de page `/DawalHF` du document si elle existe.
pub fn get_header_footer(data: &[u8]) -> Result<Option<HeaderFooterSpec>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    for page_id in doc.get_pages().into_values() {
        let raw = doc.get_page_content(page_id);
        if raw.is_empty() {
            continue;
        }
        let Ok(content) = Content::decode(&raw) else { continue };
        for (_, _, spec) in find_dawal_hf_spans(&content.operations) {
            if let Some(s) = spec {
                return Ok(Some(s));
            }
        }
    }
    Ok(None)
}

/// Applique (ou met à jour sans doublon) l'en-tête et le pied de page sur toutes les pages du document.
pub fn set_header_footer(data: &[u8], spec: &HeaderFooterSpec) -> Result<Vec<u8>> {
    if !spec.font_size.is_finite() || !(6.0..=36.0).contains(&spec.font_size) {
        return Err(DawalError::Edit("taille de police d'en-tête/pied de page invalide (6 à 36 pt)".into()));
    }
    if !spec.margin_top_pt.is_finite() || !spec.margin_bottom_pt.is_finite() || !spec.margin_x_pt.is_finite() {
        return Err(DawalError::Edit("marges d'en-tête/pied de page invalides".into()));
    }

    let has_any_header = !spec.header_left.trim().is_empty()
        || !spec.header_center.trim().is_empty()
        || !spec.header_right.trim().is_empty()
        || spec.header_rule;
    let has_any_footer = !spec.footer_left.trim().is_empty()
        || !spec.footer_center.trim().is_empty()
        || !spec.footer_right.trim().is_empty()
        || spec.footer_rule;
    if !has_any_header && !has_any_footer {
        return remove_header_footer(data);
    }

    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if pages.is_empty() {
        return Err(DawalError::NothingToDo);
    }
    let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
    let total_pages = pages.len() as u32;
    let start_num = spec.start_page_number.max(1);
    let size = spec.font_size as f64;
    let spec_json = serde_json::to_vec(spec).map_err(|e| DawalError::Edit(e.to_string()))?;

    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let mut changed = false;

    for (p_idx, &page_id) in pages.iter().enumerate() {
        let prev_doc = inc.get_prev_documents();
        let raw = prev_doc.get_page_content(page_id);
        let mut ops = if raw.is_empty() {
            Vec::new()
        } else {
            Content::decode(&raw)
                .map_err(|e| DawalError::Edit(format!("contenu de la page {} illisible : {e}", p_idx + 1)))?
                .operations
        };

        // Supprime tout ancien bloc `/DawalHF` sur cette page.
        let old_spans = find_dawal_hf_spans(&ops);
        let had_old = !old_spans.is_empty();
        for (s, e, _) in old_spans.into_iter().rev() {
            if e < ops.len() && s <= e {
                ops.drain(s..=e);
            }
        }

        let skip = spec.skip_first_page && p_idx == 0;
        if skip {
            if had_old {
                let mut stream = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
                let _ = stream.compress();
                let stream_id = inc.new_document.add_object(stream);
                inc.opt_clone_object_to_new_document(page_id)?;
                inc.new_document
                    .get_object_mut(page_id)
                    .and_then(Object::as_dict_mut)?
                    .set("Contents", Object::Reference(stream_id));
                changed = true;
            }
            continue;
        }

        let Some(hpage) = pdf.pages().get(p_idx) else { continue };
        let to_display: Affine = hpage.initial_transform(true).to_kurbo();
        let to_user = to_display.inverse();
        let (pw_f32, ph_f32) = hpage.render_dimensions();
        let (pw, ph) = (pw_f32 as f64, ph_f32 as f64);

        let margin_x = (spec.margin_x_pt as f64).clamp(12.0, (pw * 0.35).max(12.0));
        let margin_top = (spec.margin_top_pt as f64).clamp(18.0, (ph * 0.25).max(18.0));
        let margin_bottom = (spec.margin_bottom_pt as f64).clamp(18.0, (ph * 0.25).max(18.0));
        let usable_w = (pw - 2.0 * margin_x).max(40.0);

        let mut resources = merged_page_resources(inc.get_prev_documents(), page_id);
        let font_res = {
            let existing = resources.get(b"Font").and_then(Object::as_dict).ok();
            let mut n = 1usize;
            loop {
                let cand = format!("DawalHF{n}").into_bytes();
                if existing.is_none_or(|d| !d.has(&cand)) {
                    break cand;
                }
                n += 1;
            }
        };
        let mut font = RichFont::open(&spec.font_family, spec.bold, spec.italic, font_res.clone());
        let page_num = start_num + p_idx as u32;

        let hl = expand_hf_tokens(&spec.header_left, page_num, total_pages, &spec.date_text);
        let hc = expand_hf_tokens(&spec.header_center, page_num, total_pages, &spec.date_text);
        let hr = expand_hf_tokens(&spec.header_right, page_num, total_pages, &spec.date_text);
        let fl = expand_hf_tokens(&spec.footer_left, page_num, total_pages, &spec.date_text);
        let fc = expand_hf_tokens(&spec.footer_center, page_num, total_pages, &spec.date_text);
        let fr = expand_hf_tokens(&spec.footer_right, page_num, total_pages, &spec.date_text);

        let mut hf_ops = Vec::new();
        let meta = dictionary! {
            "V" => 1i64,
            "Spec" => Object::String(spec_json.clone(), StringFormat::Hexadecimal),
        };
        hf_ops.push(Operation::new("BDC", vec![Object::Name(b"DawalHF".to_vec()), Object::Dictionary(meta)]));
        hf_ops.push(Operation::new("q", vec![]));
        hf_ops.push(fill_rgb_op(spec.color));
        hf_ops.push(stroke_rgb_op(spec.color));

        // Positionnement en-tête dans la bande haute (au-dessus de la marge supérieure utile)
        if has_any_header {
            let h_hi = (margin_top - 6.0).max(size + 6.0).min((ph - 12.0).max(size + 6.0));
            let h_lo = (size + 6.0).min(h_hi);
            let hy = (margin_top * 0.62).clamp(h_lo, h_hi);
            if !hl.trim().is_empty() {
                let enc = font.encode_object(hl.trim());
                push_text_line(&mut hf_ops, to_user, margin_x, hy, font.resource(), size, enc);
            }
            if !hc.trim().is_empty() {
                let s = hc.trim();
                let w = font.text_width(s, size);
                let cx = margin_x + ((usable_w - w) / 2.0).max(0.0);
                let enc = font.encode_object(s);
                push_text_line(&mut hf_ops, to_user, cx, hy, font.resource(), size, enc);
            }
            if !hr.trim().is_empty() {
                let s = hr.trim();
                let w = font.text_width(s, size);
                let rx = (pw - margin_x - w).max(margin_x);
                let enc = font.encode_object(s);
                push_text_line(&mut hf_ops, to_user, rx, hy, font.resource(), size, enc);
            }
            if spec.header_rule {
                let ry = (margin_top - 3.0).max(hy + 4.0).min(ph - 8.0);
                hf_ops.push(Operation::new("w", vec![Object::Real(0.5)]));
                push_line(&mut hf_ops, to_user, margin_x, ry, pw - margin_x, ry);
            }
        }

        // Positionnement pied de page dans la bande basse (sous la marge inférieure utile)
        if has_any_footer {
            let f_hi = (ph - 10.0).max(12.0);
            let f_lo = (ph - margin_bottom + size + 5.0).min(f_hi);
            let fy = (ph - margin_bottom * 0.42).clamp(f_lo, f_hi);
            if spec.footer_rule {
                let ry = (ph - margin_bottom + 3.0).min(fy - size - 2.0).max(8.0);
                hf_ops.push(Operation::new("w", vec![Object::Real(0.5)]));
                push_line(&mut hf_ops, to_user, margin_x, ry, pw - margin_x, ry);
            }
            if !fl.trim().is_empty() {
                let enc = font.encode_object(fl.trim());
                push_text_line(&mut hf_ops, to_user, margin_x, fy, font.resource(), size, enc);
            }
            if !fc.trim().is_empty() {
                let s = fc.trim();
                let w = font.text_width(s, size);
                let cx = margin_x + ((usable_w - w) / 2.0).max(0.0);
                let enc = font.encode_object(s);
                push_text_line(&mut hf_ops, to_user, cx, fy, font.resource(), size, enc);
            }
            if !fr.trim().is_empty() {
                let s = fr.trim();
                let w = font.text_width(s, size);
                let rx = (pw - margin_x - w).max(margin_x);
                let enc = font.encode_object(s);
                push_text_line(&mut hf_ops, to_user, rx, fy, font.resource(), size, enc);
            }
        }

        hf_ops.push(Operation::new("Q", vec![]));
        hf_ops.push(Operation::new("EMC", vec![]));

        if let Some(font_id) = font.build_object(&mut inc.new_document)? {
            let mut sub = resources.get(b"Font").and_then(Object::as_dict).cloned().unwrap_or_default();
            sub.set(font_res, Object::Reference(font_id));
            resources.set(b"Font".to_vec(), Object::Dictionary(sub));
        }

        // Enveloppe le flux existant une seule fois s'il n'est pas isolé au niveau racine.
        let (needs_wrap, unclosed) = ops_q_stats(&ops);
        let mut final_ops = Vec::with_capacity(ops.len() + hf_ops.len() + unclosed + 2);
        if needs_wrap && !ops.is_empty() {
            final_ops.push(Operation::new("q", vec![]));
            final_ops.append(&mut ops);
            for _ in 0..=unclosed {
                final_ops.push(Operation::new("Q", vec![]));
            }
        } else {
            final_ops.append(&mut ops);
        }
        final_ops.extend(hf_ops);

        let mut stream = Stream::new(Dictionary::new(), Content { operations: final_ops }.encode()?);
        let _ = stream.compress();
        let stream_id = inc.new_document.add_object(stream);
        let res_id = inc.new_document.add_object(resources);
        inc.opt_clone_object_to_new_document(page_id)?;
        let page_dict = inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?;
        page_dict.set("Resources", Object::Reference(res_id));
        page_dict.set("Contents", Object::Reference(stream_id));
        changed = true;
    }

    if !changed {
        return Ok(data.to_vec());
    }
    let mut out = Vec::with_capacity(data.len() + 16384);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

/// Supprime l'en-tête et le pied de page `/DawalHF` de toutes les pages du document.
pub fn remove_header_footer(data: &[u8]) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let mut changed = false;

    for &page_id in &pages {
        let raw = inc.get_prev_documents().get_page_content(page_id);
        if raw.is_empty() {
            continue;
        }
        let Ok(mut content) = Content::decode(&raw) else { continue };
        let spans = find_dawal_hf_spans(&content.operations);
        if spans.is_empty() {
            continue;
        }
        for (s, e, _) in spans.into_iter().rev() {
            if e < content.operations.len() && s <= e {
                content.operations.drain(s..=e);
            }
        }
        let mut stream = Stream::new(Dictionary::new(), Content { operations: content.operations }.encode()?);
        let _ = stream.compress();
        let stream_id = inc.new_document.add_object(stream);
        inc.opt_clone_object_to_new_document(page_id)?;
        inc.new_document
            .get_object_mut(page_id)
            .and_then(Object::as_dict_mut)?
            .set("Contents", Object::Reference(stream_id));
        changed = true;
    }

    if !changed {
        return Ok(data.to_vec());
    }
    let mut out = Vec::with_capacity(data.len() + 8192);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}
