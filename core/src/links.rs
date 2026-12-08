//! Liens et signets d'un PDF.
//!
//! - **Liens** : annotations `/Link` de chaque page (adresse web, courriel ou renvoi vers
//!   une autre page du document), plus les adresses écrites en clair dans le texte
//!   (« www.exemple.sn », « contact@exemple.sn »), rendues cliquables comme dans Acrobat.
//! - **Signets** (sommaire, `/Outlines`) : arbre aplati avec le niveau de chaque entrée.
//!
//! Les rectangles et positions sont donnés dans les mêmes coordonnées que la recherche :
//! points PDF, origine en haut à gauche de la page affichée (rotation appliquée).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point, Rect};
use lopdf::{Dictionary, Document, Object, ObjectId, decode_text_string};
use regex::Regex;

use crate::error::{DawalError, Result};
use crate::text::{TextIndex, TextRect};

/// Où mène un lien.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// Adresse externe : `https://…`, `mailto:…`.
    Uri(String),
    /// Page du document (à partir de 0) ; `top` = hauteur à afficher en haut de la vue
    /// (points, origine en haut de la page), si le PDF la précise.
    Page { page: usize, top: Option<f32> },
}

/// Zone cliquable d'une page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLink {
    pub page: usize,
    pub rect: TextRect,
    pub target: LinkTarget,
    /// `true` pour une adresse détectée dans le texte (pas d'annotation dans le PDF).
    pub detected: bool,
}

/// Entrée du sommaire (signet).
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    /// 0 = premier niveau.
    pub level: usize,
    pub target: Option<LinkTarget>,
}

/// Contexte commun : pages lopdf ↔ index, transformations d'affichage de hayro.
struct Ctx<'a> {
    doc: &'a Document,
    page_index: HashMap<ObjectId, usize>,
    page_ids: Vec<ObjectId>,
    to_display: Vec<Affine>,
    sizes: Vec<(f64, f64)>,
}

impl<'a> Ctx<'a> {
    fn new(doc: &'a Document, data: &[u8]) -> Result<Self> {
        let pdf = Pdf::new(Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
        let pages = pdf.pages();
        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let mut to_display = Vec::with_capacity(page_ids.len());
        let mut sizes = Vec::with_capacity(page_ids.len());
        for i in 0..page_ids.len() {
            match pages.get(i) {
                Some(p) => {
                    to_display.push(p.initial_transform(true).to_kurbo());
                    let (w, h) = p.render_dimensions();
                    sizes.push((w as f64, h as f64));
                }
                None => {
                    to_display.push(Affine::IDENTITY);
                    sizes.push((0.0, 0.0));
                }
            }
        }
        let page_index = page_ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        Ok(Self { doc, page_index, page_ids, to_display, sizes })
    }

    fn deref<'o>(&'o self, obj: &'o Object) -> &'o Object {
        match obj {
            Object::Reference(id) => self.doc.get_object(*id).unwrap_or(obj),
            _ => obj,
        }
    }

    fn display_rect(&self, page: usize, r: [f64; 4]) -> Rect {
        let m = self.to_display[page];
        let a = m * Point::new(r[0], r[1]);
        let b = m * Point::new(r[2], r[3]);
        Rect::from_points(a, b)
    }

    /// Cible d'un dictionnaire d'action ou d'une annotation (`/A` ou `/Dest`).
    fn target_of(&self, dict: &Dictionary, current_page: Option<usize>) -> Option<LinkTarget> {
        if let Ok(action) = dict.get(b"A") {
            if let Object::Dictionary(a) = self.deref(action) {
                return self.action_target(a, current_page);
            }
        }
        dict.get(b"Dest").ok().and_then(|d| self.dest_target(d, 0))
    }

    fn action_target(&self, a: &Dictionary, current_page: Option<usize>) -> Option<LinkTarget> {
        let kind = a.get(b"S").ok().and_then(|s| self.deref(s).as_name().ok())?;
        match kind {
            b"URI" => {
                let uri = a.get(b"URI").ok().map(|u| self.deref(u))?;
                let uri = match uri {
                    Object::String(bytes, _) => decode_text_string(uri)
                        .ok()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned()),
                    _ => return None,
                };
                normalize_uri(uri.trim()).map(LinkTarget::Uri)
            }
            b"GoTo" => a.get(b"D").ok().and_then(|d| self.dest_target(d, 0)),
            b"Named" => {
                let name = a.get(b"N").ok().and_then(|n| self.deref(n).as_name().ok())?;
                let last = self.page_ids.len().checked_sub(1)?;
                let page = match name {
                    b"FirstPage" => 0,
                    b"LastPage" => last,
                    b"NextPage" => (current_page? + 1).min(last),
                    b"PrevPage" => current_page?.saturating_sub(1),
                    _ => return None,
                };
                Some(LinkTarget::Page { page, top: None })
            }
            // Launch, GoToR, JavaScript… : volontairement ignorés (sécurité).
            _ => None,
        }
    }

