//! Reconnaissance de texte (OCR) des pages scannées, façon « Rendre le texte modifiable ».
//!
//! 1. La page est rendue en image (~300 DPI) par hayro, sans passer par le PNG.
//! 2. Le moteur PaddleOCR ([`crate::paddle`], Rust pur sur le runtime rten) détecte les
//!    lignes puis reconnaît chaque ligne, lettres accentuées comprises (PP-OCRv6). Si le
//!    modèle arabe est installé, chaque ligne est aussi lue en arabe et la lecture la plus
//!    sûre est gardée : un document bilingue français/arabe est reconnu correctement.
//! 3. Une couche de texte **invisible** (`3 Tr`) est ajoutée par mise à jour incrémentale :
//!    chaque mot est placé exactement sur son image (taille de police = hauteur du mot,
//!    mise à l'échelle horizontale `Tz` = largeur du mot). La recherche et la sélection
//!    tombent ainsi au bon endroit, et l'aspect de la page ne change pas.
//!
//! Les modèles (PaddlePaddle, Apache-2.0, ~31 Mo + 8 Mo pour l'arabe) ne sont pas
//! embarqués : ils sont cherchés dans [`models_dir`] et téléchargés uniquement sur
//! demande explicite ([`download_ocr_models`]).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hayro::hayro_interpret::{InterpreterSettings, TransformExt};
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, dictionary};

use crate::error::{DawalError, Result, io_err};
use crate::paddle::{DetParams, Detector, LineResult, PxRect, Recognizer, Rgba, TextBox};
use crate::text::TextRect;

/// Résolution de rendu des pages avant reconnaissance.
pub const OCR_DPI: f32 = 300.0;

/// Nom de la police ajoutée aux ressources des pages pour la couche invisible.
const FONT_RESOURCE: &str = "DawalOCR";

/// Paquet de modèles : la base (détection + latin, français accentué compris) est
/// nécessaire ; l'arabe est facultatif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrPack {
    /// Détection + reconnaissance PP-OCRv6 (latin accentué, anglais, chiffres…).
    Base,
    /// Reconnaissance arabe (arabic_PP-OCRv5 : arabe, persan, ourdou + chiffres).
    Arabic,
}

/// Un fichier de modèle OCR.
#[derive(Debug, Clone, Copy)]
pub struct OcrModelFile {
    pub name: &'static str,
    pub url: &'static str,
    /// Taille attendue en octets (vérifiée après téléchargement ; 0 = non vérifiée).
    pub size: u64,
    pub pack: OcrPack,
}

/// Modèles officiels PaddlePaddle (Apache-2.0), en ONNX sur Hugging Face.
pub const OCR_MODELS: [OcrModelFile; 5] = [
    OcrModelFile {
        name: "ppocr-det.onnx",
        url: "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_det_onnx/resolve/main/inference.onnx",
        size: 9_880_512,
        pack: OcrPack::Base,
    },
    OcrModelFile {
        name: "ppocr-rec.onnx",
        url: "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/main/inference.onnx",
        size: 21_159_378,
        pack: OcrPack::Base,
    },
    OcrModelFile {
        name: "ppocr-rec.yml",
        url: "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/main/inference.yml",
        size: 0,
        pack: OcrPack::Base,
    },
    OcrModelFile {
        name: "ppocr-rec-arabic.onnx",
        url: "https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx",
        size: 7_998_947,
        pack: OcrPack::Arabic,
    },
    OcrModelFile {
        name: "ppocr-rec-arabic.yml",
        url: "https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/main/inference.yml",
        size: 0,
        pack: OcrPack::Arabic,
    },
];

/// Taille (approximative pour les dictionnaires) d'un paquet, en octets.
pub fn ocr_pack_size(pack: OcrPack) -> u64 {
    OCR_MODELS.iter().filter(|m| m.pack == pack).map(|m| m.size.max(150_000)).sum()
}

/// Dossiers où chercher les modèles, par ordre de priorité :
/// `DAWAL_MODELS_DIR`, puis `<config>/models`, puis `models/` à côté de l'exécutable.
pub fn model_search_dirs() -> Vec<PathBuf> {
    if let Some(dir) = std::env::var_os("DAWAL_MODELS_DIR").filter(|d| !d.is_empty()) {
        return vec![PathBuf::from(dir)];
    }
    let mut dirs = vec![crate::recents::config_dir().join("models")];
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        dirs.push(exe_dir.join("models"));
    }
    dirs
}

fn has_pack(dir: &Path, pack: OcrPack) -> bool {
    OCR_MODELS.iter().filter(|m| m.pack == pack).all(|m| dir.join(m.name).is_file())
}

/// Dossier des modèles : le premier qui contient la base, sinon celui où la télécharger.
pub fn models_dir() -> PathBuf {
    let dirs = model_search_dirs();
    dirs.iter().find(|d| has_pack(d, OcrPack::Base)).cloned().unwrap_or_else(|| dirs[0].clone())
}

/// Les modèles de base sont-ils présents (l'OCR est-il utilisable hors ligne) ?
pub fn ocr_models_available() -> bool {
    has_pack(&models_dir(), OcrPack::Base)
}

/// Le modèle arabe est-il installé ?
pub fn ocr_arabic_available() -> bool {
    has_pack(&models_dir(), OcrPack::Arabic)
}

