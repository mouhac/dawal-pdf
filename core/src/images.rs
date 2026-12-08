//! Détection et remplacement des images d'une page.
//!
//! On rejoue les opérateurs de la page (`q`/`Q`/`cm`/`Do`) pour connaître la matrice
//! de chaque image, donc son rectangle exact sur la page. Remplacer une image ne
//! change que l'objet image (même nom, même place) : la mise en page reste intacte, et
//! la sauvegarde est incrémentale comme pour le texte.

use std::io::Write;

use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, Point, Rect};
use lopdf::content::Content;
use lopdf::{Document, IncrementalDocument, Object, ObjectId, Stream, dictionary};

use crate::error::{DawalError, Result};
use crate::text::TextRect;

/// Une image placée sur une page.
#[derive(Debug, Clone)]
pub struct PageImage {
    /// Page (à partir de 0).
    pub page: usize,
    /// Nom de la ressource (`/Im0`) : identifie l'image pour la remplacer.
    pub name: String,
    /// Objet PDF de l'image.
    pub object: (u32, u16),
    /// Rectangle affiché (points PDF, origine en haut à gauche, rotation appliquée).
    pub rect: TextRect,
    /// Taille en pixels et compression (`DCTDecode` = JPEG…).
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub filter: String,
    /// Part de la page couverte (0–1) : ≈ 1 pour une page scannée.
    pub coverage: f32,
}

/// Images de toutes les pages, dans l'ordre de dessin.
pub fn list_images(data: &[u8]) -> Result<Vec<PageImage>> {
    let doc = Document::load_mem(data)?;
    let pdf = Pdf::new(std::sync::Arc::new(data.to_vec())).map_err(|_| DawalError::InvalidPdf)?;
    let pages = pdf.pages();
    let mut out = Vec::new();
    for (index, (_, page_id)) in doc.get_pages().into_iter().enumerate() {
        let Some(hpage) = pages.get(index) else { break };
        let to_display = hpage.initial_transform(true).to_kurbo_affine();
        let (w, h) = hpage.render_dimensions();
        let page_area = (w * h).max(1.0) as f64;
        for (name, object, ctm) in placed_images(&doc, page_id) {
            let Ok(stream) = doc.get_object(object).and_then(Object::as_stream) else { continue };
            let dict = &stream.dict;
            let int = |k: &[u8]| dict.get(k).and_then(Object::as_i64).unwrap_or(0) as u32;
            let filter = match dict.get(b"Filter") {
                Ok(Object::Name(n)) => String::from_utf8_lossy(n).into_owned(),
                Ok(Object::Array(a)) => a
                    .iter()
                    .filter_map(|o| o.as_name().ok())
                    .map(|n| String::from_utf8_lossy(n).into_owned())
                    .collect::<Vec<_>>()
                    .join("+"),
                _ => String::new(),
            };
            let m = to_display * ctm;
            let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| m * Point::new(x, y));
            let mut r = Rect::from_points(corners[0], corners[1]);
            for c in &corners[2..] {
                r = r.union_pt(*c);
            }
            let visible = r.intersect(Rect::new(0.0, 0.0, w as f64, h as f64));
            out.push(PageImage {
                page: index,
                name: String::from_utf8_lossy(&name).into_owned(),
                object,
                rect: TextRect { x: r.x0 as f32, y: r.y0 as f32, width: r.width() as f32, height: r.height() as f32 },
                pixel_width: int(b"Width"),
                pixel_height: int(b"Height"),
                filter,
                coverage: (visible.area().max(0.0) / page_area) as f32,
            });
        }
    }
    Ok(out)
}

trait ToKurbo {
    fn to_kurbo_affine(&self) -> Affine;
}

impl ToKurbo for hayro::hayro_syntax::transform::Transform {
    fn to_kurbo_affine(&self) -> Affine {
        use hayro::hayro_interpret::TransformExt;
        self.to_kurbo()
    }
}

