use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use super::{RenderBackend, RenderEngine};
use crate::document::{PageSize, RenderedPage};
use crate::error::{DawalError, Result};

/// Moteur principal : [hayro](https://github.com/LaurenzV/hayro), rasteriseur PDF en Rust pur.
pub(crate) struct HayroEngine {
    pdf: Pdf,
    sizes: Vec<PageSize>,
}

impl HayroEngine {
    pub(crate) fn open(data: Arc<Vec<u8>>) -> Result<Self> {
        let pdf = Pdf::new(data).map_err(|e| match e {
            LoadPdfError::Decryption(_) => DawalError::Encrypted,
            LoadPdfError::Invalid => DawalError::InvalidPdf,
        })?;
        let sizes: Vec<PageSize> = pdf
            .pages()
            .iter()
            .map(|p| {
                let (width, height) = p.render_dimensions();
                PageSize { width, height }
            })
            .collect();
        if sizes.is_empty() {
            return Err(DawalError::InvalidPdf);
        }
        Ok(Self { pdf, sizes })
    }
}

impl RenderEngine for HayroEngine {
    fn backend(&self) -> RenderBackend {
        RenderBackend::Hayro
    }

    fn page_sizes(&self) -> &[PageSize] {
        &self.sizes
    }

    fn render(&self, index: usize, scale: f32) -> Result<RenderedPage> {
        let page = &self.pdf.pages()[index];
        let cache = RenderCache::new();
        let pixmap = hayro::render(
            page,
            &cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
        );
        let (width, height) = (pixmap.width() as u32, pixmap.height() as u32);
        let png = pixmap.into_png().map_err(|e| DawalError::Render(e.to_string()))?;
        Ok(RenderedPage { width, height, png })
    }
}
