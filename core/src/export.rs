//! Export PDF haute qualité (100 % Rust pur, hors ligne, Windows & Linux Ubuntu).
//!
//! Formats pris en charge :
//! - **Microsoft Word (`.docx`)** : OOXML ECMA-376 strict (tailles de page & marges, sauts de page,
//!   titres détectés H1–H3 + correspondance signets, paragraphes, polices, tailles, couleurs, gras,
//!   italique, souligné, barré, alignement, listes à puces et numérotées `<w:numPr>`, vrais tableaux
//!   `<w:tbl>` avec bordures/fonds/largeurs, liens hypertextes `<w:hyperlink>`, images extraites
//!   `<w:drawing>` dans `word/media/` avec déduplication, et gestion propre des pages scannées).
//! - **Microsoft Excel (`.xlsx`)** : OOXML ECMA-376 strict (une feuille par tableau détecté avec
//!   en-têtes stylés, bordures, zébrage, largeurs auto et filtre automatique ; repli structuré
//!   par page si aucun tableau n'est détecté).
//! - **Images (`.png`, `.jpg`)** : rendu haute résolution configurable (72 / 150 / 200 / 300 DPI)
//!   et qualité JPEG réglable.
//! - **Page Web autonome (`.html`)** : HTML5 + CSS responsive, tableaux, liens et images en base64.
//! - **Markdown (`.md`)** et **Texte brut (`.txt`)** en UTF-8 propre.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps, InterpreterCache,
    InterpreterSettings, Paint, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
use lopdf::Document;

use crate::document::PdfDocument;
use crate::edit::{base_font_names, fill_colors, group_lines, marked_ids, mcid_parents, page_rules};
use crate::error::{DawalError, Result, io_err};
use crate::links::{LinkTarget, OutlineItem, PageLink, annotation_links};
use crate::ranges::PageRange;
use crate::replace::prepare_page;
use crate::text::TextRect;

/// Format d'export souhaité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Docx,
    Xlsx,
    Png,
    Jpeg,
    Html,
    Markdown,
    Text,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Html => "html",
            Self::Markdown => "md",
            Self::Text => "txt",
        }
    }

    pub fn is_image(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg)
    }
}

/// Comportement face aux pages scannées (sans texte vectoriel visible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScannedPageMode {
    /// Image fidèle de la page + texte OCR extrait s'il est présent dans le PDF.
    #[default]
    ImageAndOcr,
    /// Image fidèle seule (aspect strictement identique au scan).
    ImageOnly,
    /// Texte OCR seul s'il est présent (sinon image pour ne jamais créer de page blanche).
    TextOnly,
}

/// Paramètres d'export.
#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// Plages de pages 1-indexées (`None` = toutes les pages).
    pub ranges: Option<Vec<PageRange>>,
    /// Résolution pour les images exportées et le rendu des pages scannées.
    pub dpi: u32,
    /// Qualité JPEG (1 à 100).
    pub jpeg_quality: u8,
    /// Gestion des pages scannées dans DOCX / HTML.
    pub scanned_mode: ScannedPageMode,
    /// Inclure les images intégrées du PDF (DOCX / HTML).
    pub include_images: bool,
    /// Détecter et exporter de vrais tableaux (DOCX / XLSX / HTML / Markdown).
    pub detect_tables: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Docx,
            ranges: None,
            dpi: 150,
            jpeg_quality: 85,
            scanned_mode: ScannedPageMode::ImageAndOcr,
            include_images: true,
            detect_tables: true,
        }
    }
}

/// Bilan d'une opération d'export.
#[derive(Debug, Clone, Default)]
pub struct ExportReport {
    pub files: Vec<PathBuf>,
    pub pages_exported: usize,
    pub images_exported: usize,
    pub tables_exported: usize,
    pub scanned_pages: usize,
    pub total_bytes: u64,
}

// ---------------------------------------------------------------------------
// API publique
// ---------------------------------------------------------------------------

/// Exporte un PDF depuis le disque vers `output` (fichier unique, ou dossier pour multi-images).
pub fn export_pdf(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    options: &ExportOptions,
) -> Result<ExportReport> {
    let doc = PdfDocument::open(input.as_ref())?;
    export_document(&doc, output.as_ref(), options)
}

/// Exporte un [`PdfDocument`] déjà ouvert (y compris modifié en mémoire ou déchiffré).
pub fn export_document(
    doc: &PdfDocument,
    output: impl AsRef<Path>,
    options: &ExportOptions,
) -> Result<ExportReport> {
    let output = output.as_ref();
    let pages = resolve_pages(doc.page_count(), options.ranges.as_deref())?;
    if pages.is_empty() {
        return Err(DawalError::NothingToDo);
    }

    if options.format.is_image() {
        return export_images(doc, &pages, output, options);
    }

    let (bytes, mut report) = export_single_file(doc, &pages, options)?;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let tmp = {
        let mut p = output.as_os_str().to_os_string();
        p.push(".dawal-tmp");
        PathBuf::from(p)
    };
    if let Err(e) = std::fs::write(&tmp, &bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(&tmp)(e));
    }
    if let Err(e) = std::fs::rename(&tmp, output) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(output)(e));
    }
    report.files = vec![output.to_path_buf()];
    report.total_bytes = bytes.len() as u64;
    Ok(report)
}

/// Exporte un format mono-fichier (`Docx`, `Xlsx`, `Html`, `Markdown`, `Text`) en mémoire.
pub fn export_document_bytes(doc: &PdfDocument, options: &ExportOptions) -> Result<(Vec<u8>, ExportReport)> {
    if options.format.is_image() {
        return Err(DawalError::Edit("utilisez export_document pour les exports en images".into()));
    }
    let pages = resolve_pages(doc.page_count(), options.ranges.as_deref())?;
    if pages.is_empty() {
        return Err(DawalError::NothingToDo);
    }
    let (bytes, mut report) = export_single_file(doc, &pages, options)?;
    report.total_bytes = bytes.len() as u64;
    Ok((bytes, report))
}

fn resolve_pages(page_count: usize, ranges: Option<&[PageRange]>) -> Result<Vec<usize>> {
    if page_count == 0 {
        return Err(DawalError::InvalidPdf);
    }
    match ranges {
        None => Ok((0..page_count).collect()),
        Some(rs) => {
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            for r in rs {
                for p in r.pages() {
                    let idx = (p as usize).checked_sub(1).ok_or(DawalError::PageOutOfRange {
                        page: p as usize,
                        count: page_count,
                    })?;
                    if idx >= page_count {
                        return Err(DawalError::PageOutOfRange { page: p as usize, count: page_count });
                    }
                    if seen.insert(idx) {
                        out.push(idx);
                    }
                }
            }
            if out.is_empty() {
                return Err(DawalError::NothingToDo);
            }
            Ok(out)
        }
    }
}

fn export_images(
    doc: &PdfDocument,
    pages: &[usize],
    output: &Path,
    options: &ExportOptions,
) -> Result<ExportReport> {
    let dpi = options.dpi.clamp(36, 600);
    let scale = dpi as f32 / 72.0;
    let ext = options.format.extension();
    let has_image_ext = output
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"));
    if pages.len() > 1 && has_image_ext {
        return Err(DawalError::Edit(
            "choisissez un dossier de destination (pas un fichier image) pour exporter plusieurs pages".into(),
        ));
    }
    let single_file = pages.len() == 1 && has_image_ext;

    let mut files = Vec::with_capacity(pages.len());
    let mut total_bytes = 0u64;

    if single_file {
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        let encoded = render_encoded_page(doc, pages[0], scale, options.format, options.jpeg_quality)?;
        std::fs::write(output, &encoded).map_err(io_err(output))?;
        total_bytes += encoded.len() as u64;
        files.push(output.to_path_buf());
    } else {
        std::fs::create_dir_all(output).map_err(io_err(output))?;
        let stem = doc
            .path()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(sanitize_filename)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "document".to_string());
        let width = pages.iter().map(|p| p + 1).max().unwrap_or(1).to_string().len().max(3);
        for &page_idx in pages {
            let encoded = render_encoded_page(doc, page_idx, scale, options.format, options.jpeg_quality)?;
            let name = format!("{stem}_page_{:0width$}.{ext}", page_idx + 1);
            let target = output.join(name);
            std::fs::write(&target, &encoded).map_err(io_err(&target))?;
            total_bytes += encoded.len() as u64;
            files.push(target);
        }
    }

    Ok(ExportReport {
        files,
        pages_exported: pages.len(),
        images_exported: pages.len(),
        tables_exported: 0,
        scanned_pages: 0,
        total_bytes,
    })
}

fn render_encoded_page(
    doc: &PdfDocument,
    page_idx: usize,
    scale: f32,
    format: ExportFormat,
    jpeg_quality: u8,
) -> Result<Vec<u8>> {
    let rendered = doc.render_page(page_idx, scale)?;
    match format {
        ExportFormat::Png => Ok(rendered.png),
        ExportFormat::Jpeg => encode_png_as_jpeg(&rendered.png, jpeg_quality),
        _ => Err(DawalError::Edit("format d'image non pris en charge".into())),
    }
}

fn encode_png_as_jpeg(png_bytes: &[u8], quality: u8) -> Result<Vec<u8>> {
    let rgb = image::load_from_memory(png_bytes)
        .map_err(|e| DawalError::Render(format!("décodage PNG : {e}")))?
        .into_rgb8();
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(10, 100));
    enc.encode_image(&DynamicImage::ImageRgb8(rgb))
        .map_err(|e| DawalError::Render(format!("encodage JPEG : {e}")))?;
    Ok(out)
}

fn encode_image_asset(img: &DynamicImage, prefer_jpeg: bool, jpeg_quality: u8) -> Result<(Vec<u8>, &'static str)> {
    if prefer_jpeg {
        let mut out = Vec::new();
        let mut enc = JpegEncoder::new_with_quality(&mut out, jpeg_quality.clamp(10, 100));
        enc.encode_image(&DynamicImage::ImageRgb8(img.to_rgb8()))
            .map_err(|e| DawalError::Render(format!("encodage JPEG : {e}")))?;
        Ok((out, "jpg"))
    } else {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| DawalError::Render(format!("encodage PNG : {e}")))?;
        Ok((out, "png"))
    }
}

fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    let upper = trimmed.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    let is_reserved = matches!(
        stem,
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    );
    if is_reserved {
        format!("_{trimmed}")
    } else {
        trimmed
    }
}

// ---------------------------------------------------------------------------
// Modèle sémantique extrait du PDF
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct MediaAsset {
    bytes: Vec<u8>,
    ext: &'static str, // "png" ou "jpg"
    pixel_w: u32,
    pixel_h: u32,
}

#[derive(Debug, Clone)]
struct StyledRun {
    text: String,
    font_name: String,
    font_size: f32,
    #[allow(dead_code)]
    family: u8, // 0 sans, 1 serif, 2 mono
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    color: u32,
    bg_color: Option<u32>,
    link_uri: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParaAlign {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Numbered,
}

#[derive(Debug, Clone)]
struct TableCell {
    runs: Vec<StyledRun>,
    paragraphs: Vec<Vec<StyledRun>>,
    bg_color: Option<u32>,
    align: ParaAlign,
    is_header: bool,
}

#[derive(Debug, Clone)]
struct ExtractedTable {
    rect: TextRect,
    col_widths_pt: Vec<f32>,
    rows: Vec<Vec<TableCell>>,
    has_header: bool,
    border_color: u32,
}

#[derive(Debug, Clone)]
struct ExtractedImage {
    rect: TextRect,
    asset_index: usize,
    is_full_page_scan: bool,
}

#[derive(Debug, Clone)]
enum PageElement {
    Heading {
        level: u8, // 1, 2, 3
        runs: Vec<StyledRun>,
        align: ParaAlign,
        y: f32,
        bg_color: Option<u32>,
    },
    Paragraph {
        runs: Vec<StyledRun>,
        align: ParaAlign,
        space_before_pt: f32,
        space_after_pt: f32,
        indent_left_pt: f32,
        bg_color: Option<u32>,
        list: Option<(ListKind, u8)>, // (kind, level 0..2)
        y: f32,
        is_ocr: bool,
    },
    Table {
        table: ExtractedTable,
        y: f32,
    },
    Image {
        image: ExtractedImage,
        y: f32,
    },
    Rule {
        y: f32,
        color: u32,
    },
}

#[derive(Debug, Clone)]
struct ExtractedPage {
    width_pt: f32,
    height_pt: f32,
    margin_left_pt: f32,
    margin_right_pt: f32,
    margin_top_pt: f32,
    margin_bottom_pt: f32,
    is_scanned: bool,
    elements: Vec<PageElement>,
    ocr_text: Option<String>,
}

struct ExtractedDocument {
    title: String,
    pages: Vec<ExtractedPage>,
    media: Vec<MediaAsset>,
    body_font_size: f32,
    tables_count: usize,
    images_count: usize,
    scanned_count: usize,
}

fn export_single_file(
    doc: &PdfDocument,
    pages: &[usize],
    options: &ExportOptions,
) -> Result<(Vec<u8>, ExportReport)> {
    // Texte brut rapide : utilise TextIndex directement pour conserver 100 % du texte OCR/invisible.
    if options.format == ExportFormat::Text && !options.detect_tables {
        let txt = export_plain_text_fast(doc, pages)?;
        let bytes = txt.into_bytes();
        let report = ExportReport {
            pages_exported: pages.len(),
            ..ExportReport::default()
        };
        return Ok((bytes, report));
    }

    let extracted = extract_document(doc, pages, options)?;
    let bytes = match options.format {
        ExportFormat::Docx => build_docx(&extracted)?,
        ExportFormat::Xlsx => build_xlsx(&extracted)?,
        ExportFormat::Html => build_html(&extracted),
        ExportFormat::Markdown => build_markdown(&extracted).into_bytes(),
        ExportFormat::Text => build_text(&extracted).into_bytes(),
        ExportFormat::Png | ExportFormat::Jpeg => unreachable!(),
    };
    let report = ExportReport {
        files: Vec::new(),
        pages_exported: extracted.pages.len(),
        images_exported: extracted.images_count,
        tables_exported: extracted.tables_count,
        scanned_pages: extracted.scanned_count,
        total_bytes: bytes.len() as u64,
    };
    Ok((bytes, report))
}

fn export_plain_text_fast(doc: &PdfDocument, pages: &[usize]) -> Result<String> {
    let idx = doc.text_index()?;
    let mut out = String::new();
    for (pos, &p) in pages.iter().enumerate() {
        if pos > 0 {
            out.push_str("\n\n");
        }
        if pages.len() > 1 {
            out.push_str(&format!("=== Page {} ===\n", p + 1));
        }
        if let Some(pt) = idx.pages.get(p) {
            out.push_str(pt.text().trim());
        }
    }
    out.push('\n');
    Ok(out)
}

// ---------------------------------------------------------------------------
// Extraction graphique (hayro Device) : images, rectangles pleins, filets
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct FilledRect {
    rect: TextRect,
    color: u32,
    alpha: u8,
}

#[derive(Debug, Clone, Copy)]
struct GLineH {
    y: f32,
    x0: f32,
    x1: f32,
    color: u32,
    thickness: f32,
}

#[derive(Debug, Clone, Copy)]
struct GLineV {
    x: f32,
    y0: f32,
    y1: f32,
}

struct CapturedImage {
    rect: TextRect,
    img: DynamicImage,
    has_alpha: bool,
    coverage: f32,
}

struct PageGraphics {
    page_area: f32,
    fills: Vec<FilledRect>,
    hlines: Vec<GLineH>,
    vlines: Vec<GLineV>,
    images: Vec<CapturedImage>,
    collect_images: bool,
    saw_full_page_image: bool,
    visible_glyphs: usize,
    invisible_glyphs: usize,
}

impl PageGraphics {
    fn new(width: f32, height: f32, collect_images: bool) -> Self {
        Self {
            page_area: (width * height).max(1.0),
            fills: Vec::new(),
            hlines: Vec::new(),
            vlines: Vec::new(),
            images: Vec::new(),
            collect_images,
            saw_full_page_image: false,
            visible_glyphs: 0,
            invisible_glyphs: 0,
        }
    }

    fn push_segment(&mut self, a: Point, b: Point, color: u32, thickness: f32) {
        let dx = (b.x - a.x).abs();
        let dy = (b.y - a.y).abs();
        if dy < 1.2 && dx > 4.0 {
            self.hlines.push(GLineH {
                y: ((a.y + b.y) * 0.5) as f32,
                x0: a.x.min(b.x) as f32,
                x1: a.x.max(b.x) as f32,
                color,
                thickness,
            });
        } else if dx < 1.2 && dy > 4.0 {
            self.vlines.push(GLineV {
                x: ((a.x + b.x) * 0.5) as f32,
                y0: a.y.min(b.y) as f32,
                y1: a.y.max(b.y) as f32,
            });
        }
    }