/// Télécharge les modèles de base manquants dans `dir` (par défaut [`models_dir`]).
pub fn download_ocr_models(dir: Option<&Path>, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<PathBuf> {
    download_ocr_packs(dir, &[OcrPack::Base], progress)
}

/// Télécharge les paquets demandés (fichiers manquants seulement).
///
/// `progress(nom, reçus, total)` est appelé régulièrement. Chaque fichier est écrit dans un
/// fichier temporaire puis renommé : une coupure réseau ne laisse jamais de modèle tronqué,
/// et les fichiers déjà reçus ne sont pas retéléchargés à la tentative suivante.
/// Renvoie le dossier utilisé.
pub fn download_ocr_packs(
    dir: Option<&Path>,
    packs: &[OcrPack],
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<PathBuf> {
    let dir = dir.map(Path::to_path_buf).unwrap_or_else(models_dir);
    std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
    let agent = http_agent()?;
    for model in OCR_MODELS.iter().filter(|m| packs.contains(&m.pack)) {
        let target = dir.join(model.name);
        if target.metadata().is_ok_and(|m| if model.size > 0 { m.len() == model.size } else { m.len() > 0 }) {
            progress(model.name, model.size, model.size);
            continue;
        }
        let tmp = dir.join(format!("{}.part", model.name));
        let net = |e: ureq::Error| DawalError::System(format!("téléchargement de {} impossible : {e}", model.name));
        let response = agent.get(model.url).call().map_err(net)?;
        let total = response.body().content_length().unwrap_or(model.size);
        let mut reader = response.into_body().into_with_config().limit(64 * 1024 * 1024).reader();
        let mut file = std::fs::File::create(&tmp).map_err(io_err(&tmp))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut received = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| {
                DawalError::System(format!("téléchargement de {} interrompu : {e}", model.name))
            })?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(io_err(&tmp))?;
            received += n as u64;
            progress(model.name, received, total);
        }
        file.sync_all().map_err(io_err(&tmp))?;
        drop(file);
        if (model.size > 0 && received != model.size) || received == 0 {
            let _ = std::fs::remove_file(&tmp);
            return Err(DawalError::System(format!(
                "{} incomplet : {received} octets reçus sur {} attendus",
                model.name, model.size
            )));
        }
        std::fs::rename(&tmp, &target).map_err(io_err(&target))?;
    }
    *ENGINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(dir)
}

/// Client HTTPS : rustls + ring, racines Mozilla. Si `SSL_CERT_FILE` est défini (proxy
/// d'entreprise qui réécrit le TLS), ses certificats remplacent les racines Mozilla.
fn http_agent() -> Result<ureq::Agent> {
    use ureq::tls::{Certificate, RootCerts, TlsConfig};
    // ring plutôt qu'aws-lc-rs : compilation simple sous Windows (pas de CMake/NASM). Pas
    // d'échange de clés post-quantique, sans enjeu pour télécharger des modèles publics.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let mut tls = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(provider));
    if let Some(file) = std::env::var_os("SSL_CERT_FILE").filter(|f| !f.is_empty()) {
        let pem = std::fs::read(&file).map_err(io_err(PathBuf::from(&file)))?;
        let certs: Vec<Certificate<'static>> = ureq::tls::parse_pem(&pem)
            .filter_map(|item| match item {
                Ok(ureq::tls::PemItem::Certificate(c)) => Some(c),
                _ => None,
            })
            .collect();
        if !certs.is_empty() {
            tls = tls.root_certs(RootCerts::new_with_certs(&certs));
        }
    }
    let config = ureq::Agent::config_builder()
        .tls_config(tls.build())
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_body(Some(std::time::Duration::from_secs(120)))
        .build();
    Ok(config.into())
}

/// Moteur chargé (les modèles ne sont lus qu'une fois par processus).
struct Engine {
    detector: Detector,
    latin: Recognizer,
    arabic: Option<Recognizer>,
}

static ENGINE: Mutex<Option<Arc<Engine>>> = Mutex::new(None);

fn engine() -> Result<Arc<Engine>> {
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = guard.as_ref() {
        return Ok(e.clone());
    }
    let dir = models_dir();
    if !has_pack(&dir, OcrPack::Base) {
        return Err(DawalError::EngineUnavailable(format!(
            "modèles OCR absents de « {} » (lancez « dawal ocr-models » pour les télécharger)",
            dir.display()
        )));
    }
    let load = |name: &str| {
        let path = dir.join(name);
        rten::Model::load_file(&path)
            .map_err(|e| DawalError::EngineUnavailable(format!("modèle OCR illisible « {} » : {e}", path.display())))
    };
    let dict = |name: &str| -> Result<Vec<String>> {
        let path = dir.join(name);
        let text = std::fs::read_to_string(&path).map_err(io_err(&path))?;
        let d = crate::paddle::parse_dict(&text);
        if d.is_empty() {
            return Err(DawalError::EngineUnavailable(format!("dictionnaire OCR vide « {} »", path.display())));
        }
        Ok(d)
    };
    let arabic = if has_pack(&dir, OcrPack::Arabic) {
        Some(Recognizer::new(load("ppocr-rec-arabic.onnx")?, dict("ppocr-rec-arabic.yml")?))
    } else {
        None
    };
    let engine = Arc::new(Engine {
        detector: Detector::new(load("ppocr-det.onnx")?),
        latin: Recognizer::new(load("ppocr-rec.onnx")?, dict("ppocr-rec.yml")?),
        arabic,
    });
    *guard = Some(engine.clone());
    Ok(engine)
}

