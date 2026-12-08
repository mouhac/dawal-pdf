//! Moteurs de rendu derrière une interface commune.
//!
//! - [`hayro`] : moteur **principal**, 100 % Rust, toujours disponible.
//! - [`pdfium`] : moteur **de secours** (feature `pdfium`), utilisé si hayro ne sait pas ouvrir
//!   un fichier ou si l'utilisateur le choisit. Il nécessite `pdfium.dll` à côté de l'exécutable.

use crate::document::{PageSize, RenderedPage};
use crate::error::Result;

pub(crate) mod hayro;
#[cfg(feature = "pdfium")]
pub(crate) mod pdfium;

/// Moteur de rendu effectivement utilisé pour un document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderBackend {
    Hayro,
    Pdfium,
}

impl RenderBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hayro => "hayro (Rust)",
            Self::Pdfium => "PDFium",
        }
    }
}

/// Choix du moteur à l'ouverture d'un document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnginePreference {
    /// hayro d'abord, PDFium seulement si hayro échoue (recommandé).
    #[default]
    Auto,
    /// Forcer un moteur précis.
    Only(RenderBackend),
}

/// Interface commune à tous les moteurs. Les implémentations doivent être `Send + Sync`
/// pour que l'interface puisse rendre plusieurs pages en parallèle.
pub trait RenderEngine: Send + Sync {
    fn backend(&self) -> RenderBackend;
    fn page_sizes(&self) -> &[PageSize];
    /// Rend la page `index` (0-indexée) à l'échelle donnée (1.0 = 72 DPI), fond blanc.
    fn render(&self, index: usize, scale: f32) -> Result<RenderedPage>;
}

/// Indique si le moteur PDFium est compilé **et** si sa bibliothèque a pu être chargée.
pub fn pdfium_available() -> bool {
    #[cfg(feature = "pdfium")]
    {
        pdfium::library().is_some()
    }
    #[cfg(not(feature = "pdfium"))]
    {
        false
    }
}

/// Ouvre `data` avec le moteur demandé, en appliquant la politique de secours.
pub(crate) fn open_engine(
    data: std::sync::Arc<Vec<u8>>,
    pref: EnginePreference,
) -> Result<Box<dyn RenderEngine>> {
    match pref {
        EnginePreference::Only(RenderBackend::Hayro) => Ok(Box::new(hayro::HayroEngine::open(data)?)),
        EnginePreference::Only(RenderBackend::Pdfium) => open_pdfium(data),
        EnginePreference::Auto => match hayro::HayroEngine::open(data.clone()) {
            Ok(engine) => Ok(Box::new(engine)),
            // Un fichier chiffré ne s'ouvrira pas mieux avec PDFium sans mot de passe.
            Err(e @ crate::DawalError::Encrypted) => Err(e),
            Err(e) if pdfium_available() => open_pdfium(data).map_err(|_| e),
            Err(e) => Err(e),
        },
    }
}

#[cfg(feature = "pdfium")]
fn open_pdfium(data: std::sync::Arc<Vec<u8>>) -> Result<Box<dyn RenderEngine>> {
    Ok(Box::new(pdfium::PdfiumEngine::open(data)?))
}

#[cfg(not(feature = "pdfium"))]
fn open_pdfium(_data: std::sync::Arc<Vec<u8>>) -> Result<Box<dyn RenderEngine>> {
    Err(crate::DawalError::EngineUnavailable("PDFium (non compilé)".into()))
}