    fn record_path(&mut self, path: &BezPath, transform: Affine, paint: &Paint<'_>, draw_mode: &DrawMode) {
        let Paint::Color(color) = paint else { return };
        let [r, g, b, a] = color.to_rgba().to_rgba8();
        // Les exporteurs modernes (Chrome, Notion, Tailwind) tracent les filets de tableau
        // en noir très transparent (ca ≈ 0.05–0.12 → alpha 12–30) : on accepte alpha >= 6
        // pour les traits fins tout en ignorant les calques invisibles (alpha < 6).
        if a < 6 {
            return;
        }
        let rgb = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        let is_fill = matches!(draw_mode, DrawMode::Fill(_) | DrawMode::FillAndStroke(_, _));
        let stroke_w = match draw_mode {
            DrawMode::Stroke(sp) | DrawMode::FillAndStroke(_, sp) => Some(sp.line_width.max(0.25)),
            _ => None,
        };
        // Normalise la couleur d'un filet semi-transparent sur fond blanc pour garder une bordure lisible.
        let rule_rgb = if a < 180 && rgb == 0 {
            0xCBD5E1
        } else if a < 180 {
            let af = a as f32 / 255.0;
            let blend = |c: u8| ((c as f32 * af + 255.0 * (1.0 - af)).round() as u32).min(235);
            (blend(r) << 16) | (blend(g) << 8) | blend(b)
        } else {
            rgb
        };

        let mut start: Option<Point> = None;
        let mut cur: Option<Point> = None;
        let mut sub_bounds: Option<Rect> = None;
        let mut sub_segs: Vec<(Point, Point)> = Vec::new();
        let mut sub_has_curve = false;

        let mut flush = |sub_bounds: &mut Option<Rect>,
                         sub_segs: &mut Vec<(Point, Point)>,
                         sub_has_curve: &mut bool| {
            let Some(bb) = sub_bounds.take() else {
                sub_segs.clear();
                *sub_has_curve = false;
                return;
            };
            let w = bb.width() as f32;
            let h = bb.height() as f32;
            let area = w * h;
            if is_fill {
                if h <= 3.0 && w >= 4.0 && !is_near_white(rgb) {
                    self.hlines.push(GLineH {
                        y: (bb.y0 + bb.y1) as f32 * 0.5,
                        x0: bb.x0 as f32,
                        x1: bb.x1 as f32,
                        color: rule_rgb,
                        thickness: h.max(0.5),
                    });
                } else if w <= 3.0 && h >= 4.0 && !is_near_white(rgb) {
                    self.vlines.push(GLineV {
                        x: (bb.x0 + bb.x1) as f32 * 0.5,
                        y0: bb.y0 as f32,
                        y1: bb.y1 as f32,
                    });
                } else if a >= 18 && w >= 6.0 && h >= 6.0 && area < self.page_area * 0.80 && !is_near_white(rgb) {
                    // Fond de cellule, bandeau, pilule de métadonnées.
                    if !*sub_has_curve || area >= 120.0 {
                        self.fills.push(FilledRect {
                            rect: TextRect { x: bb.x0 as f32, y: bb.y0 as f32, width: w, height: h },
                            color: rgb,
                            alpha: a,
                        });
                    }
                }
            }
            if let Some(lw) = stroke_w
                && !is_near_white(rgb)
            {
                for &(p0, p1) in sub_segs.iter() {
                    self.push_segment(p0, p1, rule_rgb, lw);
                }
            }
            sub_segs.clear();
            *sub_has_curve = false;
        };

        let extend = |bb: &mut Option<Rect>, p: Point| {
            *bb = Some(match *bb {
                Some(r) => r.union_pt(p),
                None => Rect::from_points(p, p),
            });
        };

        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    flush(&mut sub_bounds, &mut sub_segs, &mut sub_has_curve);
                    let pt = transform * p;
                    extend(&mut sub_bounds, pt);
                    start = Some(pt);
                    cur = Some(pt);
                }
                PathEl::LineTo(p) => {
                    let pt = transform * p;
                    extend(&mut sub_bounds, pt);
                    if let Some(c) = cur {
                        sub_segs.push((c, pt));
                    }
                    cur = Some(pt);
                }
                PathEl::QuadTo(p1, p2) => {
                    sub_has_curve = true;
                    let pt1 = transform * p1;
                    let pt2 = transform * p2;
                    extend(&mut sub_bounds, pt1);
                    extend(&mut sub_bounds, pt2);
                    cur = Some(pt2);
                }
                PathEl::CurveTo(p1, p2, p3) => {
                    sub_has_curve = true;
                    let pt1 = transform * p1;
                    let pt2 = transform * p2;
                    let pt3 = transform * p3;
                    extend(&mut sub_bounds, pt1);
                    extend(&mut sub_bounds, pt2);
                    extend(&mut sub_bounds, pt3);
                    cur = Some(pt3);
                }
                PathEl::ClosePath => {
                    if let (Some(c), Some(s)) = (cur, start)
                        && c.distance(s) > 0.2
                    {
                        sub_segs.push((c, s));
                    }
                    cur = start;
                }
            }
        }
        flush(&mut sub_bounds, &mut sub_segs, &mut sub_has_curve);
    }
}

impl<'a> Device<'a> for PageGraphics {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, draw_mode: &DrawMode) {
        self.record_path(path, props.transform, &props.paint, draw_mode);
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, draw_mode: &DrawMode) {
        let count = run
            .glyphs()
            .iter()
            .filter(|g| g.as_unicode().is_some())
            .count();
        if matches!(draw_mode, DrawMode::Invisible) {
            self.invisible_glyphs += count;
        } else {
            self.visible_glyphs += count;
        }
    }

    fn draw_image(&mut self, img: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let Image::Raster(raster) = img else { return };
        let w = raster.width() as f64;
        let h = raster.height() as f64;
        if w < 4.0 || h < 4.0 {
            return;
        }
        let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| props.transform * Point::new(x, y));
        let bb = corners[1..]
            .iter()
            .fold(Rect::from_points(corners[0], corners[0]), |acc, p| acc.union_pt(*p));
        let rw = bb.width() as f32;
        let rh = bb.height() as f32;
        if rw < 6.0 || rh < 6.0 {
            return;
        }
        let coverage = ((rw * rh) / self.page_area).clamp(0.0, 1.0);
        if coverage >= 0.55 {
            self.saw_full_page_image = true;
        }
        if !self.collect_images {
            return;
        }
        // Évite d'extraire des dizaines d'images pleine page inutiles si la page est scannée :
        // elle sera rendue proprement avec `doc.render_page`.
        let max_hint = ((rw.max(rh) * 3.0).round() as u32).clamp(64, 2400);
        let target = if raster.width() > max_hint || raster.height() > max_hint {
            let ratio = (max_hint as f32 / raster.width().max(raster.height()) as f32).min(1.0);
            Some((
                (raster.width() as f32 * ratio).round().max(1.0) as u32,
                (raster.height() as f32 * ratio).round().max(1.0) as u32,
            ))
        } else {
            None
        };

        let mut captured: Option<(DynamicImage, bool)> = None;
        raster.with_rgba(
            |data, alpha| {
                let (iw, ih) = (data.width(), data.height());
                if iw < 4 || ih < 4 {
                    return;
                }
                let rgb_bytes: Vec<u8> = match data {
                    ImageData::Rgb(r) => r.data,
                    ImageData::Luma(l) => l.data.into_iter().flat_map(|v| [v, v, v]).collect(),
                };
                if rgb_bytes.len() < (iw as usize) * (ih as usize) * 3 {
                    return;
                }
                if let Some(a) = alpha
                    && a.width == iw
                    && a.height == ih
                    && a.data.len() == (iw as usize) * (ih as usize)
                    && a.data.iter().any(|&v| v < 250)
                {
                    let mut rgba = Vec::with_capacity((iw as usize) * (ih as usize) * 4);
                    for i in 0..((iw as usize) * (ih as usize)) {
                        rgba.push(rgb_bytes[i * 3]);
                        rgba.push(rgb_bytes[i * 3 + 1]);
                        rgba.push(rgb_bytes[i * 3 + 2]);
                        rgba.push(a.data[i]);
                    }
                    if let Some(buf) = RgbaImage::from_raw(iw, ih, rgba) {
                        captured = Some((DynamicImage::ImageRgba8(buf), true));
                    }
                } else if let Some(buf) = RgbImage::from_raw(iw, ih, rgb_bytes) {
                    captured = Some((DynamicImage::ImageRgb8(buf), false));
                }
            },
            target,
        );

        if let Some((dyn_img, has_alpha)) = captured {
            // Ignore les images unicolores quasi blanches (caches/masques de fond).
            if is_mostly_blank_image(&dyn_img) {
                return;
            }
            self.images.push(CapturedImage {
                rect: TextRect { x: bb.x0 as f32, y: bb.y0 as f32, width: rw, height: rh },
                img: dyn_img,
                has_alpha,
                coverage,
            });
        }
    }
}

fn is_near_white(rgb: u32) -> bool {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    r >= 250 && g >= 250 && b >= 250
}

fn is_mostly_blank_image(img: &DynamicImage) -> bool {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return true;
    }
    let sx = (w / 16).max(1) as usize;
    let sy = (h / 16).max(1) as usize;
    let mut non_white = 0usize;
    let mut total = 0usize;
    for y in (0..h as usize).step_by(sy) {
        for x in (0..w as usize).step_by(sx) {
            let p = rgb.get_pixel(x as u32, y as u32);
            if p[0] < 248 || p[1] < 248 || p[2] < 248 {
                non_white += 1;
            }
            total += 1;
        }
    }
    non_white == 0 && total > 0
}

// ---------------------------------------------------------------------------
// Extraction des lignes stylées (avec runs gras/italique/couleur inline)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct RichLine {
    rect: TextRect,
    text: String,
    runs: Vec<StyledRun>,
    dominant_size: f32,
    dominant_bold: bool,
    bg_color: Option<u32>,
    baseline_y: f32,
}

fn expand_ligature(ch: char) -> Option<&'static str> {
    match ch {
        '\u{FB00}' => Some("ff"),
        '\u{FB01}' => Some("fi"),
        '\u{FB02}' => Some("fl"),
        '\u{FB03}' => Some("ffi"),
        '\u{FB04}' => Some("ffl"),
        '\u{FB05}' | '\u{FB06}' => Some("st"),
        _ => None,
    }
}

fn char_to_clean_string(ch: char) -> String {
    match expand_ligature(ch) {
        Some(s) => s.to_string(),
        None => ch.to_string(),
    }
}

fn extract_rich_lines(
    ldoc: &Document,
    page_id: lopdf::ObjectId,
    to_display: Affine,
    graphics: &PageGraphics,
    page_links: &[PageLink],
) -> Vec<RichLine> {
    let Ok(Some(prep)) = prepare_page(ldoc, page_id) else {
        return Vec::new();
    };
    let names = base_font_names(ldoc, page_id);
    let colors = fill_colors(&prep.operations);
    let rules = page_rules(&prep.operations);
    let mcids = marked_ids(&prep.operations);
    let parents = mcid_parents(ldoc, page_id);
    let raw_lines = group_lines(&prep.segs, &rules.v, &mcids, &parents);
    let scale = (to_display * Point::new(0.0, 1.0) - to_display * Point::ORIGIN).hypot().max(0.001);

    let mut out = Vec::with_capacity(raw_lines.len());
    for line in raw_lines {
        if line.corners.is_empty() {
            continue;
        }
        // Ignore le texte très incliné (filigranes diagonaux) lors de la mise en flux Word/HTML.
        let d = to_display * Point::new(line.dir.x, line.dir.y) - to_display * Point::ORIGIN;
        let angle = d.y.atan2(d.x).to_degrees().abs();
        if angle > 20.0 && angle < 160.0 {
            continue;
        }
        let mut rect = Rect::from_points(to_display * line.corners[0], to_display * line.corners[1]);
        for c in &line.corners[2..] {
            rect = rect.union_pt(to_display * *c);
        }
        let line_rect = TextRect {
            x: rect.x0 as f32,
            y: rect.y0 as f32,
            width: rect.width() as f32,
            height: rect.height() as f32,
        };
        let baseline_y = (to_display * line.origin).y as f32;

        // Construit les runs stylés caractère par caractère.
        let mut runs: Vec<StyledRun> = Vec::new();
        let mut trimmed_end = line.chars.len();
        while trimmed_end > 0 && line.chars[trimmed_end - 1].is_whitespace() {
            trimmed_end -= 1;
        }
        if trimmed_end == 0 {
            continue;
        }

        // Pré-résout la couleur et le lien hypertexte exact caractère par caractère
        // (pour ne pas transformer toute une phrase en lien quand un seul mot est cliquable).
        let mut char_styles: Vec<Option<StyledRun>> = Vec::with_capacity(trimmed_end);
        for k in 0..trimmed_end {
            let ch = line.chars[k];
            let style = line.map[k].and_then(|(si, ui)| {
                let seg = prep.segs.get(si)?;
                let info = prep.fonts.get(&seg.font.name)?;
                let raw_name = names.get(&seg.font.name).map(String::as_str).unwrap_or("");
                let family = info.fallback.family;
                let font_name = clean_font_family(raw_name, family);
                let font_size = ((seg.size_dev * scale) as f32).clamp(5.0, 96.0);
                let color = colors.get(&seg.op_index).copied().unwrap_or(0);
                let link_uri = seg.geo.get(ui).and_then(|g| *g).and_then(|(o, e)| {
                    let po = to_display * o;
                    let pe = to_display * e;
                    let cx = ((po.x + pe.x) * 0.5) as f32;
                    let cy = (((po.y + pe.y) * 0.5) - (seg.size_dev * scale * 0.30)) as f32;
                    find_matching_link_point(cx, cy, page_links)
                });
                Some(StyledRun {
                    text: char_to_clean_string(ch),
                    font_name,
                    font_size,
                    family,
                    bold: info.fallback.bold,
                    italic: info.fallback.italic,
                    underline: false,
                    strikethrough: false,
                    color,
                    bg_color: None,
                    link_uri,
                })
            });
            char_styles.push(style);
        }

        // Pré-résout le soulignement / barré à partir de l'intervalle X de chaque caractère
        // pour éviter de souligner les parenthèses voisines d'un lien.
        let mut char_xs: Vec<Option<(f32, f32)>> = Vec::with_capacity(trimmed_end);
        for k in 0..trimmed_end {
            let xr = line.map[k].and_then(|(si, ui)| {
                let seg = prep.segs.get(si)?;
                let (o, e) = seg.geo.get(ui).and_then(|g| *g)?;
                let x0 = (to_display * o).x as f32;
                let x1 = (to_display * e).x as f32;
                Some((x0.min(x1), x0.max(x1)))
            });
            char_xs.push(xr);
        }

        for k in 0..trimmed_end {
            let ch = line.chars[k];
            let mut run = if let Some(s) = char_styles[k].clone() {
                s
            } else if let Some(prev) = runs.last() {
                let mut inherited = prev.clone();
                inherited.text = char_to_clean_string(ch);
                // N'étend un lien sur un espace que si le caractère suivant est aussi dans le même lien.
                let next_link = char_styles[k + 1..].iter().find_map(|x| x.as_ref().map(|r| r.link_uri.clone()));
                if inherited.link_uri.is_some() && next_link.as_ref().and_then(|o| o.as_deref()) != inherited.link_uri.as_deref() {
                    inherited.link_uri = None;
                }
                inherited
            } else if let Some(next) = char_styles[k + 1..].iter().find_map(|x| x.clone()) {
                let mut inherited = next;
                inherited.text = char_to_clean_string(ch);
                inherited
            } else {
                continue;
            };
            if let Some((cx0, cx1)) = char_xs[k] {
                let cw = (cx1 - cx0).max(0.5);
                run.underline = run.link_uri.is_none()
                    && graphics.hlines.iter().any(|hl| {
                        hl.thickness <= 2.2
                            && hl.y >= baseline_y + 0.5
                            && hl.y <= line_rect.y + line_rect.height + 3.0
                            && overlap_1d(hl.x0, hl.x1, cx0, cx1) >= cw * 0.55
                    });
                run.strikethrough = graphics.hlines.iter().any(|hl| {
                    hl.thickness <= 2.0
                        && hl.y >= line_rect.y + line_rect.height * 0.35
                        && hl.y <= line_rect.y + line_rect.height * 0.68
                        && overlap_1d(hl.x0, hl.x1, cx0, cx1) >= cw * 0.55
                });
            } else {
                run.underline = false;
                run.strikethrough = false;
            }
            if let Some(last) = runs.last_mut()
                && same_run_style(last, &run)
            {
                last.text.push_str(&run.text);
            } else {
                runs.push(run);
            }
        }

        if runs.is_empty() {
            continue;
        }
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        if text.trim().is_empty() {
            continue;
        }

        // Style dominant pondéré par le nombre de caractères alphanumériques.
        let mut dom_size = runs[0].font_size;
        let mut dom_bold = runs[0].bold;
        let mut best_w = 0usize;
        let mut bold_chars = 0usize;
        let mut total_chars = 0usize;
        for r in &runs {
            let w = r.text.chars().filter(|c| c.is_alphanumeric()).count();
            total_chars += w;
            if r.bold {
                bold_chars += w;
            }
            if w > best_w {
                best_w = w;
                dom_size = r.font_size;
                dom_bold = r.bold;
            }
        }
        if total_chars > 0 && bold_chars * 2 >= total_chars {
            dom_bold = true;
        }

        let bg_color = find_bg_color(&line_rect, &graphics.fills);

        out.push(RichLine {
            rect: line_rect,
            text: text.trim().to_string(),
            runs,
            dominant_size: dom_size,
            dominant_bold: dom_bold,
            bg_color,
            baseline_y,
        });
    }
    out
}

