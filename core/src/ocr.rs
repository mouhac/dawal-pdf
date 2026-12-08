//! Reconnaissance de texte (OCR) des pages scannées, façon « Rendre le texte modifiable ».
//!
//! 1. La page est rendue en image (~300 DPI) par hayro, sans passer par le PNG.
//! 2. Le moteur [ocrs](https://github.com/robertknight/ocrs) (Rust pur, runtime rten) détecte
//!    les mots puis reconnaît chaque ligne.
//! 3. Une couche de texte **invisible** (`3 Tr`) est ajoutée par mise à jour incrémentale :
//!    chaque mot est placé exactement sur son image (taille de police = hauteur du mot,
//!    mise à l'échelle horizontale `Tz` = largeur du mot). La recherche et la sélection
//!    tombent ainsi au bon endroit, et l'aspect de la page ne change pas.
//!
//! Les modèles (`text-detection.onnx`, `text-recognition.onnx`, ~12 Mo au total) ne sont
//! pas embarqués : ils sont cherchés dans [`models_dir`] et téléchargés uniquement sur
//! demande explicite ([`download_ocr_models`]).
//!
//! Limite actuelle : les modèles ocrs ne reconnaissent que l'alphabet latin **sans accents**
//! (ASCII). L'arabe, par exemple, n'est pas reconnu.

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
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};

use crate::error::{DawalError, Result, io_err};
use crate::text::TextRect;

/// Résolution de rendu des pages avant reconnaissance.
pub const OCR_DPI: f32 = 300.0;

/// Nom de la police ajoutée aux ressources des pages pour la couche invisible.
const FONT_RESOURCE: &str = "DawalOCR";

/// Un fichier de modèle OCR.
#[derive(Debug, Clone, Copy)]
pub struct OcrModelFile {
    pub name: &'static str,
    pub url: &'static str,
    /// Taille attendue en octets (vérifiée après téléchargement).
    pub size: u64,
}

/// Modèles ocrs officiels (entraînés sur HierText, CC-BY-SA 4.0), hébergés par l'auteur d'ocrs.
pub const OCR_MODELS: [OcrModelFile; 2] = [
    OcrModelFile {
        name: "text-detection.onnx",
        url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx",
        size: 2_499_479,
    },
    OcrModelFile {
        name: "text-recognition.onnx",
        url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx",
        size: 9_713_177,
    },
];

/// Alphabet du modèle de reconnaissance ocrs (doit rester identique à celui d'ocrs 0.14).
const OCRS_ALPHABET: &str = " 0123456789!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~EABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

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

fn has_models(dir: &Path) -> bool {
    OCR_MODELS.iter().all(|m| dir.join(m.name).is_file())
}

/// Dossier des modèles : le premier qui les contient tous, sinon celui où les télécharger.
pub fn models_dir() -> PathBuf {
    let dirs = model_search_dirs();
    dirs.iter().find(|d| has_models(d)).cloned().unwrap_or_else(|| dirs[0].clone())
}

/// Les modèles OCR sont-ils présents (l'OCR est-il utilisable hors ligne) ?
pub fn ocr_models_available() -> bool {
    has_models(&models_dir())
}

