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
mod engine;
mod error;
mod ops;
mod ranges;

pub use document::{PageSize, PdfDocument, RenderedPage};
pub use engine::{EnginePreference, RenderBackend, RenderEngine, pdfium_available};
pub use error::{DawalError, Result};
pub use ops::{merge_pdfs, merge_pdfs_bytes, split_every, split_pdf};
pub use ranges::{PageRange, parse_page_ranges};