    /// Destination : tableau explicite, nom (`/Dests`) ou chaîne (arbre `/Names /Dests`).
    fn dest_target(&self, dest: &Object, depth: usize) -> Option<LinkTarget> {
        if depth > 4 {
            return None;
        }
        match self.deref(dest) {
            Object::Array(arr) => self.explicit_dest(arr),
            Object::Dictionary(d) => d.get(b"D").ok().and_then(|d| self.dest_target(d, depth + 1)),
            Object::Name(name) => {
                let found = self.catalog().and_then(|c| c.get(b"Dests").ok()).and_then(|dests| {
                    match self.deref(dests) {
                        Object::Dictionary(d) => d.get(name).ok(),
                        _ => None,
                    }
                });
                // Certains producteurs mettent aussi les noms dans l'arbre /Names.
                match found {
                    Some(o) => self.dest_target(o, depth + 1),
                    None => self.named_dest(name).and_then(|o| self.dest_target(o, depth + 1)),
                }
            }
            Object::String(name, _) => self.named_dest(name).and_then(|o| self.dest_target(o, depth + 1)),
            _ => None,
        }
    }

    fn catalog(&self) -> Option<&Dictionary> {
        self.doc.catalog().ok()
    }

    fn named_dest(&self, name: &[u8]) -> Option<&Object> {
        let names = self.catalog()?.get(b"Names").ok()?;
        let Object::Dictionary(names) = self.deref(names) else { return None };
        let root = names.get(b"Dests").ok()?;
        self.name_tree_lookup(root, name, 0)
    }

