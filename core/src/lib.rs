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

mod document;
mod edit;
mod engine;
mod error;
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
mod ranges;
mod recents;
mod replace;
mod security;
mod system;
mod text;

pub use document::{PageSize, PdfDocument, RenderedPage};
pub use engine::{EnginePreference, RenderBackend, RenderEngine, pdfium_available};
pub use edit::{TextBlock, TextLine, replace_block, replace_line, text_blocks, text_lines};
pub use error::{DawalError, Result};
pub use images::{PageImage, list_images, replace_image, transform_image};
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
pub use ranges::{PageRange, parse_page_ranges};
pub use recents::{MAX_RECENTS, RecentFile, RecentStore, config_dir};
pub use replace::{ReplaceReport, ReplaceTarget, SignatureInfo, document_signature_info, replace_text};
pub use text::{PageText, SearchHit, TextChar, TextIndex, TextRect};
pub use system::{
    APP_NAME, PROG_ID, PdfHandlerStatus, open_default_apps_settings, pdf_handler_status, register_pdf_handler,
    unregister_pdf_handler,
};
