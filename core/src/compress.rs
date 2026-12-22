//! Compression et optimisation de PDF en Rust pur.
//!
//! Fonctionne sur les PDF normaux **et** les PDF scannés / OCR (JPEG, PNG/Flate avec
//! prédicteurs, JPEG2000 `JPXDecode`, CMYK/YCCK, `ICCBased`, `CalRGB`/`CalGray`,
//! `Indexed`, scans MRC avec masque 1-bit `JBIG2`/`CCITT`) tout en préservant 100 %
//! des pages, du texte, de la couche OCR consultable, des signets et des liens.
//!
//! Trois niveaux adaptés aux usages courants :
//! - [`CompressLevel::Lossless`] : aucune perte visuelle (recompression Flate niveau maximal,
//!   dédoublonnage des images/polices identiques, suppression des objets orphelins et des
//!   miniatures `/Thumb`, fusion des mises à jour incrémentales).
//! - [`CompressLevel::Balanced`] : en plus du sans perte, rééchantillonnage parallèle des
//!   images dépassant 150 DPI (JPEG qualité 75) uniquement si le gain dépasse 5 %. Sur les
//!   scans MRC, les masques texte 1-bit (`JBIG2`/`CCITT`) restent 100 % intacts pour une
//!   netteté de texte maximale.
//! - [`CompressLevel::Strong`] : images ramenées à 100 DPI (JPEG qualité 55) + aplatissement
//!   intelligent des couches raster MRC lourdes (125 DPI, q42) en conservant intacte la couche
//!   OCR invisible `3 Tr`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::hayro_interpret::{InterpreterSettings, RenderContent};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use hayro_jpeg2000::{ColorSpace as JpxColorSpace, DecodeSettings, DecoderContext, Image as JpxImage};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, GrayImage, RgbImage};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Error as LoError, Object, ObjectId, Stream, dictionary};
use rayon::prelude::*;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace as JpegColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::error::{DawalError, Result, io_err};

/// Niveau de compression souhaité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressLevel {
    /// Sans perte : aucune altération des images ni du texte.
    Lossless,
    /// Équilibré : images ramenées à 150 DPI, JPEG qualité 75 (recommandé).
    Balanced,
    /// Maximum : images ramenées à 100 DPI, JPEG qualité 55 (+ aplatissement MRC net).
    Strong,
}

/// Options de compression d'un PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressOptions {
    pub level: CompressLevel,
    /// Retire les métadonnées XMP (`/Metadata`), `/Info` et données privées (`/PieceInfo`).
    pub strip_metadata: bool,
}

impl Default for CompressOptions {
    fn default() -> Self {
        Self { level: CompressLevel::Balanced, strip_metadata: false }
    }
}

/// Bilan d'une compression.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompressReport {
    pub original_bytes: u64,
    pub compressed_bytes: u64,
    pub images_optimized: usize,
    pub streams_recompressed: usize,
    pub duplicates_removed: usize,
}

impl CompressReport {
    pub fn saved_bytes(&self) -> u64 {
        self.original_bytes.saturating_sub(self.compressed_bytes)
    }

    pub fn saved_percent(&self) -> f32 {
        if self.original_bytes == 0 {
            0.0
        } else {
            self.saved_bytes() as f32 * 100.0 / self.original_bytes as f32
        }
    }
}

/// Compresse un PDF en mémoire.
pub fn compress_pdf_bytes(data: &[u8], options: &CompressOptions) -> Result<(Vec<u8>, CompressReport)> {
    let original_bytes = data.len() as u64;
    let mut doc = Document::load_mem(data).map_err(|e| match e {
        LoError::Decryption(_) | LoError::InvalidPassword => DawalError::Encrypted,
        other => DawalError::Structure(other),
    })?;
    // Refuser aussi les PDF chiffrés avec mot de passe propriétaire seul (auto-déchiffrés par lopdf).
    if doc.is_encrypted() || doc.encryption_state.is_some() {
        return Err(DawalError::Encrypted);
    }

    let mut report = CompressReport { original_bytes, ..Default::default() };

    // 1. Calcul de la taille d'affichage maximale de chaque objet image selon ses propres axes
    //    (largeur/hauteur locales issues de la CTM, insensible aux rotations 90°/270°), en
    //    descendant aussi dans les Form XObjects.
    let max_display_pt = if options.level != CompressLevel::Lossless {
        collect_image_display_extents(&doc)
    } else {
        HashMap::new()
    };

    // 2. Optimisation parallèle des images (modes Équilibré et Maximum).
    if let Some((target_dpi, max_fallback_px, jpeg_quality)) = match options.level {
        CompressLevel::Lossless => None,
        CompressLevel::Balanced => Some((150.0, 1800u32, 75u8)),
        CompressLevel::Strong => Some((100.0, 1200u32, 55u8)),
    } {
        // Ne jamais réencoder les objets utilisés comme /SMask ou /Mask d'une autre image :
        // ils définissent la transparence ou la forme exacte des glyphes (ex. JBIG2 1-bit).
        let mut mask_ids: HashSet<ObjectId> = HashSet::new();
        for obj in doc.objects.values() {
            let dict = match obj {
                Object::Stream(s) => Some(&s.dict),
                Object::Dictionary(d) => Some(d),
                _ => None,
            };
            if let Some(d) = dict {
                for key in [b"SMask".as_slice(), b"Mask".as_slice()] {
                    if let Ok(Object::Reference(mid)) = d.get(key) {
                        mask_ids.insert(*mid);
                    }
                }
            }
        }

        let jobs: Vec<ImageJob> = doc
            .objects
            .iter()
            .filter_map(|(&id, obj)| {
                if mask_ids.contains(&id) {
                    return None;
                }
                let Object::Stream(s) = obj else { return None };
                let is_img = s.dict.get_deref(b"Subtype", &doc).and_then(Object::as_name).is_ok_and(|n| n == b"Image");
                if !is_img {
                    return None;
                }
                prepare_image_job(&doc, id, s, max_display_pt.get(&id).copied(), target_dpi, max_fallback_px, jpeg_quality)
            })
            .collect();

        let results: Vec<OptimizedImage> = jobs.into_par_iter().filter_map(process_image_job).collect();
        for res in results {
            if let Ok(Object::Stream(s)) = doc.get_object_mut(res.id) {
                s.dict.set("Width", Object::Integer(res.width as i64));
                s.dict.set("Height", Object::Integer(res.height as i64));
                if let Some(cs_name) = res.new_colorspace {
                    s.dict.set("ColorSpace", Object::Name(cs_name.as_bytes().to_vec()));
                }
                s.dict.set("BitsPerComponent", Object::Integer(8));
                s.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
                s.dict.remove(b"DecodeParms");
                s.dict.remove(b"Decode");
                s.set_content(res.jpeg);
                report.images_optimized += 1;
            }
        }
    }

    // 2b. En mode Maximum, si des pages purement scannées MRC restent alourdies par un gros
    //     masque JBIG2/CCITT (>= 10 Ko, total page >= 25 Ko) même après optimisation des couches
    //     couleur, on les aplatit en un seul JPEG lisible (125 DPI, q42) uniquement si cela réduit
    //     encore la taille de la page d'au moins 15 % — tout en gardant intacte la couche OCR `3 Tr`.
    if options.level == CompressLevel::Strong {
        report.images_optimized += flatten_heavy_mrc_pages(&mut doc, data);
    }

    // 3. Suppression des miniatures de pages obsolètes (/Thumb) et nettoyage optionnel des métadonnées.
    clean_bloat(&mut doc, options.strip_metadata);

    // 4. Recompression Flate au niveau maximal AVANT le dédoublonnage et le nettoyage :
    //    - deux flux identiques compressés à des niveaux différents deviennent identiques ;
    //    - les objets indirects `/Length` devenus orphelins après `set_content` sont ensuite purgés.
    report.streams_recompressed = recompress_streams(&mut doc);

    // 5. Dédoublonnage des flux ressources strictement identiques (images et programmes de police).
    report.duplicates_removed = deduplicate_resource_streams(&mut doc);

    // 6. Suppression des objets non référencés.
    doc.prune_objects();

    // 7. Renumérotation et écriture propre (flux d'objets compressés PDF 1.5+ type Acrobat Pro,
    //    supprime l'historique des révisions incrémentales et évite de gonfler les PDF modernes).
    doc.renumber_objects();
    let mut out = Vec::with_capacity(data.len());
    if doc.save_modern(&mut out).is_err() {
        out.clear();
        doc.save_to(&mut out).map_err(|e| DawalError::Edit(format!("enregistrement impossible : {e}")))?;
    }

    // Ne jamais grossir un fichier déjà optimal (sauf si l'utilisateur a explicitement
    // demandé le retrait des métadonnées).
    if !options.strip_metadata && out.len() >= data.len() {
        return Ok((
            data.to_vec(),
            CompressReport {
                original_bytes,
                compressed_bytes: original_bytes,
                images_optimized: 0,
                streams_recompressed: 0,
                duplicates_removed: 0,
            },
        ));
    }

    report.compressed_bytes = out.len() as u64;
    Ok((out, report))
}

