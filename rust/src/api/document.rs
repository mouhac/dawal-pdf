//! API « lecteur » exposée à Flutter.

use dawal_core::{EnginePreference, LinkTarget, PdfDocument, RenderBackend, ReplaceTarget, SearchOptions};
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

/// Options de recherche (voir `dawal_core::SearchOptions`).
#[derive(Debug, Clone, Copy, Default)]
pub struct SearchOptionsDto {
    /// Respecter majuscules / minuscules.
    pub case_sensitive: bool,
    /// Mots entiers uniquement.
    pub whole_word: bool,
    /// Distinguer les accents (par défaut « ecole » trouve « école »).
    pub match_accents: bool,
    /// Expression régulière.
    pub regex: bool,
    /// Au remplacement, reprendre la casse de chaque occurrence (« CISSE » → « DIOP »).
    pub preserve_case: bool,
}

impl From<SearchOptionsDto> for SearchOptions {
    fn from(o: SearchOptionsDto) -> Self {
        SearchOptions {
            case_sensitive: o.case_sensitive,
            whole_word: o.whole_word,
            match_accents: o.match_accents,
            regex: o.regex,
            preserve_case: o.preserve_case,
        }
    }
}

/// Rectangle en points PDF, origine en haut à gauche de la page affichée.
/// Multiplier par le zoom pour le superposer à l'image rendue.
#[derive(Debug, Clone, Copy)]
pub struct TextRectDto {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Une occurrence trouvée.
#[derive(Debug, Clone)]
pub struct SearchHitDto {
    /// Page (0-indexée).
    pub page: u32,
    /// Rang de l'occurrence sur sa page (sert au « Remplacer » un par un).
    pub nth_on_page: u32,
    pub rects: Vec<TextRectDto>,
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Bilan d'un remplacement.
#[derive(Debug, Clone)]
pub struct ReplaceReportDto {
    pub replaced: u32,
    /// Dont écrites avec la police d'origine installée sur l'ordinateur (glyphes absents du
    /// sous-ensemble intégré au PDF).
    pub system_font: u32,
    /// Dont écrites avec une police compatible livrée avec Dawal (Carlito pour Calibri…).
    pub compatible_font: u32,
    /// Dont écrites avec une police standard de substitution (police d'origine introuvable).
    pub substituted: u32,
    pub pages: Vec<u32>,
}

/// Ligne de texte éditable (outil « Modifier le texte »).
#[derive(Debug, Clone)]
pub struct TextLineDto {
    pub page: u32,
    /// Numéro de la ligne dans la page : à renvoyer à `replace_line`.
    pub index: u32,
    pub text: String,
    /// Rectangle de la ligne, en points PDF, origine en haut à gauche.
    pub rect: TextRectDto,
    /// Taille du texte en points.
    pub font_size: f64,
    /// Police d'origine (« Calibri-Bold »).
    pub font_name: String,
    pub bold: bool,
    pub italic: bool,
    /// 0 sans empattement, 1 avec empattement, 2 chasse fixe.
    pub family: u8,
    /// Couleur du texte, 0xRRGGBB.
    pub color: u32,
    /// Angle de la ligne de base, en degrés.
    pub angle: f64,
}

/// Fragment de texte avec son propre style à l'intérieur d'un bloc de texte riche.
#[derive(Debug, Clone)]
pub struct RichTextSpanDto {
    pub text: String,
    pub font_family: String,
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub color: u32,
    pub background_color: Option<u32>,
    pub char_spacing: f64,
}

fn span_to_core(s: RichTextSpanDto) -> dawal_core::TextSpanRun {
    dawal_core::TextSpanRun {
        text: s.text,
        font_family: s.font_family,
        font_size: s.font_size as f32,
        bold: s.bold,
        italic: s.italic,
        underline: s.underline,
        strikethrough: s.strikethrough,
        color: s.color,
        background_color: s.background_color,
        char_spacing: s.char_spacing as f32,
    }
}

fn span_from_core(s: dawal_core::TextSpanRun) -> RichTextSpanDto {
    RichTextSpanDto {
        text: s.text,
        font_family: s.font_family,
        font_size: s.font_size as f64,
        bold: s.bold,
        italic: s.italic,
        underline: s.underline,
        strikethrough: s.strikethrough,
        color: s.color,
        background_color: s.background_color,
        char_spacing: s.char_spacing as f64,
    }
}

/// Paragraphe éditable (outil « Modifier le texte ») : une ou plusieurs lignes.
#[derive(Debug, Clone)]
pub struct TextBlockDto {
    pub page: u32,
    /// Numéro du paragraphe dans la page : à renvoyer à `replace_block`.
    pub index: u32,
    /// Texte, lignes jointes par des espaces.
    pub text: String,
    /// Cadre du paragraphe, en points PDF, origine en haut à gauche.
    pub rect: TextRectDto,
    pub line_count: u32,
    /// Interligne en points.
    pub leading: f64,
    pub font_size: f64,
    pub font_name: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub family: u8,
    pub color: u32,
    pub background_color: Option<u32>,
    pub align: TextAlignDto,
    pub line_spacing: f64,
    pub char_spacing: f64,
    pub is_dawal_box: bool,
    pub angle: f64,
    pub spans: Vec<RichTextSpanDto>,
}

/// Annotation graphique ou tableau ajouté dans l'éditeur (sélectionnable, déplaçable, supprimable).
#[derive(Debug, Clone)]
pub struct PageAnnotationDto {
    pub page: u32,
    pub index: u32,
    pub kind: String,
    pub rect: TextRectDto,
}

/// État des signatures numériques.
#[derive(Debug, Clone, Copy)]
pub struct SignatureInfoDto {
    pub signed: bool,
    pub signatures: u32,
}

/// Image placée sur une page.
#[derive(Debug, Clone)]
pub struct PageImageDto {
    pub page: u32,
    pub name: String,
    /// Numéro d'objet PDF : sert à remplacer l'image.
    pub object_id: u32,
    pub object_gen: u16,
    /// Rectangle affiché, en points PDF, origine en haut à gauche (comme les résultats de recherche).
    pub rect: TextRectDto,
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// Compression : DCTDecode = JPEG, FlateDecode = sans perte…
    pub filter: String,
    /// Part de la page couverte (≈ 1 pour une page scannée).
    pub coverage: f64,
    /// Apparition de l'image dans le flux de la page : à renvoyer à `transform_image`.
    pub placement: u32,
}

/// Bilan d'une reconnaissance de texte (OCR).
#[derive(Debug, Clone)]
pub struct OcrReportDto {
    /// Pages traitées (0-indexées).
    pub pages_done: Vec<u32>,
    /// Mots ajoutés à la couche de texte invisible.
    pub words: u32,
    /// Confiance moyenne du modèle (0 à 1).
    pub mean_confidence: f64,
    /// Durée totale en millisecondes.
    pub millis: u64,
}

/// Modèles OCR : présents ou non, où, et combien à télécharger.
#[derive(Debug, Clone)]
pub struct OcrModelsInfoDto {
    pub available: bool,
    pub dir: String,
    /// Taille des modèles de base en octets (~31 Mo : détection + latin accentué).
    pub total_bytes: u64,
    /// Modèle arabe installé.
    pub arabic_available: bool,
    /// Taille du modèle arabe en octets (~8 Mo).
    pub arabic_bytes: u64,
}

/// Droits d'un document protégé (vrai = autorisé).
#[derive(Debug, Clone, Copy)]
pub struct PdfPermissionsDto {
    pub print: bool,
    pub print_high_quality: bool,
    pub modify: bool,
    pub copy: bool,
    pub annotate: bool,
    pub fill_forms: bool,
    pub assemble: bool,
}

impl From<dawal_core::PdfPermissions> for PdfPermissionsDto {
    fn from(p: dawal_core::PdfPermissions) -> Self {
        Self {
            print: p.print,
            print_high_quality: p.print_high_quality,
            modify: p.modify,
            copy: p.copy,
            annotate: p.annotate,
            fill_forms: p.fill_forms,
            assemble: p.assemble,
        }
    }
}

impl From<PdfPermissionsDto> for dawal_core::PdfPermissions {
    fn from(p: PdfPermissionsDto) -> Self {
        Self {
            print: p.print,
            print_high_quality: p.print_high_quality,
            modify: p.modify,
            copy: p.copy,
            annotate: p.annotate,
            fill_forms: p.fill_forms,
            assemble: p.assemble,
        }
    }
}

/// Sécurité d'un document (outil « Protéger »).
#[derive(Debug, Clone)]
pub struct SecurityInfoDto {
    pub encrypted: bool,
    pub open_password: bool,
    /// « AES 256 bits »…
    pub method: String,
    /// Droits effectifs de la personne qui a ouvert le document.
    pub permissions: PdfPermissionsDto,
    /// Droits enregistrés dans le fichier.
    pub stored_permissions: PdfPermissionsDto,
    /// Droits du propriétaire (mot de passe des droits donné ou protection posée ici).
    pub owner: bool,
}

/// Réglages de « Protéger » : mot de passe d'ouverture, mot de passe des droits, droits.
#[derive(Debug, Clone)]
pub struct ProtectOptionsDto {
    pub open_password: Option<String>,
    pub owner_password: Option<String>,
    pub permissions: PdfPermissionsDto,
}

/// `true` si le fichier demande un mot de passe pour s'ouvrir.
pub fn pdf_needs_password(path: String) -> anyhow::Result<bool> {
    let data = std::fs::read(&path)?;
    Ok(dawal_core::pdf_needs_password(&data))
}

/// Zone cliquable d'une page. Soit `uri` est rempli (adresse web ou courriel), soit
/// `dest_page` (renvoi vers une page du document).
#[derive(Debug, Clone)]
pub struct PageLinkDto {
    pub page: u32,
    /// Points PDF, origine en haut à gauche (comme les résultats de recherche).
    pub rect: TextRectDto,
    pub uri: Option<String>,
    pub dest_page: Option<u32>,
    /// Hauteur (points, depuis le haut de la page) à amener en haut de la vue.
    pub dest_top: Option<f64>,
    /// Adresse détectée dans le texte (pas un lien posé par l'auteur du PDF).
    pub detected: bool,
}

/// Entrée du sommaire (signet).
#[derive(Debug, Clone)]
pub struct OutlineItemDto {
    pub title: String,
    /// 0 = premier niveau.
    pub level: u32,
    pub uri: Option<String>,
    pub dest_page: Option<u32>,
    pub dest_top: Option<f64>,
}

fn split_target(t: Option<&LinkTarget>) -> (Option<String>, Option<u32>, Option<f64>) {
    match t {
        Some(LinkTarget::Uri(u)) => (Some(u.clone()), None, None),
        Some(LinkTarget::Page { page, top }) => (None, Some(*page as u32), top.map(|t| t as f64)),
        None => (None, None, None),
    }
}

/// Ouvre une adresse `https://…` ou `mailto:…` dans le navigateur / la messagerie par
/// défaut. Les autres adresses (fichiers, programmes) sont refusées.
pub fn open_link(url: String) -> anyhow::Result<()> {
    Ok(dawal_core::open_url(&url)?)
}

/// `true` si les modèles OCR sont présents : la reconnaissance de texte marche hors ligne.
#[frb(sync)]
pub fn ocr_available() -> bool {
    dawal_core::ocr_models_available()
}

#[frb(sync)]
pub fn ocr_models_info() -> OcrModelsInfoDto {
    OcrModelsInfoDto {
        available: dawal_core::ocr_models_available(),
        dir: dawal_core::models_dir().display().to_string(),
        total_bytes: dawal_core::ocr_pack_size(dawal_core::OcrPack::Base),
        arabic_available: dawal_core::ocr_arabic_available(),
        arabic_bytes: dawal_core::ocr_pack_size(dawal_core::OcrPack::Arabic),
    }
}

/// Télécharge le modèle arabe (~8 Mo) en plus des modèles de base.
pub fn download_ocr_arabic() -> anyhow::Result<String> {
    let packs = [dawal_core::OcrPack::Base, dawal_core::OcrPack::Arabic];
    let dir = dawal_core::download_ocr_packs(None, &packs, &mut |_, _, _| {})?;
    Ok(dir.display().to_string())
}

/// Télécharge les modèles OCR de base manquants (~31 Mo, HTTPS). Renvoie le dossier des modèles.
/// À n'appeler que sur action explicite de l'utilisateur (connexion parfois instable).
pub fn download_ocr_models() -> anyhow::Result<String> {
    let dir = dawal_core::download_ocr_models(None, &mut |_, _, _| {})?;
    Ok(dir.display().to_string())
}

/// `true` si pdfium.dll a été trouvé (sinon seul hayro est utilisable).
#[frb(sync)]
pub fn pdfium_available() -> bool {
    dawal_core::pdfium_available()
}

/// Liste des familles de polices utilisables dans l'éditeur (polices intégrées + système).
#[frb(sync)]
pub fn available_fonts() -> Vec<String> {
    dawal_core::available_font_families()
}

/// Alignement horizontal d'une zone de texte riche.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignDto {
    Left,
    Center,
    Right,
    Justify,
}

impl From<TextAlignDto> for dawal_core::TextAlign {
    fn from(a: TextAlignDto) -> Self {
        match a {
            TextAlignDto::Left => Self::Left,
            TextAlignDto::Center => Self::Center,
            TextAlignDto::Right => Self::Right,
            TextAlignDto::Justify => Self::Justify,
        }
    }
}

impl From<dawal_core::TextAlign> for TextAlignDto {
    fn from(a: dawal_core::TextAlign) -> Self {
        match a {
            dawal_core::TextAlign::Left => Self::Left,
            dawal_core::TextAlign::Center => Self::Center,
            dawal_core::TextAlign::Right => Self::Right,
            dawal_core::TextAlign::Justify => Self::Justify,
        }
    }
}

/// Zone de texte mise en forme à ajouter sur une page.
#[derive(Debug, Clone)]
pub struct RichTextBoxDto {
    pub page: u32,
    pub rect: TextRectDto,
    pub text: String,
    pub font_family: String,
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub color: u32,
    pub background_color: Option<u32>,
    pub align: TextAlignDto,
    pub line_spacing: f64,
    pub char_spacing: f64,
    pub spans: Vec<RichTextSpanDto>,
}

/// Type de forme, annotation ou tracé à main levée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKindDto {
    Highlight,
    Underline,
    Strikethrough,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Freehand,
}