fn clean_font_family(raw: &str, family: u8) -> String {
    let base = raw
        .split_once('+')
        .map_or(raw, |(_, rest)| rest);
    let mut name = base.split('-').next().unwrap_or(base).trim().to_string();
    for suffix in ["PSMT", "MT", "PS", "Bold", "Italic", "Regular", "Medium", "Light", "SemiBold", "DemiBold", "Oblique"] {
        if let Some(stripped) = name.strip_suffix(suffix)
            && stripped.len() >= 3
        {
            name = stripped.trim_end_matches([',', '_', ' ']).to_string();
        }
    }
    let lower = name.to_ascii_lowercase();
    if name.is_empty() || lower.starts_with("cidfont") || lower.starts_with("dawal") || lower.starts_with("type3") {
        return match family {
            1 => "Georgia".to_string(),
            2 => "Consolas".to_string(),
            _ => "Calibri".to_string(),
        };
    }
    if lower.contains("helvetica") {
        return "Arial".to_string();
    }
    if lower.contains("times") {
        return "Times New Roman".to_string();
    }
    if lower.contains("courier") {
        return "Courier New".to_string();
    }
    if lower.contains("carlito") {
        return "Calibri".to_string();
    }
    if lower.contains("caladea") {
        return "Cambria".to_string();
    }
    if lower.contains("arimo") || lower.contains("liberation sans") {
        return "Arial".to_string();
    }
    if lower.contains("tinos") || lower.contains("liberation serif") {
        return "Times New Roman".to_string();
    }
    if lower.contains("cousine") || lower.contains("liberation mono") {
        return "Courier New".to_string();
    }
    name
}

fn same_run_style(a: &StyledRun, b: &StyledRun) -> bool {
    a.font_name == b.font_name
        && (a.font_size * 2.0).round() == (b.font_size * 2.0).round()
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strikethrough == b.strikethrough
        && a.color == b.color
        && a.bg_color == b.bg_color
        && a.link_uri == b.link_uri
}

