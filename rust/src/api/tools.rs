//! Outils « Acrobat » : fusion, division, compression, organisation et création.

/// Niveau de compression PDF.
pub enum CompressPreset {
    /// Sans perte : aucune altération des images ni du texte.
    Lossless,
    /// Équilibré : images ramenées à 150 DPI, JPEG qualité 75 (recommandé).
    Balanced,
    /// Maximum : images ramenées à 100 DPI, JPEG qualité 55.
    Strong,
}

/// Bilan d'une compression PDF.
pub struct CompressReportDto {
    pub original_bytes: u64,
    pub compressed_bytes: u64,
    pub images_optimized: u32,
    pub streams_recompressed: u32,
    pub duplicates_removed: u32,
}

/// Compresse `input` vers `output` selon `level` et `strip_metadata`.
pub fn compress_pdf(
    input: String,
    output: String,
    level: CompressPreset,
    strip_metadata: bool,
) -> anyhow::Result<CompressReportDto> {
    let level = match level {
        CompressPreset::Lossless => dawal_core::CompressLevel::Lossless,
        CompressPreset::Balanced => dawal_core::CompressLevel::Balanced,
        CompressPreset::Strong => dawal_core::CompressLevel::Strong,
    };
    let r = dawal_core::compress_pdf(&input, &output, &dawal_core::CompressOptions { level, strip_metadata })?;
    Ok(CompressReportDto {
        original_bytes: r.original_bytes,
        compressed_bytes: r.compressed_bytes,
        images_optimized: r.images_optimized as u32,
        streams_recompressed: r.streams_recompressed as u32,
        duplicates_removed: r.duplicates_removed as u32,
    })
}

/// Élément d'un plan de réorganisation de pages.
pub struct OrganizePageItemDto {
    /// Indice dans `sources` (ignoré si `blank == true`).
    pub source_index: u32,
    /// Page 0-indexée dans la source (ignorée si `blank == true`).
    pub page_index: u32,
    /// Rotation supplémentaire en degrés (multiple de 90 : 0, 90, 180, 270, -90…).
    pub rotate_delta: i32,
    /// Si `true`, insère une page vierge (`blank_width` × `blank_height` pt).
    pub blank: bool,
    pub blank_width: f32,
    pub blank_height: f32,
}

/// Réorganise, supprime, pivote, duplique, extrait ou insère des pages vers `output`.
/// Renvoie le nombre de pages écrites.
pub fn organize_pdf(
    sources: Vec<String>,
    pages: Vec<OrganizePageItemDto>,
    output: String,
) -> anyhow::Result<u32> {
    let plan: Vec<dawal_core::PageSpec> = pages
        .into_iter()
        .map(|p| dawal_core::PageSpec {
            source: if p.blank {
                dawal_core::PageSource::Blank { width: p.blank_width, height: p.blank_height }
            } else {
                dawal_core::PageSource::Existing {
                    source_index: p.source_index as usize,
                    page_index: p.page_index as usize,
                }
            },
            rotate_delta: p.rotate_delta,
        })
        .collect();
    Ok(dawal_core::organize_pages(&sources, &plan, &output)? as u32)
}

/// Format de page pour la création d'un nouveau PDF.
pub enum CreatePageFormatDto {
    A4,
    Letter,
    A3,
    FitImage,
}

impl From<CreatePageFormatDto> for dawal_core::CreatePageFormat {
    fn from(f: CreatePageFormatDto) -> Self {
        match f {
            CreatePageFormatDto::A4 => Self::A4,
            CreatePageFormatDto::Letter => Self::Letter,
            CreatePageFormatDto::A3 => Self::A3,
            CreatePageFormatDto::FitImage => Self::FitImage,
        }
    }
}

/// Orientation de page pour la création depuis des images.
pub enum CreateOrientationDto {
    Auto,
    Portrait,
    Landscape,
}

impl From<CreateOrientationDto> for dawal_core::CreateOrientation {
    fn from(o: CreateOrientationDto) -> Self {
        match o {
            CreateOrientationDto::Auto => Self::Auto,
            CreateOrientationDto::Portrait => Self::Portrait,
            CreateOrientationDto::Landscape => Self::Landscape,
        }
    }
}

/// Crée un PDF à partir d'images (PNG, JPEG, WebP, BMP). Renvoie le nombre de pages créées.
pub fn create_pdf_from_images(
    image_paths: Vec<String>,
    output: String,
    format: CreatePageFormatDto,
    orientation: CreateOrientationDto,
    margin_pt: f32,
) -> anyhow::Result<u32> {
    let opts = dawal_core::CreateFromImagesOptions {
        format: format.into(),
        orientation: orientation.into(),
        margin_pt,
    };
    Ok(dawal_core::create_pdf_from_images(&image_paths, &output, &opts)? as u32)
}

/// Crée un PDF de pages vierges. Renvoie le nombre de pages créées.
pub fn create_blank_pdf(
    output: String,
    page_count: u32,
    format: CreatePageFormatDto,
    landscape: bool,
) -> anyhow::Result<u32> {
    let opts = dawal_core::CreateBlankOptions {
        page_count: page_count as usize,
        format: format.into(),
        landscape,
    };
    Ok(dawal_core::create_blank_pdf(&output, &opts)? as u32)
}

/// Crée un PDF mis en page depuis un titre facultatif et un texte. Renvoie le nombre de pages créées.
pub fn create_pdf_from_text(
    output: String,
    title: Option<String>,
    body: String,
    format: CreatePageFormatDto,
    landscape: bool,
    font_size: f32,
    margin_pt: f32,
) -> anyhow::Result<u32> {
    let opts = dawal_core::CreateFromTextOptions {
        title,
        body,
        format: format.into(),
        landscape,
        font_size,
        margin_pt,
    };
    Ok(dawal_core::create_pdf_from_text(&output, &opts)? as u32)
}

