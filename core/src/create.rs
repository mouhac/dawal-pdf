//! Création d'un nouveau PDF : à partir d'images (PNG, JPEG, WebP, BMP),
//! de pages vierges, ou d'un texte mis en page automatiquement avec police Unicode intégrée.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use image::ImageFormat;
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Encoding, Object, ObjectId, Stream, StringFormat, dictionary};
use unicode_normalization::UnicodeNormalization;

use crate::error::{DawalError, Result, io_err};
use crate::fonts::{EmbedPlan, FontRequest, find_system_font};

/// Format de page pour la création d'un PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatePageFormat {
    A4,
    Letter,
    A3,
    /// Adapte chaque page aux dimensions exactes de son image (uniquement pour les images).
    FitImage,
}

impl CreatePageFormat {
    /// Dimensions portrait en points PDF (1 pt = 1/72 pouce).
    pub fn portrait_pt(self) -> (f64, f64) {
        match self {
            Self::A4 | Self::FitImage => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
            Self::A3 => (841.89, 1190.55),
        }
    }
}

/// Orientation de page pour la création depuis des images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOrientation {
    /// Choisit automatiquement portrait ou paysage selon le format de chaque image.
    Auto,
    Portrait,
    Landscape,
}

/// Options de création d'un PDF à partir d'images.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreateFromImagesOptions {
    pub format: CreatePageFormat,
    pub orientation: CreateOrientation,
    /// Marge uniforme en points PDF (ignorée si `format == FitImage`).
    pub margin_pt: f32,
}

impl Default for CreateFromImagesOptions {
    fn default() -> Self {
        Self { format: CreatePageFormat::A4, orientation: CreateOrientation::Auto, margin_pt: 28.35 }
    }
}

/// Options de création d'un PDF de pages vierges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateBlankOptions {
    pub page_count: usize,
    pub format: CreatePageFormat,
    pub landscape: bool,
}

impl Default for CreateBlankOptions {
    fn default() -> Self {
        Self { page_count: 1, format: CreatePageFormat::A4, landscape: false }
    }
}

/// Options de création d'un PDF à partir de texte.
#[derive(Debug, Clone, PartialEq)]
pub struct CreateFromTextOptions {
    pub title: Option<String>,
    pub body: String,
    pub format: CreatePageFormat,
    pub landscape: bool,
    pub font_size: f32,
    pub margin_pt: f32,
}

impl Default for CreateFromTextOptions {
    fn default() -> Self {
        Self {
            title: None,
            body: String::new(),
            format: CreatePageFormat::A4,
            landscape: false,
            font_size: 11.0,
            margin_pt: 56.7,
        }
    }
}

/// Inspecte les marqueurs SOF d'un flux JPEG brut pour vérifier qu'il s'agit bien d'un
/// JPEG standard 8 bits à 1 (niveaux de gris) ou 3 (YCbCr/RGB) composantes.
/// Indispensable car `image` (`zune-jpeg`) convertit les JPEG CMYK/YCCK 4 composantes en
/// `ColorType::Rgb8` au décodage : un tel flux brut ne doit jamais être injecté tel quel
/// sous `/ColorSpace /DeviceRGB`.
fn raw_jpeg_dct_colorspace(bytes: &[u8]) -> Option<&'static str> {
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
        // Marqueurs sans payload (RST0..7, SOI, EOI, TEM).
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
        // SOF0 (baseline), SOF1 (extended sequential), SOF2 (progressive) : seuls formats DCTDecode sûrs.
        if matches!(marker, 0xC0..=0xC2) {
            if seg_len < 8 {
                return None;
            }
            let precision = bytes[i + 2];
            let components = bytes[i + 7];
            if precision != 8 {
                return None;
            }
            return match components {
                1 => Some("DeviceGray"),
                3 => Some("DeviceRGB"),
                _ => None, // CMYK / YCCK (4 composantes) → passe par le décodage FlateDecode RGB.
            };
        }
        // Autres marqueurs SOF (sans perte, arithmétique, hiérarchique…) : ne pas injecter brut.
        if matches!(marker, 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            return None;
        }
        // SOS (début des données compressées) : aucun SOF rencontré avant.
        if marker == 0xDA {
            return None;
        }
        i += seg_len;
    }
    None
}