fn overlap_1d(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

fn rect_center_in(inner: &TextRect, outer: &TextRect, pad: f32) -> bool {
    let cx = inner.x + inner.width * 0.5;
    let cy = inner.y + inner.height * 0.5;
    cx >= outer.x - pad
        && cx <= outer.x + outer.width + pad
        && cy >= outer.y - pad
        && cy <= outer.y + outer.height + pad
}

fn find_bg_color(line_rect: &TextRect, fills: &[FilledRect]) -> Option<u32> {
    let cx = line_rect.x + line_rect.width * 0.5;
    let cy = line_rect.y + line_rect.height * 0.5;
    // Prend le plus petit rectangle coloré qui contient le centre de la ligne (pilule/cellule).
    fills
        .iter()
        .filter(|f| {
            f.alpha >= 180
                && cx >= f.rect.x - 1.0
                && cx <= f.rect.x + f.rect.width + 1.0
                && cy >= f.rect.y - 1.0
                && cy <= f.rect.y + f.rect.height + 1.0
                && f.rect.height <= line_rect.height * 6.0
        })
        .min_by(|a, b| {
            let aa = a.rect.width * a.rect.height;
            let ba = b.rect.width * b.rect.height;
            aa.total_cmp(&ba)
        })
        .map(|f| f.color)
}

fn find_matching_link_point(cx: f32, cy: f32, links: &[PageLink]) -> Option<String> {
    for l in links {
        if let LinkTarget::Uri(ref uri) = l.target
            && cx >= l.rect.x - 1.0
            && cx <= l.rect.x + l.rect.width + 1.0
            && cy >= l.rect.y - 1.5
            && cy <= l.rect.y + l.rect.height + 1.5
        {
            return Some(uri.clone());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Extraction complète du document
// ---------------------------------------------------------------------------

fn extract_document(
    doc: &PdfDocument,
    pages: &[usize],
    options: &ExportOptions,
) -> Result<ExtractedDocument> {
    let raw = Arc::new(doc.bytes().to_vec());
    let ldoc = Document::load_mem(doc.bytes())?;
    let pdf = Pdf::new(raw.clone()).map_err(|_| DawalError::InvalidPdf)?;
    let page_ids: Vec<lopdf::ObjectId> = ldoc.get_pages().into_values().collect();
    let pdf_pages = pdf.pages();

    let outline = crate::links::outline(doc.bytes()).unwrap_or_default();
    let annots = annotation_links(doc.bytes()).unwrap_or_default();
    let mut annots_by_page: HashMap<usize, Vec<PageLink>> = HashMap::new();
    for l in annots {
        annots_by_page.entry(l.page).or_default().push(l);
    }

    let text_index = doc.text_index().ok();
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings::default();

    let mut media: Vec<MediaAsset> = Vec::new();
    let mut media_dedup: HashMap<(u64, usize, u32, u32), usize> = HashMap::new();

    // Passe 1 : collecte lignes + graphismes + images pour calculer la taille de police courante.
    struct RawExtractedPage {
        page_idx: usize,
        width: f32,
        height: f32,
        graphics: PageGraphics,
        lines: Vec<RichLine>,
        is_scanned: bool,
        ocr_text: Option<String>,
    }

    let mut raw_pages = Vec::with_capacity(pages.len());
    let mut font_size_hist: HashMap<u32, usize> = HashMap::new();

    for &page_idx in pages {
        let Some(hpage) = pdf_pages.get(page_idx) else { continue };
        let Some(&page_id) = page_ids.get(page_idx) else { continue };
        let (width, height) = hpage.render_dimensions();
        let to_display = hpage.initial_transform(true).to_kurbo();
        let bbox = Rect::new(0.0, 0.0, width as f64, height as f64);

        let mut graphics = PageGraphics::new(width, height, options.include_images);
        let mut ctx = Context::new(to_display, bbox, &cache, hpage.xref(), settings.clone());
        interpret_page(hpage, &mut ctx, &mut graphics);

        let page_links = annots_by_page.get(&page_idx).map(Vec::as_slice).unwrap_or(&[]);
        let lines = extract_rich_lines(&ldoc, page_id, to_display, &graphics, page_links);

        let visible_chars: usize = lines.iter().map(|l| l.text.chars().count()).sum();
        let has_big_image = graphics.saw_full_page_image || graphics.images.iter().any(|im| im.coverage >= 0.55);
        // Une page n'est classée comme scannée que si elle contient réellement une image pleine page.
        // Les couvertures purement vectorielles ("CHAPITRE 1") restent numériques.
        let is_scanned = visible_chars < 12 && has_big_image;
        if is_scanned {
            // La page scannée est rendue via `doc.render_page` : libère immédiatement les bitmaps décodés.
            graphics.images.clear();
        }

        let ocr_text = text_index
            .as_ref()
            .and_then(|ti| ti.pages.get(page_idx))
            .map(|pt| pt.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if !is_scanned {
            for l in &lines {
                let bucket = (l.dominant_size * 2.0).round() as u32;
                *font_size_hist.entry(bucket).or_default() += l.text.chars().count();
            }
        }

        raw_pages.push(RawExtractedPage {
            page_idx,
            width,
            height,
            graphics,
            lines,
            is_scanned,
            ocr_text,
        });
    }

    let body_font_size = font_size_hist
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .map(|(bucket, _)| (bucket as f32) * 0.5)
        .filter(|&s| (6.0..=20.0).contains(&s))
        .unwrap_or(10.5);

    // Passe 2 : construction structurée (tableaux, titres, listes, paragraphes, images, scans).
    let mut out_pages = Vec::with_capacity(raw_pages.len());
    let mut tables_count = 0usize;
    let mut images_count = 0usize;
    let mut scanned_count = 0usize;

    for rp in raw_pages {
        if rp.is_scanned {
            scanned_count += 1;
            let mut elements = Vec::new();
            let has_ocr = rp.ocr_text.as_deref().is_some_and(|t| !t.trim().is_empty());
            let emit_image = match options.scanned_mode {
                ScannedPageMode::ImageOnly | ScannedPageMode::ImageAndOcr => true,
                ScannedPageMode::TextOnly => !has_ocr,
            };
            let emit_ocr = match options.scanned_mode {
                ScannedPageMode::ImageOnly => false,
                ScannedPageMode::ImageAndOcr | ScannedPageMode::TextOnly => has_ocr,
            };

            if emit_image && !matches!(options.format, ExportFormat::Markdown | ExportFormat::Text | ExportFormat::Xlsx) {
                let dpi = options.dpi.clamp(72, 300);
                let scale = dpi as f32 / 72.0;
                if let Ok(rendered) = doc.render_page(rp.page_idx, scale) {
                    let asset_bytes = if options.format == ExportFormat::Docx || options.format == ExportFormat::Html {
                        encode_png_as_jpeg(&rendered.png, options.jpeg_quality.clamp(70, 92))
                            .map(|b| (b, "jpg"))
                            .unwrap_or((rendered.png, "png"))
                    } else {
                        (rendered.png, "png")
                    };
                    let asset_index = store_media(
                        &mut media,
                        &mut media_dedup,
                        MediaAsset {
                            bytes: asset_bytes.0,
                            ext: asset_bytes.1,
                            pixel_w: rendered.width,
                            pixel_h: rendered.height,
                        },
                    );
                    images_count += 1;
                    elements.push(PageElement::Image {
                        image: ExtractedImage {
                            rect: TextRect { x: 0.0, y: 0.0, width: rp.width, height: rp.height },
                            asset_index,
                            is_full_page_scan: true,
                        },
                        y: 0.0,
                    });
                }
            }
            if emit_ocr
                && !matches!(options.format, ExportFormat::Markdown | ExportFormat::Text)
                && let Some(ref ocr) = rp.ocr_text
            {
                let compact_ocr = ocr
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !compact_ocr.is_empty() {
                    elements.push(PageElement::Paragraph {
                        runs: vec![StyledRun {
                            text: format!("Texte reconnu (OCR) — page {}", rp.page_idx + 1),
                            font_name: "Calibri".to_string(),
                            font_size: 8.5,
                            family: 0,
                            bold: true,
                            italic: true,
                            underline: false,
                            strikethrough: false,
                            color: 0x64748B,
                            bg_color: None,
                            link_uri: None,
                        }],
                        align: ParaAlign::Left,
                        space_before_pt: 6.0,
                        space_after_pt: 2.0,
                        indent_left_pt: 0.0,
                        bg_color: None,
                        list: None,
                        y: 899.0,
                        is_ocr: true,
                    });
                    elements.push(PageElement::Paragraph {
                        runs: vec![StyledRun {
                            text: compact_ocr,
                            font_name: "Calibri".to_string(),
                            font_size: 8.5,
                            family: 0,
                            bold: false,
                            italic: false,
                            underline: false,
                            strikethrough: false,
                            color: 0x334155,
                            bg_color: None,
                            link_uri: None,
                        }],
                        align: ParaAlign::Left,
                        space_before_pt: 0.0,
                        space_after_pt: 2.0,
                        indent_left_pt: 0.0,
                        bg_color: None,
                        list: None,
                        y: 900.0,
                        is_ocr: true,
                    });
                }
            }

            out_pages.push(ExtractedPage {
                width_pt: rp.width,
                height_pt: rp.height,
                margin_left_pt: if emit_image { 18.0 } else { 42.0 },
                margin_right_pt: if emit_image { 18.0 } else { 42.0 },
                margin_top_pt: if emit_image { 18.0 } else { 42.0 },
                margin_bottom_pt: if emit_image { 18.0 } else { 42.0 },
                is_scanned: true,
                elements,
                ocr_text: rp.ocr_text,
            });
            continue;
        }

        // Page numérique (texte vectoriel réel).
        let (margin_left, margin_right, margin_top, margin_bottom) =
            estimate_margins(&rp.lines, rp.width, rp.height);

        let mut used_lines = vec![false; rp.lines.len()];
        let mut elements: Vec<PageElement> = Vec::new();

        // 1. Tableaux (filets / bandes puis colonnes alignées).
        if options.detect_tables {
            let tables = detect_tables(&rp.lines, &rp.graphics, &mut used_lines);
            tables_count += tables.len();
            for t in tables {
                let y = t.rect.y;
                elements.push(PageElement::Table { table: t, y });
            }
        }

        // 2. Images intégrées (hors fonds pleine page).
        if options.include_images && !matches!(options.format, ExportFormat::Markdown | ExportFormat::Text | ExportFormat::Xlsx) {
            for cap in rp.graphics.images {
                if cap.coverage >= 0.85 {
                    continue;
                }
                let prefer_jpeg = !cap.has_alpha && (cap.img.width() > 360 || cap.img.height() > 360);
                if let Ok((bytes, ext)) = encode_image_asset(&cap.img, prefer_jpeg, options.jpeg_quality) {
                    let asset_index = store_media(
                        &mut media,
                        &mut media_dedup,
                        MediaAsset {
                            bytes,
                            ext,
                            pixel_w: cap.img.width(),
                            pixel_h: cap.img.height(),
                        },
                    );
                    images_count += 1;
                    let y = cap.rect.y;
                    elements.push(PageElement::Image {
                        image: ExtractedImage {
                            rect: cap.rect,
                            asset_index,
                            is_full_page_scan: false,
                        },
                        y,
                    });
                }
            }
        }

        // 3. Lignes restantes → titres, listes et paragraphes.
        let remaining: Vec<&RichLine> = rp
            .lines
            .iter()
            .enumerate()
            .filter(|(i, _)| !used_lines[*i])
            .map(|(_, l)| l)
            .collect();

        let table_ys: Vec<(f32, f32)> = elements
            .iter()
            .filter_map(|e| match e {
                PageElement::Table { table, .. } => Some((table.rect.y, table.rect.y + table.rect.height)),
                _ => None,
            })
            .collect();

        let page_outline: Vec<&OutlineItem> = outline
            .iter()
            .filter(|o| matches!(o.target, Some(LinkTarget::Page { page, .. }) if page == rp.page_idx))
            .collect();

        let mut text_elements = build_text_elements(
            &remaining,
            body_font_size,
            rp.width,
            margin_left,
            margin_right,
            &page_outline,
            &table_ys,
        );
        elements.append(&mut text_elements);

        // 4. Filets séparateurs horizontaux majeurs (hors tableaux).
        for hl in &rp.graphics.hlines {
            let span = hl.x1 - hl.x0;
            if span >= (rp.width - margin_left - margin_right) * 0.55
                && hl.thickness <= 2.5
                && !table_ys.iter().any(|&(y0, y1)| hl.y >= y0 - 4.0 && hl.y <= y1 + 4.0)
                && !rp.lines.iter().any(|l| (hl.y - (l.baseline_y + 1.5)).abs() < 3.0)
            {
                elements.push(PageElement::Rule { y: hl.y, color: hl.color });
            }
        }

        elements.sort_by(|a, b| element_y(a).total_cmp(&element_y(b)));

        out_pages.push(ExtractedPage {
            width_pt: rp.width,
            height_pt: rp.height,
            margin_left_pt: margin_left,
            margin_right_pt: margin_right,
            margin_top_pt: margin_top,
            margin_bottom_pt: margin_bottom,
            is_scanned: false,
            elements,
            ocr_text: rp.ocr_text,
        });
    }

    let title = doc
        .path()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .map(String::from)
        .unwrap_or_else(|| "Document exporté".to_string());

    Ok(ExtractedDocument {
        title,
        pages: out_pages,
        media,
        body_font_size,
        tables_count,
        images_count,
        scanned_count,
    })
}

fn element_y(el: &PageElement) -> f32 {
    match el {
        PageElement::Heading { y, .. }
        | PageElement::Paragraph { y, .. }
        | PageElement::Table { y, .. }
        | PageElement::Image { y, .. }
        | PageElement::Rule { y, .. } => *y,
    }
}

fn store_media(
    media: &mut Vec<MediaAsset>,
    dedup: &mut HashMap<(u64, usize, u32, u32), usize>,
    asset: MediaAsset,
) -> usize {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in &asset.bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let key = (hash, asset.bytes.len(), asset.pixel_w, asset.pixel_h);
    if let Some(&idx) = dedup.get(&key) {
        return idx;
    }
    let idx = media.len();
    media.push(asset);
    dedup.insert(key, idx);
    idx
}

fn estimate_margins(lines: &[RichLine], width: f32, height: f32) -> (f32, f32, f32, f32) {
    if lines.is_empty() {
        return (42.0, 42.0, 42.0, 42.0);
    }
    let min_x = lines.iter().map(|l| l.rect.x).fold(f32::INFINITY, f32::min);
    let max_x = lines.iter().map(|l| l.rect.x + l.rect.width).fold(0.0f32, f32::max);
    let min_y = lines.iter().map(|l| l.rect.y).fold(f32::INFINITY, f32::min);
    let max_y = lines.iter().map(|l| l.rect.y + l.rect.height).fold(0.0f32, f32::max);
    (
        min_x.clamp(24.0, (width * 0.16).max(36.0)),
        (width - max_x).clamp(24.0, (width * 0.16).max(36.0)),
        min_y.clamp(24.0, (height * 0.12).max(36.0)),
        (height - max_y).clamp(24.0, (height * 0.12).max(36.0)),
    )
}

// ---------------------------------------------------------------------------
// Détection intelligente de tableaux (filets + colonnes alignées)
// ---------------------------------------------------------------------------

fn cluster_coords(values: &[f32], tol: f32) -> Vec<f32> {
    if values.is_empty() {
        return Vec::new();
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut clusters: Vec<(f32, usize)> = Vec::new();
    for v in sorted {
        if let Some(last) = clusters.last_mut()
            && (v - last.0).abs() <= tol
        {
            let total = last.1 + 1;
            last.0 = (last.0 * last.1 as f32 + v) / total as f32;
            last.1 = total;
        } else {
            clusters.push((v, 1));
        }
    }
    clusters.into_iter().map(|(c, _)| c).collect()
}

fn merge_collinear_hlines(raw: &[GLineH]) -> Vec<GLineH> {
    let mut lines: Vec<GLineH> = raw.iter().copied().filter(|h| h.thickness <= 3.0).collect();
    lines.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x0.total_cmp(&b.x0)));
    let mut out: Vec<GLineH> = Vec::new();
    for h in lines {
        if let Some(last) = out.last_mut()
            && (h.y - last.y).abs() <= 2.0
            && h.x0 <= last.x1 + 5.0
        {
            last.x1 = last.x1.max(h.x1);
            last.thickness = last.thickness.max(h.thickness);
        } else {
            out.push(h);
        }
    }
    out
}

fn detect_tables(lines: &[RichLine], graphics: &PageGraphics, used: &mut [bool]) -> Vec<ExtractedTable> {
    let mut tables = Vec::new();

    // Fusionne les segments colinéaires (les tableaux Chrome/Notion dessinent un filet par cellule).
    let merged_h_all = merge_collinear_hlines(&graphics.hlines);
    let long_h: Vec<GLineH> = merged_h_all
        .iter()
        .copied()
        .filter(|h| (h.x1 - h.x0) >= 60.0)
        .collect();
    let tall_v: Vec<GLineV> = graphics
        .vlines
        .iter()
        .copied()
        .filter(|v| (v.y1 - v.y0) >= 5.5)
        .collect();

    if !long_h.is_empty() && !tall_v.is_empty() {
        // Regroupe les filets verticaux appartenant au même tableau :
        // - soit ils se chevauchent verticalement sur la même ligne (séparateurs de colonnes côte à côte),
        // - soit ils se touchent verticalement (gap <= 4 pt) et partagent une coordonnée X (tableaux dessinés ligne par ligne).
        let mut v_used = vec![false; tall_v.len()];
        for i in 0..tall_v.len() {
            if v_used[i] {
                continue;
            }
            let mut group = vec![i];
            v_used[i] = true;
            let (mut gy0, mut gy1) = (tall_v[i].y0, tall_v[i].y1);
            let mut changed = true;
            while changed {
                changed = false;
                for j in 0..tall_v.len() {
                    if v_used[j] {
                        continue;
                    }
                    let vj = tall_v[j];
                    let min_h = (vj.y1 - vj.y0).min(gy1 - gy0).max(1.0);
                    let same_band = overlap_1d(gy0, gy1, vj.y0, vj.y1) >= min_h.min(8.0) * 0.65;
                    let y_gap = (vj.y0 - gy1).max(gy0 - vj.y1);
                    let touches_vert = y_gap <= 4.0
                        && group.iter().any(|&k| (tall_v[k].x - vj.x).abs() <= 4.0);
                    if same_band || touches_vert {
                        group.push(j);
                        v_used[j] = true;
                        gy0 = gy0.min(vj.y0);
                        gy1 = gy1.max(vj.y1);
                        changed = true;
                    }
                }
            }
            let mut xs = cluster_coords(&group.iter().map(|&k| tall_v[k].x).collect::<Vec<_>>(), 3.5);
            if xs.is_empty() || gy1 - gy0 < 22.0 {
                continue;
            }
            let gx_min = xs[0];
            let gx_max = *xs.last().unwrap();
            let min_h_span = ((gx_max - gx_min) * 0.45).max(50.0);
            let matching_h: Vec<GLineH> = long_h
                .iter()
                .copied()
                .filter(|h| {
                    h.y >= gy0 - 8.0
                        && h.y <= gy1 + 8.0
                        && (h.x1 - h.x0) >= min_h_span
                        && overlap_1d(h.x0, h.x1, gx_min - 20.0, gx_max + 20.0) >= min_h_span
                        && !lines.iter().any(|l| {
                            (h.y - (l.baseline_y + 1.0)).abs() < 2.6
                                && overlap_1d(h.x0, h.x1, l.rect.x, l.rect.x + l.rect.width) >= l.rect.width * 0.65
                        })
                })
                .collect();
            if matching_h.is_empty() {
                continue;
            }
            // Ajoute les bords extérieurs gauche/droite (les tableaux à cadre arrondi
            // ne dessinent que les séparateurs internes en `re`).
            let hx_min = matching_h.iter().map(|h| h.x0).fold(f32::INFINITY, f32::min);
            let hx_max = matching_h.iter().map(|h| h.x1).fold(0.0f32, f32::max);
            if xs[0] > hx_min + 18.0 {
                xs.insert(0, hx_min);
            }
            if *xs.last().unwrap() < hx_max - 18.0 {
                xs.push(hx_max);
            }
            if xs.len() < 3 {
                continue;
            }
            let mut ys = cluster_coords(&matching_h.iter().map(|h| h.y).collect::<Vec<_>>(), 3.5);
            if ys.is_empty() {
                continue;
            }
            if ys[0] > gy0 + 8.0 {
                ys.insert(0, gy0);
            }
            if *ys.last().unwrap() < gy1 - 8.0 {
                ys.push(gy1);
            }
            if ys.len() < 3 {
                continue;
            }
            let border_color = matching_h.first().map(|h| h.color).unwrap_or(0xCBD5E1);
            if let Some(tbl) = build_grid_table(lines, &graphics.fills, &xs, &ys, border_color, used) {
                tables.push(tbl);
            }
        }
    }

    // Stratégie 1.5 : tableaux modernes à filets horizontaux seuls (Notion, Chrome, Word, Acrobat)
    // sans bordures verticales complètes — fusionne toutes les lignes multi-lignes entre deux filets !
    let h_tables = detect_hrule_tables(lines, &merged_h_all, &graphics.fills, used);
    tables.extend(h_tables);

    // Stratégie 2 : tableaux sans filets (colonnes alignées par espaces).
    let row_tables = detect_columnar_tables(lines, graphics, used);
    tables.extend(row_tables);

    tables.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
    tables
}

/// Détecte les tableaux séparés par des filets horizontaux sans bordures verticales.
fn detect_hrule_tables(lines: &[RichLine], merged_h: &[GLineH], fills: &[FilledRect], used: &mut [bool]) -> Vec<ExtractedTable> {
    let mut rules: Vec<GLineH> = merged_h
        .iter()
        .copied()
        .filter(|h| (h.x1 - h.x0) >= 120.0 && h.thickness <= 3.0)
        .filter(|h| !lines.iter().any(|l| (h.y - (l.baseline_y + 1.0)).abs() < 2.6 && overlap_1d(h.x0, h.x1, l.rect.x, l.rect.x + l.rect.width) >= (l.rect.width * 0.65)))
        .collect();
    if rules.len() < 2 {
        return Vec::new();
    }
    rules.sort_by(|a, b| a.y.total_cmp(&b.y));

    // Déduplique les filets horizontaux quasiment confondus en Y.
    let mut dedup: Vec<GLineH> = Vec::new();
    for r in rules {
        if let Some(last) = dedup.last_mut()
            && (r.y - last.y).abs() <= 3.5
            && overlap_1d(last.x0, last.x1, r.x0, r.x1) >= 80.0
        {
            last.x0 = last.x0.min(r.x0);
            last.x1 = last.x1.max(r.x1);
        } else {
            dedup.push(r);
        }
    }

    // Regroupe les filets empilés qui couvrent le même intervalle horizontal.
    let mut groups: Vec<Vec<GLineH>> = Vec::new();
    for r in dedup {
        let mut placed = false;
        for g in groups.iter_mut().rev() {
            let last = g.last().unwrap();
            let gap = r.y - last.y;
            let ov = overlap_1d(last.x0, last.x1, r.x0, r.x1);
            let min_w = (last.x1 - last.x0).min(r.x1 - r.x0).max(1.0);
            if (10.0..=260.0).contains(&gap) && ov / min_w >= 0.70 {
                g.push(r);
                placed = true;
                break;
            }
        }
        if !placed {
            groups.push(vec![r]);
        }
    }

    let mut out = Vec::new();
    for g in groups {
        if g.len() < 2 {
            continue;
        }
        let tx0 = g.iter().map(|r| r.x0).fold(f32::INFINITY, f32::min);
        let tx1 = g.iter().map(|r| r.x1).fold(0.0f32, f32::max);
        let table_w = (tx1 - tx0).max(1.0);
        let border_color = g[0].color;

        // Construit les bandes Y : inclut une éventuelle ligne d'en-tête juste au-dessus du 1er filet
        // et une éventuelle dernière ligne juste sous le dernier filet.
        let mut ys: Vec<f32> = Vec::with_capacity(g.len() + 2);
        let first_y = g[0].y;
        let header_cands: Vec<usize> = (0..lines.len())
            .filter(|&i| !used[i])
            .filter(|&i| {
                let l = &lines[i];
                l.rect.x >= tx0 - 6.0
                    && l.rect.x + l.rect.width <= tx1 + 6.0
                    && l.rect.y + l.rect.height <= first_y + 2.0
                    && l.rect.y >= first_y - 52.0
            })
            .collect();
        if header_cands.len() >= 2 && has_multiple_x_groups(&header_cands, lines, 24.0) {
            let min_h_y = header_cands.iter().map(|&i| lines[i].rect.y).fold(f32::INFINITY, f32::min);
            // Stoppe si le bloc juste au-dessus est un paragraphe de titre large.
            let max_h_w = header_cands.iter().map(|&i| lines[i].rect.width).fold(0.0f32, f32::max);
            if max_h_w < table_w * 0.72 {
                ys.push(min_h_y - 2.0);
            }
        }
        for r in &g {
            ys.push(r.y);
        }
        let last_y = g.last().unwrap().y;
        let tail_cands: Vec<usize> = (0..lines.len())
            .filter(|&i| !used[i])
            .filter(|&i| {
                let l = &lines[i];
                l.rect.x >= tx0 - 6.0
                    && l.rect.x + l.rect.width <= tx1 + 6.0
                    && l.rect.y >= last_y - 2.0
                    && l.rect.y <= last_y + 68.0
                    && l.rect.width < table_w * 0.72
            })
            .collect();
        if tail_cands.len() >= 2 && has_multiple_x_groups(&tail_cands, lines, 24.0) {
            let max_t_y = tail_cands.iter().map(|&i| lines[i].rect.y + lines[i].rect.height).fold(0.0f32, f32::max);
            // Ne ramasse que les lignes proches (sans saut de paragraphe).
            if max_t_y - last_y <= 95.0 {
                ys.push(max_t_y + 2.0);
            }
        }

        if ys.len() < 3 {
            continue;
        }

        // Collecte les lignes de chaque bande.
        let n_bands = ys.len() - 1;
        let mut band_lines: Vec<Vec<usize>> = Vec::with_capacity(n_bands);
        for b in 0..n_bands {
            let (y0, y1) = (ys[b], ys[b + 1]);
            let mut bl: Vec<usize> = (0..lines.len())
                .filter(|&i| !used[i])
                .filter(|&i| {
                    let l = &lines[i];
                    let cy = l.rect.y + l.rect.height * 0.5;
                    cy >= y0 - 1.5
                        && cy <= y1 + 1.5
                        && l.rect.x >= tx0 - 8.0
                        && l.rect.x + l.rect.width <= tx1 + 8.0
                })
                .collect();
            bl.sort_by(|&a, &b| lines[a].rect.y.total_cmp(&lines[b].rect.y).then_with(|| lines[a].rect.x.total_cmp(&lines[b].rect.x)));
            band_lines.push(bl);
        }

        // Ne garde que les bandes non vides.
        band_lines.retain(|b| !b.is_empty());
        if band_lines.len() < 2 {
            continue;
        }

        // Calcule les colonnes à partir des intervalles X de toutes les lignes du tableau.
        let mut all_line_idxs: Vec<usize> = Vec::new();
        let mut multi_bands = 0usize;
        for bl in &band_lines {
            all_line_idxs.extend(bl.iter().copied());
            if has_multiple_x_groups(bl, lines, 20.0) {
                multi_bands += 1;
            }
        }
        if multi_bands < 2 {
            continue;
        }

        // Union d'intervalles X pour trouver les gouttières franches entre colonnes.
        let mut intervals: Vec<(f32, f32)> = all_line_idxs
            .iter()
            .filter(|&&i| lines[i].rect.width < table_w * 0.80)
            .map(|&i| (lines[i].rect.x, lines[i].rect.x + lines[i].rect.width))
            .collect();
        if intervals.len() < 4 {
            continue;
        }
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f32, f32)> = Vec::new();
        for (a, b) in intervals {
            if let Some(last) = merged.last_mut()
                && a <= last.1 + 3.5
            {
                last.1 = last.1.max(b);
            } else {
                merged.push((a, b));
            }
        }

        // Si l'union donne >= 2 colonnes nettes, on les utilise directement !
        // Sinon, repli sur le clustering des débuts de ligne X.
        let mut bounds: Vec<f32> = Vec::new();
        let col_starts: Vec<f32>;
        if merged.len() >= 2 && merged.len() <= 10 {
            bounds.push(tx0.min(merged[0].0) - 2.0);
            for w in merged.windows(2) {
                bounds.push((w[0].1 + w[1].0) * 0.5);
            }
            bounds.push(tx1.max(merged.last().unwrap().1) + 4.0);
            col_starts = merged.iter().map(|m| m.0).collect();
        } else {
            let xs: Vec<f32> = all_line_idxs
                .iter()
                .filter(|&&i| lines[i].rect.width < table_w * 0.72)
                .map(|&i| lines[i].rect.x)
                .collect();
            let clustered = cluster_coords(&xs, 26.0);
            if clustered.len() < 2 || clustered.len() > 10 {
                continue;
            }
            bounds.push(tx0.min(clustered[0]) - 2.0);
            for c in 1..clustered.len() {
                bounds.push((clustered[c - 1] + clustered[c]) * 0.5);
            }
            bounds.push(tx1 + 4.0);
            col_starts = clustered;
        }

        let n_cols = col_starts.len();
        let mut rows: Vec<Vec<TableCell>> = Vec::with_capacity(band_lines.len());
        let mut matched: Vec<usize> = Vec::new();
        for bl in &band_lines {
            let mut cells: Vec<TableCell> = (0..n_cols)
                .map(|_| TableCell {
                    runs: Vec::new(),
                    paragraphs: Vec::new(),
                    bg_color: None,
                    align: ParaAlign::Left,
                    is_header: false,
                })
                .collect();
            for &li in bl {
                let l = &lines[li];
                let cx = l.rect.x + l.rect.width * 0.5;
                // Assigne à la colonne dont l'intervalle [bounds[c], bounds[c+1]] contient x (début).
                let col = (0..n_cols)
                    .find(|&c| l.rect.x >= bounds[c] - 4.0 && l.rect.x < bounds[c + 1])
                    .unwrap_or_else(|| {
                        col_starts
                            .iter()
                            .enumerate()
                            .min_by(|&(_, xa), &(_, xb)| {
                                (cx - xa).abs().total_cmp(&(cx - xb).abs())
                            })
                            .map(|(i, _)| i)
                            .unwrap_or(0)
                    });
                append_wrapped_runs(&mut cells[col].runs, &l.runs);
                if cells[col].bg_color.is_none() {
                    cells[col].bg_color = l.bg_color.or_else(|| find_bg_color(&l.rect, fills));
                }
                if let Some(last_p) = cells[col].paragraphs.last_mut() {
                    append_wrapped_runs(last_p, &l.runs);
                } else {
                    cells[col].paragraphs.push(l.runs.clone());
                }
                matched.push(li);
            }
            rows.push(cells);
        }

        // Vérifie que le tableau n'est pas un faux positif (ex. simple liste avec traits de séparation).
        let avg_occupied = rows
            .iter()
            .map(|r| r.iter().filter(|c| !c.runs.is_empty()).count())
            .sum::<usize>() as f32
            / rows.len() as f32;
        if avg_occupied < 1.8 {
            continue;
        }

        for li in matched {
            used[li] = true;
        }
        // En-tête : première ligne ombrée, en gras, ou juste au-dessus du 1er filet.
        let has_header = detect_header_row(&rows[0]) || ys[0] < first_y - 1.0;
        if has_header {
            for c in &mut rows[0] {
                c.is_header = true;
                if c.bg_color.is_none() {
                    c.bg_color = Some(0xF1F5F9);
                }
            }
        }
        let col_widths_pt = (0..n_cols).map(|c| (bounds[c + 1] - bounds[c]).max(32.0)).collect();
        out.push(ExtractedTable {
            rect: TextRect {
                x: tx0,
                y: ys[0],
                width: table_w,
                height: (*ys.last().unwrap() - ys[0]).max(24.0),
            },
            col_widths_pt,
            rows,
            has_header,
            border_color,
        });
    }
    out
}

fn has_multiple_x_groups(idxs: &[usize], lines: &[RichLine], min_gap: f32) -> bool {
    if idxs.len() < 2 {
        return false;
    }
    let mut xs: Vec<f32> = idxs.iter().map(|&i| lines[i].rect.x).collect();
    xs.sort_by(f32::total_cmp);
    xs.windows(2).any(|w| w[1] - w[0] >= min_gap)
}

fn build_grid_table(
    lines: &[RichLine],
    fills: &[FilledRect],
    xs: &[f32],
    ys: &[f32],
    border_color: u32,
    used: &mut [bool],
) -> Option<ExtractedTable> {
    let n_cols = xs.len().saturating_sub(1);
    let n_rows = ys.len().saturating_sub(1);
    if n_cols < 2 || n_rows < 2 {
        return None;
    }

    let table_rect = TextRect {
        x: xs[0],
        y: ys[0],
        width: xs[n_cols] - xs[0],
        height: ys[n_rows] - ys[0],
    };

    let mut rows: Vec<Vec<TableCell>> = Vec::with_capacity(n_rows);
    let mut matched_lines: Vec<usize> = Vec::new();
    let mut non_empty_cells = 0usize;

    for r in 0..n_rows {
        let mut row = Vec::with_capacity(n_cols);
        for c in 0..n_cols {
            let cell_rect = TextRect {
                x: xs[c],
                y: ys[r],
                width: xs[c + 1] - xs[c],
                height: ys[r + 1] - ys[r],
            };
            let mut cell_lines: Vec<usize> = Vec::new();
            for (li, l) in lines.iter().enumerate() {
                if !used[li] && rect_center_in(&l.rect, &cell_rect, 2.5) {
                    cell_lines.push(li);
                }
            }
            cell_lines.sort_by(|&a, &b| {
                lines[a].rect.y.total_cmp(&lines[b].rect.y).then_with(|| lines[a].rect.x.total_cmp(&lines[b].rect.x))
            });
            let bg = fills
                .iter()
                .filter(|f| f.alpha >= 160 && rect_center_in(&cell_rect, &f.rect, 4.0) && f.rect.height <= cell_rect.height * 1.6)
                .min_by(|a, b| (a.rect.width * a.rect.height).total_cmp(&(b.rect.width * b.rect.height)))
                .map(|f| f.color)
                .or_else(|| cell_lines.first().and_then(|&li| lines[li].bg_color));

            let mut paragraphs: Vec<Vec<StyledRun>> = Vec::new();
            let mut flat_runs = Vec::new();
            for &li in &cell_lines {
                matched_lines.push(li);
                let l_runs = &lines[li].runs;
                append_wrapped_runs(&mut flat_runs, l_runs);
                if let Some(last_p) = paragraphs.last_mut() {
                    append_wrapped_runs(last_p, l_runs);
                } else {
                    paragraphs.push(l_runs.clone());
                }
            }
            if !flat_runs.is_empty() {
                non_empty_cells += 1;
            }
            let align = infer_cell_align(&cell_rect, &cell_lines, lines);
            row.push(TableCell {
                runs: flat_runs,
                paragraphs,
                bg_color: bg,
                align,
                is_header: false,
            });
        }
        rows.push(row);
    }

    if non_empty_cells < 3 || matched_lines.len() < 2 {
        return None;
    }

    // Supprime les lignes entièrement vides (bordures doubles / espacement).
    rows.retain(|row| row.iter().any(|c| !c.runs.is_empty()));
    if rows.len() < 2 {
        return None;
    }

    let has_header = detect_header_row(&rows[0]);
    if has_header {
        for cell in &mut rows[0] {
            cell.is_header = true;
        }
    }

    for li in matched_lines {
        used[li] = true;
    }

    let col_widths_pt = (0..n_cols).map(|c| (xs[c + 1] - xs[c]).max(24.0)).collect();
    Some(ExtractedTable {
        rect: table_rect,
        col_widths_pt,
        rows,
        has_header,
        border_color,
    })
}

fn detect_columnar_tables(lines: &[RichLine], graphics: &PageGraphics, used: &mut [bool]) -> Vec<ExtractedTable> {
    // Regroupe les lignes non consommées en bandes horizontales.
    let mut idxs: Vec<usize> = (0..lines.len()).filter(|&i| !used[i]).collect();
    idxs.sort_by(|&a, &b| {
        let ya = lines[a].rect.y + lines[a].rect.height * 0.5;
        let yb = lines[b].rect.y + lines[b].rect.height * 0.5;
        ya.total_cmp(&yb).then_with(|| lines[a].rect.x.total_cmp(&lines[b].rect.x))
    });

    let mut visual_rows: Vec<Vec<usize>> = Vec::new();
    for li in idxs {
        let l = &lines[li];
        let cy = l.rect.y + l.rect.height * 0.5;
        if let Some(last_row) = visual_rows.last_mut() {
            let r0 = &lines[last_row[0]];
            let rcy = r0.rect.y + r0.rect.height * 0.5;
            let tol = r0.dominant_size.max(l.dominant_size) * 0.55;
            if (cy - rcy).abs() <= tol {
                last_row.push(li);
                continue;
            }
        }
        visual_rows.push(vec![li]);
    }
    for row in &mut visual_rows {
        row.sort_by(|&a, &b| lines[a].rect.x.total_cmp(&lines[b].rect.x));
    }

    let is_multi_col = |row: &[usize]| -> bool {
        if row.len() < 2 {
            return false;
        }
        let mut gaps = 0;
        let mut tight_gaps = 0;
        for w in row.windows(2) {
            let a = &lines[w[0]];
            let b = &lines[w[1]];
            let gap = b.rect.x - (a.rect.x + a.rect.width);
            let ref_sz = a.dominant_size.max(b.dominant_size);
            if gap >= ref_sz * 1.4 {
                gaps += 1;
            } else if gap >= (ref_sz * 0.35).max(3.5) {
                tight_gaps += 1;
            }
        }
        gaps >= 1 || (row.len() >= 3 && gaps + tight_gaps >= 2)
    };

    let mut tables = Vec::new();
    let mut r_i = 0usize;
    while r_i < visual_rows.len() {
        if !is_multi_col(&visual_rows[r_i]) {
            r_i += 1;
            continue;
        }
        let start = r_i;
        let mut end = r_i + 1;
        let mut last_y = row_bottom(&visual_rows[r_i], lines);
        while end < visual_rows.len() {
            let cur_top = row_top(&visual_rows[end], lines);
            let gap = cur_top - last_y;
            let max_gap = 38.0;
            if gap <= max_gap && is_multi_col(&visual_rows[end]) {
                last_y = row_bottom(&visual_rows[end], lines);
                end += 1;
            } else {
                break;
            }
        }
        let span_rows = &visual_rows[start..end];
        if span_rows.len() >= 2 {
            // Vérifie qu'on n'a pas deux colonnes de prose longue.
            let max_cell_len = span_rows
                .iter()
                .flat_map(|r| r.iter())
                .map(|&li| lines[li].text.chars().count())
                .max()
                .unwrap_or(0);
            let avg_cols = span_rows.iter().map(|r| r.len()).sum::<usize>() as f32 / span_rows.len() as f32;
            let has_nearby_rule = graphics.hlines.iter().any(|h| {
                h.y >= row_top(&span_rows[0], lines) - 10.0
                    && h.y <= last_y + 10.0
                    && (h.x1 - h.x0) >= 80.0
            });
            let has_wide_gap = span_rows.iter().any(|r| {
                r.windows(2).any(|w| {
                    let a = &lines[w[0]];
                    let b = &lines[w[1]];
                    b.rect.x - (a.rect.x + a.rect.width) >= a.dominant_size.max(b.dominant_size) * 1.4
                })
            });
            let aligned_cols_ok = has_wide_gap || has_tight_column_alignment(span_rows, lines);
            let looks_like_table = aligned_cols_ok
                && avg_cols >= 2.0
                && (max_cell_len <= 110 || has_nearby_rule)
                && (span_rows.len() >= 3 || avg_cols >= 2.5 || has_nearby_rule);
            if looks_like_table
                && let Some(tbl) = build_columnar_table(span_rows, lines, &graphics.fills, used)
            {
                tables.push(tbl);
            }
        }
        r_i = end;
    }
    tables
}

fn has_tight_column_alignment(span_rows: &[Vec<usize>], lines: &[RichLine]) -> bool {
    if span_rows.len() < 3 {
        return false;
    }
    // Vérifie qu'au moins 2 colonnes après la 1re s'alignent en X (±3.5 pt) sur >= 3 lignes.
    let starts: Vec<f32> = span_rows
        .iter()
        .flat_map(|r| r.iter().skip(1).map(|&li| lines[li].rect.x))
        .collect();
    let clusters = cluster_coords(&starts, 3.5);
    let strong = clusters
        .iter()
        .filter(|&&cx| {
            span_rows
                .iter()
                .filter(|r| r.iter().skip(1).any(|&li| (lines[li].rect.x - cx).abs() <= 3.5))
                .count()
                >= 3
        })
        .count();
    strong >= 2
}

fn row_top(row: &[usize], lines: &[RichLine]) -> f32 {
    row.iter().map(|&i| lines[i].rect.y).fold(f32::INFINITY, f32::min)
}

fn row_bottom(row: &[usize], lines: &[RichLine]) -> f32 {
    row.iter().map(|&i| lines[i].rect.y + lines[i].rect.height).fold(0.0f32, f32::max)
}

fn build_columnar_table(
    span_rows: &[Vec<usize>],
    lines: &[RichLine],
    fills: &[FilledRect],
    used: &mut [bool],
) -> Option<ExtractedTable> {
    // Regroupe les débuts de colonnes par clustering X sans jamais fusionner deux cellules
    // d'une même ligne (tolérance bornée par le plus petit écart intra-ligne).
    let min_intra_dx = span_rows
        .iter()
        .flat_map(|r| r.windows(2).map(|w| lines[w[1]].rect.x - lines[w[0]].rect.x))
        .fold(f32::INFINITY, f32::min);
    let col_tol = if min_intra_dx.is_finite() {
        (min_intra_dx * 0.45).clamp(2.5, 22.0)
    } else {
        22.0
    };
    let starts: Vec<f32> = span_rows
        .iter()
        .flat_map(|r| r.iter().map(|&li| lines[li].rect.x))
        .collect();
    let mut col_xs = cluster_coords(&starts, col_tol);
    if col_xs.len() < 2 {
        return None;
    }
    // Évite les sur-segmentations (max 12 colonnes pour tableaux alignés).
    if col_xs.len() > 12 {
        return None;
    }

    let min_x = span_rows.iter().flat_map(|r| r.iter()).map(|&i| lines[i].rect.x).fold(f32::INFINITY, f32::min);
    let max_x = span_rows.iter().flat_map(|r| r.iter()).map(|&i| lines[i].rect.x + lines[i].rect.width).fold(0.0f32, f32::max);
    let min_y = row_top(&span_rows[0], lines);
    let max_y = row_bottom(span_rows.last().unwrap(), lines);

    col_xs[0] = min_x;
    let n_cols = col_xs.len();
    let mut bounds = Vec::with_capacity(n_cols + 1);
    bounds.push(min_x);
    for c in 1..n_cols {
        bounds.push((col_xs[c - 1] + col_xs[c]) * 0.5);
    }
    bounds.push(max_x + 4.0);

    let mut rows = Vec::with_capacity(span_rows.len());
    for row_lines in span_rows {
        let mut cells: Vec<TableCell> = (0..n_cols)
            .map(|_| TableCell {
                runs: Vec::new(),
                paragraphs: Vec::new(),
                bg_color: None,
                align: ParaAlign::Left,
                is_header: false,
            })
            .collect();
        for &li in row_lines {
            let l = &lines[li];
            let cx = l.rect.x + l.rect.width * 0.5;
            // Associe au cluster de début le plus proche sans dépasser la colonne suivante.
            let col = col_xs
                .iter()
                .enumerate()
                .min_by(|&(ia, xa), &(ib, xb)| {
                    let da = (l.rect.x - xa).abs() + if ia + 1 < n_cols && cx > bounds[ia + 1] { 100.0 } else { 0.0 };
                    let db = (l.rect.x - xb).abs() + if ib + 1 < n_cols && cx > bounds[ib + 1] { 100.0 } else { 0.0 };
                    da.total_cmp(&db)
                })
                .map(|(i, _)| i)
                .unwrap_or(0);
            if let Some(bg) = l.bg_color {
                cells[col].bg_color = Some(bg);
            } else if cells[col].bg_color.is_none() {
                cells[col].bg_color = find_bg_color(&l.rect, fills);
            }
            cells[col].runs.extend(l.runs.clone());
            cells[col].paragraphs.push(l.runs.clone());
        }
        rows.push(cells);
    }

    for row_lines in span_rows {
        for &li in row_lines {
            used[li] = true;
        }
    }

    let has_header = detect_header_row(&rows[0]);
    if has_header {
        for cell in &mut rows[0] {
            cell.is_header = true;
        }
    }

    let col_widths_pt: Vec<f32> = (0..n_cols).map(|c| (bounds[c + 1] - bounds[c]).max(32.0)).collect();
    Some(ExtractedTable {
        rect: TextRect {
            x: min_x,
            y: min_y,
            width: (max_x - min_x).max(60.0),
            height: (max_y - min_y).max(20.0),
        },
        col_widths_pt,
        rows,
        has_header,
        border_color: 0xCBD5E1,
    })
}

fn infer_cell_align(cell: &TextRect, line_idxs: &[usize], lines: &[RichLine]) -> ParaAlign {
    if line_idxs.is_empty() || cell.width <= 12.0 {
        return ParaAlign::Left;
    }
    let first = &lines[line_idxs[0]].rect;
    let left_gap = (first.x - cell.x).max(0.0);
    let right_gap = (cell.x + cell.width - (first.x + first.width)).max(0.0);
    if right_gap + 4.0 < left_gap && left_gap > 14.0 {
        ParaAlign::Right
    } else if (left_gap - right_gap).abs() <= 5.0 && left_gap > 12.0 {
        ParaAlign::Center
    } else {
        ParaAlign::Left
    }
}

fn detect_header_row(row: &[TableCell]) -> bool {
    let filled: Vec<&TableCell> = row.iter().filter(|c| !c.runs.is_empty()).collect();
    if filled.is_empty() {
        return false;
    }
    let shaded = filled.iter().filter(|c| c.bg_color.is_some()).count();
    let bold = filled.iter().filter(|c| c.runs.iter().all(|r| r.bold || r.text.trim().is_empty())).count();
    shaded * 2 >= filled.len() || bold * 2 >= filled.len()
}

// ---------------------------------------------------------------------------
// Classification des paragraphes, titres et listes
// ---------------------------------------------------------------------------

fn build_text_elements(
    lines: &[&RichLine],
    body_size: f32,
    page_width: f32,
    margin_left: f32,
    margin_right: f32,
    outline: &[&OutlineItem],
    table_ys: &[(f32, f32)],
) -> Vec<PageElement> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut sorted = lines.to_vec();
    sorted.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y).then_with(|| a.rect.x.total_cmp(&b.rect.x)));

    let content_w = (page_width - margin_left - margin_right).max(120.0);
    let page_center = margin_left + content_w * 0.5;

    let mut elements = Vec::new();
    let mut cur_lines: Vec<&RichLine> = Vec::new();

    let flush = |group: &mut Vec<&RichLine>, out: &mut Vec<PageElement>| {
        if group.is_empty() {
            return;
        }
        let first = group[0];
        let last = group[group.len() - 1];
        let full_text: String = group.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        let trimmed = full_text.trim();
        if trimmed.is_empty() {
            group.clear();
            return;
        }

        // Détecte une liste (puce / numéro) sur la première ligne du groupe.
        let list_info = detect_list_prefix(trimmed);
        let max_size = group.iter().map(|l| l.dominant_size).fold(0.0f32, f32::max);
        let all_bold = group.iter().all(|l| l.dominant_bold);

        // Détecte l'alignement.
        let align = infer_para_align(group, margin_left, margin_right, page_center, content_w);

        // Fusionne les runs avec césure et mots composés français intelligents.
        let mut runs: Vec<StyledRun> = Vec::new();
        for l in group.iter() {
            append_wrapped_runs(&mut runs, &l.runs);
        }

        // Retire le préfixe de puce/numéro si on émet une vraie liste OOXML/HTML/MD.
        let list = if let Some((kind, strip_chars)) = list_info {
            strip_leading_chars(&mut runs, strip_chars);
            let indent = (first.rect.x - margin_left).max(0.0);
            let level = if indent > 38.0 {
                2
            } else if indent > 16.0 {
                1
            } else {
                0
            };
            Some((kind, level))
        } else {
            None
        };

        // Détecte les titres (par signet PDF ou par ratio de taille + gras).
        let norm_heading = normalize_match(trimmed);
        let outline_level = outline.iter().find_map(|o| {
            let ot = normalize_match(&o.title);
            (!ot.is_empty() && ot == norm_heading).then_some((o.level + 1).clamp(1, 3) as u8)
        });

        let heading_level = if list.is_some() {
            None
        } else if let Some(lvl) = outline_level {
            Some(lvl)
        } else if trimmed.chars().count() <= 140
            && !trimmed.ends_with([',', ';'])
            && group.len() <= 3
        {
            let ratio = max_size / body_size.max(6.0);
            if ratio >= 1.65 {
                Some(1)
            } else if ratio >= 1.28 {
                Some(2)
            } else if ratio >= 1.12 && all_bold && !trimmed.ends_with('.') {
                Some(3)
            } else {
                None
            }
        } else {
            None
        };

        let bg_color = first.bg_color;
        let y = first.rect.y;
        let indent_left = if list.is_none() && align == ParaAlign::Left {
            (first.rect.x - margin_left).clamp(0.0, 120.0)
        } else {
            0.0
        };
        let _ = last;

        if let Some(level) = heading_level {
            out.push(PageElement::Heading { level, runs, align, y, bg_color });
        } else {
            out.push(PageElement::Paragraph {
                runs,
                align,
                space_before_pt: if list.is_some() { 1.0 } else { 0.0 },
                space_after_pt: if list.is_some() { 2.0 } else { 4.0 },
                indent_left_pt: indent_left,
                bg_color,
                list,
                y,
                is_ocr: false,
            });
        }
        group.clear();
    };

    for &line in &sorted {
        if let Some(&prev) = cur_lines.last() {
            let vgap = line.rect.y - (prev.rect.y + prev.rect.height);
            let same_size = (line.dominant_size - prev.dominant_size).abs() <= prev.dominant_size.max(line.dominant_size) * 0.16;
            let cur_is_list = detect_list_prefix(&line.text).is_some();
            let prev_is_heading_like = prev.dominant_size / body_size.max(6.0) >= 1.28 && prev.text.chars().count() <= 100;
            let crossed_table = table_ys.iter().any(|&(y0, y1)| {
                let mid = (prev.rect.y + prev.rect.height + line.rect.y) * 0.5;
                mid >= y0 - 2.0 && mid <= y1 + 2.0
            });
            let left_diff = (line.rect.x - cur_lines[0].rect.x).abs();
            let same_col = left_diff <= 26.0 || (cur_is_list == false && detect_list_prefix(&cur_lines[0].text).is_some() && line.rect.x >= cur_lines[0].rect.x - 4.0 && line.rect.x <= cur_lines[0].rect.x + 28.0);
            let same_bg = prev.bg_color == line.bg_color;
            let close_vertically = vgap >= -prev.dominant_size * 0.4 && vgap <= prev.dominant_size.max(line.dominant_size) * 1.15;
            let is_continuation = !cur_is_list
                && !crossed_table
                && same_size
                && same_col
                && same_bg
                && close_vertically
                && (!prev_is_heading_like || (line.dominant_bold == prev.dominant_bold && (line.rect.y - prev.rect.y) <= prev.dominant_size * 1.45));

            if !is_continuation {
                flush(&mut cur_lines, &mut elements);
            }
        }
        cur_lines.push(line);
    }
    flush(&mut cur_lines, &mut elements);
    elements
}