/// Un mot reconnu.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub text: String,
    /// Position sur la page affichée (points PDF, origine en haut à gauche, comme la recherche).
    pub rect: TextRect,
    /// Confiance moyenne du modèle sur les lettres du mot (0 à 1).
    pub confidence: f32,
    /// Numéro de ligne dans la page (les mots d'une même ligne se suivent).
    pub line: usize,
}

/// Résultat de la reconnaissance d'une page.
#[derive(Debug, Clone, Default)]
pub struct OcrPage {
    /// Page (à partir de 0).
    pub page: usize,
    pub words: Vec<OcrWord>,
    /// Durée de la reconnaissance (rendu compris), en millisecondes.
    pub millis: u64,
}

impl OcrPage {
    /// Texte reconnu, ligne par ligne.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut line = None;
        for w in &self.words {
            if line.is_some() {
                out.push(if line == Some(w.line) { ' ' } else { '\n' });
            }
            out.push_str(&w.text);
            line = Some(w.line);
        }
        out
    }
}

/// Bilan d'une passe d'OCR sur un document.
#[derive(Debug, Clone, Default)]
pub struct OcrReport {
    /// Pages traitées (à partir de 0).
    pub pages_done: Vec<usize>,
    /// Nombre total de mots ajoutés.
    pub words: usize,
    /// Confiance moyenne sur tous les mots (0 à 1, 0 s'il n'y a aucun mot).
    pub mean_confidence: f32,
    /// Détail par page.
    pub pages: Vec<OcrPage>,
}

/// Image RGBA (non prémultipliée) d'une page.
pub(crate) struct PagePixels {
    pub width: u32,
    pub height: u32,
    /// Échelle réellement appliquée (pixels par point PDF).
    pub scale: f32,
    pub rgba: Vec<u8>,
}

/// Rend une page en pixels bruts (fond blanc, donc RGBA opaque), sans encodage PNG.
pub(crate) fn render_page_pixels(pdf: &Pdf, index: usize, scale: f32) -> Result<PagePixels> {
    let page = pdf
        .pages()
        .get(index)
        .ok_or(DawalError::PageOutOfRange { page: index + 1, count: pdf.pages().len() })?;
    let (w, h) = page.render_dimensions();
    let scale = scale.min(16000.0 / w.max(h).max(1.0));
    let cache = RenderCache::new();
    let pixmap = hayro::render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (width, height) = (pixmap.width() as u32, pixmap.height() as u32);
    // Fond blanc opaque : prémultiplié = non prémultiplié.
    Ok(PagePixels { width, height, scale, rgba: pixmap.data_as_u8_slice().to_vec() })
}

/// Reconnaît le texte d'une image RGBA (fond opaque).
/// Les rectangles renvoyés sont en pixels de l'image.
pub fn recognize_image(pixels: &[u8], width: u32, height: u32) -> Result<Vec<OcrWord>> {
    if pixels.len() < width as usize * height as usize * 4 || width == 0 || height == 0 {
        return Err(DawalError::Render("OCR : image RGBA attendue".into()));
    }
    let engine = engine()?;
    let err = |e: String| DawalError::Render(format!("OCR : {e}"));
    let img = Rgba { data: pixels, width, height };
    let boxes = engine.detector.detect(&img, &DetParams::default()).map_err(err)?;

    let mut words = Vec::new();
    let mut line = 0usize;
    let mut prev: Option<PxRect> = None;
    for r in &boxes {
        let aabb = r.aabb();
        if prev.is_some_and(|p| !crate::paddle::same_line(&p, &aabb)) {
            line += 1;
        }
        prev = Some(aabb);
        let latin = engine.latin.recognize(&img, r).map_err(err)?;
        let mut best = (latin, false);
        if let Some(ar) = &engine.arabic {
            // Lecture arabe seulement si la lecture latine est hésitante (deux fois plus lent sinon).
            if best.0.confidence() < 0.93 {
                let arabic = ar.recognize(&img, r).map_err(err)?;
                if crate::paddle::has_arabic(&arabic.text()) && arabic.confidence() >= best.0.confidence() {
                    best = (arabic, true);
                }
            }
        }
        let (result, rtl) = best;
        let box_words = split_words(&result, r, rtl, &img);
        let box_word_count = box_words.len();
        for (text, rect, confidence) in box_words {
            if is_noise(&text, confidence, box_word_count) {
                continue;
            }
            words.push(OcrWord { text, rect, confidence, line });
        }
    }
    Ok(words)
}