/// Fusionne `inputs` (dans l'ordre) vers `output`. Renvoie le nombre de pages produites.
pub fn merge_pdfs(inputs: Vec<String>, output: String) -> anyhow::Result<u32> {
    Ok(dawal_core::merge_pdfs(&inputs, &output)? as u32)
}

/// Divise selon une saisie du type "1-3, 5, 8-". Renvoie les chemins créés.
pub fn split_pdf_by_ranges(input: String, ranges: String, out_dir: String) -> anyhow::Result<Vec<String>> {
    let count = dawal_core::PdfDocument::open(&input)?.page_count() as u32;
    let ranges = dawal_core::parse_page_ranges(&ranges, count)?;
    Ok(paths(dawal_core::split_pdf(&input, &ranges, &out_dir)?))
}

/// Divise en paquets de `every` pages.
pub fn split_pdf_every(input: String, every: u32, out_dir: String) -> anyhow::Result<Vec<String>> {
    Ok(paths(dawal_core::split_every(&input, every, &out_dir)?))
}

/// Vérifie une saisie de plages sans rien écrire (pour la validation en direct dans l'UI).
#[flutter_rust_bridge::frb(sync)]
pub fn validate_ranges(ranges: String, page_count: u32) -> Option<String> {
    dawal_core::parse_page_ranges(&ranges, page_count).err().map(|e| e.to_string())
}

/// Format d'export PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormatDto {
    Docx,
    Xlsx,
    Png,
    Jpeg,
    Html,
    Markdown,
    Text,
}

impl From<ExportFormatDto> for dawal_core::ExportFormat {
    fn from(f: ExportFormatDto) -> Self {
        match f {
            ExportFormatDto::Docx => Self::Docx,
            ExportFormatDto::Xlsx => Self::Xlsx,
            ExportFormatDto::Png => Self::Png,
            ExportFormatDto::Jpeg => Self::Jpeg,
            ExportFormatDto::Html => Self::Html,
            ExportFormatDto::Markdown => Self::Markdown,
            ExportFormatDto::Text => Self::Text,
        }
    }
}

/// Comportement sur les pages scannées lors d'un export DOCX / HTML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScannedPageModeDto {
    ImageAndOcr,
    ImageOnly,
    TextOnly,
}

impl From<ScannedPageModeDto> for dawal_core::ScannedPageMode {
    fn from(m: ScannedPageModeDto) -> Self {
        match m {
            ScannedPageModeDto::ImageAndOcr => Self::ImageAndOcr,
            ScannedPageModeDto::ImageOnly => Self::ImageOnly,
            ScannedPageModeDto::TextOnly => Self::TextOnly,
        }
    }
}

/// Options d'export PDF.
#[derive(Debug, Clone)]
pub struct ExportOptionsDto {
    pub format: ExportFormatDto,
    /// Plages de pages 1-indexées (vide ou `None` = toutes les pages).
    pub ranges: Option<String>,
    pub dpi: u32,
    pub jpeg_quality: u8,
    pub scanned_mode: ScannedPageModeDto,
    pub include_images: bool,
    pub detect_tables: bool,
}

/// Bilan d'un export PDF.
#[derive(Debug, Clone)]
pub struct ExportReportDto {
    pub files: Vec<String>,
    pub pages_exported: u32,
    pub images_exported: u32,
    pub tables_exported: u32,
    pub scanned_pages: u32,
    pub total_bytes: u64,
}

pub(crate) fn build_export_options(
    page_count: u32,
    options: &ExportOptionsDto,
) -> anyhow::Result<dawal_core::ExportOptions> {
    let ranges = match options.ranges.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(spec) => Some(dawal_core::parse_page_ranges(spec, page_count)?),
        None => None,
    };
    Ok(dawal_core::ExportOptions {
        format: options.format.into(),
        ranges,
        dpi: options.dpi,
        jpeg_quality: options.jpeg_quality,
        scanned_mode: options.scanned_mode.into(),
        include_images: options.include_images,
        detect_tables: options.detect_tables,
    })
}

pub(crate) fn export_report_dto(r: dawal_core::ExportReport) -> ExportReportDto {
    ExportReportDto {
        files: paths(r.files),
        pages_exported: r.pages_exported as u32,
        images_exported: r.images_exported as u32,
        tables_exported: r.tables_exported as u32,
        scanned_pages: r.scanned_pages as u32,
        total_bytes: r.total_bytes,
    }
}

/// Exporte un PDF depuis le disque vers `output` (fichier ou dossier pour multi-images).
pub fn export_pdf(
    input: String,
    output: String,
    options: ExportOptionsDto,
) -> anyhow::Result<ExportReportDto> {
    if output.trim().is_empty() {
        anyhow::bail!("chemin de destination vide");
    }
    let in_path = std::fs::canonicalize(&input).ok();
    let out_path = std::fs::canonicalize(&output).ok();
    if let (Some(a), Some(b)) = (in_path, out_path) {
        if a == b {
            anyhow::bail!("le fichier de sortie ne peut pas écraser le PDF source");
        }
    }
    let doc = dawal_core::PdfDocument::open(&input)?;
    let opts = build_export_options(doc.page_count() as u32, &options)?;
    Ok(export_report_dto(dawal_core::export_document(&doc, &output, &opts)?))
}

fn paths(v: Vec<std::path::PathBuf>) -> Vec<String> {
    v.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}
