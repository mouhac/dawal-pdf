use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::engine::{EnginePreference, RenderBackend, RenderEngine, open_engine};
use crate::error::{DawalError, Result, io_err};
use crate::matcher::{Matcher, SearchOptions};
use crate::replace::{ReplaceReport, ReplaceTarget, SignatureInfo, document_signature_info, replace_text};
use crate::text::{SearchHit, TextIndex};

/// Taille d'une page en points PDF (1 pt = 1/72 de pouce), rotation déjà appliquée.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

/// Page rendue en image, encodée en PNG (directement affichable par Flutter `Image.memory`).
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// Document PDF ouvert en lecture.
///
/// Les octets du fichier sont gardés en mémoire (partagés via `Arc`), ce qui permet
/// de rendre n'importe quelle page à tout moment sans relire le disque.
pub struct PdfDocument {
    path: Option<PathBuf>,
    data: Arc<Vec<u8>>,
    engine: Box<dyn RenderEngine>,
    pref: EnginePreference,
    /// Texte extrait, calculé à la première recherche puis gardé en cache.
    text: Mutex<Option<Arc<TextIndex>>>,
    /// Modifications non enregistrées.
    modified: bool,
    /// PDF protégé (déchiffré en mémoire) ou protection à appliquer à l'enregistrement.
    security: Option<crate::security::Security>,
    /// Historique Annuler / Rétablir (états du document, voir [`Self::undo`]).
    history: History,
}

/// Un état du document dans l'historique.
struct Snapshot {
    data: Arc<Vec<u8>>,
    label: &'static str,
}

/// Historique Annuler / Rétablir. Chaque modification ajoute ses octets à la fin du
/// fichier (mise à jour incrémentale) : un état est simplement une version des octets,
/// partagée via `Arc`. On garde au plus [`History::MAX_STEPS`] états et
/// [`History::MAX_BYTES`] octets (les plus anciens sont oubliés).
#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Octets du dernier enregistrement (ou de l'ouverture).
    saved: Option<Arc<Vec<u8>>>,
    /// Protection modifiée depuis l'enregistrement (hors historique).
    settings_dirty: bool,
}

impl History {
    const MAX_STEPS: usize = 100;
    const MAX_BYTES: usize = 1 << 30;

    fn trim(&mut self) {
        while self.undo.len() > Self::MAX_STEPS
            || (self.undo.len() > 1 && self.undo.iter().map(|s| s.data.len()).sum::<usize>() > Self::MAX_BYTES)
        {
            self.undo.remove(0);
        }
    }
}