/// Découpe une ligne reconnue en mots, avec le cadre de chaque mot (déduit des colonnes du
/// modèle où chaque lettre a été lue). Pour l'arabe (`rtl`), les mots sont rendus dans
/// l'ordre de lecture (de droite à gauche) et leurs lettres dans l'ordre logique.
fn split_words(line: &LineResult, r: &TextBox, rtl: bool, img: &Rgba) -> Vec<(String, TextRect, f32)> {
    let mut groups: Vec<Vec<&crate::paddle::DecodedChar>> = vec![Vec::new()];
    for c in &line.chars {
        if c.ch.trim().is_empty() {
            if !groups.last().is_some_and(|g| g.is_empty()) {
                groups.push(Vec::new());
            }
        } else {
            groups.last_mut().unwrap().push(c);
        }
    }
    groups.retain(|g| !g.is_empty());
    if groups.is_empty() {
        return Vec::new();
    }
    // Largeur moyenne d'une lettre : écart médian entre colonnes de lettres voisines.
    let mut gaps: Vec<f32> = groups
        .iter()
        .flat_map(|g| g.windows(2).map(|w| (w[1].step - w[0].step) as f32 * line.step_px))
        .collect();
    gaps.sort_by(f32::total_cmp);
    let char_w = gaps.get(gaps.len() / 2).copied().unwrap_or(r.h * 0.5).clamp(r.h * 0.2, r.h * 1.2);
    let x_of = |step: usize| (step as f32 + 0.5) * line.step_px;

    // Profil d'encre le long de la ligne (une colonne par pixel) : les limites des mots
    // sont recalées dans les blancs, la position des lettres donnée par le modèle n'étant
    // précise qu'à une demi-lettre près.
    let cols = r.w.max(1.0).ceil() as usize;
    let lum = |(x, y): (f32, f32)| {
        let p = img.sample_pub(x, y);
        0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
    };
    let rows = ((r.h / 2.0).ceil() as usize).max(4);
    let mut darkest = vec![255f32; cols];
    let mut brightest = vec![0f32; cols];
    let mut edge_lums = Vec::with_capacity(cols * 2);
    let (mut lo_l, mut hi_l) = (255f32, 0f32);
    for c in 0..cols {
        for k in 0..rows {
            let v = lum(r.at(c as f32 + 0.5, (k as f32 + 0.5) * r.h / rows as f32));
            darkest[c] = darkest[c].min(v);
            brightest[c] = brightest[c].max(v);
            if k == 0 || k + 1 == rows {
                edge_lums.push(v);
            }
            lo_l = lo_l.min(v);
            hi_l = hi_l.max(v);
        }
    }
    let thresh = (lo_l + hi_l) / 2.0;
    edge_lums.sort_by(f32::total_cmp);
    let edge_med = edge_lums.get(edge_lums.len() / 2).copied().unwrap_or(255.0);
    let inverted = edge_med < thresh;
    let ink: Vec<bool> = if inverted {
        brightest.iter().map(|&v| v > thresh && hi_l - lo_l > 40.0).collect()
    } else {
        darkest.iter().map(|&v| v < thresh && hi_l - lo_l > 40.0).collect()
    };
    let has_profile = ink.iter().any(|&b| b);
    let col = |x: f32| (x.max(0.0) as usize).min(cols.saturating_sub(1));
    // Plus long blanc entre deux colonnes : (début, fin).
    let widest_blank = |a: usize, b: usize| -> Option<(usize, usize)> {
        let (mut best, mut run): (Option<(usize, usize)>, Option<usize>) = (None, None);
        for c in a..=b.min(cols - 1) {
            if !ink[c] {
                run.get_or_insert(c);
            } else if let Some(s) = run.take() {
                if best.is_none_or(|(bs, be)| c - s > be - bs) {
                    best = Some((s, c));
                }
            }
        }
        if let Some(s) = run {
            let e = b.min(cols - 1) + 1;
            if best.is_none_or(|(bs, be)| e - s > be - bs) {
                best = Some((s, e));
            }
        }
        best
    };
    let n = groups.len();
    let mut bounds: Vec<(f32, f32)> = groups
        .iter()
        .map(|g| (x_of(g[0].step) - 0.6 * char_w, x_of(g[g.len() - 1].step) + 0.6 * char_w))
        .collect();
    if has_profile {
        for i in 0..n {
            // Limite avec le mot suivant : au milieu du plus grand blanc entre les deux.
            if i + 1 < n {
                let a = col(x_of(groups[i][groups[i].len() - 1].step));
                let b = col(x_of(groups[i + 1][0].step));
                if b > a + 1 && let Some((s, e)) = widest_blank(a, b) {
                    bounds[i].1 = s as f32;
                    bounds[i + 1].0 = e as f32;
                }
            }
        }
        // Bords extérieurs : on suit l'encre jusqu'au premier vrai blanc.
        let blank = (0.25 * r.h).max(2.0) as usize;
        let mut left = col(x_of(groups[0][0].step));
        let mut empty = 0;
        let mut c = left;
        while c > 0 && empty < blank {
            c -= 1;
            if ink[c] {
                left = c;
                empty = 0;
            } else {
                empty += 1;
            }
        }
        bounds[0].0 = left as f32;
        let mut right = col(x_of(groups[n - 1][groups[n - 1].len() - 1].step));
        let (mut empty, mut c) = (0, right);
        while c + 1 < cols && empty < blank {
            c += 1;
            if ink[c] {
                right = c;
                empty = 0;
            } else {
                empty += 1;
            }
        }
        bounds[n - 1].1 = right as f32 + 1.0;
    }
    let mut out: Vec<(String, TextRect, f32)> = groups
        .iter()
        .zip(bounds)
        .map(|(g, (left, right))| {
            let left = left.clamp(0.0, r.w);
            let right = right.clamp(left + 1.0, r.w.max(left + 1.0));
            let visual: String = g.iter().map(|c| c.ch.as_str()).collect();
            let text = if rtl { crate::paddle::visual_to_logical(&visual) } else { visual };
            let conf = g.iter().map(|c| c.prob).sum::<f32>() / g.len() as f32;
            let b = r.bounds(left, right);
            (text, TextRect { x: b.x, y: b.y, width: b.w, height: b.h }, conf)
        })
        .collect();
    if rtl {
        out.reverse();
    }
    out
}