    fn name_tree_lookup<'o>(&'o self, node: &'o Object, key: &[u8], depth: usize) -> Option<&'o Object> {
        if depth > 32 {
            return None;
        }
        let Object::Dictionary(node) = self.deref(node) else { return None };
        if let Ok(names) = node.get(b"Names") {
            if let Object::Array(names) = self.deref(names) {
                for pair in names.chunks(2) {
                    if let [Object::String(k, _), v] = pair {
                        if k.as_slice() == key {
                            return Some(v);
                        }
                    }
                }
            }
        }
        if let Ok(kids) = node.get(b"Kids") {
            if let Object::Array(kids) = self.deref(kids) {
                for kid in kids {
                    // Les /Limits permettent d'éviter les branches inutiles, mais elles sont
                    // souvent fausses : on parcourt tout (les arbres sont petits).
                    if let Some(found) = self.name_tree_lookup(kid, key, depth + 1) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    /// `[page /XYZ gauche haut zoom]`, `[page /FitH haut]`, `[page /Fit]`…
    fn explicit_dest(&self, arr: &[Object]) -> Option<LinkTarget> {
        let page = match arr.first()? {
            Object::Reference(id) => *self.page_index.get(id)?,
            // Rare : numéro de page (normalement réservé aux liens vers un autre fichier).
            Object::Integer(n) => usize::try_from(*n).ok().filter(|n| *n < self.page_ids.len())?,
            _ => return None,
        };
        let num = |i: usize| -> Option<f64> {
            match arr.get(i).map(|o| self.deref(o))? {
                Object::Integer(n) => Some(*n as f64),
                Object::Real(r) => Some(*r as f64),
                _ => None,
            }
        };
        let kind = arr.get(1).and_then(|o| self.deref(o).as_name().ok()).unwrap_or(b"Fit");
        let user_top = match kind {
            b"XYZ" => num(3).map(|t| (num(2).unwrap_or(0.0), t)),
            b"FitH" | b"FitBH" => num(2).map(|t| (0.0, t)),
            b"FitR" => num(5).map(|t| (num(2).unwrap_or(0.0), t)),
            _ => None,
        };
        let top = user_top.and_then(|(x, y)| {
            let p = self.to_display[page] * Point::new(x, y);
            let h = self.sizes[page].1;
            (p.y.is_finite() && h > 0.0).then(|| p.y.clamp(0.0, h) as f32)
        });
        Some(LinkTarget::Page { page, top })
    }
}

/// N'accepte que les adresses sûres à ouvrir dans le navigateur ou la messagerie.
pub fn normalize_uri(uri: &str) -> Option<String> {
    let uri = uri.trim();
    let lower = uri.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        Some(uri.to_string())
    } else if lower.starts_with("www.") {
        Some(format!("https://{uri}"))
    } else {
        None
    }
}

/// Liens des annotations `/Link` de toutes les pages.
pub fn annotation_links(data: &[u8]) -> Result<Vec<PageLink>> {
    let doc = Document::load_mem(data)?;
    let ctx = Ctx::new(&doc, data)?;
    let mut out = Vec::new();
    for (index, page_id) in ctx.page_ids.iter().enumerate() {
        let Ok(annots) = doc.get_page_annotations(*page_id) else { continue };
        for annot in annots {
            if annot.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Link".as_slice()) {
                continue;
            }
            let Some(rect) = annot.get(b"Rect").ok().and_then(|r| rect_of(ctx.deref(r))) else { continue };
            let Some(target) = ctx.target_of(annot, Some(index)) else { continue };
            let r = ctx.display_rect(index, rect);
            if r.width() < 0.5 || r.height() < 0.5 {
                continue;
            }
            out.push(PageLink {
                page: index,
                rect: TextRect { x: r.x0 as f32, y: r.y0 as f32, width: r.width() as f32, height: r.height() as f32 },
                target,
                detected: false,
            });
        }
    }
    Ok(out)
}

fn rect_of(obj: &Object) -> Option<[f64; 4]> {
    let Object::Array(a) = obj else { return None };
    let n: Vec<f64> = a
        .iter()
        .filter_map(|o| match o {
            Object::Integer(i) => Some(*i as f64),
            Object::Real(r) => Some(*r as f64),
            _ => None,
        })
        .collect();
    (n.len() == 4).then(|| [n[0], n[1], n[2], n[3]])
}

static URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:https?://|www\.)[^\s<>{}\x22\x27]+|\b[a-z0-9][a-z0-9._%+-]*@[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b",
    )
    .expect("regex des adresses")
});