/// (nom, objet, matrice en espace utilisateur PDF) de chaque `Do` d'image de la page.
fn placed_images(doc: &Document, page_id: ObjectId) -> Vec<(Vec<u8>, ObjectId, Affine)> {
    let xobjects = page_xobjects(doc, page_id);
    let Ok(content) = Content::decode(&doc.get_page_content(page_id)) else { return Vec::new() };
    let mut ctm = Affine::IDENTITY;
    let mut stack = Vec::new();
    let mut out = Vec::new();
    for op in &content.operations {
        let f = |k: usize| {
            op.operands
                .get(k)
                .and_then(|o| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64)))
        };
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => ctm = stack.pop().unwrap_or(Affine::IDENTITY),
            "cm" => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(g)) = (f(0), f(1), f(2), f(3), f(4), f(5)) {
                    ctm *= Affine::new([a, b, c, d, e, g]);
                }
            }
            "Do" => {
                let Some(Object::Name(name)) = op.operands.first() else { continue };
                if let Some(id) = xobjects.iter().find(|(n, _)| n == name).map(|(_, id)| *id) {
                    let is_image = doc
                        .get_object(id)
                        .and_then(Object::as_stream)
                        .is_ok_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Image"));
                    if is_image {
                        out.push((name.clone(), id, ctm));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn page_xobjects(doc: &Document, page_id: ObjectId) -> Vec<(Vec<u8>, ObjectId)> {
    let mut out = Vec::new();
    let Ok((own, inherited)) = doc.get_page_resources(page_id) else { return out };
    let mut dicts: Vec<&lopdf::Dictionary> = own.into_iter().collect();
    dicts.extend(inherited.iter().filter_map(|id| doc.get_dictionary(*id).ok()));
    for res in dicts {
        let Ok(xo) = res.get_deref(b"XObject", doc).and_then(Object::as_dict) else { continue };
        for (name, obj) in xo.iter() {
            if let Ok(id) = obj.as_reference()
                && !out.iter().any(|(n, _)| n == name)
            {
                out.push((name.clone(), id));
            }
        }
    }
    out
}

/// Remplace l'objet image `object` par l'image `new_image` (JPEG, PNG, WebP, BMP).
/// Le JPEG est inséré tel quel ; les autres formats sont compressés sans perte, avec
/// leur transparence. Toutes les apparitions de l'image sont remplacées.
pub fn replace_image(data: &[u8], object: (u32, u16), new_image: &[u8]) -> Result<Vec<u8>> {
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    let old = doc.get_object(object).and_then(Object::as_stream).map_err(|_| DawalError::Edit("image introuvable".into()))?;
    let is_image = old.dict.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Image");
    if !is_image {
        return Err(DawalError::Edit("cet objet n'est pas une image".into()));
    }

    let format = image::guess_format(new_image).map_err(|_| DawalError::Edit("format d'image non reconnu".into()))?;
    let decoded = image::load_from_memory(new_image).map_err(|e| DawalError::Edit(format!("image illisible : {e}")))?;
    let (w, h) = (decoded.width() as i64, decoded.height() as i64);

    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    let new_stream = if format == image::ImageFormat::Jpeg && !decoded.color().has_alpha() {
        let color = if decoded.color().channel_count() == 1 { "DeviceGray" } else { "DeviceRGB" };
        Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h,
                "ColorSpace" => color, "BitsPerComponent" => 8, "Filter" => "DCTDecode",
            },
            new_image.to_vec(),
        )
    } else {
        let rgba = decoded.to_rgba8();
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        let mut alpha = Vec::with_capacity((w * h) as usize);
        for p in rgba.pixels() {
            rgb.extend_from_slice(&p.0[..3]);
            alpha.push(p.0[3]);
        }
        let mut dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "FlateDecode",
        };
        if alpha.iter().any(|a| *a < 255) {
            let mask = Stream::new(
                dictionary! {
                    "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h,
                    "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8, "Filter" => "FlateDecode",
                },
                deflate(&alpha)?,
            );
            let mask_id = inc.new_document.add_object(mask);
            dict.set("SMask", Object::Reference(mask_id));
        }
        Stream::new(dict, deflate(&rgb)?)
    };
    // Même numéro d'objet : toutes les pages qui utilisent l'image la voient changer.
    inc.new_document.set_object(object, Object::Stream(new_stream));
    let mut out = Vec::with_capacity(data.len() + new_image.len() + 1024);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

fn deflate(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(bytes).and_then(|_| enc.finish()).map_err(|e| DawalError::Edit(e.to_string()))
}