/// Bruit typique des scans (trames de sécurité, taches, formes géométriques isolées) :
/// lettres isolées ou mots dont le modèle lui-même doute fortement.
fn is_noise(text: &str, confidence: f32, box_word_count: usize) -> bool {
    if confidence < 0.35 {
        return true;
    }
    let chars = text.chars().count();
    if chars <= 1 {
        if confidence < 0.65 && !text.chars().all(|c| c.is_alphanumeric()) {
            return true;
        }
        // Une boîte détectée contenant une seule lettre isolée avec confiance moyenne
        // correspond presque toujours à un logo, une icône ou un hexagone décoratif.
        if box_word_count == 1 && confidence < 0.82 && !text.chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    false
}

/// Reconnaît le texte d'une page du PDF (rendue à `dpi`). Rectangles en points PDF,
/// origine en haut à gauche de la page affichée.
#[allow(dead_code)]
pub fn ocr_page(pdf: &Pdf, index: usize, dpi: f32) -> Result<OcrPage> {
    Ok(ocr_page_styled(pdf, index, dpi, false)?.0)
}

/// Comme [`ocr_page`], avec en plus (si `styles`) les pixels et l'aspect de chaque mot.
fn ocr_page_styled(
    pdf: &Pdf,
    index: usize,
    dpi: f32,
    styles: bool,
) -> Result<(OcrPage, PagePixels, Vec<crate::scan_edit::WordAnalysis>)> {
    let start = Instant::now();
    let pixels = render_page_pixels(pdf, index, dpi / 72.0)?;
    let mut words = recognize_image(&pixels.rgba, pixels.width, pixels.height)?;
    let analyses = if styles { crate::scan_edit::word_styles(&pixels, &words) } else { Vec::new() };
    let fx = pixels.scale;
    for w in &mut words {
        w.rect = TextRect { x: w.rect.x / fx, y: w.rect.y / fx, width: w.rect.width / fx, height: w.rect.height / fx };
    }
    Ok((OcrPage { page: index, words, millis: start.elapsed().as_millis() as u64 }, pixels, analyses))
}

fn load_pdf(data: &[u8]) -> Result<Pdf> {
    Pdf::new(Arc::new(data.to_vec())).map_err(|e| match e {
        LoadPdfError::Decryption(_) => DawalError::Encrypted,
        LoadPdfError::Invalid => DawalError::InvalidPdf,
    })
}

/// Ce que l'OCR ajoute à la page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OcrMode {
    /// Couche de texte invisible : l'image ne change pas, le texte devient recherchable
    /// et sélectionnable.
    #[default]
    Searchable,
    /// « Rendre le texte modifiable » : les mots sont réécrits en vrai texte par-dessus le
    /// scan (fond recouvert), éditables ensuite. Refusé sur les pièces d'identité.
    Editable,
}

/// Lance l'OCR sur les pages `pages` (à partir de 0) et ajoute la couche de texte invisible.
///
/// `progress(faites, total)` est appelé avant chaque page puis à la fin.
///
/// Renvoie le nouveau PDF (mise à jour incrémentale : les octets d'origine sont conservés
/// tels quels, une éventuelle signature reste vérifiable sur sa révision) et le bilan.
#[allow(dead_code)]
pub fn ocr_document(
    data: &[u8],
    pages: &[usize],
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, OcrReport)> {
    ocr_document_with(data, pages, OcrMode::Searchable, progress)
}

/// Couche ajoutée à une page.
struct PageLayer {
    index: usize,
    content: Vec<u8>,
    ocr_font: bool,
    edit_regular_font: bool,
    edit_bold_font: bool,
}