impl From<ShapeKindDto> for dawal_core::ShapeKind {
    fn from(k: ShapeKindDto) -> Self {
        match k {
            ShapeKindDto::Highlight => Self::Highlight,
            ShapeKindDto::Underline => Self::Underline,
            ShapeKindDto::Strikethrough => Self::Strikethrough,
            ShapeKindDto::Rectangle => Self::Rectangle,
            ShapeKindDto::Ellipse => Self::Ellipse,
            ShapeKindDto::Line => Self::Line,
            ShapeKindDto::Arrow => Self::Arrow,
            ShapeKindDto::Freehand => Self::Freehand,
        }
    }
}

/// Point en coordonnées PDF affichées (origine en haut à gauche).
#[derive(Debug, Clone, Copy)]
pub struct StrokePointDto {
    pub x: f64,
    pub y: f64,
}

/// Un tracé continu (suite de points) pour le pinceau ou la signature manuscrite.
#[derive(Debug, Clone)]
pub struct ShapeStrokeDto {
    pub points: Vec<StrokePointDto>,
}

/// Forme, surlignage, soulignement, coloriage ou signature vectorielle.
#[derive(Debug, Clone)]
pub struct ShapeSpecDto {
    pub page: u32,
    pub kind: ShapeKindDto,
    pub rect: TextRectDto,
    pub strokes: Vec<ShapeStrokeDto>,
    pub stroke_color: Option<u32>,
    pub fill_color: Option<u32>,
    pub stroke_width: f64,
    pub opacity: f64,
}

