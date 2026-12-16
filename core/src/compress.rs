//! Compression et optimisation de PDF en Rust pur.
//!
//! Trois niveaux adaptés aux usages courants :
//! - [`CompressLevel::Lossless`] : aucune perte visuelle (recompression Flate niveau maximal,
//!   dédoublonnage des images/polices identiques, suppression des objets orphelins et des
//!   miniatures `/Thumb`, fusion des mises à jour incrémentales).
//! - [`CompressLevel::Balanced`] : en plus du sans perte, rééchantillonnage des images
//!   dépassant 150 DPI sur la page et réencodage JPEG (qualité 75) uniquement si le gain
//!   est réel.
//! - [`CompressLevel::Strong`] : images ramenées à 100 DPI (JPEG qualité 55) + nettoyage
//!   des données privées d'éditeurs (`/PieceInfo`) et métadonnées si demandé.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use hayro::kurbo::Affine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, GrayImage, ImageFormat, RgbImage};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Error as LoError, Object, ObjectId, Stream};

use crate::error::{DawalError, Result, io_err};

/// Niveau de compression souhaité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressLevel {
    /// Sans perte : aucune altération des images ni du texte.
    Lossless,
    /// Équilibré : images ramenées à 150 DPI, JPEG qualité 75 (recommandé).
    Balanced,
    /// Maximum : images ramenées à 100 DPI, JPEG qualité 55.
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

    // 2. Optimisation des images (modes Équilibré et Maximum).
    if let Some((target_dpi, max_fallback_px, jpeg_quality)) = match options.level {
        CompressLevel::Lossless => None,
        CompressLevel::Balanced => Some((150.0, 1800u32, 75u8)),
        CompressLevel::Strong => Some((100.0, 1200u32, 55u8)),
    } {
        // Ne jamais réencoder les objets utilisés comme /SMask ou /Mask d'une autre image :
        // ils définissent la transparence et doivent garder leurs dimensions et valeurs exactes.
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

        let img_ids: Vec<ObjectId> = doc
            .objects
            .iter()
            .filter_map(|(&id, obj)| {
                if mask_ids.contains(&id) {
                    return None;
                }
                let Object::Stream(s) = obj else { return None };
                let is_img = s.dict.get_deref(b"Subtype", &doc).and_then(Object::as_name).is_ok_and(|n| n == b"Image");
                is_img.then_some(id)
            })
            .collect();

        for id in img_ids {
            let display = max_display_pt.get(&id).copied();
            if optimize_image_object(&mut doc, id, display, target_dpi, max_fallback_px, jpeg_quality) {
                report.images_optimized += 1;
            }
        }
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

    // 7. Renumérotation et écriture propre (supprime l'historique des révisions incrémentales).
    doc.renumber_objects();
    let mut out = Vec::with_capacity(data.len());
    doc.save_to(&mut out).map_err(|e| DawalError::Edit(format!("enregistrement impossible : {e}")))?;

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

/// Identifie le nombre de canaux (1 = gris, 3 = RGB) pour les espaces strictement compatibles
/// avec un réencodage JPEG sans perte de profil ni dérive chromatique (`DeviceRGB` / `DeviceGray`).
fn jpeg_compatible_channels(doc: &Document, dict: &Dictionary) -> Option<u8> {
    let resolved = dict.get_deref(b"ColorSpace", doc).ok()?;
    match resolved {
        Object::Name(n) if n == b"DeviceRGB" => Some(3),
        Object::Name(n) if n == b"DeviceGray" => Some(1),
        _ => None,
    }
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

fn optimize_image_object(
    doc: &mut Document,
    id: ObjectId,
    display_pt: Option<(f64, f64)>,
    target_dpi: f64,
    max_fallback_px: u32,
    jpeg_quality: u8,
) -> bool {
    // Lecture préalable des informations immuables (déréférencées) avant emprunt mutable de `doc`.
    let (channels, w, h, filter_kind, raw_len) = {
        let Ok(Object::Stream(s)) = doc.get_object(id) else { return false };
        let d = &s.dict;
        // On ne touche jamais aux masques, images transparentes (/SMask, /Mask), /Decode
        // spécial ou flux avec /DecodeParms (ex. prédicteurs PNG ou /ColorTransform 0 sur JPEG).
        if d.get_deref(b"ImageMask", doc).and_then(Object::as_bool).unwrap_or(false)
            || d.has(b"SMask")
            || d.has(b"Mask")
            || d.has(b"Decode")
            || d.has(b"DecodeParms")
        {
            return false;
        }
        if d.get_deref(b"BitsPerComponent", doc).and_then(Object::as_i64).ok() != Some(8) {
            return false;
        }
        let Ok(w_i64) = d.get_deref(b"Width", doc).and_then(Object::as_i64) else { return false };
        let Ok(h_i64) = d.get_deref(b"Height", doc).and_then(Object::as_i64) else { return false };
        let (Ok(w), Ok(h)) = (u32::try_from(w_i64), u32::try_from(h_i64)) else { return false };
        if w == 0 || h == 0 || (w < 64 && h < 64) || s.content.len() < 4096 {
            return false;
        }
        let Some(channels) = jpeg_compatible_channels(doc, d) else { return false };
        let Ok(filter) = single_filter(doc, d) else { return false };
        let kind = match filter {
            None => 0u8,
            Some(b"FlateDecode") => 1u8,
            Some(b"DCTDecode") => 2u8,
            _ => return false,
        };
        (channels, w, h, kind, s.content.len())
    };

    // Décodage en DynamicImage.
    let img: DynamicImage = {
        let Ok(Object::Stream(s)) = doc.get_object(id) else { return false };
        match filter_kind {
            2 => match image::load_from_memory_with_format(&s.content, ImageFormat::Jpeg) {
                Ok(im) if im.color().channel_count() == channels => im,
                _ => return false,
            },
            0 | 1 => {
                let pixels = if filter_kind == 1 {
                    match s.decompressed_content() {
                        Ok(p) => p,
                        Err(_) => return false,
                    }
                } else {
                    s.content.clone()
                };
                let expected = (w as usize).saturating_mul(h as usize).saturating_mul(channels as usize);
                if pixels.len() != expected {
                    return false;
                }
                if channels == 1 {
                    match GrayImage::from_raw(w, h, pixels) {
                        Some(g) => DynamicImage::ImageLuma8(g),
                        None => return false,
                    }
                } else {
                    match RgbImage::from_raw(w, h, pixels) {
                        Some(rgb) => DynamicImage::ImageRgb8(rgb),
                        None => return false,
                    }
                }
            }
            _ => return false,
        }
    };

    // Calcul de la taille cible (ne jamais agrandir ; réduire uniquement si gain ≥ 10 % en pixels).
    let (target_w, target_h) = match display_pt {
        Some((dw, dh)) if dw > 1.0 && dh > 1.0 => {
            let tw = ((dw / 72.0) * target_dpi).round().clamp(32.0, w as f64) as u32;
            let th = ((dh / 72.0) * target_dpi).round().clamp(32.0, h as f64) as u32;
            (tw, th)
        }
        _ => (w.min(max_fallback_px), h.min(max_fallback_px)),
    };

    let processed = if (target_w as f64) < (w as f64) * 0.9 || (target_h as f64) < (h as f64) * 0.9 {
        img.resize(target_w, target_h, FilterType::Triangle)
    } else {
        img
    };

    let (nw, nh) = (processed.width(), processed.height());
    let mut jpeg = Vec::with_capacity(raw_len.min(256 * 1024));
    let (color_space, encode_res) = if channels == 1 {
        let gray = processed.to_luma8();
        let res = JpegEncoder::new_with_quality(&mut jpeg, jpeg_quality).encode(
            gray.as_raw(),
            nw,
            nh,
            ColorType::L8.into(),
        );
        ("DeviceGray", res)
    } else {
        let rgb = processed.to_rgb8();
        let res = JpegEncoder::new_with_quality(&mut jpeg, jpeg_quality).encode(
            rgb.as_raw(),
            nw,
            nh,
            ColorType::Rgb8.into(),
        );
        ("DeviceRGB", res)
    };
    if encode_res.is_err() {
        return false;
    }

    // Ne remplacer que si le gain dépasse 5 % (évite toute recompression inutile avec perte).
    if jpeg.len() >= raw_len * 95 / 100 {
        return false;
    }

    let Ok(Object::Stream(s)) = doc.get_object_mut(id) else { return false };
    s.dict.set("Width", Object::Integer(nw as i64));
    s.dict.set("Height", Object::Integer(nh as i64));
    s.dict.set("ColorSpace", Object::Name(color_space.as_bytes().to_vec()));
    s.dict.set("BitsPerComponent", Object::Integer(8));
    s.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    s.dict.remove(b"DecodeParms");
    s.set_content(jpeg);
    true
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