/// Compresse le fichier `input` et écrit le résultat dans `output`.
pub fn compress_pdf(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
    options: &CompressOptions,
) -> Result<CompressReport> {
    let input = input.as_ref();
    let output = output.as_ref();
    let data = std::fs::read(input).map_err(io_err(input))?;
    let (compressed, report) = compress_pdf_bytes(&data, options)?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    std::fs::write(output, &compressed).map_err(io_err(output))?;
    Ok(report)
}

/// Mesure, pour chaque image XObject placée dans le document (pages et Form XObjects),
/// la taille maximale affichée en points PDF selon les **propres axes de l'image**
/// (`hypot(a, b)` pour l'axe X de l'image, `hypot(c, d)` pour l'axe Y).
/// Ainsi une image pivotée de 90° ou 270° garde son vrai rapport largeur/hauteur.
fn collect_image_display_extents(doc: &Document) -> HashMap<ObjectId, (f64, f64)> {
    let mut out: HashMap<ObjectId, (f64, f64)> = HashMap::new();
    for page_id in doc.get_pages().into_values() {
        let xobjects = page_xobjects(doc, page_id);
        let content_bytes = doc.get_page_content(page_id);
        let mut active_forms = HashSet::new();
        walk_content_for_images(doc, &content_bytes, &xobjects, Affine::IDENTITY, &mut active_forms, &mut out);
    }
    out
}