impl PdfDocument {
    /// Ouvre un PDF depuis le disque (moteur hayro, PDFium en secours).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, EnginePreference::Auto)
    }

    /// Ouvre un PDF depuis le disque avec un choix de moteur explicite.
    pub fn open_with(path: impl AsRef<Path>, pref: EnginePreference) -> Result<Self> {
        Self::open_with_password(path, None, pref)
    }

    /// Ouvre un PDF, protégé ou non. Sans mot de passe, un PDF qui en demande un renvoie
    /// [`DawalError::PasswordRequired`] ; un mot de passe faux, [`DawalError::WrongPassword`].
    /// `password` peut être le mot de passe d'ouverture ou celui des droits (qui donne
    /// tous les droits).
    pub fn open_with_password(path: impl AsRef<Path>, password: Option<&str>, pref: EnginePreference) -> Result<Self> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(io_err(path))?;
        let mut doc = Self::from_bytes_with_password(bytes, password, pref)?;
        doc.path = Some(path.to_path_buf());
        Ok(doc)
    }

    /// Ouvre un PDF déjà chargé en mémoire.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::from_bytes_with(bytes, EnginePreference::Auto)
    }

    /// Crée un nouveau PDF vierge en mémoire, prêt à être composé dans l'éditeur visuel
    /// avant son premier enregistrement.
    pub fn new_blank(
        format: crate::create::CreatePageFormat,
        landscape: bool,
        page_count: usize,
        pref: EnginePreference,
    ) -> Result<Self> {
        let bytes = crate::create::create_blank_pdf_bytes(&crate::create::CreateBlankOptions {
            page_count,
            format,
            landscape,
        })?;
        let mut doc = Self::from_bytes_with(bytes, pref)?;
        doc.modified = true;
        doc.history.saved = None;
        Ok(doc)
    }

    /// Change le moteur de rendu (hayro / PDFium) sur le document en mémoire sans perdre
    /// aucune modification non enregistrée.
    pub fn switch_engine(&mut self, pref: EnginePreference) -> Result<()> {
        let engine = open_engine(self.data.clone(), pref)?;
        self.engine = engine;
        self.pref = pref;
        Ok(())
    }

    pub fn from_bytes_with(bytes: Vec<u8>, pref: EnginePreference) -> Result<Self> {
        Self::from_bytes_with_password(bytes, None, pref)
    }

    pub fn from_bytes_with_password(bytes: Vec<u8>, password: Option<&str>, pref: EnginePreference) -> Result<Self> {
        // PDF chiffré : déchiffré en mémoire, la sécurité est réappliquée à l'enregistrement.
        let (bytes, security) = if crate::security::is_encrypted_file(&bytes) {
            let (plain, sec) = crate::security::unlock(&bytes, password.filter(|p| !p.is_empty()))?;
            (plain, Some(sec))
        } else {
            (bytes, None)
        };
        let data = Arc::new(bytes);
        let engine = open_engine(data.clone(), pref)?;
        let history = History { saved: Some(data.clone()), ..History::default() };
        Ok(Self { path: None, data, engine, pref, text: Mutex::new(None), modified: false, security, history })
    }

    /// Moteur réellement utilisé (utile pour l'afficher dans l'interface).
    pub fn backend(&self) -> RenderBackend {
        self.engine.backend()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub fn page_count(&self) -> usize {
        self.engine.page_sizes().len()
    }

    pub fn page_sizes(&self) -> &[PageSize] {
        self.engine.page_sizes()
    }

    pub fn page_size(&self, index: usize) -> Result<PageSize> {
        self.engine
            .page_sizes()
            .get(index)
            .copied()
            .ok_or(DawalError::PageOutOfRange { page: index + 1, count: self.page_count() })
    }

    /// Rend la page `index` (0-indexée) avec un facteur d'échelle.
    /// `scale = 1.0` → 72 DPI ; `scale = 2.0` → 144 DPI (bon compromis écran HiDPI).
    pub fn render_page(&self, index: usize, scale: f32) -> Result<RenderedPage> {
        self.render_page_with_width_limit(index, scale, u32::MAX)
    }

    /// Comme [`Self::render_page`] mais en garantissant une largeur maximale en pixels
    /// (utile pour les miniatures).
    pub fn render_thumbnail(&self, index: usize, max_width: u32) -> Result<RenderedPage> {
        let size = self.page_size(index)?;
        let scale = (max_width as f32 / size.width.max(1.0)).min(4.0);
        self.render_page_with_width_limit(index, scale, max_width)
    }

    fn render_page_with_width_limit(&self, index: usize, scale: f32, max_width: u32) -> Result<RenderedPage> {
        let size = self.page_size(index)?;
        // vello_cpu travaille sur des surfaces u16 : on borne l'échelle pour rester < 65535 px.
        let max_dim = size.width.max(size.height).max(1.0);
        let mut scale = scale.clamp(0.05, 16.0).min(16000.0 / max_dim);
        if size.width * scale > max_width as f32 {
            scale = max_width as f32 / size.width.max(1.0);
        }
        self.engine.render(index, scale)
    }
}

impl PdfDocument {
    /// Texte de toutes les pages avec positions (extrait une seule fois).
    pub fn text_index(&self) -> Result<Arc<TextIndex>> {
        let mut guard = self.text.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = guard.as_ref() {
            return Ok(index.clone());
        }
        let index = Arc::new(TextIndex::extract(self.data.clone())?);
        *guard = Some(index.clone());
        Ok(index)
    }

    /// Recherche dans tout le document (au plus `limit` résultats).
    pub fn search(&self, query: &str, options: &SearchOptions, limit: usize) -> Result<Vec<SearchHit>> {
        let matcher = Matcher::new(query, options)?;
        Ok(self.text_index()?.search(&matcher, limit))
    }