/// Tableau complet à insérer ou modifier sur une page.
#[derive(Debug, Clone)]
pub struct TableSpecDto {
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub rows: Vec<Vec<String>>,
    pub col_weights: Vec<f64>,
    pub header_row: bool,
    pub header_bg: u32,
    pub header_text_color: u32,
    pub cell_bg: Option<u32>,
    pub zebra_bg: Option<u32>,
    pub border_color: u32,
    pub border_width: f64,
    pub font_family: String,
    pub font_size: f64,
    pub text_color: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub cell_padding: f64,
}

/// En-tête et pied de page normalisés (avec variables `{page}`, `{total}`, `{date}`).
#[derive(Debug, Clone)]
pub struct HeaderFooterSpecDto {
    pub header_left: String,
    pub header_center: String,
    pub header_right: String,
    pub footer_left: String,
    pub footer_center: String,
    pub footer_right: String,
    pub font_family: String,
    pub font_size: f64,
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    pub margin_top_pt: f64,
    pub margin_bottom_pt: f64,
    pub margin_x_pt: f64,
    pub header_rule: bool,
    pub footer_rule: bool,
    pub skip_first_page: bool,
    pub start_page_number: u32,
    pub date_text: String,
}

fn table_spec_to_core(spec: TableSpecDto) -> dawal_core::TableSpec {
    dawal_core::TableSpec {
        page: spec.page as usize,
        x: spec.x as f32,
        y: spec.y as f32,
        width: spec.width as f32,
        rows: spec.rows,
        col_weights: spec.col_weights.into_iter().map(|w| w as f32).collect(),
        header_row: spec.header_row,
        header_bg: spec.header_bg,
        header_text_color: spec.header_text_color,
        cell_bg: spec.cell_bg,
        zebra_bg: spec.zebra_bg,
        border_color: spec.border_color,
        border_width: spec.border_width as f32,
        font_family: spec.font_family,
        font_size: spec.font_size as f32,
        text_color: spec.text_color,
        bold: spec.bold,
        italic: spec.italic,
        underline: spec.underline,
        cell_padding: spec.cell_padding as f32,
    }
}