/// Télécharge les modèles manquants dans `dir` (par défaut [`models_dir`]).
///
/// `progress(nom, reçus, total)` est appelé régulièrement. Chaque fichier est écrit dans un
/// fichier temporaire puis renommé : une coupure réseau ne laisse jamais de modèle tronqué.
/// Renvoie le dossier utilisé.
pub fn download_ocr_models(dir: Option<&Path>, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<PathBuf> {
    let dir = dir.map(Path::to_path_buf).unwrap_or_else(models_dir);
    std::fs::create_dir_all(&dir).map_err(io_err(&dir))?;
    let agent = http_agent()?;
    for model in OCR_MODELS {
        let target = dir.join(model.name);
        if target.metadata().is_ok_and(|m| m.len() == model.size) {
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
        if received != model.size {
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
        .timeout_recv_body(Some(std::time::Duration::from_secs(60)))
        .build();
    Ok(config.into())
}

/// Moteur chargé (les modèles ne sont lus qu'une fois par processus).
struct Engine {
    ocr: OcrEngine,
    /// Second exemplaire du modèle de reconnaissance, pour calculer la confiance par mot
    /// (ocrs ne l'expose pas).
    recognition: rten::Model,
}

static ENGINE: Mutex<Option<Arc<Engine>>> = Mutex::new(None);

fn engine() -> Result<Arc<Engine>> {
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = guard.as_ref() {
        return Ok(e.clone());
    }
    let dir = models_dir();
    if !has_models(&dir) {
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
    let ocr = OcrEngine::new(OcrEngineParams {
        detection_model: Some(load(OCR_MODELS[0].name)?),
        recognition_model: Some(load(OCR_MODELS[1].name)?),
        ..Default::default()
    })
    .map_err(|e| DawalError::EngineUnavailable(format!("moteur OCR : {e}")))?;
    let engine = Arc::new(Engine { ocr, recognition: load(OCR_MODELS[1].name)? });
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

/// Reconnaît le texte d'une image RGB ou RGBA (`channels` = 3 ou 4).
/// Les rectangles renvoyés sont en pixels de l'image.
pub fn recognize_image(pixels: &[u8], width: u32, height: u32) -> Result<Vec<OcrWord>> {
    let engine = engine()?;
    let err = |e: &dyn std::fmt::Display| DawalError::Render(format!("OCR : {e}"));
    let source = ImageSource::from_bytes(pixels, (width, height)).map_err(|e| err(&e))?;
    let input = engine.ocr.prepare_input(source).map_err(|e| err(&e))?;
    let word_rects = engine.ocr.detect_words(&input).map_err(|e| err(&e))?;
    let line_rects = engine.ocr.find_text_lines(&input, &word_rects);
    let lines = engine.ocr.recognize_text(&input, &line_rects).map_err(|e| err(&e))?;

    let mut words = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(line) = line else { continue };
        let line_words: Vec<_> = line.words().collect();
        if line_words.is_empty() {
            continue;
        }
        let confidences = engine
            .ocr
            .prepare_recognition_input(&input, &line_rects[index])
            .ok()
            .and_then(|img| word_confidences(&engine.recognition, img.view()))
            .filter(|c| c.len() == line_words.len());
        for (i, word) in line_words.iter().enumerate() {
            let text = word.to_string();
            let r = word.bounding_rect();
            let confidence = confidences.as_ref().map_or(0.5, |c| c[i]);
            if is_noise(&text, confidence) {
                continue;
            }
            words.push(OcrWord {
                text,
                rect: TextRect {
                    x: r.left() as f32,
                    y: r.top() as f32,
                    width: r.width().max(1) as f32,
                    height: r.height().max(1) as f32,
                },
                confidence,
                line: index,
            });
        }
    }
    Ok(words)
}

/// Bruit typique des scans (trames de sécurité, taches) : lettres isolées ou mots dont le
/// modèle lui-même doute fortement. On ne les ajoute pas à la couche texte.
fn is_noise(text: &str, confidence: f32) -> bool {
    confidence < 0.25 || (text.chars().count() <= 2 && confidence < 0.5)
}

/// Confiance par mot d'une ligne : décodage CTC glouton du modèle de reconnaissance, puis
/// moyenne des probabilités des lettres retenues, mot par mot.
fn word_confidences(model: &rten::Model, line: NdTensorView<f32, 2>) -> Option<Vec<f32>> {
    let [h, w] = line.shape();
    let input: NdTensor<f32, 4> = line.to_tensor().into_shape([1, 1, h, w]);
    let output = model.run_one(input.into(), None).ok()?;
    let seq: NdTensor<f32, 3> = output.try_into().ok()?; // [seq, batch, classe]
    let alphabet: Vec<char> = OCRS_ALPHABET.chars().collect();
    let mut words: Vec<Vec<f32>> = vec![Vec::new()];
    let mut prev = 0usize;
    for t in 0..seq.size(0) {
        let row = seq.slice((t, 0));
        let (best, logp) = row
            .iter()
            .enumerate()
            .fold((0usize, f32::NEG_INFINITY), |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc });
        if best != 0 && best != prev {
            // Classe 0 = « blanc » CTC ; les suivantes suivent l'alphabet.
            match alphabet.get(best - 1) {
                Some(' ') => words.push(Vec::new()),
                Some(_) => words.last_mut()?.push(logp.exp()),
                None => {}
            }
        }
        prev = best;
    }
    let out: Vec<f32> = words
        .into_iter()
        .filter(|w| !w.is_empty())
        .map(|w| w.iter().sum::<f32>() / w.len() as f32)
        .collect();
    Some(out)
}

/// Reconnaît le texte d'une page du PDF (rendue à `dpi`). Rectangles en points PDF,
/// origine en haut à gauche de la page affichée.
pub fn ocr_page(pdf: &Pdf, index: usize, dpi: f32) -> Result<OcrPage> {
    let start = Instant::now();
    let pixels = render_page_pixels(pdf, index, dpi / 72.0)?;
    let mut words = recognize_image(&pixels.rgba, pixels.width, pixels.height)?;
    let fx = pixels.scale;
    for w in &mut words {
        w.rect = TextRect { x: w.rect.x / fx, y: w.rect.y / fx, width: w.rect.width / fx, height: w.rect.height / fx };
    }
    Ok(OcrPage { page: index, words, millis: start.elapsed().as_millis() as u64 })
}

fn load_pdf(data: &[u8]) -> Result<Pdf> {
    Pdf::new(Arc::new(data.to_vec())).map_err(|e| match e {
        LoadPdfError::Decryption(_) => DawalError::Encrypted,
        LoadPdfError::Invalid => DawalError::InvalidPdf,
    })
}

/// Lance l'OCR sur les pages `pages` (à partir de 0) et ajoute la couche de texte invisible.
///
/// `progress(faites, total)` est appelé avant chaque page puis à la fin.
///
/// Renvoie le nouveau PDF (mise à jour incrémentale : les octets d'origine sont conservés
/// tels quels, une éventuelle signature reste vérifiable sur sa révision) et le bilan.
pub fn ocr_document(
    data: &[u8],
    pages: &[usize],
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

    let mut layers: Vec<(usize, Vec<u8>)> = Vec::new();
    for (done, &index) in targets.iter().enumerate() {
        progress(done, targets.len());
        let page = ocr_page(&pdf, index, OCR_DPI)?;
        let to_user = pdf.pages()[index].initial_transform(true).to_kurbo().inverse();
        if !page.words.is_empty() {
            layers.push((index, text_layer(&page.words, to_user)));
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
    let bytes = add_text_layers(data, &layers)?;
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
    let mut out = String::from("Q\nq\nBT\n3 Tr\n");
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
        // Espace entre deux mots d'une même ligne : étiré jusqu'au mot suivant, pour que
        // l'extraction de texte et la recherche de plusieurs mots fonctionnent.
        if let Some(next) = words.get(i + 1).filter(|n| n.line == w.line) {
            let gap = (next.rect.x - (w.rect.x + w.rect.width)) as f64;
            let space_natural = GLYPH_WIDTH / 1000.0 * size;
            let tz_gap = (100.0 * gap / space_natural).max(1.0);
            out.push_str(&format!("{} Tz\n<0020> Tj\n", fmt(tz_gap)));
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
fn add_font_resource(inc: &mut IncrementalDocument, page_id: ObjectId, font_id: ObjectId) -> Result<()> {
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
    fonts.set(FONT_RESOURCE, Object::Reference(font_id));
    Ok(())
}

/// Écrit les couches invisibles dans une mise à jour incrémentale.
///
/// Le contenu existant est encadré par `q … Q` (flux ajouté en tête), la couche OCR
/// commence par `Q` : elle part donc toujours de l'état graphique initial de la page,
/// quel que soit le contenu d'origine.
fn add_text_layers(data: &[u8], layers: &[(usize, Vec<u8>)]) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let font_id = add_ocr_font(&mut inc);
    let open_id = inc.new_document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));

    for (index, content) in layers {
        let page_id = page_ids[*index];
        let mut stream = Stream::new(Dictionary::new(), content.clone());
        let _ = stream.compress();
        let layer_id = inc.new_document.add_object(stream);

        inc.opt_clone_object_to_new_document(page_id)?;
        let existing: Vec<Object> = {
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
        let mut contents = Vec::with_capacity(existing.len() + 2);
        contents.push(Object::Reference(open_id));
        contents.extend(existing);
        contents.push(Object::Reference(layer_id));
        add_font_resource(&mut inc, page_id, font_id)?;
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
        let out = add_text_layers(&data, &[(0, text_layer(&words, to_user))]).unwrap();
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