/// Comme [`ocr_document`], avec le choix du mode.
pub fn ocr_document_with(
    data: &[u8],
    pages: &[usize],
    mode: OcrMode,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, OcrReport)> {
    let mut targets = pages.to_vec();
    targets.sort_unstable();
    targets.dedup();
    let pdf = load_pdf(data)?;
    let count = pdf.pages().len();
    if let Some(&bad) = targets.iter().find(|&&p| p >= count) {
        return Err(DawalError::PageOutOfRange { page: bad + 1, count });
    }
    let mut report = OcrReport::default();
    if targets.is_empty() {
        progress(0, 0);
        return Ok((data.to_vec(), report));
    }
    // Charge le moteur avant tout rendu : erreur immédiate si les modèles manquent.
    engine()?;
    let editable = mode == OcrMode::Editable;
    let mut plans = if editable {
        Some(crate::scan_edit::scan_font_plans().ok_or_else(|| {
            DawalError::Edit("aucune police disponible pour réécrire le texte du scan".into())
        })?)
    } else {
        None
    };

    let mut layers: Vec<PageLayer> = Vec::new();
    for (done, &index) in targets.iter().enumerate() {
        progress(done, targets.len());
        let (page, pixels, analyses) = ocr_page_styled(&pdf, index, OCR_DPI, editable)?;
        if editable && crate::scan_edit::looks_like_identity_document(&page.text()) {
            return Err(DawalError::IdentityDocument);
        }
        let to_user = pdf.pages()[index].initial_transform(true).to_kurbo().inverse();
        if !page.words.is_empty() {
            let mut layer = PageLayer {
                index,
                content: Vec::new(),
                ocr_font: false,
                edit_regular_font: false,
                edit_bold_font: false,
            };
            let mut invisible: Vec<OcrWord> = page.words.clone();
            if let Some(plans) = plans.as_mut() {
                let e = crate::scan_edit::editable_layer(&pixels, &page.words, &analyses, to_user, plans);
                layer.content = e.content;
                layer.edit_regular_font = e.uses_regular;
                layer.edit_bold_font = e.uses_bold;
                invisible = e.leftovers.iter().map(|&i| page.words[i].clone()).collect();
            }
            if !invisible.is_empty() {
                layer.content.extend(text_layer(&invisible, to_user));
                layer.ocr_font = true;
            }
            if !layer.content.is_empty() {
                // Un seul `Q\n` en tête pour refermer le `q\n` ajouté avant le contenu d'origine,
                // même lorsque couche modifiable et mots restants invisibles coexistent.
                let mut balanced = Vec::with_capacity(layer.content.len() + 2);
                balanced.extend_from_slice(b"Q\n");
                balanced.extend_from_slice(&layer.content);
                layer.content = balanced;
                layers.push(layer);
            }
        }
        report.pages_done.push(index);
        report.pages.push(page);
    }
    progress(targets.len(), targets.len());

    let all: Vec<&OcrWord> = report.pages.iter().flat_map(|p| &p.words).collect();
    report.words = all.len();
    report.mean_confidence =
        if all.is_empty() { 0.0 } else { all.iter().map(|w| w.confidence).sum::<f32>() / all.len() as f32 };
    if layers.is_empty() {
        return Ok((data.to_vec(), report));
    }
    let bytes = add_text_layers(data, &layers, plans.as_ref())?;
    Ok((bytes, report))
}

/// Code CID (Identity-H) d'un caractère : son point de code Unicode (plan de base).
fn cid_hex(text: &str) -> String {
    let mut s = String::with_capacity(text.len() * 4 + 2);
    s.push('<');
    for c in text.chars() {
        let c = c as u32;
        let c = if c > 0xFFFF || (0xD800..0xE000).contains(&c) { 0xFFFD } else { c };
        s.push_str(&format!("{c:04X}"));
    }
    s.push('>');
    s
}

/// Avance de chaque glyphe de la police OCR (unités de 1/1000 d'em), cf. `/DW`.
const GLYPH_WIDTH: f64 = 500.0;
/// Position de la ligne de base dans la hauteur du mot (la recherche suppose un glyphe de
/// -0,21 em à +0,79 em autour de la ligne de base).
const BASELINE: f64 = 0.79;

fn fmt(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Flux de contenu de la couche invisible d'une page. `to_user` convertit les coordonnées
/// de la page affichée (origine en haut à gauche) en espace utilisateur PDF.
fn text_layer(words: &[OcrWord], to_user: Affine) -> Vec<u8> {
    let mut out = String::from("q\nBT\n3 Tr\n");
    for (i, w) in words.iter().enumerate() {
        let n = w.text.chars().count();
        if n == 0 {
            continue;
        }
        let size = (w.rect.height as f64).max(1.0);
        let natural = n as f64 * GLYPH_WIDTH / 1000.0 * size;
        let tz = 100.0 * w.rect.width as f64 / natural;
        // Matrice de texte dans l'espace « affiché » (y vers le bas) : glyphes à l'endroit.
        let display = Affine::new([1.0, 0.0, 0.0, -1.0, w.rect.x as f64, w.rect.y as f64 + size * BASELINE]);
        let m = (to_user * display).as_coeffs();
        out.push_str(&format!(
            "/{FONT_RESOURCE} {} Tf\n{} Tz\n{} {} {} {} {} {} Tm\n{} Tj\n",
            fmt(size),
            fmt(tz),
            fmt(m[0]),
            fmt(m[1]),
            fmt(m[2]),
            fmt(m[3]),
            fmt(m[4]),
            fmt(m[5]),
            cid_hex(&w.text)
        ));
        // Espace entre deux mots proches d'une même ligne (jamais au-delà d'une colonne).
        if let Some(next) = words.get(i + 1).filter(|n| n.line == w.line) {
            let gap = (next.rect.x - (w.rect.x + w.rect.width)) as f64;
            if gap > 0.0 && gap <= size * 1.6 {
                let space_natural = GLYPH_WIDTH / 1000.0 * size;
                let tz_gap = (100.0 * gap / space_natural).clamp(1.0, 400.0);
                out.push_str(&format!("{} Tz\n<0020> Tj\n", fmt(tz_gap)));
            }
        }
    }
    out.push_str("ET\nQ\n");
    out.into_bytes()
}

/// CMap ToUnicode identité (CID = point de code Unicode), par tranches de 256 codes.
fn identity_to_unicode() -> Vec<u8> {
    let mut ranges = Vec::new();
    for hi in 0u32..=0xFF {
        if (0xD8..=0xDF).contains(&hi) {
            continue;
        }
        ranges.push(format!("<{hi:02X}00> <{hi:02X}FF> <{hi:02X}00>"));
    }
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in ranges.chunks(100) {
        s.push_str(&format!("{} beginbfrange\n", chunk.len()));
        for r in chunk {
            s.push_str(r);
            s.push('\n');
        }
        s.push_str("endbfrange\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s.into_bytes()
}

/// Police Type0 non incorporée (Identity-H, largeur fixe) : n'importe quel caractère Unicode
/// du plan de base passe, et la largeur d'un mot ne dépend que de son nombre de lettres.
fn add_ocr_font(inc: &mut IncrementalDocument) -> ObjectId {
    let mut to_unicode = Stream::new(Dictionary::new(), identity_to_unicode());
    let _ = to_unicode.compress();
    let to_unicode = inc.new_document.add_object(to_unicode);
    let cid_font = inc.new_document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType2",
        "BaseFont" => "Helvetica",
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => "Helvetica",
            "Flags" => 32,
            "FontBBox" => vec![0.into(), Object::Integer(-210), 500.into(), 790.into()],
            "ItalicAngle" => 0,
            "Ascent" => 790,
            "Descent" => -210,
            "CapHeight" => 700,
            "StemV" => 80,
        },
        "DW" => GLYPH_WIDTH as i64,
        "CIDToGIDMap" => "Identity",
    });
    inc.new_document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => "Helvetica",
        "Encoding" => "Identity-H",
        "DescendantFonts" => vec![Object::Reference(cid_font)],
        "ToUnicode" => Object::Reference(to_unicode),
    })
}

