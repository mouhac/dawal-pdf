//! Extraction du texte avec sa position exacte sur la page, et recherche.
//!
//! On fait « jouer » chaque page par l'interpréteur de hayro (le même que pour le rendu)
//! avec un périphérique ([`Device`]) qui, au lieu de dessiner, note chaque glyphe :
//! son texte Unicode et le rectangle qu'il occupe. Les coordonnées sont celles de la
//! page affichée (rotation appliquée, origine en haut à gauche, en points PDF), donc
//! directement superposables à l'image rendue : il suffit de multiplier par le zoom.

use std::sync::Arc;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::kurbo::{Affine, BezPath, Point, Rect, Vec2};

use crate::error::{DawalError, Result};
use crate::matcher::{CharRange, Matcher};

/// Rectangle en points PDF, origine en haut à gauche de la page affichée.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl TextRect {
    fn from_kurbo(r: Rect) -> Self {
        Self { x: r.x0 as f32, y: r.y0 as f32, width: r.width() as f32, height: r.height() as f32 }
    }
    fn right(&self) -> f32 {
        self.x + self.width
    }
    fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// Un caractère du texte de la page. Les espaces et retours à la ligne déduits de la
/// mise en page n'ont pas de rectangle.
#[derive(Debug, Clone, Copy)]
pub struct TextChar {
    pub ch: char,
    pub rect: Option<TextRect>,
}

/// Texte d'une page, dans l'ordre de lecture du flux de contenu.
#[derive(Debug, Clone, Default)]
pub struct PageText {
    pub chars: Vec<TextChar>,
}

impl PageText {
    pub fn text(&self) -> String {
        self.chars.iter().map(|c| c.ch).collect()
    }

    /// Rectangles couvrant une plage de caractères, fusionnés ligne par ligne.
    pub fn rects_for(&self, range: CharRange) -> Vec<TextRect> {
        let mut out: Vec<TextRect> = Vec::new();
        for c in &self.chars[range.start..range.end.min(self.chars.len())] {
            let Some(r) = c.rect else { continue };
            if let Some(last) = out.last_mut() {
                let same_line = (r.y - last.y).abs() < last.height.max(r.height) * 0.5;
                if same_line && r.x >= last.x - 1.0 && r.x <= last.right() + last.height * 1.5 {
                    let (x0, y0) = (last.x.min(r.x), last.y.min(r.y));
                    let (x1, y1) = (last.right().max(r.right()), last.bottom().max(r.bottom()));
                    *last = TextRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
                    continue;
                }
            }
            out.push(r);
        }
        out
    }
}