    /// Remplace du texte dans le document en mémoire. Rien n'est écrit sur le disque
    /// avant [`Self::save_as`].
    pub fn replace(
        &mut self,
        query: &str,
        replacement: &str,
        options: &SearchOptions,
        targets: Option<&[ReplaceTarget]>,
    ) -> Result<ReplaceReport> {
        self.check_modify()?;
        let (bytes, report) = replace_text(&self.data, query, replacement, options, targets)?;
        if report.replaced > 0 {
            self.commit(bytes, "Remplacer")?;
        }
        Ok(report)
    }

    /// Lignes de texte éditables d'une page (outil « Modifier le texte »).
    pub fn text_lines(&self, page: usize) -> Result<Vec<crate::edit::TextLine>> {
        crate::edit::text_lines(&self.data, page)
    }

    /// Réécrit une ligne de texte en place (outil « Modifier le texte »). `expected` est le
    /// texte de la ligne tel qu'il était affiché. Rien n'est écrit sur le disque avant
    /// [`Self::save_as`].
    pub fn replace_line(&mut self, page: usize, index: usize, expected: &str, new_text: &str) -> Result<ReplaceReport> {
        self.check_modify()?;
        let (bytes, report) = crate::edit::replace_line(&self.data, page, index, expected, new_text)?;
        if report.replaced > 0 {
            self.commit(bytes, "Modifier le texte")?;
        }
        Ok(report)
    }

    /// Paragraphes éditables d'une page (outil « Modifier le texte »).
    pub fn text_blocks(&self, page: usize) -> Result<Vec<crate::edit::TextBlock>> {
        crate::edit::text_blocks(&self.data, page)
    }

    /// Réécrit un paragraphe avec retour à la ligne automatique (outil « Modifier le
    /// texte »). `expected` est le texte du paragraphe tel qu'il était affiché.
    pub fn replace_block(&mut self, page: usize, index: usize, expected: &str, new_text: &str) -> Result<ReplaceReport> {
        self.replace_block_in_box(page, index, expected, new_text, None, 0.0)
    }

    /// Réécrit un paragraphe en utilisant une largeur de cadre personnalisée (`max_width_pt`)
    /// et/ou un décalage horizontal du bord gauche (`dx_pt`), en une seule étape d'annulation.
    pub fn replace_block_in_box(
        &mut self,
        page: usize,
        index: usize,
        expected: &str,
        new_text: &str,
        max_width_pt: Option<f32>,
        dx_pt: f32,
    ) -> Result<ReplaceReport> {
        self.check_modify()?;
        let (bytes, report) =
            crate::edit::replace_block_in_box(&self.data, page, index, expected, new_text, max_width_pt, dx_pt)?;
        if report.replaced > 0 {
            self.commit(bytes, "Modifier le texte")?;
        }
        Ok(report)
    }