/// Ajoute la police aux ressources de la page (en recopiant dans la révision ce qui doit l'être).
fn add_font_resource(inc: &mut IncrementalDocument, page_id: ObjectId, name: &str, font_id: ObjectId) -> Result<()> {
    let resources = inc.get_or_create_resources(page_id)?.as_dict_mut()?;
    let fonts_ref = match resources.get(b"Font") {
        Ok(Object::Reference(id)) => Some(*id),
        Ok(Object::Dictionary(_)) => None,
        _ => {
            resources.set("Font", Dictionary::new());
            None
        }
    };
    let fonts = match fonts_ref {
        Some(id) => {
            inc.opt_clone_object_to_new_document(id)?;
            inc.new_document.get_object_mut(id)?.as_dict_mut()?
        }
        None => inc.get_or_create_resources(page_id)?.as_dict_mut()?.get_mut(b"Font")?.as_dict_mut()?,
    };
    fonts.set(name, Object::Reference(font_id));
    Ok(())
}

/// Lit les octets décompressés d'un objet de flux (`Contents`).
fn stream_bytes(inc: &IncrementalDocument, obj: &Object) -> Option<Vec<u8>> {
    let stream = match obj {
        Object::Reference(id) => inc
            .new_document
            .get_object(*id)
            .or_else(|_| inc.get_prev_documents().get_object(*id))
            .ok()
            .and_then(|o| o.as_stream().ok())?,
        Object::Stream(s) => s,
        _ => return None,
    };
    stream.decompressed_content().ok().or_else(|| Some(stream.content.clone()))
}

/// Vrai si le flux est une ancienne couche OCR invisible (`3 Tr` + `/DawalOCR`, sans texte visible).
fn is_old_dawal_ocr_stream(inc: &IncrementalDocument, obj: &Object) -> bool {
    let Some(bytes) = stream_bytes(inc, obj) else { return false };
    let text = String::from_utf8_lossy(&bytes);
    text.contains("/DawalOCR ")
        && text.contains("3 Tr")
        && !text.contains("0 Tr")
        && !text.contains("/DawalScan")
        && !text.contains(" Do")
}

/// Vrai si le flux est uniquement notre enveloppe d'ouverture `q\n`.
fn is_bare_q_opener(inc: &IncrementalDocument, obj: &Object) -> bool {
    let Some(bytes) = stream_bytes(inc, obj) else { return false };
    bytes.iter().filter(|b| !b.is_ascii_whitespace()).eq(b"q".iter())
}