/// Une occurrence trouvée.
#[derive(Debug, Clone)]
pub struct SearchHit {
    /// Page (à partir de 0).
    pub page: usize,
    pub range: CharRange,
    /// Zones à surligner sur la page.
    pub rects: Vec<TextRect>,
    /// Extrait autour de l'occurrence, pour la liste des résultats.
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Texte de tout un document, prêt pour la recherche.
#[derive(Debug, Clone, Default)]
pub struct TextIndex {
    pub pages: Vec<PageText>,
}

impl TextIndex {
    /// Extrait le texte de toutes les pages.
    pub fn extract(data: Arc<Vec<u8>>) -> Result<Self> {
        let pdf = Pdf::new(data).map_err(|e| match e {
            LoadPdfError::Decryption(_) => DawalError::Encrypted,
            LoadPdfError::Invalid => DawalError::InvalidPdf,
        })?;
        let cache = InterpreterCache::new();
        let settings = InterpreterSettings::default();
        let pages = pdf
            .pages()
            .iter()
            .map(|page| {
                let (w, h) = page.render_dimensions();
                let transform = page.initial_transform(true).to_kurbo();
                let bbox = Rect::new(0.0, 0.0, w as f64, h as f64);
                let mut ctx = Context::new(transform, bbox, &cache, page.xref(), settings.clone());
                let mut collector = GlyphCollector::default();
                interpret_page(page, &mut ctx, &mut collector);
                collector.into_page_text()
            })
            .collect();
        Ok(Self { pages })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Nombre total de caractères (0 = PDF scanné sans couche texte : il faudra l'OCR).
    pub fn char_count(&self) -> usize {
        self.pages.iter().map(|p| p.chars.len()).sum()
    }

    /// Recherche dans tout le document, page par page.
    pub fn search(&self, matcher: &Matcher, limit: usize) -> Vec<SearchHit> {
        let mut hits = Vec::new();
        for (page, pt) in self.pages.iter().enumerate() {
            if pt.chars.is_empty() {
                continue;
            }
            let chars: Vec<char> = pt.chars.iter().map(|c| c.ch).collect();
            let text: String = chars.iter().collect();
            for range in matcher.find_all(&text) {
                if hits.len() >= limit {
                    return hits;
                }
                hits.push(SearchHit {
                    page,
                    range,
                    rects: pt.rects_for(range),
                    before: snippet(&chars[range.start.saturating_sub(40)..range.start], true),
                    matched: chars[range.start..range.end].iter().collect(),
                    after: snippet(&chars[range.end..(range.end + 40).min(chars.len())], false),
                });
            }
        }
        hits
    }
}

fn snippet(chars: &[char], leading: bool) -> String {
    let s: String = chars.iter().map(|c| if c.is_whitespace() { ' ' } else { *c }).collect();
    if leading { s.trim_start().to_string() } else { s.trim_end().to_string() }
}

/// Glyphe brut tel que vu par le périphérique.
struct RawGlyph {
    text: String,
    origin: Point,
    /// Point d'arrivée théorique (origine + avance).
    end: Point,
    /// Direction de la ligne de base (unitaire).
    dir: Vec2,
    size: f64,
    bbox: Rect,
}

#[derive(Default)]
struct GlyphCollector {
    glyphs: Vec<RawGlyph>,
}

impl GlyphCollector {
    fn push(&mut self, g: RawGlyph) {
        // Texte dessiné deux fois (remplissage + contour, faux gras) : on ne le garde qu'une fois.
        let dup = self.glyphs.iter().rev().take(16).any(|o| {
            o.text == g.text && o.origin.distance(g.origin) < g.size.max(1.0) * 0.08
        });
        if !dup {
            self.glyphs.push(g);
        }
    }

    fn into_page_text(self) -> PageText {
        let mut chars: Vec<TextChar> = Vec::with_capacity(self.glyphs.len() + 16);
        let mut prev: Option<&RawGlyph> = None;
        for g in &self.glyphs {
            if let Some(p) = prev {
                let delta = g.origin - p.end;
                let along = delta.dot(p.dir);
                let across = delta.cross(p.dir).abs();
                let size = p.size.max(g.size).max(1.0);
                let last_is_space = chars.last().is_some_and(|c| c.ch.is_whitespace());
                let starts_with_space = g.text.starts_with(char::is_whitespace);
                if across > size * 0.6 || along < -size * 2.0 {
                    if last_is_space {
                        chars.pop();
                    }
                    chars.push(TextChar { ch: '\n', rect: None });
                } else if along > size * 0.18 && !last_is_space && !starts_with_space {
                    chars.push(TextChar { ch: ' ', rect: None });
                }
            }
            // Ligatures (« ﬁ » → « fi ») : on partage le rectangle entre les lettres.
            let n = g.text.chars().count().max(1) as f64;
            for (i, ch) in g.text.chars().enumerate() {
                let r = if n > 1.0 {
                    let w = g.bbox.width() / n;
                    Rect::new(g.bbox.x0 + w * i as f64, g.bbox.y0, g.bbox.x0 + w * (i + 1) as f64, g.bbox.y1)
                } else {
                    g.bbox
                };
                let ch = if ch == '\u{0}' { ' ' } else { ch };
                chars.push(TextChar { ch, rect: Some(TextRect::from_kurbo(r)) });
            }
            prev = Some(g);
        }
        PageText { chars }
    }
}

fn bf_to_string(s: BfString) -> String {
    match s {
        BfString::Char(c) => c.to_string(),
        BfString::String(s) => s,
    }
}

impl<'a> Device<'a> for GlyphCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let glyphs = run.glyphs();
        for (i, pg) in glyphs.iter().enumerate() {
            let text = match pg.as_unicode() {
                Some(s) => bf_to_string(s),
                None => continue,
            };
            if text.is_empty() || text.chars().all(|c| c.is_control() && c != '\u{0}') {
                continue;
            }
            // Espace « glyphe » mappé sur U+0000 dans certains PDF : on l'ignore, la
            // mise en page recréera l'espace si nécessaire.
            if text == "\u{0}" {
                continue;
            }
            let m: Affine = props.transform * pg.transform();
            let advance = match &**pg {
                Glyph::Outline(o) => o.advance_width(),
                Glyph::Type3(t) => t.advance_width(),
            }
            .filter(|a| a.is_finite() && *a > 0.0)
            .unwrap_or(500.0) as f64;
            let origin = m * Point::ORIGIN;
            let mut end = m * Point::new(advance, 0.0);
            // L'avance réelle est plus sûre : le glyphe suivant du même passage commence là.
            if let Some(next) = glyphs.get(i + 1) {
                let n = props.transform * next.transform() * Point::ORIGIN;
                if n.distance(end) < origin.distance(end) * 0.5 + 0.5 {
                    end = n;
                }
            }
            let up = m * Point::new(0.0, 1000.0) - origin;
            let size = up.hypot();
            let dir = {
                let d = m * Point::new(1000.0, 0.0) - origin;
                let len = d.hypot();
                if len > 0.0 { d / len } else { Vec2::new(1.0, 0.0) }
            };
            let corners = [
                m * Point::new(0.0, -210.0),
                m * Point::new(advance, -210.0),
                m * Point::new(advance, 790.0),
                m * Point::new(0.0, 790.0),
            ];
            let mut bbox = Rect::from_points(corners[0], corners[1]);
            for c in &corners[2..] {
                bbox = bbox.union_pt(*c);
            }
            self.push(RawGlyph { text, origin, end, dir, size, bbox });
        }
    }
}