/// Adresses web et courriels écrits en clair dans le texte des pages.
pub fn text_links(index: &TextIndex) -> Vec<PageLink> {
    let mut out = Vec::new();
    for (page, text) in index.pages.iter().enumerate() {
        let s = text.text();
        if !s.contains("://") && !s.contains("www.") && !s.contains("WWW.") && !s.contains('@') {
            continue;
        }
        // Positions en octets → positions en caractères.
        let char_at: HashMap<usize, usize> = s.char_indices().enumerate().map(|(ci, (bi, _))| (bi, ci)).collect();
        for m in URL_RE.find_iter(&s) {
            let raw = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '»', '’']);
            // Parenthèse fermante qui fait partie de l'adresse (Wikipédia…) : on la garde.
            let raw = if m.as_str()[raw.len()..].starts_with(')') && raw.contains('(') && !raw.contains(')') {
                &m.as_str()[..raw.len() + 1]
            } else {
                raw
            };
            let uri = if raw.contains('@') && !raw.contains("://") {
                format!("mailto:{raw}")
            } else {
                match normalize_uri(raw) {
                    Some(u) => u,
                    None => continue,
                }
            };
            let (Some(&start), Some(end)) =
                (char_at.get(&m.start()), char_at.get(&(m.start() + raw.len())).copied().or(Some(text.chars.len())))
            else {
                continue;
            };
            for rect in text.rects_for(crate::matcher::CharRange { start, end }) {
                out.push(PageLink { page, rect, target: LinkTarget::Uri(uri.clone()), detected: true });
            }
        }
    }
    out
}

/// Fusionne les liens des annotations et ceux détectés dans le texte (une adresse déjà
/// couverte par une annotation n'est pas dupliquée).
pub fn merge_links(mut annotations: Vec<PageLink>, detected: Vec<PageLink>) -> Vec<PageLink> {
    let overlaps = |a: &TextRect, b: &TextRect| {
        let x = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
        let y = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
        x > 0.0 && y > 0.0 && x * y > 0.3 * (b.width * b.height).max(0.01)
    };
    let extra: Vec<PageLink> = detected
        .into_iter()
        .filter(|d| !annotations.iter().any(|a| a.page == d.page && overlaps(&a.rect, &d.rect)))
        .collect();
    annotations.extend(extra);
    annotations.sort_by_key(|l| l.page);
    annotations
}

/// Sommaire du document (signets), aplati dans l'ordre d'affichage.
pub fn outline(data: &[u8]) -> Result<Vec<OutlineItem>> {
    let doc = Document::load_mem(data)?;
    let ctx = Ctx::new(&doc, data)?;
    let mut out = Vec::new();
    let Some(root) = ctx.catalog().and_then(|c| c.get(b"Outlines").ok()) else { return Ok(out) };
    let Object::Dictionary(root) = ctx.deref(root) else { return Ok(out) };
    let mut seen = HashSet::new();
    if let Ok(Object::Reference(first)) = root.get(b"First") {
        walk_outline(&ctx, *first, 0, &mut seen, &mut out);
    }
    Ok(out)
}

fn walk_outline(ctx: &Ctx, first: ObjectId, level: usize, seen: &mut HashSet<ObjectId>, out: &mut Vec<OutlineItem>) {
    if level > 32 {
        return;
    }
    let mut next = Some(first);
    while let Some(id) = next {
        // Protection contre les boucles (PDF abîmés) et les sommaires démesurés.
        if !seen.insert(id) || out.len() > 20_000 {
            return;
        }
        let Ok(item) = ctx.doc.get_dictionary(id) else { return };
        let title = item
            .get(b"Title")
            .ok()
            .map(|t| ctx.deref(t))
            .and_then(|t| decode_text_string(t).ok())
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        out.push(OutlineItem { title, level, target: ctx.target_of(item, None) });
        if let Ok(Object::Reference(child)) = item.get(b"First") {
            walk_outline(ctx, *child, level + 1, seen, out);
        }
        next = match item.get(b"Next") {
            Ok(Object::Reference(n)) => Some(*n),
            _ => None,
        };
    }
}

/// Ouvre une adresse (`https://`, `mailto:`) avec le navigateur ou la messagerie par défaut.
/// Toute autre forme d'adresse est refusée (pas d'exécution de programme depuis un PDF).
pub fn open_url(url: &str) -> Result<()> {
    let Some(url) = normalize_uri(url) else {
        return Err(DawalError::System(format!("adresse non prise en charge : {url}")));
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| DawalError::System(e.to_string()))
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(&url).spawn().map(|_| ()).map_err(|e| DawalError::System(e.to_string()))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map(|_| ())
            .map_err(|e| DawalError::System(e.to_string()))
    }
}