/// Écrit les couches OCR dans une mise à jour incrémentale.
///
/// Le contenu existant est encadré par `q … Q` (flux ajouté en tête), la couche OCR
/// commence par un unique `Q` : elle part donc toujours de l'état graphique initial de la
/// page, quel que soit le contenu d'origine. Lors d'un passage en mode modifiable sur une
/// page qui contenait déjà une couche invisible `DawalOCR`, celle-ci (et son `q` apparié)
/// est retirée de `/Contents` pour éviter les doublons de recherche.
fn add_text_layers(
    data: &[u8],
    layers: &[PageLayer],
    edit_plans: Option<&crate::scan_edit::ScanFontPlans>,
) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let font_id = layers.iter().any(|l| l.ocr_font).then(|| add_ocr_font(&mut inc));
    let edit_regular_id = match edit_plans.filter(|p| !p.regular.is_empty() && layers.iter().any(|l| l.edit_regular_font)) {
        Some(plans) => Some(plans.regular.build(&mut inc.new_document).map_err(DawalError::Edit)?),
        None => None,
    };
    let edit_bold_id = match edit_plans.filter(|p| !p.bold.is_empty() && layers.iter().any(|l| l.edit_bold_font)) {
        Some(plans) => Some(plans.bold.build(&mut inc.new_document).map_err(DawalError::Edit)?),
        None => None,
    };
    let open_id = inc.new_document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));

    for layer in layers {
        let page_id = page_ids[layer.index];
        let mut stream = Stream::new(Dictionary::new(), layer.content.clone());
        let _ = stream.compress();
        let layer_id = inc.new_document.add_object(stream);

        inc.opt_clone_object_to_new_document(page_id)?;
        let mut existing: Vec<Object> = {
            let page = inc.new_document.get_dictionary(page_id)?;
            match page.get(b"Contents") {
                Ok(Object::Reference(id)) => match inc.get_prev_documents().get_object(*id) {
                    Ok(Object::Array(items)) => items.clone(),
                    _ => match inc.new_document.get_object(*id) {
                        Ok(Object::Array(items)) => items.clone(),
                        _ => vec![Object::Reference(*id)],
                    },
                },
                Ok(Object::Array(items)) => items.clone(),
                _ => Vec::new(),
            }
        };
        // Si on ajoute une couche modifiable, retirer une éventuelle ancienne couche OCR
        // invisible (`3 Tr`) de Dawal ainsi que son `q\n` d'ouverture apparié.
        if layer.edit_regular_font || layer.edit_bold_font {
            let mut removed_ocr = 0usize;
            existing.retain(|obj| {
                if is_old_dawal_ocr_stream(&inc, obj) {
                    removed_ocr += 1;
                    false
                } else {
                    true
                }
            });
            while removed_ocr > 0 && existing.first().is_some_and(|obj| is_bare_q_opener(&inc, obj)) {
                existing.remove(0);
                removed_ocr -= 1;
            }
        }
        let mut contents = Vec::with_capacity(existing.len() + 2);
        contents.push(Object::Reference(open_id));
        contents.extend(existing);
        contents.push(Object::Reference(layer_id));
        if let (true, Some(id)) = (layer.ocr_font, font_id) {
            add_font_resource(&mut inc, page_id, FONT_RESOURCE, id)?;
        }
        if let (true, Some(id)) = (layer.edit_regular_font, edit_regular_id) {
            add_font_resource(&mut inc, page_id, crate::scan_edit::EDIT_FONT_RESOURCE, id)?;
        }
        if let (true, Some(id)) = (layer.edit_bold_font, edit_bold_id) {
            add_font_resource(&mut inc, page_id, crate::scan_edit::EDIT_FONT_BOLD_RESOURCE, id)?;
        }
        let page = inc.new_document.get_object_mut(page_id)?.as_dict_mut()?;
        page.set("Contents", Object::Array(contents));
    }
    let mut out = Vec::with_capacity(data.len() + 16 * 1024);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextIndex;

    #[test]
    fn cid_hex_encode_unicode() {
        assert_eq!(cid_hex("Aé"), "<004100E9>");
        assert_eq!(cid_hex("ب"), "<0628>");
    }

    #[test]
    fn couche_sans_ocr_ajoutee_et_trouvee() {
        // Page vierge + mots « reconnus » fictifs : la recherche doit les retrouver au bon endroit.
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => content,
            "Resources" => Dictionary::new(),
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut data = Vec::new();
        doc.save_to(&mut data).unwrap();

        let words = vec![
            OcrWord {
                text: "Bonjour".into(),
                rect: TextRect { x: 100.0, y: 200.0, width: 120.0, height: 20.0 },
                confidence: 0.9,
                line: 0,
            },
            OcrWord {
                text: "monde".into(),
                rect: TextRect { x: 235.0, y: 200.0, width: 90.0, height: 20.0 },
                confidence: 0.9,
                line: 0,
            },
        ];
        let pdf = load_pdf(&data).unwrap();
        let to_user = pdf.pages()[0].initial_transform(true).to_kurbo().inverse();
        let mut content = b"Q\n".to_vec();
        content.extend(text_layer(&words, to_user));
        let layer = PageLayer {
            index: 0,
            content,
            ocr_font: true,
            edit_regular_font: false,
            edit_bold_font: false,
        };
        let out = add_text_layers(&data, &[layer], None).unwrap();
        assert!(out.starts_with(&data), "mise à jour incrémentale attendue");

        let index = TextIndex::extract(Arc::new(out)).unwrap();
        let text = index.pages[0].text();
        assert_eq!(text.trim(), "Bonjour monde");
        let m = crate::matcher::Matcher::new("bonjour monde", &Default::default()).unwrap();
        let hits = index.search(&m, 10);
        assert_eq!(hits.len(), 1);
        let r = hits[0].rects[0];
        assert!((r.x - 100.0).abs() < 1.0 && (r.y - 200.0).abs() < 1.0, "{r:?}");
        assert!((r.x + r.width - 325.0).abs() < 2.0 && (r.height - 20.0).abs() < 1.0, "{r:?}");
    }
}
