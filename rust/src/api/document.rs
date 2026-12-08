//! API « lecteur » exposée à Flutter.

use dawal_core::{EnginePreference, PdfDocument, RenderBackend};
use flutter_rust_bridge::frb;

/// Dimensions d'une page en points PDF (rotation appliquée).
#[derive(Debug, Clone, Copy)]
pub struct PageSizeDto {
    pub width: f64,
    pub height: f64,
}

/// Page rendue en PNG.
pub struct RenderedPageDto {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// Moteur de rendu demandé par l'interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineChoice {
    /// hayro (Rust) puis PDFium en secours si hayro échoue.
    Auto,
    Hayro,
    Pdfium,
}

impl From<EngineChoice> for EnginePreference {
    fn from(c: EngineChoice) -> Self {
        match c {
            EngineChoice::Auto => EnginePreference::Auto,
            EngineChoice::Hayro => EnginePreference::Only(RenderBackend::Hayro),
            EngineChoice::Pdfium => EnginePreference::Only(RenderBackend::Pdfium),
        }
    }
}

/// `true` si pdfium.dll a été trouvé (sinon seul hayro est utilisable).
#[frb(sync)]
pub fn pdfium_available() -> bool {
    dawal_core::pdfium_available()
}

/// Document PDF ouvert. Côté Dart c'est un objet opaque : les octets restent en mémoire Rust.
#[frb(opaque)]
pub struct DawalDocument {
    inner: PdfDocument,
}

impl DawalDocument {
    /// Ouvre un PDF depuis son chemin (exécuté hors du thread UI).
    pub fn open(path: String, engine: EngineChoice) -> anyhow::Result<DawalDocument> {
        Ok(Self { inner: PdfDocument::open_with(&path, engine.into())? })
    }

    /// Nom lisible du moteur réellement utilisé, ex. « hayro (Rust) ».
    #[frb(sync, getter)]
    pub fn engine_label(&self) -> String {
        self.inner.backend().label().to_string()
    }

    #[frb(sync, getter)]
    pub fn uses_pdfium(&self) -> bool {
        self.inner.backend() == RenderBackend::Pdfium
    }

    #[frb(sync, getter)]
    pub fn page_count(&self) -> u32 {
        self.inner.page_count() as u32
    }

    #[frb(sync, getter)]
    pub fn path(&self) -> Option<String> {
        self.inner.path().map(|p| p.to_string_lossy().into_owned())
    }

    #[frb(sync)]
    pub fn page_sizes(&self) -> Vec<PageSizeDto> {
        self.inner
            .page_sizes()
            .iter()
            .map(|s| PageSizeDto { width: s.width as f64, height: s.height as f64 })
            .collect()
    }

    /// Rend la page `index` (0-indexée). `scale` 1.0 = 72 DPI.
    pub fn render_page(&self, index: u32, scale: f64) -> anyhow::Result<RenderedPageDto> {
        let r = self.inner.render_page(index as usize, scale as f32)?;
        Ok(RenderedPageDto { width: r.width, height: r.height, png: r.png })
    }

    /// Miniature d'au plus `max_width` pixels de large.
    pub fn render_thumbnail(&self, index: u32, max_width: u32) -> anyhow::Result<RenderedPageDto> {
        let r = self.inner.render_thumbnail(index as usize, max_width)?;
        Ok(RenderedPageDto { width: r.width, height: r.height, png: r.png })
    }
}