/// Crée un PDF en mémoire contenant une image par page (PNG, JPEG, WebP, BMP).
pub fn create_pdf_from_images_bytes(images: &[Vec<u8>], options: &CreateFromImagesOptions) -> Result<Vec<u8>> {
    if images.is_empty() {
        return Err(DawalError::NothingToDo);
    }
    if !options.margin_pt.is_finite() || options.margin_pt < 0.0 {
        return Err(DawalError::Edit("marge invalide".into()));
    }

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::with_capacity(images.len());

    for (idx, raw) in images.iter().enumerate() {
        let format = image::guess_format(raw)
            .map_err(|_| DawalError::Edit(format!("image #{} : format non reconnu (utilisez PNG, JPEG, WebP ou BMP)", idx + 1)))?;
        let decoded = image::load_from_memory(raw)
            .map_err(|e| DawalError::Edit(format!("image #{} illisible : {e}", idx + 1)))?;
        let (pw, ph) = (decoded.width(), decoded.height());
        if pw == 0 || ph == 0 {
            return Err(DawalError::Edit(format!("image #{} vide", idx + 1)));
        }

        // Insertion directe uniquement pour les JPEG 8 bits à 1 ou 3 composantes vérifiés
        // dans le marqueur SOF ; tout le reste (PNG, WebP, BMP, RGBA, CMYK/YCCK JPEG…) est
        // converti proprement en RGB FlateDecode (+ /SMask si transparence).
        let img_id = if format == ImageFormat::Jpeg
            && let Some(cs) = raw_jpeg_dct_colorspace(raw)
        {
            doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => pw as i64,
                    "Height" => ph as i64,
                    "ColorSpace" => cs,
                    "BitsPerComponent" => 8,
                    "Filter" => "DCTDecode",
                },
                raw.clone(),
            ))
        } else {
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
            doc.add_object(Stream::new(dict, deflate_best(&rgb)?))
        };

        let (page_w, page_h, draw_x, draw_y, draw_w, draw_h) = if options.format == CreatePageFormat::FitImage {
            let mut w = pw as f64;
            let mut h = ph as f64;
            let max_side = w.max(h);
            if max_side > 14_400.0 {
                let s = 14_400.0 / max_side;
                w *= s;
                h *= s;
            }
            (w, h, 0.0, 0.0, w, h)
        } else {
            let (base_w, base_h) = options.format.portrait_pt();
            let landscape = match options.orientation {
                CreateOrientation::Auto => pw > ph,
                CreateOrientation::Portrait => false,
                CreateOrientation::Landscape => true,
            };
            let (page_w, page_h) = if landscape { (base_h, base_w) } else { (base_w, base_h) };
            let margin = options.margin_pt as f64;
            let avail_w = page_w - 2.0 * margin;
            let avail_h = page_h - 2.0 * margin;
            if avail_w < 10.0 || avail_h < 10.0 {
                return Err(DawalError::Edit("marge trop grande pour ce format de page".into()));
            }
            let scale = (avail_w / pw as f64).min(avail_h / ph as f64);
            let draw_w = pw as f64 * scale;
            let draw_h = ph as f64 * scale;
            let draw_x = (page_w - draw_w) / 2.0;
            let draw_y = (page_h - draw_h) / 2.0;
            (page_w, page_h, draw_x, draw_y, draw_w, draw_h)
        };

        let content = Content {
            operations: vec![
                Operation::new("q", vec![]),
                Operation::new(
                    "cm",
                    vec![
                        Object::Real(draw_w),
                        Object::Integer(0),
                        Object::Integer(0),
                        Object::Real(draw_h),
                        Object::Real(draw_x),
                        Object::Real(draw_y),
                    ],
                ),
                Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
                Operation::new("Q", vec![]),
            ],
        };
        let mut content_stream = Stream::new(Dictionary::new(), content.encode()?);
        let _ = content_stream.compress();
        let content_id = doc.add_object(content_stream);

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(page_w), Object::Real(page_h)],
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => img_id },
            },
            "Contents" => content_id,
        });
        kids.push(Object::Reference(page_id));
    }

    finalize_document(&mut doc, pages_id, kids)
}

/// Variante fichiers de [`create_pdf_from_images_bytes`]. Renvoie le nombre de pages créées.
pub fn create_pdf_from_images<P: AsRef<Path>>(
    image_paths: &[P],
    output: impl AsRef<Path>,
    options: &CreateFromImagesOptions,
) -> Result<usize> {
    let images: Vec<Vec<u8>> = image_paths
        .iter()
        .map(|p| {
            let p = p.as_ref();
            std::fs::read(p).map_err(io_err(p))
        })
        .collect::<Result<Vec<_>>>()?;
    let bytes = create_pdf_from_images_bytes(&images, options)?;
    write_output(output.as_ref(), &bytes)?;
    Ok(images.len())
}