    /// Supprime un paragraphe de texte existant ou ajouté.
    pub fn delete_block(&mut self, page: usize, index: usize, expected: &str) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::edit::delete_block(&self.data, page, index, expected)?;
        self.commit(bytes, "Supprimer le texte")
    }

    /// Déplace un paragraphe de texte (en conservant sa police et sa couleur d'origine).
    pub fn move_block(&mut self, page: usize, index: usize, expected: &str, dx_pt: f32, dy_pt: f32) -> Result<()> {
        self.check_modify()?;
        if dx_pt.is_finite() && dy_pt.is_finite() && dx_pt.abs() < 0.25 && dy_pt.abs() < 0.25 {
            return Ok(());
        }
        let bytes = crate::edit::move_block(&self.data, page, index, expected, dx_pt, dy_pt)?;
        if bytes.as_slice() == self.data.as_slice() {
            return Ok(());
        }
        self.commit(bytes, "Déplacer le texte")
    }

    /// Modifie le style (police, taille, gras, italique, souligné, barré, couleur…) d'un paragraphe existant.
    pub fn restyle_block(
        &mut self,
        page: usize,
        index: usize,
        expected: &str,
        spec: &crate::annotate::RichTextBox,
    ) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::edit::restyle_block(&self.data, page, index, expected, spec)?;
        if bytes.as_slice() == self.data.as_slice() {
            return Ok(());
        }
        self.commit(bytes, "Mettre en forme le texte")
    }

    /// Enregistre une modification dans l'historique puis l'applique.
    fn commit(&mut self, bytes: Vec<u8>, label: &'static str) -> Result<()> {
        let before = self.data.clone();
        self.reload(bytes)?;
        self.history.undo.push(Snapshot { data: before, label });
        self.history.redo.clear();
        self.history.trim();
        self.modified = true;
        Ok(())
    }

    /// Annule la dernière modification. Renvoie `false` s'il n'y a rien à annuler.
    pub fn undo(&mut self) -> Result<bool> {
        let Some(prev) = self.history.undo.pop() else { return Ok(false) };
        let current = Snapshot { data: self.data.clone(), label: prev.label };
        self.restore(prev.data.clone())?;
        self.history.redo.push(current);
        Ok(true)
    }

    /// Rétablit la dernière modification annulée.
    pub fn redo(&mut self) -> Result<bool> {
        let Some(next) = self.history.redo.pop() else { return Ok(false) };
        let current = Snapshot { data: self.data.clone(), label: next.label };
        self.restore(next.data.clone())?;
        self.history.undo.push(current);
        Ok(true)
    }

    /// Nom de l'action qu'« Annuler » défera (« Modifier le texte »…), s'il y en a une.
    pub fn undo_label(&self) -> Option<&'static str> {
        self.history.undo.last().map(|s| s.label)
    }

    /// Nom de l'action qu'« Rétablir » refera, s'il y en a une.
    pub fn redo_label(&self) -> Option<&'static str> {
        self.history.redo.last().map(|s| s.label)
    }

    fn restore(&mut self, data: Arc<Vec<u8>>) -> Result<()> {
        self.engine = open_engine(data.clone(), self.pref)?;
        self.data = data;
        *self.text.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.modified = self.path.is_none()
            || self.history.settings_dirty
            || !self.history.saved.as_ref().is_some_and(|s| Arc::ptr_eq(s, &self.data));
        Ok(())
    }

    fn reload(&mut self, bytes: Vec<u8>) -> Result<()> {
        let data = Arc::new(bytes);
        self.engine = open_engine(data.clone(), self.pref)?;
        self.data = data;
        *self.text.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }

    /// Zones cliquables de toutes les pages : annotations `/Link` du PDF, plus les adresses
    /// web et courriels écrits en clair dans le texte.
    pub fn links(&self) -> Result<Vec<crate::links::PageLink>> {
        let annotations = crate::links::annotation_links(&self.data).unwrap_or_default();
        let detected = match self.text_index() {
            Ok(index) => crate::links::text_links(&index),
            Err(_) => Vec::new(),
        };
        Ok(crate::links::merge_links(annotations, detected))
    }

    /// Sommaire (signets) du document, aplati avec le niveau de chaque entrée.
    pub fn outline(&self) -> Result<Vec<crate::links::OutlineItem>> {
        crate::links::outline(&self.data)
    }

    /// Images placées sur les pages (position, taille, compression).
    pub fn images(&self) -> Result<Vec<crate::images::PageImage>> {
        crate::images::list_images(&self.data)
    }

    /// Remplace une image (toutes ses apparitions) par un fichier JPEG/PNG/WebP/BMP.
    pub fn replace_image(&mut self, object: (u32, u16), new_image: &[u8]) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::images::replace_image(&self.data, object, new_image)?;
        self.commit(bytes, "Remplacer l'image")?;
        Ok(())
    }

    /// Déplace / redimensionne une image sur sa page (`target` = nouveau rectangle affiché)
    /// ou la supprime (`None`). `placement` et `name` viennent de [`Self::images`].
    pub fn transform_image(
        &mut self,
        page: usize,
        placement: usize,
        name: &str,
        target: Option<crate::text::TextRect>,
    ) -> Result<()> {
        self.check_modify()?;
        let label = if target.is_some() { "Déplacer l'image" } else { "Supprimer l'image" };
        let bytes = crate::images::transform_image(&self.data, page, placement, name, target)?;
        self.commit(bytes, label)
    }

    /// Duplique une image existante sur la page `page` à la position `target`.
    pub fn duplicate_image(
        &mut self,
        page: usize,
        placement: usize,
        name: &str,
        target: crate::text::TextRect,
    ) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::images::duplicate_image(&self.data, page, placement, name, target)?;
        self.commit(bytes, "Dupliquer l'image")
    }

    /// Ajoute une zone de texte mis en forme sur une page (gras, italique, souligné, police, couleur…).
    pub fn add_text_box(&mut self, spec: &crate::annotate::RichTextBox) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::add_text_box(&self.data, spec)?;
        self.commit(bytes, "Ajouter du texte")
    }

    /// Ajoute un surlignage, soulignement, barré, forme, coloriage ou signature vectorielle.
    pub fn add_shape(&mut self, spec: &crate::annotate::ShapeSpec) -> Result<()> {
        self.check_modify()?;
        let label = match spec.kind {
            crate::annotate::ShapeKind::Highlight => "Surligner",
            crate::annotate::ShapeKind::Underline => "Souligner",
            crate::annotate::ShapeKind::Strikethrough => "Barrer",
            crate::annotate::ShapeKind::Rectangle => "Ajouter un rectangle",
            crate::annotate::ShapeKind::Ellipse => "Ajouter une ellipse",
            crate::annotate::ShapeKind::Line => "Tracer une ligne",
            crate::annotate::ShapeKind::Arrow => "Ajouter une flèche",
            crate::annotate::ShapeKind::Freehand => "Dessiner",
        };
        let bytes = crate::annotate::add_shape(&self.data, spec)?;
        self.commit(bytes, label)
    }

    /// Insère un tableau mis en forme sur une page.
    pub fn add_table(&mut self, spec: &crate::annotate::TableSpec) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::add_table(&self.data, spec)?;
        self.commit(bytes, "Insérer un tableau")
    }

    /// Liste les annotations graphiques et tableaux ajoutés dans l'éditeur sur la page `page`.
    pub fn page_annotations(&self, page: usize) -> Result<Vec<crate::annotate::PageAnnotation>> {
        crate::annotate::page_annotations(&self.data, page)
    }

    /// Déplace l'annotation graphique ou tableau d'indice `index` de `(dx_pt, dy_pt)`.
    pub fn move_annotation(&mut self, page: usize, index: usize, dx_pt: f32, dy_pt: f32) -> Result<()> {
        self.check_modify()?;
        if dx_pt.is_finite() && dy_pt.is_finite() && dx_pt.abs() < 0.25 && dy_pt.abs() < 0.25 {
            return Ok(());
        }
        let bytes = crate::annotate::move_annotation(&self.data, page, index, dx_pt, dy_pt)?;
        self.commit(bytes, "Déplacer l'annotation")
    }

    /// Supprime l'annotation graphique ou tableau d'indice `index` sur la page `page`.
    pub fn delete_annotation(&mut self, page: usize, index: usize) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::delete_annotation(&self.data, page, index)?;
        self.commit(bytes, "Supprimer l'annotation")
    }

    /// Duplique l'annotation graphique ou tableau d'indice `index` sur la page `page`.
    pub fn duplicate_annotation(&mut self, page: usize, index: usize, dx_pt: f32, dy_pt: f32) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::duplicate_annotation(&self.data, page, index, dx_pt, dy_pt)?;
        self.commit(bytes, "Dupliquer l'annotation")
    }

    /// Lit la structure complète d'un tableau (`/DawalObj` de type `"table"`) pour le modifier en place.
    pub fn table_spec(&self, page: usize, index: usize) -> Result<crate::annotate::TableSpec> {
        crate::annotate::get_table_spec(&self.data, page, index)
    }

    /// Remplace en place un tableau existant (`index`) sans créer de doublon.
    pub fn replace_table(&mut self, page: usize, index: usize, spec: &crate::annotate::TableSpec) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::replace_table(&self.data, page, index, spec)?;
        self.commit(bytes, "Modifier le tableau")
    }

    /// Lit la configuration d'en-tête et pied de page du document si elle a été définie par Dawal.
    pub fn header_footer(&self) -> Result<Option<crate::annotate::HeaderFooterSpec>> {
        crate::annotate::get_header_footer(&self.data)
    }

    /// Applique ou met à jour l'en-tête et le pied de page sur le document.
    pub fn set_header_footer(&mut self, spec: &crate::annotate::HeaderFooterSpec) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::set_header_footer(&self.data, spec)?;
        if bytes.as_slice() == self.data.as_slice() {
            return Ok(());
        }
        self.commit(bytes, "En-tête et pied de page")
    }

    /// Supprime l'en-tête et le pied de page définis par Dawal sur toutes les pages.
    pub fn remove_header_footer(&mut self) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::remove_header_footer(&self.data)?;
        if bytes.as_slice() == self.data.as_slice() {
            return Ok(());
        }
        self.commit(bytes, "Supprimer l'en-tête / pied de page")
    }

    /// Insère une image ou signature image sur une page.
    pub fn add_image(&mut self, page: usize, rect: crate::text::TextRect, image_bytes: &[u8]) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::add_image_on_page(&self.data, page, rect, image_bytes)?;
        self.commit(bytes, "Insérer une image")
    }

    /// Insère une page vierge après `after_page` (ou à la fin si `None`).
    pub fn insert_blank_page(
        &mut self,
        after_page: Option<usize>,
        format: crate::create::CreatePageFormat,
        landscape: bool,
    ) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::insert_blank_page(&self.data, after_page, format, landscape)?;
        self.commit(bytes, "Ajouter une page")
    }

    /// Supprime une page du document (refusé s'il ne reste qu'une seule page).
    pub fn delete_page(&mut self, page: usize) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::delete_page_at(&self.data, page)?;
        self.commit(bytes, "Supprimer la page")
    }

    /// Pivote la page `page` de `delta_degrees` degrés (90, -90, 180…).
    pub fn rotate_page(&mut self, page: usize, delta_degrees: i32) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::rotate_page_at(&self.data, page, delta_degrees)?;
        self.commit(bytes, "Pivoter la page")
    }

    /// Insère une page créée à partir d'une image.
    pub fn append_image_page(
        &mut self,
        image_bytes: &[u8],
        after_page: Option<usize>,
        format: crate::create::CreatePageFormat,
        orientation: crate::create::CreateOrientation,
        margin_pt: f32,
    ) -> Result<()> {
        self.check_modify()?;
        let bytes = crate::annotate::append_image_page(&self.data, image_bytes, after_page, format, orientation, margin_pt)?;
        self.commit(bytes, "Ajouter une page image")
    }

    /// Pages sans texte exploitable (scans) : candidates à l'OCR.
    pub fn pages_without_text(&self) -> Result<Vec<usize>> {
        let index = self.text_index()?;
        Ok(index
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.chars.iter().all(|c| c.ch.is_whitespace()))
            .map(|(i, _)| i)
            .collect())
    }

    /// Reconnaît le texte (OCR) et ajoute une couche de texte invisible, recherchable et
    /// sélectionnable, sur les pages `pages` (à partir de 0) ou, par défaut, sur toutes
    /// les pages sans texte. Le document en mémoire est modifié (mise à jour incrémentale) ;
    /// rien n'est écrit sur le disque avant [`Self::save_as`].
    ///
    /// `progress(faites, total)` permet d'afficher l'avancement (une page prend quelques
    /// secondes).
    #[cfg(feature = "ocr")]
    pub fn ocr_pages(
        &mut self,
        pages: Option<&[usize]>,
        progress: Option<&mut dyn FnMut(usize, usize)>,
    ) -> Result<crate::ocr::OcrReport> {
        self.ocr_pages_with(pages, crate::ocr::OcrMode::Searchable, progress)
    }

    /// Comme [`Self::ocr_pages`], avec le choix du mode : [`crate::ocr::OcrMode::Editable`]
    /// réécrit le texte des scans en vrai texte modifiable (« Rendre le texte modifiable »).
    #[cfg(feature = "ocr")]
    pub fn ocr_pages_with(
        &mut self,
        pages: Option<&[usize]>,
        mode: crate::ocr::OcrMode,
        progress: Option<&mut dyn FnMut(usize, usize)>,
    ) -> Result<crate::ocr::OcrReport> {
        self.check_modify()?;
        let targets = match pages {
            Some(p) => p.to_vec(),
            None => self.pages_without_text()?,
        };
        let mut noop = |_: usize, _: usize| {};
        let progress: &mut dyn FnMut(usize, usize) = match progress {
            Some(p) => p,
            None => &mut noop,
        };
        let (bytes, report) = crate::ocr::ocr_document_with(&self.data, &targets, mode, progress)?;
        if report.words > 0 {
            self.commit(bytes, "Reconnaître le texte")?;
        }
        Ok(report)
    }

    pub fn is_modified(&self) -> bool {
        self.modified
    }

    /// Sécurité du document : chiffrement, mot de passe d'ouverture, droits.
    pub fn security(&self) -> crate::security::SecurityInfo {
        self.security.as_ref().map_or_else(crate::security::SecurityInfo::none, |s| s.info())
    }

    /// Les droits du propriétaire permettent-ils de modifier le document ?
    pub fn can_modify(&self) -> bool {
        self.security.as_ref().is_none_or(|s| s.can_modify())
    }

    fn check_modify(&self) -> Result<()> {
        if self.can_modify() { Ok(()) } else { Err(DawalError::PermissionDenied("modifier ce document".into())) }
    }

    /// Donne le mot de passe des droits d'un document déjà ouvert : lève les restrictions
    /// pour cette session (impression, copie, modification, retrait de la protection).
    pub fn unlock_permissions(&mut self, password: &str) -> Result<()> {
        let Some(sec) = &self.security else { return Ok(()) };
        if sec.owner {
            return Ok(());
        }
        // Le document en mémoire est en clair : on vérifie sur sa version chiffrée.
        let encrypted = crate::security::encrypt(&self.data, sec)?;
        let (_, unlocked) = crate::security::unlock(&encrypted, Some(password))?;
        if !unlocked.owner {
            return Err(DawalError::WrongPassword);
        }
        self.security = Some(unlocked);
        Ok(())
    }

    /// Protège le document (AES-256) : appliqué à l'enregistrement. Remplace une protection
    /// existante, ce qui exige les droits du propriétaire.
    pub fn protect(&mut self, options: &crate::security::ProtectOptions) -> Result<()> {
        if self.security.as_ref().is_some_and(|s| !s.owner) {
            return Err(DawalError::PermissionDenied("changer la protection".into()));
        }
        self.security = Some(crate::security::new_security(options)?);
        self.modified = true;
        self.history.settings_dirty = true;
        Ok(())
    }

    /// Retire la protection (le fichier enregistré ne sera plus chiffré).
    pub fn remove_protection(&mut self) -> Result<()> {
        match &self.security {
            None => Ok(()),
            Some(s) if !s.owner && !s.info().stored_permissions.is_unrestricted() => {
                Err(DawalError::PermissionDenied("retirer la protection".into()))
            }
            Some(_) => {
                self.security = None;
                self.modified = true;
                self.history.settings_dirty = true;
                Ok(())
            }
        }
    }

    /// Octets à écrire sur le disque : rechiffrés si le document est protégé.
    pub fn output_bytes(&self) -> Result<Vec<u8>> {
        match &self.security {
            Some(sec) => crate::security::encrypt(&self.data, sec),
            None => Ok(self.data.to_vec()),
        }
    }

    /// Signatures numériques du document.
    pub fn signature_info(&self) -> SignatureInfo {
        document_signature_info(&self.data)
    }

    /// Enregistre le document (écriture atomique : fichier temporaire puis renommage).
    pub fn save_as(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let tmp = path.with_extension("pdf.dawal-tmp");
        let bytes = self.output_bytes()?;
        std::fs::write(&tmp, &bytes).map_err(io_err(&tmp))?;
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(io_err(path)(e));
        }
        self.path = Some(path.to_path_buf());
        self.modified = false;
        self.history.saved = Some(self.data.clone());
        self.history.settings_dirty = false;
        Ok(())
    }
}

impl std::fmt::Debug for PdfDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfDocument")
            .field("path", &self.path)
            .field("pages", &self.page_count())
            .field("backend", &self.backend())
            .finish()
    }
}