fn infer_para_align(
    group: &[&RichLine],
    margin_left: f32,
    margin_right: f32,
    page_center: f32,
    content_w: f32,
) -> ParaAlign {
    let right_margin_x = margin_left + content_w;
    if group.len() == 1 {
        let l = &group[0].rect;
        if l.width < content_w * 0.82 {
            let cx = l.x + l.width * 0.5;
            if (cx - page_center).abs() <= 14.0 && l.x - margin_left > 18.0 {
                return ParaAlign::Center;
            }
            if (right_margin_x - (l.x + l.width)).abs() <= 10.0 && l.x - margin_left > content_w * 0.25 {
                return ParaAlign::Right;
            }
        }
        let _ = margin_right;
        return ParaAlign::Left;
    }
    // Paragraphe multi-lignes : justifié si toutes les lignes sauf la dernière touchent la marge droite.
    let aligned_right = group[..group.len() - 1]
        .iter()
        .filter(|l| (right_margin_x - (l.rect.x + l.rect.width)).abs() <= 8.0)
        .count();
    let aligned_left = group.iter().filter(|l| (l.rect.x - margin_left).abs() <= 8.0).count();
    if group.len() >= 3 && aligned_left >= group.len() - 1 && aligned_right >= group.len() - 2 {
        ParaAlign::Justify
    } else {
        ParaAlign::Left
    }
}

