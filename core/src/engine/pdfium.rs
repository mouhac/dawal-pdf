use std::sync::{Arc, OnceLock};

use pdfium_render::prelude::*;

use super::{RenderBackend, RenderEngine};
use crate::document::{PageSize, RenderedPage};
use crate::error::{DawalError, Result};

/// Bibliothèque PDFium chargée une seule fois pour tout le processus.
///
/// Ordre de recherche : variable `DAWAL_PDFIUM_DIR`, dossier de l'exécutable, puis bibliothèque système.
pub(crate) fn library() -> Option<&'static Pdfium> {
    static LIB: OnceLock<Option<Pdfium>> = OnceLock::new();
    LIB.get_or_init(|| {
        let mut dirs = Vec::new();
        if let Ok(d) = std::env::var("DAWAL_PDFIUM_DIR") {
            dirs.push(std::path::PathBuf::from(d));
        }
        if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())) {
            dirs.push(d);
        }
        dirs.iter()
            .find_map(|d| Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(d)).ok())
            .or_else(|| Pdfium::bind_to_system_library().ok())
            .map(Pdfium::new)
    })
    .as_ref()
}

fn pdfium_err(e: PdfiumError) -> DawalError {
    match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => DawalError::Encrypted,
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => DawalError::InvalidPdf,
        other => DawalError::Render(other.to_string()),
    }
}

/// Moteur de secours : PDFium (moteur de Chrome), via pdfium-render.
///
/// Les octets restent dans un `Arc` et le document PDFium est rouvert à chaque rendu :
/// c'est rapide (PDFium lit à la demande) et évite tout problème de durée de vie entre threads.
pub(crate) struct PdfiumEngine {
    lib: &'static Pdfium,
    data: Arc<Vec<u8>>,
    sizes: Vec<PageSize>,
}

impl PdfiumEngine {
    pub(crate) fn open(data: Arc<Vec<u8>>) -> Result<Self> {
        let lib = library().ok_or_else(|| DawalError::EngineUnavailable("PDFium (pdfium.dll introuvable)".into()))?;
        let sizes = {
            let doc = lib.load_pdf_from_byte_slice(&data, None).map_err(pdfium_err)?;
            doc.pages()
                .iter()
                .map(|p| PageSize { width: p.width().value, height: p.height().value })
                .collect::<Vec<_>>()
        };
        if sizes.is_empty() {
            return Err(DawalError::InvalidPdf);
        }
        Ok(Self { lib, data, sizes })
    }
}

impl RenderEngine for PdfiumEngine {
    fn backend(&self) -> RenderBackend {
        RenderBackend::Pdfium
    }

    fn page_sizes(&self) -> &[PageSize] {
        &self.sizes
    }

    fn render(&self, index: usize, scale: f32) -> Result<RenderedPage> {
        let doc = self.lib.load_pdf_from_byte_slice(&self.data, None).map_err(pdfium_err)?;
        let page = doc.pages().get(index as PdfPageIndex).map_err(pdfium_err)?;
        let config = PdfRenderConfig::new().scale_page_by_factor(scale).render_form_data(true);
        let image = page
            .render_with_config(&config)
            .and_then(|b| b.as_image())
            .map_err(pdfium_err)?
            .into_rgba8();
        let (width, height) = image.dimensions();
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| DawalError::Render(e.to_string()))?;
        Ok(RenderedPage { width, height, png })
    }
}