fn table_spec_from_core(s: dawal_core::TableSpec) -> TableSpecDto {
    TableSpecDto {
        page: s.page as u32,
        x: s.x as f64,
        y: s.y as f64,
        width: s.width as f64,
        rows: s.rows,
        col_weights: s.col_weights.into_iter().map(|w| w as f64).collect(),
        header_row: s.header_row,
        header_bg: s.header_bg,
        header_text_color: s.header_text_color,
        cell_bg: s.cell_bg,
        zebra_bg: s.zebra_bg,
        border_color: s.border_color,
        border_width: s.border_width as f64,
        font_family: s.font_family,
        font_size: s.font_size as f64,
        text_color: s.text_color,
        bold: s.bold,
        italic: s.italic,
        underline: s.underline,
        cell_padding: s.cell_padding as f64,
    }
}

fn hf_to_core(spec: HeaderFooterSpecDto) -> dawal_core::HeaderFooterSpec {
    dawal_core::HeaderFooterSpec {
        header_left: spec.header_left,
        header_center: spec.header_center,
        header_right: spec.header_right,
        footer_left: spec.footer_left,
        footer_center: spec.footer_center,
        footer_right: spec.footer_right,
        font_family: spec.font_family,
        font_size: spec.font_size as f32,
        color: spec.color,
        bold: spec.bold,
        italic: spec.italic,
        margin_top_pt: spec.margin_top_pt as f32,
        margin_bottom_pt: spec.margin_bottom_pt as f32,
        margin_x_pt: spec.margin_x_pt as f32,
        header_rule: spec.header_rule,
        footer_rule: spec.footer_rule,
        skip_first_page: spec.skip_first_page,
        start_page_number: spec.start_page_number,
        date_text: spec.date_text,
    }
}