fn detect_list_prefix(s: &str) -> Option<(ListKind, usize)> {
    let t = s.trim_start();
    let ws = s.len() - t.len();
    let lead_chars = s[..ws].chars().count();
    for marker in ['•', '◦', '▪', '▸', '►', '●', '○', '■', '·', '–', '—'] {
        if let Some(rest) = t.strip_prefix(marker) {
            let after_ws = rest.len() - rest.trim_start().len();
            if after_ws > 0 || !rest.is_empty() {
                return Some((ListKind::Bullet, lead_chars + 1 + rest[..after_ws].chars().count()));
            }
        }
    }
    if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        let _ = rest;
        return Some((ListKind::Bullet, lead_chars + 2));
    }
    // Liste numérotée : « 1. », « 2) », « 12. »
    let mut chars = t.char_indices();
    let mut digits = 0usize;
    let mut sep_end = None;
    for (i, c) in &mut chars {
        if c.is_ascii_digit() && digits < 3 {
            digits += 1;
        } else if digits > 0 && (c == '.' || c == ')') {
            sep_end = Some(i + c.len_utf8());
            break;
        } else {
            break;
        }
    }
    if let Some(end) = sep_end
        && t[end..].starts_with(' ')
    {
        let rest = &t[end..];
        let sp = rest.len() - rest.trim_start().len();
        return Some((ListKind::Numbered, lead_chars + t[..end].chars().count() + rest[..sp].chars().count()));
    }
    None
}

fn strip_leading_chars(runs: &mut Vec<StyledRun>, mut count: usize) {
    while count > 0 && !runs.is_empty() {
        let len = runs[0].text.chars().count();
        if len <= count {
            count -= len;
            runs.remove(0);
        } else {
            runs[0].text = runs[0].text.chars().skip(count).collect();
            count = 0;
        }
    }
    if let Some(first) = runs.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    runs.retain(|r| !r.text.is_empty());
}

