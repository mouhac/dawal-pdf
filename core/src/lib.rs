//! # dawal_core
//!
//! Cœur 100 % Rust de **Dawal PDF**.
//!
//! - [`PdfDocument`] : ouvrir un PDF, lire ses métadonnées et rendre ses pages en image.
//! - [`merge_pdfs`] : fusionner plusieurs PDF en un seul, dans l'ordre donné.
//! - [`split_pdf`] / [`split_every`] : diviser un PDF par plages de pages ou par paquets.
//! - [`parse_page_ranges`] : lire une saisie utilisateur du type `"1-3, 5, 8-10"`.
//!
//! Le rendu passe par l'interface [`RenderEngine`] : [hayro](https://github.com/LaurenzV/hayro)
//! (Rust pur) est le moteur principal, PDFium (feature `pdfium`) sert de secours.
//! et la manipulation de structure utilise [lopdf](https://github.com/J-F-Liu/lopdf).

mod annotate;
mod compress;
mod create;
mod document;
mod edit;
mod engine;
mod error;
mod export;
mod fonts;
mod images;
mod links;
mod matcher;
#[cfg(feature = "ocr")]
mod ocr;
#[cfg(feature = "ocr")]
mod paddle;
#[cfg(feature = "ocr")]
mod scan_edit;
mod ops;
mod organize;
mod ranges;
mod recents;
mod replace;
mod security;
mod system;
mod text;

pub use annotate::{
    HeaderFooterSpec, PageAnnotation, RichTextBox, ShapeKind, ShapeSpec, TableSpec, TextAlign, TextSpanRun,
    add_image_on_page, add_shape, add_table, add_text_box, append_image_page, delete_annotation, delete_page_at,
    duplicate_annotation, get_header_footer, get_table_spec, insert_blank_page, move_annotation, page_annotations,
    remove_header_footer, replace_table, rotate_page_at, set_header_footer,
};
pub use compress::{CompressLevel, CompressOptions, CompressReport, compress_pdf, compress_pdf_bytes};
pub use fonts::available_font_families;
pub use create::{
    CreateBlankOptions, CreateFromImagesOptions, CreateFromTextOptions, CreateOrientation, CreatePageFormat,
    create_blank_pdf, create_blank_pdf_bytes, create_pdf_from_images, create_pdf_from_images_bytes,
    create_pdf_from_text, create_pdf_from_text_bytes,
};
pub use document::{PageSize, PdfDocument, RenderedPage};
pub use engine::{EnginePreference, RenderBackend, RenderEngine, pdfium_available};
pub use edit::{
    TextBlock, TextLine, delete_block, move_block, replace_block, replace_block_in_box, replace_line, restyle_block,
    text_blocks, text_lines,
};
pub use error::{DawalError, Result};
pub use export::{
    ExportFormat, ExportOptions, ExportReport, ScannedPageMode, export_document, export_document_bytes, export_pdf,
};
pub use images::{PageImage, duplicate_image, list_images, replace_image, transform_image};
pub use links::{LinkTarget, OutlineItem, PageLink, normalize_uri, open_url};
pub use matcher::{CharRange, Matcher, SearchOptions};
#[cfg(feature = "ocr")]
pub use ocr::{
    OCR_DPI, OCR_MODELS, OcrMode, OcrModelFile, OcrPack, OcrPage, OcrReport, OcrWord, download_ocr_models, download_ocr_packs,
    model_search_dirs, models_dir, ocr_arabic_available, ocr_models_available, ocr_pack_size, recognize_image,
};
pub use security::{
    PdfPermissions, ProtectOptions, SecurityInfo, pdf_needs_password, protect_pdf, remove_protection, security_info,
};
pub use ops::{merge_pdfs, merge_pdfs_bytes, split_every, split_pdf};
pub use organize::{PageSource, PageSpec, organize_pages, organize_pages_bytes};
pub use ranges::{PageRange, parse_page_ranges};
pub use recents::{MAX_RECENTS, RecentFile, RecentStore, config_dir};
pub use replace::{ReplaceReport, ReplaceTarget, SignatureInfo, document_signature_info, replace_text};
pub use text::{PageText, SearchHit, TextChar, TextIndex, TextRect};
pub use system::{
    APP_NAME, PROG_ID, PdfHandlerStatus, open_default_apps_settings, pdf_handler_status, register_pdf_handler,
    unregister_pdf_handler,
};