fn hf_from_core(s: dawal_core::HeaderFooterSpec) -> HeaderFooterSpecDto {
    HeaderFooterSpecDto {
        header_left: s.header_left,
        header_center: s.header_center,
        header_right: s.header_right,
        footer_left: s.footer_left,
        footer_center: s.footer_center,
        footer_right: s.footer_right,
        font_family: s.font_family,
        font_size: s.font_size as f64,
        color: s.color,
        bold: s.bold,
        italic: s.italic,
        margin_top_pt: s.margin_top_pt as f64,
        margin_bottom_pt: s.margin_bottom_pt as f64,
        margin_x_pt: s.margin_x_pt as f64,
        header_rule: s.header_rule,
        footer_rule: s.footer_rule,
        skip_first_page: s.skip_first_page,
        start_page_number: s.start_page_number,
        date_text: s.date_text,
    }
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

    /// Ouvre un PDF protégé avec son mot de passe (d'ouverture ou des droits).
    pub fn open_with_password(path: String, password: String, engine: EngineChoice) -> anyhow::Result<DawalDocument> {
        Ok(Self { inner: PdfDocument::open_with_password(&path, Some(&password), engine.into())? })
    }

    /// Crée un nouveau PDF vierge en mémoire pour l'éditeur visuel (« Créer un PDF »).
    pub fn new_blank(
        format: crate::api::tools::CreatePageFormatDto,
        landscape: bool,
        page_count: u32,
        engine: EngineChoice,
    ) -> anyhow::Result<DawalDocument> {
        Ok(Self { inner: PdfDocument::new_blank(format.into(), landscape, page_count as usize, engine.into())? })
    }

    /// Change le moteur de rendu (hayro / PDFium) sur le document en mémoire sans perdre les modifications.
    pub fn switch_engine(&mut self, engine: EngineChoice) -> anyhow::Result<()> {
        Ok(self.inner.switch_engine(engine.into())?)
    }

    /// Sécurité du document : chiffrement, mot de passe d'ouverture, droits.
    #[frb(sync)]
    pub fn security(&self) -> SecurityInfoDto {
        let s = self.inner.security();
        SecurityInfoDto {
            encrypted: s.encrypted,
            open_password: s.open_password,
            method: s.method,
            permissions: s.permissions.into(),
            stored_permissions: s.stored_permissions.into(),
            owner: s.owner,
        }
    }

    /// Les droits permettent-ils de modifier le document ?
    #[frb(sync, getter)]
    pub fn can_modify(&self) -> bool {
        self.inner.can_modify()
    }

    /// Protège le document (AES-256), appliqué à l'enregistrement.
    #[frb(sync)]
    pub fn protect(&mut self, options: ProtectOptionsDto) -> anyhow::Result<()> {
        Ok(self.inner.protect(&dawal_core::ProtectOptions {
            open_password: options.open_password.filter(|p| !p.is_empty()),
            owner_password: options.owner_password.filter(|p| !p.is_empty()),
            permissions: Some(options.permissions.into()),
        })?)
    }

    /// Retire la protection (le fichier enregistré ne sera plus chiffré).
    #[frb(sync)]
    pub fn remove_protection(&mut self) -> anyhow::Result<()> {
        Ok(self.inner.remove_protection()?)
    }

    /// Donne le mot de passe des droits : lève les restrictions pour cette session.
    pub fn unlock_permissions(&mut self, password: String) -> anyhow::Result<()> {
        Ok(self.inner.unlock_permissions(&password)?)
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

    /// Recherche dans tout le document (le texte est extrait une fois puis mis en cache).
    pub fn search(&self, query: String, options: SearchOptionsDto, limit: u32) -> anyhow::Result<Vec<SearchHitDto>> {
        let hits = self.inner.search(&query, &options.into(), limit as usize)?;
        let mut out = Vec::with_capacity(hits.len());
        let mut last_page = usize::MAX;
        let mut nth = 0u32;
        for h in hits {
            if h.page != last_page {
                last_page = h.page;
                nth = 0;
            }
            out.push(SearchHitDto {
                page: h.page as u32,
                nth_on_page: nth,
                rects: h
                    .rects
                    .iter()
                    .map(|r| TextRectDto { x: r.x as f64, y: r.y as f64, width: r.width as f64, height: r.height as f64 })
                    .collect(),
                before: h.before,
                matched: h.matched,
                after: h.after,
            });
            nth += 1;
        }
        Ok(out)
    }

    /// Remplace toutes les occurrences (ou seulement `targets`, liste de (page, rang)).
    /// La modification reste en mémoire jusqu'à `save_as`.
    pub fn replace(
        &mut self,
        query: String,
        replacement: String,
        options: SearchOptionsDto,
        targets: Option<Vec<SearchHitDto>>,
    ) -> anyhow::Result<ReplaceReportDto> {
        let targets: Option<Vec<ReplaceTarget>> = targets.map(|t| {
            t.iter().map(|h| ReplaceTarget { page: h.page as usize, nth: h.nth_on_page as usize }).collect()
        });
        let r = self.inner.replace(&query, &replacement, &options.into(), targets.as_deref())?;
        Ok(ReplaceReportDto {
            replaced: r.replaced as u32,
            system_font: r.system_font as u32,
            compatible_font: r.compatible_font as u32,
            substituted: r.substituted as u32,
            pages: r.pages.iter().map(|p| *p as u32).collect(),
        })
    }

    /// Lignes de texte éditables d'une page (outil « Modifier le texte »).
    pub fn text_lines(&self, page: u32) -> anyhow::Result<Vec<TextLineDto>> {
        Ok(self
            .inner
            .text_lines(page as usize)?
            .into_iter()
            .map(|l| TextLineDto {
                page: l.page as u32,
                index: l.index as u32,
                text: l.text,
                rect: TextRectDto {
                    x: l.rect.x as f64,
                    y: l.rect.y as f64,
                    width: l.rect.width as f64,
                    height: l.rect.height as f64,
                },
                font_size: l.font_size as f64,
                font_name: l.font_name,
                bold: l.bold,
                italic: l.italic,
                family: l.family,
                color: l.color,
                angle: l.angle as f64,
            })
            .collect())
    }

    /// Réécrit une ligne en place : seule la partie changée est réécrite, avec la police
    /// d'origine si possible. `expected` = texte de la ligne tel qu'affiché (sécurité si la
    /// page a changé). La modification reste en mémoire jusqu'à `save_as`.
    pub fn replace_line(&mut self, page: u32, index: u32, expected: String, new_text: String) -> anyhow::Result<ReplaceReportDto> {
        let r = self.inner.replace_line(page as usize, index as usize, &expected, &new_text)?;
        Ok(ReplaceReportDto {
            replaced: r.replaced as u32,
            system_font: r.system_font as u32,
            compatible_font: r.compatible_font as u32,
            substituted: r.substituted as u32,
            pages: r.pages.iter().map(|p| *p as u32).collect(),
        })
    }

    /// Paragraphes éditables d'une page (outil « Modifier le texte »).
    pub fn text_blocks(&self, page: u32) -> anyhow::Result<Vec<TextBlockDto>> {
        Ok(self
            .inner
            .text_blocks(page as usize)?
            .into_iter()
            .map(|b| TextBlockDto {
                page: b.page as u32,
                index: b.index as u32,
                text: b.text,
                rect: TextRectDto {
                    x: b.rect.x as f64,
                    y: b.rect.y as f64,
                    width: b.rect.width as f64,
                    height: b.rect.height as f64,
                },
                line_count: b.line_count as u32,
                leading: b.leading as f64,
                font_size: b.font_size as f64,
                font_name: b.font_name,
                bold: b.bold,
                italic: b.italic,
                underline: b.underline,
                strikethrough: b.strikethrough,
                family: b.family,
                color: b.color,
                background_color: b.background_color,
                align: b.align.into(),
                line_spacing: b.line_spacing as f64,
                char_spacing: b.char_spacing as f64,
                is_dawal_box: b.is_dawal_box,
                angle: b.angle as f64,
                spans: b.spans.into_iter().map(span_from_core).collect(),
            })
            .collect())
    }

    /// Réécrit un paragraphe avec retour à la ligne automatique dans sa largeur d'origine
    /// ou dans une largeur de cadre personnalisée (`max_width_pt` en points PDF, `dx_pt` si
    /// la poignée gauche a été déplacée). `\n` = retour à la ligne forcé. Une seule étape d'annulation.
    pub fn replace_block(
        &mut self,
        page: u32,
        index: u32,
        expected: String,
        new_text: String,
        max_width_pt: Option<f64>,
        dx_pt: Option<f64>,
    ) -> anyhow::Result<ReplaceReportDto> {
        let r = self.inner.replace_block_in_box(
            page as usize,
            index as usize,
            &expected,
            &new_text,
            max_width_pt.map(|v| v as f32),
            dx_pt.unwrap_or(0.0) as f32,
        )?;
        Ok(ReplaceReportDto {
            replaced: r.replaced as u32,
            system_font: r.system_font as u32,
            compatible_font: r.compatible_font as u32,
            substituted: r.substituted as u32,
            pages: r.pages.iter().map(|p| *p as u32).collect(),
        })
    }

    /// Supprime un paragraphe de texte existant ou ajouté.
    pub fn delete_block(&mut self, page: u32, index: u32, expected: String) -> anyhow::Result<()> {
        Ok(self.inner.delete_block(page as usize, index as usize, &expected)?)
    }

    /// Déplace un paragraphe de texte en conservant sa police et sa couleur d'origine.
    pub fn move_block(&mut self, page: u32, index: u32, expected: String, dx_pt: f64, dy_pt: f64) -> anyhow::Result<()> {
        Ok(self.inner.move_block(page as usize, index as usize, &expected, dx_pt as f32, dy_pt as f32)?)
    }

    /// Modifie le style (police, taille, gras, italique, souligné, barré, couleur…) d'un paragraphe existant.
    pub fn restyle_block(
        &mut self,
        page: u32,
        index: u32,
        expected: String,
        spec: RichTextBoxDto,
    ) -> anyhow::Result<()> {
        let core_spec = dawal_core::RichTextBox {
            page: spec.page as usize,
            rect: dawal_core::TextRect {
                x: spec.rect.x as f32,
                y: spec.rect.y as f32,
                width: spec.rect.width as f32,
                height: spec.rect.height as f32,
            },
            text: spec.text,
            font_family: spec.font_family,
            font_size: spec.font_size as f32,
            bold: spec.bold,
            italic: spec.italic,
            underline: spec.underline,
            strikethrough: spec.strikethrough,
            color: spec.color,
            background_color: spec.background_color,
            align: spec.align.into(),
            line_spacing: spec.line_spacing as f32,
            char_spacing: spec.char_spacing as f32,
            spans: spec.spans.into_iter().map(span_to_core).collect(),
        };
        Ok(self.inner.restyle_block(page as usize, index as usize, &expected, &core_spec)?)
    }

    /// Déplace / redimensionne une image (`target` = nouveau rectangle, points PDF, origine
    /// en haut à gauche) ou la supprime de la page (`target` absent). Pixels intacts.
    pub fn transform_image(&mut self, page: u32, placement: u32, name: String, target: Option<TextRectDto>) -> anyhow::Result<()> {
        let target = target.map(|r| dawal_core::TextRect {
            x: r.x as f32,
            y: r.y as f32,
            width: r.width as f32,
            height: r.height as f32,
        });
        Ok(self.inner.transform_image(page as usize, placement as usize, &name, target)?)
    }

    /// Duplique une image sur la page à un nouvel emplacement (réutilise les mêmes pixels).
    pub fn duplicate_image(&mut self, page: u32, placement: u32, name: String, target: TextRectDto) -> anyhow::Result<()> {
        let r = dawal_core::TextRect {
            x: target.x as f32,
            y: target.y as f32,
            width: target.width as f32,
            height: target.height as f32,
        };
        Ok(self.inner.duplicate_image(page as usize, placement as usize, &name, r)?)
    }

    /// Ajoute une zone de texte formaté sur une page (gras, italique, souligné, police, couleur…).
    pub fn add_text_box(&mut self, spec: RichTextBoxDto) -> anyhow::Result<()> {
        let core_spec = dawal_core::RichTextBox {
            page: spec.page as usize,
            rect: dawal_core::TextRect {
                x: spec.rect.x as f32,
                y: spec.rect.y as f32,
                width: spec.rect.width as f32,
                height: spec.rect.height as f32,
            },
            text: spec.text,
            font_family: spec.font_family,
            font_size: spec.font_size as f32,
            bold: spec.bold,
            italic: spec.italic,
            underline: spec.underline,
            strikethrough: spec.strikethrough,
            color: spec.color,
            background_color: spec.background_color,
            align: spec.align.into(),
            line_spacing: spec.line_spacing as f32,
            char_spacing: spec.char_spacing as f32,
            spans: spec.spans.into_iter().map(span_to_core).collect(),
        };
        Ok(self.inner.add_text_box(&core_spec)?)
    }

    /// Ajoute un surlignage, soulignement, forme, coloriage ou signature manuscrite.
    pub fn add_shape(&mut self, spec: ShapeSpecDto) -> anyhow::Result<()> {
        let core_spec = dawal_core::ShapeSpec {
            page: spec.page as usize,
            kind: spec.kind.into(),
            rect: dawal_core::TextRect {
                x: spec.rect.x as f32,
                y: spec.rect.y as f32,
                width: spec.rect.width as f32,
                height: spec.rect.height as f32,
            },
            strokes: spec
                .strokes
                .into_iter()
                .map(|s| s.points.into_iter().map(|p| (p.x as f32, p.y as f32)).collect())
                .collect(),
            stroke_color: spec.stroke_color,
            fill_color: spec.fill_color,
            stroke_width: spec.stroke_width as f32,
            opacity: spec.opacity as f32,
        };
        Ok(self.inner.add_shape(&core_spec)?)
    }

    /// Insère un tableau mis en forme sur une page.
    pub fn add_table(&mut self, spec: TableSpecDto) -> anyhow::Result<()> {
        let core_spec = table_spec_to_core(spec);
        Ok(self.inner.add_table(&core_spec)?)
    }

    /// Lit la configuration complète d'un tableau existant sur une page pour le modifier en place.
    pub fn table_spec(&self, page: u32, index: u32) -> anyhow::Result<TableSpecDto> {
        Ok(table_spec_from_core(self.inner.table_spec(page as usize, index as usize)?))
    }

    /// Remplace en place un tableau existant sans créer de doublon.
    pub fn replace_table(&mut self, page: u32, index: u32, spec: TableSpecDto) -> anyhow::Result<()> {
        let core_spec = table_spec_to_core(spec);
        Ok(self.inner.replace_table(page as usize, index as usize, &core_spec)?)
    }

    /// Lit l'en-tête / pied de page du document s'il existe.
    pub fn header_footer(&self) -> anyhow::Result<Option<HeaderFooterSpecDto>> {
        Ok(self.inner.header_footer()?.map(hf_from_core))
    }

    /// Applique ou met à jour l'en-tête et le pied de page sur le document.
    pub fn set_header_footer(&mut self, spec: HeaderFooterSpecDto) -> anyhow::Result<()> {
        let core_spec = hf_to_core(spec);
        Ok(self.inner.set_header_footer(&core_spec)?)
    }

    /// Supprime l'en-tête et le pied de page du document.
    pub fn remove_header_footer(&mut self) -> anyhow::Result<()> {
        Ok(self.inner.remove_header_footer()?)
    }

    /// Liste les annotations graphiques et tableaux ajoutés dans l'éditeur sur la page `page`.
    pub fn page_annotations(&self, page: u32) -> anyhow::Result<Vec<PageAnnotationDto>> {
        Ok(self
            .inner
            .page_annotations(page as usize)?
            .into_iter()
            .map(|a| PageAnnotationDto {
                page: a.page as u32,
                index: a.index as u32,
                kind: a.kind,
                rect: TextRectDto {
                    x: a.rect.x as f64,
                    y: a.rect.y as f64,
                    width: a.rect.width as f64,
                    height: a.rect.height as f64,
                },
            })
            .collect())
    }

    /// Déplace une annotation graphique ou tableau ajouté sur la page `page`.
    pub fn move_annotation(&mut self, page: u32, index: u32, dx_pt: f64, dy_pt: f64) -> anyhow::Result<()> {
        Ok(self.inner.move_annotation(page as usize, index as usize, dx_pt as f32, dy_pt as f32)?)
    }

    /// Supprime une annotation graphique ou tableau ajouté sur la page `page`.
    pub fn delete_annotation(&mut self, page: u32, index: u32) -> anyhow::Result<()> {
        Ok(self.inner.delete_annotation(page as usize, index as usize)?)
    }

    /// Duplique une annotation graphique ou tableau ajouté sur la page `page`.
    pub fn duplicate_annotation(&mut self, page: u32, index: u32, dx_pt: f64, dy_pt: f64) -> anyhow::Result<()> {
        Ok(self.inner.duplicate_annotation(page as usize, index as usize, dx_pt as f32, dy_pt as f32)?)
    }

    /// Insère une image (ou signature image) depuis un fichier sur une page.
    pub fn add_image_file(&mut self, page: u32, rect: TextRectDto, image_path: String) -> anyhow::Result<()> {
        let bytes = std::fs::read(&image_path)?;
        self.add_image_bytes(page, rect, bytes)
    }

    /// Insère une image (ou signature image) depuis des octets en mémoire sur une page.
    pub fn add_image_bytes(&mut self, page: u32, rect: TextRectDto, image_bytes: Vec<u8>) -> anyhow::Result<()> {
        let r = dawal_core::TextRect {
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        };
        Ok(self.inner.add_image(page as usize, r, &image_bytes)?)
    }

    /// Insère une page vierge après `after_page` (ou à la fin si `None`).
    pub fn insert_blank_page(
        &mut self,
        after_page: Option<u32>,
        format: crate::api::tools::CreatePageFormatDto,
        landscape: bool,
    ) -> anyhow::Result<()> {
        Ok(self.inner.insert_blank_page(after_page.map(|p| p as usize), format.into(), landscape)?)
    }

    /// Supprime la page `page` (0-indexée).
    pub fn delete_page(&mut self, page: u32) -> anyhow::Result<()> {
        Ok(self.inner.delete_page(page as usize)?)
    }

    /// Pivote la page `page` de `delta_degrees` (90, -90, 180…).
    pub fn rotate_page(&mut self, page: u32, delta_degrees: i32) -> anyhow::Result<()> {
        Ok(self.inner.rotate_page(page as usize, delta_degrees)?)
    }

    /// Ajoute une nouvelle page contenant une image après `after_page` (ou à la fin).
    pub fn append_image_page(
        &mut self,
        image_path: String,
        after_page: Option<u32>,
        format: crate::api::tools::CreatePageFormatDto,
        orientation: crate::api::tools::CreateOrientationDto,
        margin_pt: f32,
    ) -> anyhow::Result<()> {
        let bytes = std::fs::read(&image_path)?;
        Ok(self.inner.append_image_page(
            &bytes,
            after_page.map(|p| p as usize),
            format.into(),
            orientation.into(),
            margin_pt,
        )?)
    }

    /// Annule la dernière modification (texte, remplacement, image, OCR). `false` si rien à annuler.
    pub fn undo(&mut self) -> anyhow::Result<bool> {
        Ok(self.inner.undo()?)
    }

    /// Rétablit la dernière modification annulée.
    pub fn redo(&mut self) -> anyhow::Result<bool> {
        Ok(self.inner.redo()?)
    }

    /// Nom de l'action qu'« Annuler » défera, s'il y en a une.
    #[frb(sync, getter)]
    pub fn undo_label(&self) -> Option<String> {
        self.inner.undo_label().map(str::to_string)
    }

    /// Nom de l'action qu'« Rétablir » refera, s'il y en a une.
    #[frb(sync, getter)]
    pub fn redo_label(&self) -> Option<String> {
        self.inner.redo_label().map(str::to_string)
    }

    /// Modifications non enregistrées ?
    #[frb(sync, getter)]
    pub fn is_modified(&self) -> bool {
        self.inner.is_modified()
    }

    #[frb(sync)]
    pub fn signature_info(&self) -> SignatureInfoDto {
        let s = self.inner.signature_info();
        SignatureInfoDto { signed: s.signed, signatures: s.signatures as u32 }
    }

    /// Enregistre le document (mise à jour incrémentale : la révision signée reste intacte).
    pub fn save_as(&mut self, path: String) -> anyhow::Result<()> {
        Ok(self.inner.save_as(&path)?)
    }

    /// Toutes les images du document avec leur position.
    pub fn images(&self) -> anyhow::Result<Vec<PageImageDto>> {
        Ok(self
            .inner
            .images()?
            .into_iter()
            .map(|im| PageImageDto {
                page: im.page as u32,
                name: im.name,
                object_id: im.object.0,
                object_gen: im.object.1,
                rect: TextRectDto {
                    x: im.rect.x as f64,
                    y: im.rect.y as f64,
                    width: im.rect.width as f64,
                    height: im.rect.height as f64,
                },
                pixel_width: im.pixel_width,
                pixel_height: im.pixel_height,
                filter: im.filter,
                coverage: im.coverage as f64,
                placement: im.placement as u32,
            })
            .collect())
    }

    /// Remplace une image par un fichier JPEG, PNG, WebP ou BMP (même place, même taille).
    pub fn replace_image(&mut self, object_id: u32, object_gen: u16, image_path: String) -> anyhow::Result<()> {
        let bytes = std::fs::read(&image_path)?;
        Ok(self.inner.replace_image((object_id, object_gen), &bytes)?)
    }

    /// Liens cliquables de toutes les pages (annotations du PDF + adresses écrites en clair).
    pub fn links(&self) -> anyhow::Result<Vec<PageLinkDto>> {
        Ok(self
            .inner
            .links()?
            .into_iter()
            .map(|l| {
                let (uri, dest_page, dest_top) = split_target(Some(&l.target));
                PageLinkDto {
                    page: l.page as u32,
                    rect: TextRectDto {
                        x: l.rect.x as f64,
                        y: l.rect.y as f64,
                        width: l.rect.width as f64,
                        height: l.rect.height as f64,
                    },
                    uri,
                    dest_page,
                    dest_top,
                    detected: l.detected,
                }
            })
            .collect())
    }

    /// Sommaire (signets) aplati ; vide si le PDF n'en a pas.
    pub fn outline(&self) -> anyhow::Result<Vec<OutlineItemDto>> {
        Ok(self
            .inner
            .outline()?
            .into_iter()
            .map(|o| {
                let (uri, dest_page, dest_top) = split_target(o.target.as_ref());
                OutlineItemDto { title: o.title, level: o.level as u32, uri, dest_page, dest_top }
            })
            .collect())
    }

    /// Pages sans aucun texte (scans) : l'OCR sera nécessaire pour y chercher.
    pub fn pages_without_text(&self) -> anyhow::Result<Vec<u32>> {
        Ok(self.inner.pages_without_text()?.into_iter().map(|p| p as u32).collect())
    }

    /// Reconnaît le texte (OCR) des pages données, ou de toutes les pages sans texte, et
    /// ajoute une couche de texte invisible (recherche, sélection). Le document est modifié
    /// en mémoire ; « Enregistrer » l'écrit. Pour afficher l'avancement, appeler page par page.
    pub fn run_ocr(&mut self, pages: Option<Vec<u32>>) -> anyhow::Result<OcrReportDto> {
        self.run_ocr_mode(pages, false)
    }

    /// Comme `run_ocr` ; `editable` = « Rendre le texte modifiable » : les mots du scan sont
    /// réécrits en vrai texte (refusé sur les pièces d'identité).
    pub fn run_ocr_mode(&mut self, pages: Option<Vec<u32>>, editable: bool) -> anyhow::Result<OcrReportDto> {
        let start = std::time::Instant::now();
        let pages: Option<Vec<usize>> = pages.map(|p| p.into_iter().map(|i| i as usize).collect());
        let mode = if editable { dawal_core::OcrMode::Editable } else { dawal_core::OcrMode::Searchable };
        let report = self.inner.ocr_pages_with(pages.as_deref(), mode, None)?;
        Ok(OcrReportDto {
            pages_done: report.pages_done.iter().map(|&p| p as u32).collect(),
            words: report.words as u32,
            mean_confidence: report.mean_confidence as f64,
            millis: start.elapsed().as_millis() as u64,
        })
    }

    /// Exporte le document ouvert (y compris ses modifications en mémoire) vers Word, Excel,
    /// Images (PNG/JPEG), HTML autonome, Markdown ou Texte brut.
    pub fn export_to(
        &self,
        output: String,
        options: crate::api::tools::ExportOptionsDto,
    ) -> anyhow::Result<crate::api::tools::ExportReportDto> {
        let opts = crate::api::tools::build_export_options(self.inner.page_count() as u32, &options)?;
        Ok(crate::api::tools::export_report_dto(dawal_core::export_document(&self.inner, &output, &opts)?))
    }
}