fn normalize_match(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Joint deux lignes consécutives (paragraphe ou cellule de tableau) en préservant les
/// traits d'union de mots composés français (`e-mail`, `lui-même`, `Afri-Carrières`, `68-08`).
fn append_wrapped_runs(dst: &mut Vec<StyledRun>, next_runs: &[StyledRun]) {
    if !dst.is_empty() && !next_runs.is_empty() {
        let next_first = next_runs.iter().find_map(|r| r.text.chars().next());
        let mut handled_hyphen = false;
        if let Some(prev) = dst.last_mut()
            && prev.text.ends_with('-')
            && !prev.text.ends_with(" -")
            && !prev.text.ends_with("--")
            && let Some(nc) = next_first
            && nc.is_alphanumeric()
        {
            handled_hyphen = true;
            let last_token = prev.text.split_whitespace().next_back().unwrap_or("").to_lowercase();
            let next_word: String = next_runs
                .iter()
                .flat_map(|r| r.text.chars())
                .take_while(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase();
            let keep_hyphen = nc.is_uppercase()
                || nc.is_ascii_digit()
                || matches!(
                    last_token.as_str(),
                    "e-" | "ex-" | "non-" | "semi-" | "sous-" | "anti-" | "co-" | "auto-"
                        | "mini-" | "multi-" | "pré-" | "post-" | "lui-" | "elle-" | "eux-"
                        | "elles-" | "soi-" | "toi-" | "moi-" | "nous-" | "vous-" | "ci-"
                        | "là-" | "tout-" | "porte-" | "chef-" | "c'est-" | "c’est-" | "vis-"
                        | "afri-" | "nord-" | "sud-" | "est-" | "ouest-" | "franco-" | "afro-"
                )
                || matches!(next_word.as_str(), "même" | "mêmes" | "ci" | "là" | "t");
            if !keep_hyphen {
                prev.text.pop();
            }
        }
        if !handled_hyphen && let Some(prev) = dst.last_mut() {
            prev.text.push(' ');
        }
    }
    for r in next_runs {
        if let Some(last_r) = dst.last_mut()
            && same_run_style(last_r, r)
        {
            last_r.text.push_str(&r.text);
        } else {
            dst.push(r.clone());
        }
    }
}

// ---------------------------------------------------------------------------
// Export Microsoft Word (.docx) — OOXML ECMA-376 strict
// ---------------------------------------------------------------------------

fn build_docx(doc: &ExtractedDocument) -> Result<Vec<u8>> {
    let mut zip = ZipWriter::new();

    let first_page = doc.pages.first();
    let page_w_twips = pt_to_twips(first_page.map(|p| p.width_pt).unwrap_or(595.28));
    let page_h_twips = pt_to_twips(first_page.map(|p| p.height_pt).unwrap_or(841.89));
    let ml_twips = pt_to_twips(first_page.map(|p| p.margin_left_pt).unwrap_or(42.0));
    let mr_twips = pt_to_twips(first_page.map(|p| p.margin_right_pt).unwrap_or(42.0));
    let mt_twips = pt_to_twips(first_page.map(|p| p.margin_top_pt).unwrap_or(42.0));
    let mb_twips = pt_to_twips(first_page.map(|p| p.margin_bottom_pt).unwrap_or(42.0));
    let usable_w_pt = ((page_w_twips - ml_twips - mr_twips).max(1440) as f32) / 20.0;

    let mut rels: Vec<(String, &'static str, String, bool)> = vec![
        ("rId1".into(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles", "styles.xml".into(), false),
        ("rId2".into(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering", "numbering.xml".into(), false),
        ("rId3".into(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings", "settings.xml".into(), false),
    ];
    let mut next_rid = 4usize;
    let mut next_docpr_id = 1usize;

    let mut media_rids: HashMap<usize, String> = HashMap::new();
    let mut has_png = false;
    let mut has_jpg = false;
    for (idx, asset) in doc.media.iter().enumerate() {
        let rid = format!("rId{next_rid}");
        next_rid += 1;
        let filename = format!("media/image{}.{}", idx + 1, asset.ext);
        if asset.ext == "png" {
            has_png = true;
        } else {
            has_jpg = true;
        }
        rels.push((
            rid.clone(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            filename.clone(),
            false,
        ));
        media_rids.insert(idx, rid);
        zip.add_stored(&format!("word/{filename}"), &asset.bytes)?;
    }

    let mut link_rids: HashMap<String, String> = HashMap::new();
    let mut get_link_rid = |uri: &str, rels: &mut Vec<(String, &'static str, String, bool)>| -> String {
        if let Some(existing) = link_rids.get(uri) {
            return existing.clone();
        }
        let rid = format!("rId{next_rid}");
        next_rid += 1;
        rels.push((
            rid.clone(),
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            uri.to_string(),
            true,
        ));
        link_rids.insert(uri.to_string(), rid.clone());
        rid
    };

    let mut body_xml = String::with_capacity(64 * 1024);
    let mut ocr_annex: Vec<Vec<StyledRun>> = Vec::new();
    let page_usable_h_fallback = (first_page.map(|p| p.height_pt - p.margin_top_pt - p.margin_bottom_pt).unwrap_or(750.0)).max(120.0);

    for (p_idx, page) in doc.pages.iter().enumerate() {
        let mut need_page_break = p_idx > 0;
        let has_image = page.elements.iter().any(|e| matches!(e, PageElement::Image { .. }));
        let non_ocr_elements: Vec<&PageElement> = if page.is_scanned && has_image {
            let mut keep = Vec::new();
            for el in &page.elements {
                if let PageElement::Paragraph { runs, is_ocr: true, .. } = el {
                    ocr_annex.push(runs.clone());
                } else {
                    keep.push(el);
                }
            }
            keep
        } else {
            page.elements.iter().collect()
        };

        if non_ocr_elements.is_empty() {
            if need_page_break {
                body_xml.push_str(r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr></w:p>"#);
            } else {
                body_xml.push_str("<w:p/>");
            }
            continue;
        }
        let max_scan_h_pt = (page_usable_h_fallback - 24.0).max(120.0);

        for el in non_ocr_elements {
            let pb = need_page_break;
            need_page_break = false;
            match el {
                PageElement::Heading { level, runs, align, bg_color, .. } => {
                    let style = match level {
                        1 => "Heading1",
                        2 => "Heading2",
                        _ => "Heading3",
                    };
                    let space_before = match level { 1 => 240, 2 => 200, _ => 140 };
                    let space_after = match level { 1 => 100, 2 => 80, _ => 60 };
                    write_docx_paragraph(
                        &mut body_xml,
                        runs,
                        Some(style),
                        None,
                        *align,
                        space_before,
                        space_after,
                        0,
                        *bg_color,
                        pb,
                        &mut |u| get_link_rid(u, &mut rels),
                    );
                }
                PageElement::Paragraph { runs, align, space_before_pt, space_after_pt, indent_left_pt, bg_color, list, .. } => {
                    let style = if list.is_some() { Some("ListParagraph") } else { None };
                    let before = pt_to_twips(*space_before_pt);
                    let after = pt_to_twips(*space_after_pt);
                    let indent = pt_to_twips(*indent_left_pt);
                    write_docx_paragraph(
                        &mut body_xml,
                        runs,
                        style,
                        *list,
                        *align,
                        before,
                        after,
                        indent,
                        *bg_color,
                        pb,
                        &mut |u| get_link_rid(u, &mut rels),
                    );
                }
                PageElement::Table { table, .. } => {
                    if pb {
                        body_xml.push_str(r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0"/><w:pageBreakBefore/></w:pPr></w:p>"#);
                    }
                    write_docx_table(
                        &mut body_xml,
                        table,
                        usable_w_pt,
                        &mut |u| get_link_rid(u, &mut rels),
                    );
                }
                PageElement::Image { image, .. } => {
                    if let (Some(rid), Some(asset)) = (media_rids.get(&image.asset_index), doc.media.get(image.asset_index)) {
                        let (mut w_pt, mut h_pt) = (image.rect.width, image.rect.height);
                        if image.is_full_page_scan {
                            // Ajuste l'image dans la zone utile avec marge de sécurité pour éviter toute page blanche.
                            let scale = (usable_w_pt / w_pt.max(1.0)).min(max_scan_h_pt / h_pt.max(1.0)).min(1.0);
                            w_pt *= scale;
                            h_pt *= scale;
                        } else if w_pt > usable_w_pt {
                            let scale = usable_w_pt / w_pt;
                            w_pt = usable_w_pt;
                            h_pt *= scale;
                        } else if asset.pixel_w > 0 && w_pt < 6.0 {
                            w_pt = 60.0;
                            h_pt = 60.0 * asset.pixel_h as f32 / asset.pixel_w as f32;
                        }
                        let cx = (w_pt * 12700.0).round().max(12700.0) as u64;
                        let cy = (h_pt * 12700.0).round().max(12700.0) as u64;
                        let doc_id = next_docpr_id;
                        next_docpr_id += 1;
                        let pb_xml = if pb { "<w:pageBreakBefore/>" } else { "" };
                        body_xml.push_str(&format!(
                            r#"<w:p><w:pPr>{pb_xml}<w:spacing w:before="0" w:after="0"/><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="{doc_id}" name="Image {doc_id}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="{doc_id}" name="Image {doc_id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
                        ));
                    }
                }
                PageElement::Rule { color, .. } => {
                    let hex = format!("{color:06X}");
                    let pb_xml = if pb { "<w:pageBreakBefore/>" } else { "" };
                    body_xml.push_str(&format!(
                        r#"<w:p><w:pPr>{pb_xml}<w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="{hex}"/></w:pBdr><w:spacing w:before="40" w:after="80"/></w:pPr></w:p>"#
                    ));
                }
            }
        }
    }

    // Regroupe le texte OCR des pages scannées dans une annexe dédiée en fin de document :
    // garantit que chaque page scannée occupe exactement 1 page visuelle dans Word.
    if !ocr_annex.is_empty() {
        let title_runs = vec![StyledRun {
            text: "Annexe — Texte reconnu (OCR)".to_string(),
            font_name: "Calibri".to_string(),
            font_size: 14.0,
            family: 0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0x1E293B,
            bg_color: None,
            link_uri: None,
        }];
        write_docx_paragraph(
            &mut body_xml,
            &title_runs,
            Some("Heading2"),
            None,
            ParaAlign::Left,
            0,
            120,
            0,
            None,
            true,
            &mut |u| get_link_rid(u, &mut rels),
        );
        for runs in &ocr_annex {
            write_docx_paragraph(
                &mut body_xml,
                runs,
                None,
                None,
                ParaAlign::Left,
                40,
                60,
                0,
                None,
                false,
                &mut |u| get_link_rid(u, &mut rels),
            );
        }
    }

    let orient = if page_w_twips > page_h_twips { r#" w:orient="landscape""# } else { "" };
    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>{body_xml}<w:sectPr><w:pgSz w:w="{page_w_twips}" w:h="{page_h_twips}"{orient}/><w:pgMar w:top="{mt_twips}" w:right="{mr_twips}" w:bottom="{mb_twips}" w:left="{ml_twips}" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );

    let mut content_types = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>"#,
    );
    if has_png {
        content_types.push_str(r#"<Default Extension="png" ContentType="image/png"/>"#);
    }
    if has_jpg {
        content_types.push_str(r#"<Default Extension="jpg" ContentType="image/jpeg"/>"#);
    }
    content_types.push_str(
        r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>
<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>
<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
</Types>"#,
    );

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>"#;

    let mut doc_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, ty, target, external) in &rels {
        let mode = if *external { r#" TargetMode="External""# } else { "" };
        doc_rels.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{ty}" Target="{}"{mode}/>"#,
            xml_escape(target)
        ));
    }
    doc_rels.push_str("</Relationships>");

    let body_half_pt = ((doc.body_font_size * 2.0).round() as u32).clamp(16, 28);
    let styles_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Calibri"/><w:sz w:val="{body_half_pt}"/><w:szCs w:val="{body_half_pt}"/><w:lang w:val="fr-FR"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="80" w:line="252" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="100"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="111827"/><w:sz w:val="40"/><w:szCs w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="80"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:color w:val="1E293B"/><w:sz w:val="30"/><w:szCs w:val="30"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:keepNext/><w:spacing w:before="140" w:after="60"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:color w:val="334155"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="540"/></w:pPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="1473E6"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:left w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:right w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#
    );

    let numbering_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:abstractNum w:abstractNumId="0">
<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="540" w:hanging="260"/></w:pPr></w:lvl>
<w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="◦"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="1080" w:hanging="260"/></w:pPr></w:lvl>
<w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="▪"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="1620" w:hanging="260"/></w:pPr></w:lvl>
</w:abstractNum>
<w:abstractNum w:abstractNumId="1">
<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="540" w:hanging="260"/></w:pPr></w:lvl>
<w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="1080" w:hanging="260"/></w:pPr></w:lvl>
<w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="%3."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="1620" w:hanging="260"/></w:pPr></w:lvl>
</w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>"#;

    let settings_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>
</w:settings>"#;

    let core_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:creator>Dawal PDF</dc:creator></cp:coreProperties>"#,
        xml_escape(&doc.title)
    );
    let app_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Dawal PDF</Application><Pages>{}</Pages></Properties>"#,
        doc.pages.len()
    );

    zip.add_deflated("[Content_Types].xml", content_types.as_bytes())?;
    zip.add_deflated("_rels/.rels", root_rels.as_bytes())?;
    zip.add_deflated("docProps/core.xml", core_xml.as_bytes())?;
    zip.add_deflated("docProps/app.xml", app_xml.as_bytes())?;
    zip.add_deflated("word/styles.xml", styles_xml.as_bytes())?;
    zip.add_deflated("word/numbering.xml", numbering_xml.as_bytes())?;
    zip.add_deflated("word/settings.xml", settings_xml.as_bytes())?;
    zip.add_deflated("word/_rels/document.xml.rels", doc_rels.as_bytes())?;
    zip.add_deflated("word/document.xml", document_xml.as_bytes())?;
    zip.finish()
}

#[allow(clippy::too_many_arguments)]
fn write_docx_paragraph(
    out: &mut String,
    runs: &[StyledRun],
    style_id: Option<&str>,
    list: Option<(ListKind, u8)>,
    align: ParaAlign,
    space_before_twips: i32,
    space_after_twips: i32,
    indent_left_twips: i32,
    bg_color: Option<u32>,
    page_break_before: bool,
    link_rid: &mut impl FnMut(&str) -> String,
) {
    out.push_str("<w:p><w:pPr>");
    if let Some(st) = style_id {
        out.push_str(&format!(r#"<w:pStyle w:val="{st}"/>"#));
    }
    if page_break_before {
        out.push_str("<w:pageBreakBefore/>");
    }
    if let Some((kind, lvl)) = list {
        let num_id = match kind {
            ListKind::Bullet => 1,
            ListKind::Numbered => 2,
        };
        out.push_str(&format!(r#"<w:numPr><w:ilvl w:val="{lvl}"/><w:numId w:val="{num_id}"/></w:numPr>"#));
    }
    if let Some(bg) = bg_color {
        out.push_str(&format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{bg:06X}"/>"#));
    }
    out.push_str(&format!(r#"<w:spacing w:before="{space_before_twips}" w:after="{space_after_twips}"/>"#));
    if indent_left_twips > 0 && list.is_none() {
        out.push_str(&format!(r#"<w:ind w:left="{indent_left_twips}"/>"#));
    }
    match align {
        ParaAlign::Left => {}
        ParaAlign::Center => out.push_str(r#"<w:jc w:val="center"/>"#),
        ParaAlign::Right => out.push_str(r#"<w:jc w:val="right"/>"#),
        ParaAlign::Justify => out.push_str(r#"<w:jc w:val="both"/>"#),
    }
    out.push_str("</w:pPr>");

    for r in runs {
        let cleaned = sanitize_xml_text(&r.text);
        if cleaned.is_empty() {
            continue;
        }
        let mut r_xml = String::new();
        let font = xml_escape(&r.font_name);
        let sz = ((r.font_size * 2.0).round() as u32).clamp(10, 144);
        r_xml.push_str("<w:r><w:rPr>");
        if r.link_uri.is_some() {
            r_xml.push_str(r#"<w:rStyle w:val="Hyperlink"/>"#);
        }
        r_xml.push_str(&format!(r#"<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/>"#));
        if r.bold {
            r_xml.push_str("<w:b/><w:bCs/>");
        }
        if r.italic {
            r_xml.push_str("<w:i/><w:iCs/>");
        }
        if r.strikethrough {
            r_xml.push_str("<w:strike/>");
        }
        if r.link_uri.is_none() && r.color != 0 {
            r_xml.push_str(&format!(r#"<w:color w:val="{:06X}"/>"#, r.color));
        }
        r_xml.push_str(&format!(r#"<w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/>"#));
        if r.underline && r.link_uri.is_none() {
            r_xml.push_str(r#"<w:u w:val="single"/>"#);
        }
        if let Some(bg) = r.bg_color {
            r_xml.push_str(&format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{bg:06X}"/>"#));
        }
        r_xml.push_str("</w:rPr>");

        let parts: Vec<&str> = cleaned.split('\n').collect();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                r_xml.push_str("<w:br/>");
            }
            let part = part.trim_end_matches('\r');
            let tabs: Vec<&str> = part.split('\t').collect();
            for (ti, seg) in tabs.iter().enumerate() {
                if ti > 0 {
                    r_xml.push_str("<w:tab/>");
                }
                if !seg.is_empty() {
                    let preserve = seg.starts_with(' ') || seg.ends_with(' ') || seg.contains("  ");
                    let sp = if preserve { r#" xml:space="preserve""# } else { "" };
                    r_xml.push_str(&format!("<w:t{sp}>{}</w:t>", xml_escape(seg)));
                }
            }
        }
        r_xml.push_str("</w:r>");

        if let Some(ref uri) = r.link_uri {
            let rid = link_rid(uri);
            out.push_str(&format!(r#"<w:hyperlink r:id="{rid}">{r_xml}</w:hyperlink>"#));
        } else {
            out.push_str(&r_xml);
        }
    }
    out.push_str("</w:p>");
}

fn write_docx_table(
    out: &mut String,
    table: &ExtractedTable,
    usable_w_pt: f32,
    link_rid: &mut impl FnMut(&str) -> String,
) {
    let n_cols = table.col_widths_pt.len().max(1);
    let total_raw: f32 = table.col_widths_pt.iter().sum::<f32>().max(1.0);
    let target_w_twips = pt_to_twips(usable_w_pt).max(1440);
    let col_twips: Vec<i32> = table
        .col_widths_pt
        .iter()
        .map(|w| ((w / total_raw) * target_w_twips as f32).round().max(360.0) as i32)
        .collect();
    let table_w_twips: i32 = col_twips.iter().sum();
    let border_hex = format!("{:06X}", if is_near_white(table.border_color) { 0xCBD5E1 } else { table.border_color });

    out.push_str(&format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="{table_w_twips}" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="{border_hex}"/><w:left w:val="single" w:sz="4" w:space="0" w:color="{border_hex}"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="{border_hex}"/><w:right w:val="single" w:sz="4" w:space="0" w:color="{border_hex}"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="{border_hex}"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="{border_hex}"/></w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="70" w:type="dxa"/><w:left w:w="100" w:type="dxa"/><w:bottom w:w="70" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>"#
    ));
    for cw in &col_twips {
        out.push_str(&format!(r#"<w:gridCol w:w="{cw}"/>"#));
    }
    out.push_str("</w:tblGrid>");

    for (ri, row) in table.rows.iter().enumerate() {
        out.push_str("<w:tr>");
        if ri == 0 && table.has_header {
            out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for ci in 0..n_cols {
            let cw = col_twips[ci];
            let cell = row.get(ci);
            let bg = cell.and_then(|c| c.bg_color);
            out.push_str(&format!(r#"<w:tc><w:tcPr><w:tcW w:w="{cw}" w:type="dxa"/>"#));
            if let Some(fill) = bg {
                out.push_str(&format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill:06X}"/>"#));
            }
            out.push_str(r#"<w:vAlign w:val="center"/></w:tcPr>"#);

            if let Some(c) = cell
                && !c.paragraphs.is_empty()
            {
                for para in &c.paragraphs {
                    write_docx_paragraph(out, para, None, None, c.align, 20, 20, 0, None, false, link_rid);
                }
            } else {
                // ECMA-376 exige au moins un <w:p> par cellule <w:tc>.
                out.push_str(r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr></w:p>"#);
            }
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
}

fn pt_to_twips(pt: f32) -> i32 {
    (pt * 20.0).round().clamp(0.0, 31680.0) as i32
}

// ---------------------------------------------------------------------------
// Export Microsoft Excel (.xlsx) — OOXML ECMA-376 strict
// ---------------------------------------------------------------------------

struct XlsxSheet {
    name: String,
    rows: Vec<Vec<String>>,
    header_row: bool,
}

fn build_xlsx(doc: &ExtractedDocument) -> Result<Vec<u8>> {
    let mut sheets: Vec<XlsxSheet> = Vec::new();
    let mut used_names: HashSet<String> = HashSet::new();

    for (p_idx, page) in doc.pages.iter().enumerate() {
        let mut t_num = 0usize;
        for el in &page.elements {
            if let PageElement::Table { table, .. } = el {
                t_num += 1;
                let base = format!("Tableau {t_num} (p.{})", p_idx + 1);
                let name = unique_sheet_name(&base, &mut used_names);
                let rows = table
                    .rows
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|c| {
                                c.runs
                                    .iter()
                                    .map(|run| run.text.as_str())
                                    .collect::<String>()
                                    .trim()
                                    .to_string()
                            })
                            .collect()
                    })
                    .collect();
                sheets.push(XlsxSheet {
                    name,
                    rows,
                    header_row: table.has_header,
                });
            }
        }
    }

    // Repli : aucun tableau structuré trouvé → exporte le texte structuré ligne par ligne par page.
    if sheets.is_empty() {
        let mut all_rows: Vec<Vec<String>> = vec![vec!["Page".into(), "Contenu".into()]];
        for (p_idx, page) in doc.pages.iter().enumerate() {
            let mut had = false;
            for el in &page.elements {
                match el {
                    PageElement::Heading { runs, .. } | PageElement::Paragraph { runs, .. } => {
                        let txt = runs_plain_text(runs);
                        if !txt.trim().is_empty() {
                            all_rows.push(vec![format!("{}", p_idx + 1), txt]);
                            had = true;
                        }
                    }
                    _ => {}
                }
            }
            if !had
                && let Some(ref ocr) = page.ocr_text
            {
                for line in ocr.lines().map(str::trim).filter(|s| !s.is_empty()) {
                    all_rows.push(vec![format!("{}", p_idx + 1), line.to_string()]);
                }
            }
        }
        sheets.push(XlsxSheet {
            name: unique_sheet_name("Contenu", &mut used_names),
            rows: all_rows,
            header_row: true,
        });
    }

    // Shared strings table.
    let mut sst: Vec<String> = Vec::new();
    let mut sst_map: HashMap<String, usize> = HashMap::new();
    let mut intern = |s: &str| -> usize {
        let cleaned = sanitize_xml_text(s);
        if let Some(&id) = sst_map.get(&cleaned) {
            return id;
        }
        let id = sst.len();
        sst.push(cleaned.clone());
        sst_map.insert(cleaned, id);
        id
    };

    let mut zip = ZipWriter::new();
    let mut sheet_xmls = Vec::with_capacity(sheets.len());

    for sh in &sheets {
        let max_cols = sh.rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
        let mut col_widths = vec![10.0f32; max_cols];
        for r in &sh.rows {
            for (ci, val) in r.iter().enumerate() {
                let len = val.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 + 3.0;
                col_widths[ci] = col_widths[ci].max(len.min(60.0));
            }
        }

        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cols>"#,
        );
        for (ci, &w) in col_widths.iter().enumerate() {
            let idx = ci + 1;
            xml.push_str(&format!(r#"<col min="{idx}" max="{idx}" width="{w:.1}" customWidth="1"/>"#));
        }
        xml.push_str("</cols><sheetData>");

        for (ri, r) in sh.rows.iter().enumerate() {
            let r_num = ri + 1;
            xml.push_str(&format!(r#"<row r="{r_num}">"#));
            for (ci, val) in r.iter().enumerate() {
                let cref = format!("{}{r_num}", excel_col_name(ci));
                let style_id = if ri == 0 && sh.header_row {
                    1
                } else if ri % 2 == 0 {
                    3
                } else {
                    2
                };
                if let Some(num) = parse_clean_number(val) {
                    xml.push_str(&format!(r#"<c r="{cref}" s="{style_id}" t="n"><v>{num}</v></c>"#));
                } else {
                    let sid = intern(val);
                    xml.push_str(&format!(r#"<c r="{cref}" s="{style_id}" t="s"><v>{sid}</v></c>"#));
                }
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData>");
        if sh.header_row && sh.rows.len() > 1 {
            let last_col = excel_col_name(max_cols - 1);
            xml.push_str(&format!(r#"<autoFilter ref="A1:{last_col}{}"/>"#, sh.rows.len()));
        }
        xml.push_str("</worksheet>");
        sheet_xmls.push(xml);
    }

    let mut sst_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{}" uniqueCount="{}">"#,
        sst.len(),
        sst.len()
    );
    for s in &sst {
        let preserve = s.starts_with(' ')
            || s.ends_with(' ')
            || s.contains('\n')
            || s.contains('\t')
            || s.contains('\r')
            || s.contains("  ");
        let sp = if preserve { r#" xml:space="preserve""# } else { "" };
        sst_xml.push_str(&format!("<si><t{sp}>{}</t></si>", xml_escape(s)));
    }
    sst_xml.push_str("</sst>");

    let mut workbook_xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#,
    );
    let mut wb_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#,
    );

    for (i, sh) in sheets.iter().enumerate() {
        let sid = i + 1;
        let rid = format!("rId{sid}");
        workbook_xml.push_str(&format!(
            r#"<sheet name="{}" sheetId="{sid}" r:id="{rid}"/>"#,
            xml_escape(&sh.name)
        ));
        wb_rels.push_str(&format!(
            r#"<Relationship Id="{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{sid}.xml"/>"#
        ));
        ct.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{sid}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        ));
        zip.add_deflated(&format!("xl/worksheets/sheet{sid}.xml"), sheet_xmls[i].as_bytes())?;
    }
    let styles_rid = sheets.len() + 1;
    let sst_rid = sheets.len() + 2;
    wb_rels.push_str(&format!(
        r#"<Relationship Id="rId{styles_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#
    ));
    wb_rels.push_str(&format!(
        r#"<Relationship Id="rId{sst_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>"#
    ));
    workbook_xml.push_str("</sheets></workbook>");
    wb_rels.push_str("</Relationships>");
    ct.push_str("</Types>");

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2">
<font><sz val="11"/><name val="Calibri"/></font>
<font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font>
</fonts>
<fills count="4">
<fill><patternFill patternType="none"/></fill>
<fill><patternFill patternType="gray125"/></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FF1E3A5F"/></patternFill></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FFF1F5F9"/></patternFill></fill>
</fills>
<borders count="2">
<border><left/><right/><top/><bottom/><diagonal/></border>
<border>
<left style="thin"><color rgb="FFCBD5E1"/></left>
<right style="thin"><color rgb="FFCBD5E1"/></right>
<top style="thin"><color rgb="FFCBD5E1"/></top>
<bottom style="thin"><color rgb="FFCBD5E1"/></bottom>
<diagonal/>
</border>
</borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="4">
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
<xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
<xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
<xf numFmtId="0" fontId="0" fillId="3" borderId="1" xfId="0" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
</cellXfs>
</styleSheet>"#;

    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/package/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>"#;
    let core_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:creator>Dawal PDF</dc:creator></cp:coreProperties>"#,
        xml_escape(&doc.title)
    );
    let app_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Dawal PDF</Application></Properties>"#;

    zip.add_deflated("[Content_Types].xml", ct.as_bytes())?;
    zip.add_deflated("_rels/.rels", root_rels.as_bytes())?;
    zip.add_deflated("docProps/core.xml", core_xml.as_bytes())?;
    zip.add_deflated("docProps/app.xml", app_xml.as_bytes())?;
    zip.add_deflated("xl/workbook.xml", workbook_xml.as_bytes())?;
    zip.add_deflated("xl/_rels/workbook.xml.rels", wb_rels.as_bytes())?;
    zip.add_deflated("xl/styles.xml", styles_xml.as_bytes())?;
    zip.add_deflated("xl/sharedStrings.xml", sst_xml.as_bytes())?;
    zip.finish()
}

fn unique_sheet_name(raw: &str, used: &mut HashSet<String>) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '[' | ']' | ':' | '*' | '?' | '/' | '\\' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('\'').trim();
    let base: String = trimmed.chars().take(27).collect();
    let base = base.trim_matches('\'').trim().to_string();
    let base = if base.is_empty() { "Feuille".to_string() } else { base };
    if used.insert(base.to_lowercase()) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let suffix = format!(" {n}");
        let prefix_len = 31usize.saturating_sub(suffix.len());
        let prefix: String = base.chars().take(prefix_len).collect();
        let cand = format!("{}{suffix}", prefix.trim_end_matches('\'').trim_end());
        if used.insert(cand.to_lowercase()) {
            return cand;
        }
        n += 1;
    }
}

fn excel_col_name(mut col: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn parse_clean_number(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() || t.len() > 15 || t.starts_with('+') {
        return None;
    }
    // Ne convertit jamais un code postal / téléphone commençant par '0' (sauf "0" ou "0.x").
    if t.starts_with('0') && t.len() > 1 && !t[1..].starts_with('.') && !t[1..].starts_with(',') {
        return None;
    }
    if t.chars().all(|c| c.is_ascii_digit()) {
        return Some(t.to_string());
    }
    let normalized = t.replace(',', ".");
    if normalized.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-')
        && normalized.matches('.').count() <= 1
        && normalized.parse::<f64>().is_ok_and(|v| v.is_finite())
    {
        // Évite d'interpréter "37.500" (séparateur de milliers français) comme 37.5 !
        if let Some((_, frac)) = normalized.split_once('.')
            && frac.len() == 3
            && t.contains('.')
        {
            return None;
        }
        return Some(normalized);
    }
    None
}

// ---------------------------------------------------------------------------
// Export HTML autonome (CSS responsive + images inline base64)
// ---------------------------------------------------------------------------

fn build_html(doc: &ExtractedDocument) -> Vec<u8> {
    let mut html = format!(
        r#"<!DOCTYPE html>
<html lang="fr">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{}</title>
<style>
  body {{ margin: 0; padding: 24px; background: #f1f5f9; color: #1e293b; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Arial, sans-serif; line-height: 1.5; }}
  .page {{ max-width: 820px; margin: 0 auto 24px; padding: 40px 48px; background: #fff; border-radius: 8px; box-shadow: 0 2px 12px rgba(15,23,42,.08); }}
  h1 {{ font-size: 26px; margin: 0 0 12px; color: #0f172a; }}
  h2 {{ font-size: 19px; margin: 20px 0 8px; color: #1e293b; }}
  h3 {{ font-size: 15px; margin: 16px 0 6px; color: #334155; }}
  p {{ margin: 0 0 10px; }}
  ul, ol {{ margin: 4px 0 12px; padding-left: 24px; }}
  li {{ margin: 3px 0; }}
  table {{ border-collapse: collapse; width: 100%; margin: 14px 0; font-size: 13.5px; }}
  th, td {{ border: 1px solid #cbd5e1; padding: 7px 10px; text-align: left; vertical-align: middle; }}
  th {{ background: #1e3a5f; color: #fff; font-weight: 600; }}
  img {{ max-width: 100%; height: auto; display: block; margin: 12px auto; border-radius: 4px; }}
  hr {{ border: none; border-top: 1px solid #cbd5e1; margin: 16px 0; }}
  a {{ color: #1473e6; }}
  .ocr-note {{ margin-top: 12px; padding: 12px 14px; background: #f8fafc; border-left: 3px solid #64748b; font-size: 13px; color: #334155; }}
  @media print {{ body {{ background: #fff; padding: 0; }} .page {{ box-shadow: none; margin: 0; page-break-after: always; }} }}
</style>
</head>
<body>
"#,
        xml_escape(&doc.title)
    );

    for (p_idx, page) in doc.pages.iter().enumerate() {
        html.push_str(&format!(r#"<section class="page" data-page="{}">"#, p_idx + 1));
        html.push('\n');
        let mut open_list: Option<ListKind> = None;
        let close_list = |out: &mut String, cur: &mut Option<ListKind>| {
            if let Some(k) = cur.take() {
                out.push_str(if k == ListKind::Bullet { "</ul>\n" } else { "</ol>\n" });
            }
        };

        for el in &page.elements {
            match el {
                PageElement::Paragraph { list: Some((kind, _)), runs, .. } => {
                    if open_list != Some(*kind) {
                        close_list(&mut html, &mut open_list);
                        html.push_str(if *kind == ListKind::Bullet { "<ul>\n" } else { "<ol>\n" });
                        open_list = Some(*kind);
                    }
                    html.push_str(&format!("  <li>{}</li>\n", runs_to_html(runs)));
                }
                _ => {
                    close_list(&mut html, &mut open_list);
                    match el {
                        PageElement::Heading { level, runs, align, .. } => {
                            let tag = match level { 1 => "h1", 2 => "h2", _ => "h3" };
                            let style = html_align_style(*align);
                            html.push_str(&format!("<{tag}{style}>{}</{tag}>\n", runs_to_html(runs)));
                        }
                        PageElement::Paragraph { runs, align, is_ocr, .. } => {
                            let cls = if *is_ocr { r#" class="ocr-note""# } else { "" };
                            let style = html_align_style(*align);
                            html.push_str(&format!("<p{cls}{style}>{}</p>\n", runs_to_html(runs)));
                        }
                        PageElement::Table { table, .. } => {
                            html.push_str("<table>\n");
                            for (ri, row) in table.rows.iter().enumerate() {
                                let cell_tag = if ri == 0 && table.has_header { "th" } else { "td" };
                                html.push_str("  <tr>");
                                for c in row {
                                    let mut style = String::new();
                                    if let Some(bg) = c.bg_color {
                                        style.push_str(&format!("background:#{bg:06X};"));
                                        if cell_tag == "th" {
                                            let r = ((bg >> 16) & 0xFF) as f32;
                                            let g = ((bg >> 8) & 0xFF) as f32;
                                            let b = (bg & 0xFF) as f32;
                                            let lum = 0.299 * r + 0.587 * g + 0.114 * b;
                                            style.push_str(if lum > 170.0 { "color:#0f172a;" } else { "color:#ffffff;" });
                                        }
                                    }
                                    if c.align != ParaAlign::Left {
                                        let a = match c.align {
                                            ParaAlign::Center => "center",
                                            ParaAlign::Right => "right",
                                            ParaAlign::Justify => "justify",
                                            ParaAlign::Left => "left",
                                        };
                                        style.push_str(&format!("text-align:{a};"));
                                    }
                                    let attr = if style.is_empty() { String::new() } else { format!(r#" style="{style}""#) };
                                    html.push_str(&format!("<{cell_tag}{attr}>{}</{cell_tag}>", runs_to_html(&c.runs)));
                                }
                                html.push_str("</tr>\n");
                            }
                            html.push_str("</table>\n");
                        }
                        PageElement::Image { image, .. } => {
                            if let Some(asset) = doc.media.get(image.asset_index) {
                                let mime = if asset.ext == "png" { "image/png" } else { "image/jpeg" };
                                let b64 = base64_encode(&asset.bytes);
                                html.push_str(&format!(
                                    r#"<img src="data:{mime};base64,{b64}" alt="Image page {}">"#,
                                    p_idx + 1
                                ));
                                html.push('\n');
                            }
                        }
                        PageElement::Rule { .. } => html.push_str("<hr>\n"),
                    }
                }
            }
        }
        close_list(&mut html, &mut open_list);
        html.push_str("</section>\n");
    }

    html.push_str("</body>\n</html>\n");
    html.into_bytes()
}

fn html_align_style(align: ParaAlign) -> &'static str {
    match align {
        ParaAlign::Left => "",
        ParaAlign::Center => r#" style="text-align:center""#,
        ParaAlign::Right => r#" style="text-align:right""#,
        ParaAlign::Justify => r#" style="text-align:justify""#,
    }
}

fn runs_to_html(runs: &[StyledRun]) -> String {
    let mut out = String::new();
    for r in runs {
        let mut s = xml_escape(&r.text).replace('\n', "<br>");
        if r.bold {
            s = format!("<strong>{s}</strong>");
        }
        if r.italic {
            s = format!("<em>{s}</em>");
        }
        if r.underline && r.link_uri.is_none() {
            s = format!("<u>{s}</u>");
        }
        if r.strikethrough {
            s = format!("<s>{s}</s>");
        }
        if r.color != 0 && r.link_uri.is_none() {
            s = format!(r#"<span style="color:#{:06X}">{s}</span>"#, r.color);
        }
        if let Some(ref uri) = r.link_uri {
            s = format!(r#"<a href="{}">{s}</a>"#, xml_escape(uri));
        }
        out.push_str(&s);
    }
    out
}

// ---------------------------------------------------------------------------
// Export Markdown (.md) et Texte brut (.txt)
// ---------------------------------------------------------------------------

fn build_markdown(doc: &ExtractedDocument) -> String {
    let mut out = String::new();
    for (p_idx, page) in doc.pages.iter().enumerate() {
        if p_idx > 0 {
            out.push_str("\n---\n\n");
        }
        let mut prev_was_list = false;
        let mut numbered_idx = 0usize;
        for el in &page.elements {
            let is_list = matches!(el, PageElement::Paragraph { list: Some(_), .. });
            if prev_was_list && !is_list {
                out.push('\n');
            }
            match el {
                PageElement::Heading { level, runs, .. } => {
                    numbered_idx = 0;
                    let hashes = "#".repeat((*level).clamp(1, 3) as usize);
                    out.push_str(&format!("{hashes} {}\n\n", runs_plain_text(runs).trim()));
                }
                PageElement::Paragraph { runs, list: Some((kind, lvl)), .. } => {
                    let indent = "  ".repeat(*lvl as usize);
                    let marker = if *kind == ListKind::Bullet {
                        numbered_idx = 0;
                        "-".to_string()
                    } else {
                        numbered_idx += 1;
                        format!("{numbered_idx}.")
                    };
                    out.push_str(&format!("{indent}{marker} {}\n", runs_to_md(runs).trim()));
                }
                PageElement::Paragraph { runs, .. } => {
                    numbered_idx = 0;
                    out.push_str(&format!("{}\n\n", runs_to_md(runs).trim()));
                }
                PageElement::Table { table, .. } => {
                    numbered_idx = 0;
                    let n_cols = table.col_widths_pt.len().max(1);
                    for (ri, row) in table.rows.iter().enumerate() {
                        out.push('|');
                        for ci in 0..n_cols {
                            let val = row
                                .get(ci)
                                .map(|c| runs_to_md(&c.runs).replace('\n', " ").replace('|', "\\|"))
                                .unwrap_or_default();
                            out.push_str(&format!(" {} |", val.trim()));
                        }
                        out.push('\n');
                        if ri == 0 {
                            out.push('|');
                            for _ in 0..n_cols {
                                out.push_str(" --- |");
                            }
                            out.push('\n');
                        }
                    }
                    out.push('\n');
                }
                PageElement::Rule { .. } => {
                    numbered_idx = 0;
                    out.push_str("---\n\n");
                }
                PageElement::Image { .. } => {}
            }
            prev_was_list = is_list;
        }
        if prev_was_list {
            out.push('\n');
        }
        if page.elements.is_empty()
            && let Some(ref ocr) = page.ocr_text
        {
            out.push_str(ocr);
            out.push_str("\n\n");
        }
    }
    out
}

fn runs_to_md(runs: &[StyledRun]) -> String {
    let mut out = String::new();
    for r in runs {
        let t = r.text.as_str();
        if t.trim().is_empty() {
            out.push_str(t);
            continue;
        }
        let inner = t.trim().replace('[', "\\[").replace(']', "\\]");
        let mut s = if let Some(ref uri) = r.link_uri {
            let safe_uri = uri.replace('(', "%28").replace(')', "%29").replace(' ', "%20");
            format!("[{inner}]({safe_uri})")
        } else {
            inner
        };
        if r.bold && r.italic {
            s = format!("***{s}***");
        } else if r.bold {
            s = format!("**{s}**");
        } else if r.italic {
            s = format!("*{s}*");
        }
        let lead: String = t.chars().take_while(|c| c.is_whitespace()).collect();
        let trail: String = t.chars().rev().take_while(|c| c.is_whitespace()).collect::<String>().chars().rev().collect();
        out.push_str(&lead);
        out.push_str(&s);
        out.push_str(&trail);
    }
    out
}

fn build_text(doc: &ExtractedDocument) -> String {
    let mut out = String::new();
    for (p_idx, page) in doc.pages.iter().enumerate() {
        if p_idx > 0 {
            out.push_str("\n\n");
        }
        if doc.pages.len() > 1 {
            out.push_str(&format!("=== Page {} ===\n\n", p_idx + 1));
        }
        for el in &page.elements {
            match el {
                PageElement::Heading { runs, .. } => {
                    out.push_str(&format!("{}\n\n", runs_plain_text(runs).trim()));
                }
                PageElement::Paragraph { runs, list: Some((kind, _)), .. } => {
                    let prefix = if *kind == ListKind::Bullet { "• " } else { "- " };
                    out.push_str(&format!("{prefix}{}\n", runs_plain_text(runs).trim()));
                }
                PageElement::Paragraph { runs, .. } => {
                    out.push_str(&format!("{}\n\n", runs_plain_text(runs).trim()));
                }
                PageElement::Table { table, .. } => {
                    for row in &table.rows {
                        let line = row
                            .iter()
                            .map(|c| runs_plain_text(&c.runs).replace('\n', " "))
                            .collect::<Vec<_>>()
                            .join("\t");
                        out.push_str(&line);
                        out.push('\n');
                    }
                    out.push('\n');
                }
                PageElement::Rule { .. } => out.push_str("----------------------------------------\n"),
                PageElement::Image { .. } => {}
            }
        }
        if page.elements.is_empty()
            && let Some(ref ocr) = page.ocr_text
        {
            out.push_str(ocr);
            out.push('\n');
        }
    }
    out
}

fn runs_plain_text(runs: &[StyledRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

// ---------------------------------------------------------------------------
// Utilitaires XML, Base64 et ZIP pur Rust (zero dépendance externe)
// ---------------------------------------------------------------------------

fn sanitize_xml_text(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
        })
        .collect()
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}' => out.push(c),
            _ => {}
        }
    }
    out
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        out.push(if chunk.len() > 1 { TABLE[((b1 & 0x0F) << 2) | (b2 >> 6)] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[b2 & 0x3F] as char } else { '=' });
    }
    out
}

struct ZipEntryMeta {
    name: String,
    method: u16,
    crc: u32,
    comp_size: u32,
    uncomp_size: u32,
    offset: u32,
}

struct ZipWriter {
    buf: Vec<u8>,
    entries: Vec<ZipEntryMeta>,
}

impl ZipWriter {
    fn new() -> Self {
        Self { buf: Vec::with_capacity(64 * 1024), entries: Vec::new() }
    }

    fn add_stored(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let mut crc = Crc::new();
        crc.update(data);
        self.write_entry(name, 0, crc.sum(), data, data.len())
    }

    fn add_deflated(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let mut crc = Crc::new();
        crc.update(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).map_err(|e| DawalError::Edit(format!("compression ZIP : {e}")))?;
        let comp = enc.finish().map_err(|e| DawalError::Edit(format!("compression ZIP : {e}")))?;
        if comp.len() >= data.len() {
            self.write_entry(name, 0, crc.sum(), data, data.len())
        } else {
            self.write_entry(name, 8, crc.sum(), &comp, data.len())
        }
    }

    fn write_entry(&mut self, name: &str, method: u16, crc: u32, payload: &[u8], uncomp_size: usize) -> Result<()> {
        let offset = u32::try_from(self.buf.len())
            .map_err(|_| DawalError::Edit("archive exportée trop volumineuse (> 4 Go)".into()))?;
        let comp_size = u32::try_from(payload.len())
            .map_err(|_| DawalError::Edit("fichier interne trop volumineux (> 4 Go)".into()))?;
        let uncomp_size = u32::try_from(uncomp_size)
            .map_err(|_| DawalError::Edit("fichier interne trop volumineux (> 4 Go)".into()))?;
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| DawalError::Edit("nom d'entrée ZIP trop long".into()))?;
        // Local File Header (PK\x03\x04)
        self.buf.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
        self.buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        self.buf.extend_from_slice(&method.to_le_bytes());
        self.buf.extend_from_slice(&0x0000u16.to_le_bytes()); // mod time
        self.buf.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date (2022-01-01)
        self.buf.extend_from_slice(&crc.to_le_bytes());
        self.buf.extend_from_slice(&comp_size.to_le_bytes());
        self.buf.extend_from_slice(&uncomp_size.to_le_bytes());
        self.buf.extend_from_slice(&name_len.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.buf.extend_from_slice(name_bytes);
        self.buf.extend_from_slice(payload);

        self.entries.push(ZipEntryMeta {
            name: name.to_string(),
            method,
            crc,
            comp_size,
            uncomp_size,
            offset,
        });
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        let cd_offset = u32::try_from(self.buf.len())
            .map_err(|_| DawalError::Edit("archive exportée trop volumineuse (> 4 Go)".into()))?;
        let count = u16::try_from(self.entries.len())
            .map_err(|_| DawalError::Edit("trop d'entrées dans l'archive ZIP (> 65 535)".into()))?;
        for e in &self.entries {
            let name_bytes = e.name.as_bytes();
            let name_len = u16::try_from(name_bytes.len())
                .map_err(|_| DawalError::Edit("nom d'entrée ZIP trop long".into()))?;
            self.buf.extend_from_slice(&0x0201_4B50u32.to_le_bytes()); // Central Directory Header
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
            self.buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
            self.buf.extend_from_slice(&e.method.to_le_bytes());
            self.buf.extend_from_slice(&0x0000u16.to_le_bytes());
            self.buf.extend_from_slice(&0x5421u16.to_le_bytes());
            self.buf.extend_from_slice(&e.crc.to_le_bytes());
            self.buf.extend_from_slice(&e.comp_size.to_le_bytes());
            self.buf.extend_from_slice(&e.uncomp_size.to_le_bytes());
            self.buf.extend_from_slice(&name_len.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // internal attr
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attr
            self.buf.extend_from_slice(&e.offset.to_le_bytes());
            self.buf.extend_from_slice(name_bytes);
        }
        let cd_size = u32::try_from(self.buf.len() - cd_offset as usize)
            .map_err(|_| DawalError::Edit("répertoire central ZIP trop volumineux (> 4 Go)".into()))?;
        // End of Central Directory (PK\x05\x06)
        self.buf.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        self.buf.extend_from_slice(&count.to_le_bytes());
        self.buf.extend_from_slice(&count.to_le_bytes());
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_offset.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
        Ok(self.buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_sanitize_and_format() {
        assert_eq!(excel_col_name(0), "A");
        assert_eq!(excel_col_name(25), "Z");
        assert_eq!(excel_col_name(26), "AA");
        assert_eq!(parse_clean_number("1250"), Some("1250".into()));
        assert_eq!(parse_clean_number("37.500"), None);
        assert_eq!(parse_clean_number("077123456"), None);
        assert_eq!(parse_clean_number("28,4"), Some("28.4".into()));
        assert_eq!(parse_clean_number("1234567890123456"), None);
        assert_eq!(detect_list_prefix("• Le problème"), Some((ListKind::Bullet, 2)));
        assert_eq!(detect_list_prefix("12. Étape finale"), Some((ListKind::Numbered, 4)));
        assert_eq!(base64_encode(b"Dawal"), "RGF3YWw=");
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.pdf"), "_nul.pdf");
        let mut used = HashSet::new();
        assert_eq!(unique_sheet_name("'Mon:Tableau/TrèsLongAvecBeaucoupDeCaracteres'", &mut used), "Mon Tableau TrèsLongAvecBea");
        let dup = unique_sheet_name("'Mon:Tableau/TrèsLongAvecBeaucoupDeCaracteres'", &mut used);
        assert!(dup.chars().count() <= 31 && dup != "Mon Tableau TrèsLongAvecBea");
        let r = crate::parse_page_ranges("1-2, 2, 1", 5).unwrap();
        assert_eq!(resolve_pages(5, Some(&r)).unwrap(), vec![0, 1]);
    }
}