fn walk_content_for_images(
    doc: &Document,
    content_bytes: &[u8],
    xobjects: &HashMap<Vec<u8>, ObjectId>,
    initial_ctm: Affine,
    active_forms: &mut HashSet<ObjectId>,
    out: &mut HashMap<ObjectId, (f64, f64)>,
) {
    let Ok(content) = Content::decode(content_bytes) else { return };
    let mut ctm = initial_ctm;
    let mut stack: Vec<Affine> = Vec::new();
    let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));

    for op in &content.operations {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or(initial_ctm),
            "cm" => {
                let f = |k: usize| op.operands.get(k).and_then(num);
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(g)) = (f(0), f(1), f(2), f(3), f(4), f(5)) {
                    ctm *= Affine::new([a, b, c, d, e, g]);
                }
            }
            "Do" => {
                let Some(Object::Name(name)) = op.operands.first() else { continue };
                let Some(&id) = xobjects.get(name) else { continue };
                let Ok(Object::Stream(stream)) = doc.get_object(id) else { continue };
                let subtype = stream.dict.get_deref(b"Subtype", doc).and_then(Object::as_name).ok();
                match subtype {
                    Some(b"Image") => {
                        let c = ctm.as_coeffs();
                        // En PDF, une image est dessinée dans le carré unité [0,1]×[0,1] :
                        // les images des vecteurs unitaires (1,0) et (0,1) donnent les dimensions
                        // exactes affichées selon les axes propres de l'image.
                        let img_w_pt = c[0].hypot(c[1]);
                        let img_h_pt = c[2].hypot(c[3]);
                        let entry = out.entry(id).or_insert((0.0, 0.0));
                        entry.0 = entry.0.max(img_w_pt);
                        entry.1 = entry.1.max(img_h_pt);
                    }
                    Some(b"Form") => {
                        if active_forms.len() >= 16 || !active_forms.insert(id) {
                            continue;
                        }
                        let form_matrix = stream
                            .dict
                            .get_deref(b"Matrix", doc)
                            .and_then(Object::as_array)
                            .ok()
                            .filter(|a| a.len() == 6)
                            .and_then(|a| {
                                Some(Affine::new([
                                    num(&a[0])?,
                                    num(&a[1])?,
                                    num(&a[2])?,
                                    num(&a[3])?,
                                    num(&a[4])?,
                                    num(&a[5])?,
                                ]))
                            })
                            .unwrap_or(Affine::IDENTITY);
                        let form_xobjects = dict_xobjects(doc, &stream.dict);
                        let sub_xobjects = if form_xobjects.is_empty() { xobjects } else { &form_xobjects };
                        if let Ok(bytes) = stream.decompressed_content().or_else(|_| Ok::<_, LoError>(stream.content.clone())) {
                            walk_content_for_images(doc, &bytes, sub_xobjects, ctm * form_matrix, active_forms, out);
                        }
                        active_forms.remove(&id);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn page_xobjects(doc: &Document, page_id: ObjectId) -> HashMap<Vec<u8>, ObjectId> {
    let mut out = HashMap::new();
    let Ok((own, inherited)) = doc.get_page_resources(page_id) else { return out };
    let mut dicts: Vec<&Dictionary> = own.into_iter().collect();
    dicts.extend(inherited.iter().filter_map(|id| doc.get_dictionary(*id).ok()));
    for res in dicts {
        let Ok(xo) = res.get_deref(b"XObject", doc).and_then(Object::as_dict) else { continue };
        for (name, obj) in xo.iter() {
            if let Ok(id) = obj.as_reference() {
                out.entry(name.clone()).or_insert(id);
            }
        }
    }
    out
}

fn dict_xobjects(doc: &Document, form_dict: &Dictionary) -> HashMap<Vec<u8>, ObjectId> {
    let mut out = HashMap::new();
    let Ok(res) = form_dict.get_deref(b"Resources", doc).and_then(Object::as_dict) else { return out };
    let Ok(xo) = res.get_deref(b"XObject", doc).and_then(Object::as_dict) else { return out };
    for (name, obj) in xo.iter() {
        if let Ok(id) = obj.as_reference() {
            out.insert(name.clone(), id);
        }
    }
    out
}

#[derive(Debug, Clone)]
enum ImageColorKind {
    Rgb { keep_colorspace: bool },
    Gray { keep_colorspace: bool },
    Cmyk,
    Indexed { base_channels: u8, lookup: Vec<u8> },
    /// Pour `JPXDecode`, `/ColorSpace` est optionnel en PDF (porté par le flux JP2 lui-même).
    FromJpx,
}

#[derive(Debug, Clone, Copy)]
enum ImageFilterKind {
    Raw,
    Flate,
    Dct { color_transform: Option<u8> },
    Jpx,
}

struct ImageJob {
    id: ObjectId,
    width: u32,
    height: u32,
    color: ImageColorKind,
    filter: ImageFilterKind,
    raw_len: usize,
    /// Octets bruts du flux (pour Raw/DCT/JPX) ou déjà décompressés (pour Flate avec prédicteurs).
    data: Vec<u8>,
    target_w: u32,
    target_h: u32,
    jpeg_quality: u8,
}

struct OptimizedImage {
    id: ObjectId,
    width: u32,
    height: u32,
    /// `None` si l'on conserve le `/ColorSpace` existant (`ICCBased` / `CalRGB` / `CalGray`).
    new_colorspace: Option<&'static str>,
    jpeg: Vec<u8>,
}

/// Résout l'espace colorimétrique d'une image vers un format gérable sans dérive chromatique.
fn resolve_color_kind(doc: &Document, dict: &Dictionary, is_jpx: bool) -> Option<ImageColorKind> {
    let Ok(resolved) = dict.get_deref(b"ColorSpace", doc) else {
        return is_jpx.then_some(ImageColorKind::FromJpx);
    };
    resolve_color_obj(doc, resolved)
}

fn resolve_color_obj(doc: &Document, obj: &Object) -> Option<ImageColorKind> {
    match obj {
        Object::Name(n) if n == b"DeviceRGB" => Some(ImageColorKind::Rgb { keep_colorspace: false }),
        Object::Name(n) if n == b"DeviceGray" => Some(ImageColorKind::Gray { keep_colorspace: false }),
        Object::Name(n) if n == b"DeviceCMYK" => Some(ImageColorKind::Cmyk),
        Object::Array(a) if !a.is_empty() => {
            let name = a[0].as_name().ok()?;
            match name {
                b"DeviceRGB" => Some(ImageColorKind::Rgb { keep_colorspace: false }),
                b"DeviceGray" => Some(ImageColorKind::Gray { keep_colorspace: false }),
                b"DeviceCMYK" => Some(ImageColorKind::Cmyk),
                b"CalRGB" => Some(ImageColorKind::Rgb { keep_colorspace: true }),
                b"CalGray" => Some(ImageColorKind::Gray { keep_colorspace: true }),
                b"ICCBased" => {
                    let icc_ref = a.get(1)?.as_reference().ok()?;
                    let icc_stream = doc.get_object(icc_ref).ok()?.as_stream().ok()?;
                    let n = icc_stream.dict.get_deref(b"N", doc).ok()?.as_i64().ok()?;
                    match n {
                        1 => Some(ImageColorKind::Gray { keep_colorspace: true }),
                        3 => Some(ImageColorKind::Rgb { keep_colorspace: true }),
                        4 => Some(ImageColorKind::Cmyk),
                        _ => None,
                    }
                }
                b"Indexed" if a.len() >= 4 => {
                    let base_obj = match &a[1] {
                        Object::Reference(rid) => doc.get_object(*rid).ok()?,
                        other => other,
                    };
                    let base_channels = match resolve_color_obj(doc, base_obj)? {
                        ImageColorKind::Rgb { .. } => 3u8,
                        ImageColorKind::Gray { .. } => 1u8,
                        _ => return None,
                    };
                    let lookup = match &a[3] {
                        Object::String(bytes, _) => bytes.clone(),
                        Object::Reference(rid) => {
                            let st = doc.get_object(*rid).ok()?.as_stream().ok()?;
                            st.decompressed_content().unwrap_or_else(|_| st.content.clone())
                        }
                        Object::Stream(st) => st.decompressed_content().unwrap_or_else(|_| st.content.clone()),
                        _ => return None,
                    };
                    Some(ImageColorKind::Indexed { base_channels, lookup })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Vérifie si `/Decode` est absent ou égal au tableau par défaut `[0 1 0 1 ...]`.
fn has_non_default_decode(doc: &Document, dict: &Dictionary) -> bool {
    let Ok(dec) = dict.get_deref(b"Decode", doc) else { return false };
    let Ok(arr) = dec.as_array() else { return true };
    if arr.is_empty() || arr.len() % 2 != 0 {
        return true;
    }
    let num = |o: &Object| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64));
    for pair in arr.chunks_exact(2) {
        let (Some(a), Some(b)) = (num(&pair[0]), num(&pair[1])) else { return true };
        if (a - 0.0).abs() > 1e-4 || (b - 1.0).abs() > 1e-4 {
            return true;
        }
    }
    false
}

/// Filtre unique d'un flux (`None` = non compressé, `Some(nom)` = un seul filtre).
/// Renvoie `Err(())` si le flux utilise une chaîne de plusieurs filtres.
fn single_filter<'a>(doc: &'a Document, dict: &'a Dictionary) -> std::result::Result<Option<&'a [u8]>, ()> {
    match dict.get_deref(b"Filter", doc) {
        Err(_) => Ok(None),
        Ok(Object::Name(n)) => Ok(Some(n.as_slice())),
        Ok(Object::Array(a)) if a.is_empty() => Ok(None),
        Ok(Object::Array(a)) if a.len() == 1 => a[0].as_name().map(Some).map_err(|_| ()),
        _ => Err(()),
    }
}

fn extract_dct_color_transform(doc: &Document, dict: &Dictionary) -> Option<u8> {
    let dp = dict.get_deref(b"DecodeParms", doc).ok()?;
    let dp_dict = match dp {
        Object::Dictionary(d) => Some(d),
        Object::Array(a) if a.len() == 1 => match &a[0] {
            Object::Dictionary(d) => Some(d),
            Object::Reference(rid) => doc.get_dictionary(*rid).ok(),
            _ => None,
        },
        _ => None,
    }?;
    dp_dict.get_deref(b"ColorTransform", doc).ok()?.as_i64().ok().and_then(|v| u8::try_from(v).ok())
}

fn prepare_image_job(
    doc: &Document,
    id: ObjectId,
    s: &Stream,
    display_pt: Option<(f64, f64)>,
    target_dpi: f64,
    max_fallback_px: u32,
    jpeg_quality: u8,
) -> Option<ImageJob> {
    let d = &s.dict;
    // Jamais d'ImageMask (masque 1-bit) ni d'image avec /SMask (alpha PNG) ni de /Decode non standard.
    if d.get_deref(b"ImageMask", doc).and_then(Object::as_bool).unwrap_or(false)
        || d.has(b"SMask")
        || has_non_default_decode(doc, d)
    {
        return None;
    }
    // /Mask : un tableau [min max ...] (direct OU indirect) est un masque chroma-key
    // (incompatible JPEG) → ignorer. En revanche, un flux ImageMask explicite (ex. scans
    // MRC JBIG2) est indépendant de la résolution de l'image de couleur (ISO 32000-1 §8.9.6.4) :
    // on peut optimiser la couche couleur tout en laissant le masque texte 1-bit intact !
    let has_explicit_stream_mask = if d.has(b"Mask") {
        match d.get_deref(b"Mask", doc) {
            Ok(Object::Stream(_)) => true,
            _ => return None,
        }
    } else {
        false
    };

    let Ok(filter_name) = single_filter(doc, d) else { return None };
    let is_jpx = filter_name == Some(b"JPXDecode");
    let filter = match filter_name {
        None => ImageFilterKind::Raw,
        Some(b"FlateDecode") => ImageFilterKind::Flate,
        Some(b"DCTDecode") => ImageFilterKind::Dct { color_transform: extract_dct_color_transform(doc, d) },
        Some(b"JPXDecode") => ImageFilterKind::Jpx,
        _ => return None,
    };

    // Pour JPXDecode, BitsPerComponent est optionnel en PDF.
    let bpc = d.get_deref(b"BitsPerComponent", doc).and_then(Object::as_i64).ok();
    if !is_jpx && bpc != Some(8) {
        return None;
    }
    if is_jpx && bpc.is_some_and(|v| v != 8) {
        return None;
    }

    let w_i64 = d.get_deref(b"Width", doc).and_then(Object::as_i64).ok()?;
    let h_i64 = d.get_deref(b"Height", doc).and_then(Object::as_i64).ok()?;
    let (Ok(w), Ok(h)) = (u32::try_from(w_i64), u32::try_from(h_i64)) else { return None };
    if w == 0 || h == 0 || (w < 64 && h < 64) || s.content.len() < 4096 {
        return None;
    }

    let color = resolve_color_kind(doc, d, is_jpx)?;
    // Un espace Indexed sur DCT/JPX ne doit pas contourner la table de palette PDF.
    if matches!(color, ImageColorKind::Indexed { .. })
        && matches!(filter, ImageFilterKind::Dct { .. } | ImageFilterKind::Jpx)
    {
        return None;
    }
    // Pour une image avant-plan MRC masquée par un masque texte 1-bit haute définition, la couche
    // couleur ne porte que la teinte de l'encre (les contours des lettres sont coupés par le masque
    // 1-bit intact) : 55 DPI (Équilibré) / 42 DPI (Maximum) divise sa taille par ~10 sans perte de netteté.
    let effective_dpi = if has_explicit_stream_mask {
        if target_dpi <= 110.0 { 42.0 } else { 55.0 }
    } else {
        target_dpi
    };
    let effective_quality = if has_explicit_stream_mask {
        if jpeg_quality <= 60 { 42 } else { 55 }
    } else {
        jpeg_quality
    };
    let (target_w, target_h) = match display_pt {
        Some((dw, dh)) if dw > 1.0 && dh > 1.0 => {
            let tw = ((dw / 72.0) * effective_dpi).round().clamp(32.0, w as f64) as u32;
            let th = ((dh / 72.0) * effective_dpi).round().clamp(32.0, h as f64) as u32;
            (tw, th)
        }
        _ => {
            let cap = if has_explicit_stream_mask { max_fallback_px.min(600) } else { max_fallback_px };
            (w.min(cap), h.min(cap))
        }
    };

    let data = match filter {
        ImageFilterKind::Flate => s.decompressed_content().ok()?,
        _ => s.content.clone(),
    };

    Some(ImageJob {
        id,
        width: w,
        height: h,
        color,
        filter,
        raw_len: s.content.len(),
        data,
        target_w,
        target_h,
        jpeg_quality: effective_quality,
    })
}

fn cmyk_to_rgb(cmyk: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((cmyk.len() / 4) * 3);
    for px in cmyk.chunks_exact(4) {
        let inv_k = 255u32 - px[3] as u32;
        rgb.push(((255u32 - px[0] as u32) * inv_k / 255) as u8);
        rgb.push(((255u32 - px[1] as u32) * inv_k / 255) as u8);
        rgb.push(((255u32 - px[2] as u32) * inv_k / 255) as u8);
    }
    rgb
}

fn is_visually_grayscale(rgb: &RgbImage) -> bool {
    let (w, h) = (rgb.width(), rgb.height());
    let step_x = (w / 48).max(1);
    let step_y = (h / 48).max(1);
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            let p = rgb.get_pixel(x, y).0;
            let rg = (p[0] as i16 - p[1] as i16).abs();
            let gb = (p[1] as i16 - p[2] as i16).abs();
            if rg > 4 || gb > 4 {
                return false;
            }
            x += step_x;
        }
        y += step_y;
    }
    true
}

fn decode_image_job(job: &ImageJob) -> Option<(DynamicImage, bool)> {
    // Renvoie (image, keep_colorspace)
    match job.filter {
        ImageFilterKind::Raw | ImageFilterKind::Flate => match &job.color {
            ImageColorKind::Gray { keep_colorspace } => {
                let expected = (job.width as usize).checked_mul(job.height as usize)?;
                if job.data.len() != expected {
                    return None;
                }
                let g = GrayImage::from_raw(job.width, job.height, job.data.clone())?;
                Some((DynamicImage::ImageLuma8(g), *keep_colorspace))
            }
            ImageColorKind::Rgb { keep_colorspace } => {
                let expected = (job.width as usize).checked_mul(job.height as usize)?.checked_mul(3)?;
                if job.data.len() != expected {
                    return None;
                }
                let rgb = RgbImage::from_raw(job.width, job.height, job.data.clone())?;
                Some((DynamicImage::ImageRgb8(rgb), *keep_colorspace))
            }
            ImageColorKind::Cmyk => {
                let expected = (job.width as usize).checked_mul(job.height as usize)?.checked_mul(4)?;
                if job.data.len() != expected {
                    return None;
                }
                let rgb_bytes = cmyk_to_rgb(&job.data);
                let rgb = RgbImage::from_raw(job.width, job.height, rgb_bytes)?;
                Some((DynamicImage::ImageRgb8(rgb), false))
            }
            ImageColorKind::Indexed { base_channels, lookup } => {
                let pixels = (job.width as usize).checked_mul(job.height as usize)?;
                if job.data.len() != pixels {
                    return None;
                }
                let bc = *base_channels as usize;
                let mut out = Vec::with_capacity(pixels * bc);
                for &idx in &job.data {
                    let off = (idx as usize) * bc;
                    if off + bc > lookup.len() {
                        return None;
                    }
                    out.extend_from_slice(&lookup[off..off + bc]);
                }
                if *base_channels == 1 {
                    Some((DynamicImage::ImageLuma8(GrayImage::from_raw(job.width, job.height, out)?), false))
                } else {
                    Some((DynamicImage::ImageRgb8(RgbImage::from_raw(job.width, job.height, out)?), false))
                }
            }
            ImageColorKind::FromJpx => None,
        },
        ImageFilterKind::Dct { color_transform } => {
            let mut decoder = JpegDecoder::new_with_options(
                ZCursor::new(&job.data),
                DecoderOptions::default().set_max_width(u16::MAX as usize).set_max_height(u16::MAX as usize),
            );
            decoder.decode_headers().ok()?;
            let input_cs = decoder.input_colorspace()?;
            let (dw, dh) = decoder.dimensions()?;
            if dw as u32 != job.width || dh as u32 != job.height {
                return None;
            }
            // /ColorTransform 0 sur YCbCr 3 canaux (RGB brut sans conversion) ou /ColorTransform 1
            // sur CMYK sans marqueur APP14 (interprétation YCCK par Acrobat) : on s'abstient.
            if (color_transform == Some(0) && input_cs == JpegColorSpace::YCbCr)
                || (color_transform == Some(1) && input_cs == JpegColorSpace::CMYK)
            {
                return None;
            }
            let (out_cs, keep_cs) = match &job.color {
                ImageColorKind::Gray { keep_colorspace } => (JpegColorSpace::Luma, *keep_colorspace),
                ImageColorKind::Rgb { keep_colorspace } => (JpegColorSpace::RGB, *keep_colorspace),
                ImageColorKind::Cmyk => match input_cs {
                    JpegColorSpace::YCCK => (JpegColorSpace::YCCK, false),
                    _ => (JpegColorSpace::CMYK, false),
                },
                _ => return None,
            };
            decoder.set_options(
                DecoderOptions::default()
                    .set_max_width(u16::MAX as usize)
                    .set_max_height(u16::MAX as usize)
                    .jpeg_set_out_colorspace(out_cs),
            );
            let mut pixels = decoder.decode().ok()?;
            match out_cs {
                JpegColorSpace::Luma => {
                    Some((DynamicImage::ImageLuma8(GrayImage::from_raw(job.width, job.height, pixels)?), keep_cs))
                }
                JpegColorSpace::YCCK => {
                    // Formule PDF / Adobe APP14 YCCK identique à hayro-syntax (0 = pas d'encre, 255 = pleine encre).
                    for c in pixels.chunks_exact_mut(4) {
                        let y = c[0] as f32;
                        let cb = c[1] as f32;
                        let cr = c[2] as f32;
                        c[0] = (434.456 - y - 1.402 * cr).clamp(0.0, 255.0) as u8;
                        c[1] = (119.541 - y + 0.344 * cb + 0.714 * cr).clamp(0.0, 255.0) as u8;
                        c[2] = (481.816 - y - 1.772 * cb).clamp(0.0, 255.0) as u8;
                    }
                    let rgb = cmyk_to_rgb(&pixels);
                    Some((DynamicImage::ImageRgb8(RgbImage::from_raw(job.width, job.height, rgb)?), false))
                }
                JpegColorSpace::CMYK => {
                    let rgb = cmyk_to_rgb(&pixels);
                    Some((DynamicImage::ImageRgb8(RgbImage::from_raw(job.width, job.height, rgb)?), false))
                }
                _ => Some((DynamicImage::ImageRgb8(RgbImage::from_raw(job.width, job.height, pixels)?), keep_cs)),
            }
        }
        ImageFilterKind::Jpx => {
            let settings = DecodeSettings {
                resolve_palette_indices: true,
                strict: false,
                target_resolution: Some((job.target_w, job.target_h)),
                cancel: None,
            };
            let jpx = JpxImage::new(&job.data, &settings).ok()?;
            if jpx.has_alpha() {
                return None;
            }
            let jw = jpx.width();
            let jh = jpx.height();
            let jpx_cs = jpx.color_space().clone();
            let mut ctx = DecoderContext::default();
            let decoded = jpx.decode(&mut ctx).ok()?;
            let bitmap = decoded.data_u8().ok()?;
            let keep_cs = matches!(
                job.color,
                ImageColorKind::Rgb { keep_colorspace: true } | ImageColorKind::Gray { keep_colorspace: true }
            );
            let channels = match jpx_cs {
                JpxColorSpace::Gray => 1u8,
                JpxColorSpace::RGB => 3u8,
                JpxColorSpace::CMYK => 4u8,
                JpxColorSpace::Icc { num_channels, .. } | JpxColorSpace::Unknown { num_channels } => num_channels,
            };
            match channels {
                1 => {
                    let g = GrayImage::from_raw(jw, jh, bitmap)?;
                    Some((DynamicImage::ImageLuma8(g), keep_cs))
                }
                3 => {
                    let rgb = RgbImage::from_raw(jw, jh, bitmap)?;
                    Some((DynamicImage::ImageRgb8(rgb), keep_cs))
                }
                4 => {
                    let rgb = RgbImage::from_raw(jw, jh, cmyk_to_rgb(&bitmap))?;
                    Some((DynamicImage::ImageRgb8(rgb), false))
                }
                _ => None,
            }
        }
    }
}

fn process_image_job(job: ImageJob) -> Option<OptimizedImage> {
    let (img, keep_cs) = decode_image_job(&job)?;
    let (cw, ch) = (img.width(), img.height());

    // Ne jamais agrandir ; réduire uniquement si gain ≥ 10 % en pixels par rapport à l'image décodée.
    let processed = if (job.target_w as f64) < (cw as f64) * 0.9 || (job.target_h as f64) < (ch as f64) * 0.9 {
        let nw = job.target_w.min(cw);
        let nh = job.target_h.min(ch);
        img.resize_exact(nw, nh, FilterType::Triangle)
    } else {
        img
    };

    let (nw, nh) = (processed.width(), processed.height());
    let mut jpeg = Vec::with_capacity(job.raw_len.min(256 * 1024));

    let encode_gray = match &processed {
        DynamicImage::ImageLuma8(_) => true,
        DynamicImage::ImageRgb8(rgb) if !keep_cs => is_visually_grayscale(rgb),
        _ => false,
    };

    let (new_colorspace, encode_res) = if encode_gray {
        let gray = processed.to_luma8();
        let res = JpegEncoder::new_with_quality(&mut jpeg, job.jpeg_quality).encode(
            gray.as_raw(),
            nw,
            nh,
            ColorType::L8.into(),
        );
        let cs = if keep_cs && matches!(job.color, ImageColorKind::Gray { .. }) {
            None
        } else {
            Some("DeviceGray")
        };
        (cs, res)
    } else {
        let rgb = processed.to_rgb8();
        let res = JpegEncoder::new_with_quality(&mut jpeg, job.jpeg_quality).encode(
            rgb.as_raw(),
            nw,
            nh,
            ColorType::Rgb8.into(),
        );
        let cs = if keep_cs && matches!(job.color, ImageColorKind::Rgb { .. }) {
            None
        } else {
            Some("DeviceRGB")
        };
        (cs, res)
    };
    if encode_res.is_err() {
        return None;
    }

    // Ne remplacer que si le gain dépasse 5 % (évite toute recompression inutile avec perte).
    if jpeg.len() >= job.raw_len * 95 / 100 {
        return None;
    }

    Some(OptimizedImage { id: job.id, width: nw, height: nh, new_colorspace, jpeg })
}

/// Compte le nombre de références à chaque `ObjectId` dans tout le document (pages + objets).
fn count_object_refs(doc: &Document) -> HashMap<ObjectId, usize> {
    fn walk(obj: &Object, counts: &mut HashMap<ObjectId, usize>) {
        match obj {
            Object::Reference(id) => *counts.entry(*id).or_insert(0) += 1,
            Object::Array(a) => {
                for v in a {
                    walk(v, counts);
                }
            }
            Object::Dictionary(d) => {
                for (_, v) in d.iter() {
                    walk(v, counts);
                }
            }
            Object::Stream(s) => {
                for (_, v) in s.dict.iter() {
                    walk(v, counts);
                }
            }
            _ => {}
        }
    }
    let mut counts = HashMap::new();
    for obj in doc.objects.values() {
        walk(obj, &mut counts);
    }
    for (_, v) in doc.trailer.iter() {
        walk(v, &mut counts);
    }
    counts
}

struct MrcPageCandidate {
    page_index: usize,
    page_id: ObjectId,
    /// Boîte exacte rendue par hayro (`CropBox ∩ MediaBox` : x0, y0, w, h).
    box_rect: (f64, f64, f64, f64),
    /// Noms des XObject images à remplacer dans le flux de la page.
    img_names: HashSet<Vec<u8>>,
    /// Taille cumulée (en octets) des images et de leurs masques sur cette page.
    old_bytes: usize,
    /// Opérations conservées (tout sauf les `Do` des images MRC remplacées : OCR `3 Tr` intact !).
    kept_ops: Vec<Operation>,
}

fn page_rotation(doc: &Document, page_id: ObjectId) -> i64 {
    let mut cur = Some(page_id);
    let mut depth = 0;
    while let Some(id) = cur
        && depth < 16
    {
        depth += 1;
        let Ok(dict) = doc.get_dictionary(id) else { break };
        if let Ok(r) = dict.get_deref(b"Rotate", doc).and_then(Object::as_i64) {
            return r.rem_euclid(360);
        }
        cur = dict.get(b"Parent").and_then(Object::as_reference).ok();
    }
    0
}

/// En mode Maximum (`CompressLevel::Strong`), aplatit les pages purement scannées MRC
/// (fond + avant-plan + lourd masque JBIG2/CCITT, sans texte visible ni tracés vectoriels)
/// en un seul JPEG net (125 DPI, qualité 42), tout en laissant 100 % intacte la couche OCR
/// invisible `3 Tr` et sans jamais graver les `/Annots`.
fn flatten_heavy_mrc_pages(doc: &mut Document, original_data: &[u8]) -> usize {
    let Ok(pdf) = Pdf::new(Arc::new(original_data.to_vec())) else {
        return 0;
    };
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    // Garde-fou B4 : refuser l'aplatissement si lopdf et hayro divergent sur la pagination.
    if pdf.pages().len() != pages.len() {
        return 0;
    }
    let refs = count_object_refs(doc);
    let mut candidates: Vec<MrcPageCandidate> = Vec::new();

    for (page_index, &page_id) in pages.iter().enumerate() {
        if page_rotation(doc, page_id) != 0 {
            continue;
        }
        // Garde-fou B1 : la page doit posséder son propre /Resources (ne jamais masquer
        // un /Resources hérité d'un parent /Pages qui porterait /Font pour la couche OCR).
        let Ok(page_dict) = doc.get_dictionary(page_id) else { continue };
        if page_dict.get_deref(b"Resources", doc).and_then(Object::as_dict).is_err() {
            continue;
        }
        let xobjects = dict_xobjects(doc, page_dict);
        if xobjects.len() < 2 {
            continue;
        }
        // Garde-fou B4 : utiliser exactement la boîte `CropBox ∩ MediaBox` rendue par hayro.
        let Some(hayro_page) = pdf.pages().get(page_index) else { continue };
        let cb = hayro_page.intersected_crop_box();
        let (bw, bh) = (cb.width(), cb.height());
        if bw <= 1.0 || bh <= 1.0 {
            continue;
        }
        let box_rect = (cb.x0, cb.y0, bw, bh);

        let content_bytes = doc.get_page_content(page_id);
        let Ok(content) = Content::decode(&content_bytes) else { continue };

        let mut cur_tr = 0i64;
        let mut tr_stack: Vec<i64> = Vec::new();
        let mut safe = true;
        let mut used_names: HashSet<Vec<u8>> = HashSet::new();
        let mut used_ids: HashSet<ObjectId> = HashSet::new();
        let mut mask_bytes = 0usize;
        let mut kept_ops: Vec<Operation> = Vec::with_capacity(content.operations.len());

        for op in content.operations {
            match op.operator.as_str() {
                "q" => {
                    tr_stack.push(cur_tr);
                    kept_ops.push(op);
                }
                "Q" => {
                    // Garde-fou B4 : rejeter tout `Q` orphelin qui pourrait dépiler notre `q` englobant.
                    let Some(prev_tr) = tr_stack.pop() else {
                        safe = false;
                        break;
                    };
                    cur_tr = prev_tr;
                    kept_ops.push(op);
                }
                "Tr" => {
                    if let Some(v) = op.operands.first().and_then(|o| o.as_i64().ok()) {
                        cur_tr = v;
                    }
                    kept_ops.push(op);
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    // Seul le texte invisible (OCR 3 Tr / 7 Tr) est autorisé.
                    if cur_tr != 3 && cur_tr != 7 {
                        safe = false;
                        break;
                    }
                    kept_ops.push(op);
                }
                // Aucun tracé vectoriel, remplissage, ombrage ou image inline visible.
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "sh" | "BI" => {
                    safe = false;
                    break;
                }
                "Do" => {
                    let Some(Object::Name(name)) = op.operands.first() else {
                        safe = false;
                        break;
                    };
                    let Some(&xid) = xobjects.get(name) else {
                        safe = false;
                        break;
                    };
                    let Ok(Object::Stream(st)) = doc.get_object(xid) else {
                        safe = false;
                        break;
                    };
                    if st.dict.get_deref(b"Subtype", doc).and_then(Object::as_name).ok() != Some(b"Image") {
                        safe = false;
                        break;
                    }
                    if refs.get(&xid).copied().unwrap_or(0) != 1 {
                        safe = false;
                        break;
                    }
                    if let Ok(Object::Reference(mid)) = st.dict.get(b"Mask") {
                        if refs.get(mid).copied().unwrap_or(0) != 1 {
                            safe = false;
                            break;
                        }
                        if let Ok(Object::Stream(ms)) = doc.get_object(*mid) {
                            let mf = single_filter(doc, &ms.dict).ok().flatten();
                            if matches!(mf, Some(b"JBIG2Decode" | b"CCITTFaxDecode")) {
                                mask_bytes += ms.content.len();
                                used_ids.insert(*mid);
                            }
                        }
                    }
                    used_names.insert(name.clone());
                    used_ids.insert(xid);
                    // On retire ce `Do` d'image MRC : il sera remplacé par `/DawalFlat Do`.
                }
                _ => kept_ops.push(op),
            }
        }

        if !safe || used_names.len() < 2 || mask_bytes < 10_000 {
            continue;
        }
        let old_bytes: usize = used_ids
            .iter()
            .filter_map(|id| doc.get_object(*id).ok().and_then(|o| o.as_stream().ok()).map(|s| s.content.len()))
            .sum();
        if old_bytes < 25_000 {
            continue;
        }
        candidates.push(MrcPageCandidate {
            page_index,
            page_id,
            box_rect,
            img_names: used_names,
            old_bytes,
            kept_ops,
        });
    }

    if candidates.is_empty() {
        return 0;
    }

    // Garde-fou B2 : rendre uniquement le contenu de la page (`RenderContent::PAGE`),
    // JAMAIS les `/Annots`, pour ne jamais graver ni dupliquer surlignages, notes ou signatures.
    let interp_settings = InterpreterSettings {
        render_content: RenderContent::PAGE,
        ..InterpreterSettings::default()
    };

    // Rendu parallèle des pages MRC encore lourdes après étape 2 : 125 DPI, qualité 42.
    // On compare par rapport à la taille DÉJÀ optimisée de la page (`cand.old_bytes`) :
    // l'aplatissement n'est retenu que s'il fait gagner au moins 15 % supplémentaires.
    let rendered: Vec<(usize, u32, u32, bool, Vec<u8>)> = candidates
        .par_iter()
        .enumerate()
        .filter_map(|(ci, cand)| {
            let page = pdf.pages().get(cand.page_index)?;
            let (pw, ph) = page.render_dimensions();
            let max_dim = pw.max(ph).max(1.0);
            let scale = (125.0 / 72.0_f32).min(1250.0 / max_dim).max(1.0);
            let cache = RenderCache::new();
            let pixmap = hayro::render(
                page,
                &cache,
                &interp_settings,
                &RenderSettings::default(),
                &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
            );
            let (w, h) = (pixmap.width() as u32, pixmap.height() as u32);
            let mut rgb_bytes = Vec::with_capacity((w as usize) * (h as usize) * 3);
            for p in pixmap.data_as_u8_slice().chunks_exact(4) {
                rgb_bytes.push(p[0]);
                rgb_bytes.push(p[1]);
                rgb_bytes.push(p[2]);
            }
            let rgb = RgbImage::from_raw(w, h, rgb_bytes)?;
            let gray_only = is_visually_grayscale(&rgb);
            let mut jpeg = Vec::with_capacity(cand.old_bytes / 2);
            if gray_only {
                let g = DynamicImage::ImageRgb8(rgb).to_luma8();
                JpegEncoder::new_with_quality(&mut jpeg, 42).encode(g.as_raw(), w, h, ColorType::L8.into()).ok()?;
            } else {
                JpegEncoder::new_with_quality(&mut jpeg, 42).encode(rgb.as_raw(), w, h, ColorType::Rgb8.into()).ok()?;
            }
            if jpeg.len() >= cand.old_bytes * 85 / 100 {
                return None;
            }
            Some((ci, w, h, gray_only, jpeg))
        })
        .collect();

    let mut flattened = 0usize;

    for (ci, w, h, gray_only, jpeg) in rendered {
        let cand = &candidates[ci];
        let cs = if gray_only { "DeviceGray" } else { "DeviceRGB" };
        let new_img_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => w as i64,
                "Height" => h as i64,
                "ColorSpace" => cs,
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            jpeg,
        ));

        // Clone /Resources et /XObject propres à cette page avant modification (ne jamais altérer un dict partagé).
        let page_xobjs = doc
            .get_dictionary(cand.page_id)
            .map(|d| dict_xobjects(doc, d))
            .unwrap_or_default();
        let mut xobj_dict = Dictionary::new();
        for (k, v) in page_xobjs {
            if !cand.img_names.contains(&k) {
                xobj_dict.set(k, Object::Reference(v));
            }
        }
        let flat_name = b"DawalFlat".to_vec();
        xobj_dict.set(flat_name.clone(), Object::Reference(new_img_id));

        let mut res_dict = doc
            .get_dictionary(cand.page_id)
            .ok()
            .and_then(|p| p.get_deref(b"Resources", doc).ok())
            .and_then(|o| o.as_dict().ok())
            .cloned()
            .unwrap_or_default();
        res_dict.set("XObject", Object::Dictionary(xobj_dict));
        if let Ok(page_dict) = doc.get_dictionary_mut(cand.page_id) {
            page_dict.set("Resources", Object::Dictionary(res_dict));
        }

        // Construit le nouveau flux : tout l'OCR invisible intact (isolé dans q ... Q)
        // suivi de l'unique image aplatie à la géométrie exacte `CropBox ∩ MediaBox`.
        let mut ops = Vec::with_capacity(cand.kept_ops.len() + 6);
        let mut depth = 0i64;
        for op in &cand.kept_ops {
            match op.operator.as_str() {
                "q" => depth += 1,
                "Q" => depth = (depth - 1).max(0),
                _ => {}
            }
        }
        ops.push(Operation::new("q", vec![]));
        ops.extend(cand.kept_ops.iter().cloned());
        for _ in 0..=depth {
            ops.push(Operation::new("Q", vec![]));
        }
        let (x0, y0, bw, bh) = cand.box_rect;
        ops.push(Operation::new("q", vec![]));
        ops.push(Operation::new(
            "cm",
            vec![
                Object::Real(bw),
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(bh),
                Object::Real(x0),
                Object::Real(y0),
            ],
        ));
        ops.push(Operation::new("Do", vec![Object::Name(flat_name)]));
        ops.push(Operation::new("Q", vec![]));

        if let Ok(encoded) = (Content { operations: ops }).encode() {
            let new_content = match deflate_best(&encoded) {
                Ok(comp) if comp.len() < encoded.len() => {
                    Stream::new(dictionary! { "Filter" => "FlateDecode" }, comp)
                }
                _ => Stream::new(Dictionary::new(), encoded),
            };
            let content_id = doc.add_object(new_content);
            if let Ok(page_dict) = doc.get_dictionary_mut(cand.page_id) {
                page_dict.set("Contents", Object::Reference(content_id));
            }
            flattened += 1;
        }
    }

    flattened
}

/// Retire les miniatures de pages (`/Thumb`) et, si demandé, les métadonnées XMP, `/Info`
/// et données privées d'éditeurs (`/PieceInfo`).
fn clean_bloat(doc: &mut Document, strip_metadata: bool) {
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for pid in page_ids {
        if let Ok(page) = doc.get_dictionary_mut(pid) {
            page.remove(b"Thumb");
            if strip_metadata {
                page.remove(b"Metadata");
                page.remove(b"PieceInfo");
            }
        }
    }
    if strip_metadata {
        if let Ok(catalog) = doc.catalog_mut() {
            catalog.remove(b"Metadata");
            catalog.remove(b"PieceInfo");
        }
        doc.trailer.remove(b"Info");
    }
}

/// Clé de dédoublonnage pour un flux ressource immuable (image ou programme de police).
fn resource_stream_key(s: &Stream) -> Option<(u64, usize)> {
    let d = &s.dict;
    let subtype = d.get(b"Subtype").and_then(Object::as_name).ok();
    let is_image = subtype == Some(b"Image");
    let is_font_program = matches!(subtype, Some(b"Type1C" | b"CIDFontType0C" | b"OpenType")) || d.has(b"Length1");
    if !is_image && !is_font_program {
        return None;
    }
    let mut h = DefaultHasher::new();
    let sorted: BTreeMap<&[u8], String> = d
        .iter()
        .filter(|(k, _)| k.as_slice() != b"Length")
        .map(|(k, v)| (k.as_slice(), format!("{v:?}")))
        .collect();
    sorted.hash(&mut h);
    s.content.hash(&mut h);
    Some((h.finish(), s.content.len()))
}

fn streams_equal(a: &Stream, b: &Stream) -> bool {
    if a.content != b.content {
        return false;
    }
    let keys_a: BTreeMap<&[u8], &Object> =
        a.dict.iter().filter(|(k, _)| k.as_slice() != b"Length").map(|(k, v)| (k.as_slice(), v)).collect();
    let keys_b: BTreeMap<&[u8], &Object> =
        b.dict.iter().filter(|(k, _)| k.as_slice() != b"Length").map(|(k, v)| (k.as_slice(), v)).collect();
    keys_a == keys_b
}

/// Fusionne les flux ressources (images, programmes de polices) strictement identiques.
fn deduplicate_resource_streams(doc: &mut Document) -> usize {
    let mut content_ids: HashSet<ObjectId> = HashSet::new();
    for pid in doc.get_pages().into_values() {
        if let Ok(page) = doc.get_dictionary(pid)
            && let Ok(c) = page.get(b"Contents")
        {
            match c {
                Object::Reference(id) => {
                    content_ids.insert(*id);
                }
                Object::Array(arr) => {
                    for o in arr {
                        if let Ok(id) = o.as_reference() {
                            content_ids.insert(id);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut buckets: HashMap<(u64, usize), Vec<ObjectId>> = HashMap::new();
    let mut redirect: HashMap<ObjectId, ObjectId> = HashMap::new();

    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if content_ids.contains(&id) {
            continue;
        }
        let Some(Object::Stream(s)) = doc.objects.get(&id) else { continue };
        let Some(key) = resource_stream_key(s) else { continue };
        let bucket = buckets.entry(key).or_default();
        if let Some(&canonical) = bucket.iter().find(|&&prev_id| {
            matches!(doc.objects.get(&prev_id), Some(Object::Stream(prev)) if streams_equal(prev, s))
        }) {
            redirect.insert(id, canonical);
        } else {
            bucket.push(id);
        }
    }

    if redirect.is_empty() {
        return 0;
    }

    for obj in doc.objects.values_mut() {
        rewrite_refs(obj, &redirect);
    }
    for (_, val) in doc.trailer.iter_mut() {
        rewrite_refs(val, &redirect);
    }
    redirect.len()
}

fn rewrite_refs(obj: &mut Object, redirect: &HashMap<ObjectId, ObjectId>) {
    match obj {
        Object::Reference(id) => {
            if let Some(&target) = redirect.get(id) {
                *id = target;
            }
        }
        Object::Array(arr) => {
            for item in arr {
                rewrite_refs(item, redirect);
            }
        }
        Object::Dictionary(dict) => {
            for (_, v) in dict.iter_mut() {
                rewrite_refs(v, redirect);
            }
        }
        Object::Stream(stream) => {
            for (_, v) in stream.dict.iter_mut() {
                rewrite_refs(v, redirect);
            }
        }
        _ => {}
    }
}

/// Recompresse au niveau maximal les flux non compressés ou compressés en FlateDecode simple.
/// Les flux XRef, ObjStm, Metadata (XMP, ISO 32000-1 §14.3.2) et ceux portant `/DecodeParms`
/// ne sont pas modifiés.
fn recompress_streams(doc: &mut Document) -> usize {
    let candidates: Vec<(ObjectId, bool)> = doc
        .objects
        .iter()
        .filter_map(|(&id, obj)| {
            let Object::Stream(stream) = obj else { return None };
            let typ = stream.dict.get_deref(b"Type", doc).and_then(Object::as_name).ok();
            if matches!(typ, Some(b"XRef" | b"ObjStm" | b"Metadata")) || stream.dict.has(b"DecodeParms") {
                return None;
            }
            match single_filter(doc, &stream.dict).ok()? {
                None => Some((id, false)),
                Some(b"FlateDecode") => Some((id, true)),
                _ => None,
            }
        })
        .collect();

    let mut count = 0usize;
    for (id, was_flate) in candidates {
        let Ok(Object::Stream(stream)) = doc.get_object_mut(id) else { continue };
        if !was_flate {
            if let Ok(compressed) = deflate_best(&stream.content)
                && compressed.len() < stream.content.len()
            {
                stream.dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
                stream.set_content(compressed);
                count += 1;
            }
        } else if let Ok(raw) = stream.decompressed_content()
            && let Ok(compressed) = deflate_best(&raw)
            && compressed.len() < stream.content.len()
        {
            stream.set_content(compressed);
            count += 1;
        }
    }
    count
}

fn deflate_best(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    enc.write_all(bytes)?;
    enc.finish()
}