/// Crée un PDF de `options.page_count` pages vierges en mémoire.
pub fn create_blank_pdf_bytes(options: &CreateBlankOptions) -> Result<Vec<u8>> {
    if options.page_count == 0 || options.page_count > 500 {
        return Err(DawalError::Edit("le nombre de pages doit être compris entre 1 et 500".into()));
    }
    let (base_w, base_h) = options.format.portrait_pt();
    let (page_w, page_h) = if options.landscape { (base_h, base_w) } else { (base_w, base_h) };

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::with_capacity(options.page_count);
    for _ in 0..options.page_count {
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(page_w), Object::Real(page_h)],
            "Resources" => Dictionary::new(),
        });
        kids.push(Object::Reference(page_id));
    }
    finalize_document(&mut doc, pages_id, kids)
}

/// Variante fichier de [`create_blank_pdf_bytes`]. Renvoie le nombre de pages créées.
pub fn create_blank_pdf(output: impl AsRef<Path>, options: &CreateBlankOptions) -> Result<usize> {
    let bytes = create_blank_pdf_bytes(options)?;
    write_output(output.as_ref(), &bytes)?;
    Ok(options.page_count)
}

/// Largeur approchée d'Helvetica en millièmes d'em (utilisée seulement si aucune police
/// TrueType système ou intégrée n'est disponible).
fn standard_char_width_em(c: char, bold: bool) -> f64 {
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

/// Encodeur de texte pour la création PDF : police Unicode TrueType intégrée (`EmbedPlan`),
/// avec cache des largeurs par caractère et repli Helvetica WinAnsi en dernier recours.
enum TextFont {
    Embedded { plan: EmbedPlan, widths: HashMap<char, f64> },
    Standard { resource: Vec<u8>, base_name: &'static str, bold: bool },
}

impl TextFont {
    fn open(names: &[&str], resource: &[u8], fallback_base: &'static str, bold: bool) -> Self {
        for &name in names {
            if let Some(req) = FontRequest::from_name(name)
                && let Some(sys) = find_system_font(&req)
            {
                return Self::Embedded {
                    plan: EmbedPlan::new(sys, resource.to_vec()),
                    widths: HashMap::new(),
                };
            }
        }
        Self::Standard { resource: resource.to_vec(), base_name: fallback_base, bold }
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
            Self::Standard { bold, .. } => standard_char_width_em(c, *bold),
        }
    }

    fn text_width(&mut self, s: &str, size: f64) -> f64 {
        let mut total = 0.0;
        for c in s.chars() {
            total += self.char_width_em(c) * size;
        }
        total
    }

    fn encode_object(&mut self, text: &str) -> Object {
        let normalized: String = text.nfc().collect();
        match self {
            Self::Embedded { plan, .. } => {
                if let Some(enc) = plan.encode(&normalized) {
                    return Object::String(enc.codes, StringFormat::Hexadecimal);
                }
                // Repli caractère par caractère sur le texte déjà normalisé NFC (préserve 'é', 'à'…).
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

/// Nettoie une chaîne (retire le BOM UTF-8 et les caractères de contrôle non imprimables
/// autres que `\n`).
fn sanitize_text(s: &str, allow_newlines: bool) -> String {
    let normalized = s.trim_start_matches('\u{FEFF}').replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
    normalized
        .nfc()
        .filter_map(|c| {
            if c == '\n' {
                Some(if allow_newlines { '\n' } else { ' ' })
            } else if c == '\u{FEFF}' || (c.is_control() && c != '\n') {
                None
            } else {
                Some(c)
            }
        })
        .collect()
}

/// Coupe une ligne logique en lignes visuelles tenant dans `max_w` points : préserve
/// l'indentation de début de ligne (espaces / tabulations) et coupe les mots trop longs
/// (URL sans espace) caractère par caractère.
fn wrap_paragraph(para: &str, font: &mut TextFont, size: f64, max_w: f64) -> Vec<String> {
    if para.is_empty() {
        return vec![String::new()];
    }
    let space_w = font.char_width_em(' ') * size;
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0;

    // Préserve l'indentation initiale (espaces / tabulations converties) dans la limite de la ligne.
    let leading_spaces = para.bytes().take_while(|&b| b == b' ').count();
    for _ in 0..leading_spaces {
        if cur_w + space_w <= max_w {
            cur.push(' ');
            cur_w += space_w;
        }
    }
    let rest = &para[leading_spaces..];
    if rest.is_empty() {
        return vec![String::new()];
    }

    for word in rest.split(' ') {
        if word.is_empty() {
            if cur_w + space_w <= max_w {
                cur.push(' ');
                cur_w += space_w;
            }
            continue;
        }
        let word_w = font.text_width(word, size);
        let need_space = !cur.is_empty() && !cur.ends_with(' ');
        let add_w = word_w + if need_space { space_w } else { 0.0 };
        if cur_w + add_w <= max_w {
            if need_space {
                cur.push(' ');
            }
            cur.push_str(word);
            cur_w += add_w;
            continue;
        }
        if !cur.trim().is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        } else {
            cur.clear();
            cur_w = 0.0;
        }
        if word_w <= max_w {
            cur.push_str(word);
            cur_w = word_w;
        } else {
            // Mot plus large qu'une ligne : découpe caractère par caractère.
            for ch in word.chars() {
                let cw = font.char_width_em(ch) * size;
                if !cur.is_empty() && cur_w + cw > max_w {
                    lines.push(std::mem::take(&mut cur));
                    cur_w = 0.0;
                }
                cur.push(ch);
                cur_w += cw;
            }
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Crée un PDF mis en page automatiquement à partir d'un titre facultatif et d'un texte brut.
/// Renvoie `(octets_pdf, nombre_de_pages)`.
pub fn create_pdf_from_text_bytes(options: &CreateFromTextOptions) -> Result<(Vec<u8>, usize)> {
    let clean_title = options
        .title
        .as_deref()
        .map(|t| sanitize_text(t, false))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let body = sanitize_text(&options.body, true);
    if clean_title.is_none() && body.trim().is_empty() {
        return Err(DawalError::NothingToDo);
    }
    if !options.font_size.is_finite() || !(6.0..=72.0).contains(&options.font_size) {
        return Err(DawalError::Edit("taille de police invalide (6 à 72 pt)".into()));
    }
    if !options.margin_pt.is_finite() || options.margin_pt < 0.0 {
        return Err(DawalError::Edit("marge invalide".into()));
    }

    let (base_w, base_h) = options.format.portrait_pt();
    let (page_w, page_h) = if options.landscape { (base_h, base_w) } else { (base_w, base_h) };
    let margin = options.margin_pt as f64;
    let avail_w = page_w - 2.0 * margin;
    let avail_h = page_h - 2.0 * margin;

    let body_size = options.font_size as f64;
    let body_leading = body_size * 1.42;
    let title_size = (body_size * 1.65).min(32.0).max(body_size);
    let title_leading = title_size * 1.3;

    if avail_w < 40.0 || avail_h < title_size.max(body_size) {
        return Err(DawalError::Edit("marge trop grande pour ce format de page".into()));
    }

    let mut body_font = TextFont::open(&["Arimo", "Arial"], b"F1", "Helvetica", false);
    let mut title_font = TextFont::open(&["Arimo-Bold", "Arial-Bold"], b"F2", "Helvetica-Bold", true);

    // Construit la séquence de lignes (is_title, font_size, leading, texte).
    let mut planned: Vec<(bool, f64, f64, String)> = Vec::new();
    if let Some(t) = clean_title {
        for line in wrap_paragraph(&t, &mut title_font, title_size, avail_w) {
            planned.push((true, title_size, title_leading, line));
        }
        planned.push((false, body_size, body_leading * 0.7, String::new()));
    }
    for para in body.strip_suffix('\n').unwrap_or(&body).split('\n') {
        for line in wrap_paragraph(para, &mut body_font, body_size, avail_w) {
            planned.push((false, body_size, body_leading, line));
        }
    }

    // Pagination en flux d'opérations par page. On suit `has_line_on_page` (pas seulement
    // `cur_ops.is_empty()`) afin que des lignes vides en début de document ou après un saut
    // de page déclenchent bien un saut de page sans jamais pousser le texte sous la marge.
    let mut page_ops: Vec<Vec<Operation>> = Vec::new();
    let mut cur_ops: Vec<Operation> = Vec::new();
    let mut has_line_on_page = false;
    let mut y = page_h - margin;

    for (is_title, size, leading, text) in planned {
        if y - size < margin && has_line_on_page {
            page_ops.push(std::mem::take(&mut cur_ops));
            y = page_h - margin;
        }
        y -= size;
        if !text.is_empty() {
            let (res_name, encoded) = if is_title {
                (title_font.resource().to_vec(), title_font.encode_object(&text))
            } else {
                (body_font.resource().to_vec(), body_font.encode_object(&text))
            };
            cur_ops.push(Operation::new("BT", vec![]));
            cur_ops.push(Operation::new("Tf", vec![Object::Name(res_name), Object::Real(size)]));
            cur_ops.push(Operation::new("Td", vec![Object::Real(margin), Object::Real(y)]));
            cur_ops.push(Operation::new("Tj", vec![encoded]));
            cur_ops.push(Operation::new("ET", vec![]));
        }
        y -= leading - size;
        has_line_on_page = true;
    }
    if has_line_on_page || page_ops.is_empty() {
        page_ops.push(cur_ops);
    }

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut font_dict = Dictionary::new();
    if let Some(id) = body_font.build_object(&mut doc)? {
        font_dict.set(body_font.resource().to_vec(), Object::Reference(id));
    }
    if let Some(id) = title_font.build_object(&mut doc)? {
        font_dict.set(title_font.resource().to_vec(), Object::Reference(id));
    }
    let resources_id = doc.add_object(dictionary! { "Font" => font_dict });

    let page_count = page_ops.len();
    let mut kids = Vec::with_capacity(page_count);
    for ops in page_ops {
        let mut stream = Stream::new(Dictionary::new(), Content { operations: ops }.encode()?);
        let _ = stream.compress();
        let content_id = doc.add_object(stream);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(page_w), Object::Real(page_h)],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        kids.push(Object::Reference(page_id));
    }

    let bytes = finalize_document(&mut doc, pages_id, kids)?;
    Ok((bytes, page_count))
}

/// Variante fichier de [`create_pdf_from_text_bytes`]. Renvoie le nombre de pages créées.
pub fn create_pdf_from_text(output: impl AsRef<Path>, options: &CreateFromTextOptions) -> Result<usize> {
    let (bytes, pages) = create_pdf_from_text_bytes(options)?;
    write_output(output.as_ref(), &bytes)?;
    Ok(pages)
}

fn finalize_document(doc: &mut Document, pages_id: ObjectId, kids: Vec<Object>) -> Result<Vec<u8>> {
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => count,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.renumber_objects();
    let mut buf = Vec::new();
    doc.save_to(&mut buf).map_err(|e| DawalError::Edit(format!("enregistrement impossible : {e}")))?;
    Ok(buf)
}

fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    std::fs::write(path, bytes).map_err(io_err(path))
}

fn deflate_best(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(bytes)
        .and_then(|_| enc.finish())
        .map_err(|e| DawalError::Edit(format!("compression impossible : {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_jpeg_with_sof(marker: u8, precision: u8, components: u8) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, marker];
        let seg_len = (8 + 3 * components as u16).to_be_bytes();
        out.extend_from_slice(&seg_len);
        out.push(precision);
        out.extend_from_slice(&16u16.to_be_bytes());
        out.extend_from_slice(&16u16.to_be_bytes());
        out.push(components);
        for c in 1..=components {
            out.extend_from_slice(&[c, 0x11, 0x00]);
        }
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    #[test]
    fn raw_jpeg_sof_rejette_cmyk_et_formats_non_standard() {
        assert_eq!(raw_jpeg_dct_colorspace(&fake_jpeg_with_sof(0xC0, 8, 1)), Some("DeviceGray"));
        assert_eq!(raw_jpeg_dct_colorspace(&fake_jpeg_with_sof(0xC0, 8, 3)), Some("DeviceRGB"));
        assert_eq!(raw_jpeg_dct_colorspace(&fake_jpeg_with_sof(0xC2, 8, 3)), Some("DeviceRGB"));
        assert_eq!(raw_jpeg_dct_colorspace(&fake_jpeg_with_sof(0xC0, 8, 4)), None);
        assert_eq!(raw_jpeg_dct_colorspace(&fake_jpeg_with_sof(0xC0, 12, 3)), None);
        assert_eq!(raw_jpeg_dct_colorspace(&fake_jpeg_with_sof(0xC3, 8, 3)), None);
    }
}
