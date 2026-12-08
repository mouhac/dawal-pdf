//! OCR de bout en bout sur un « scan » synthétique : texte dessiné dans une image JPEG
//! pleine page, OCR, puis recherche du mot au bon endroit.
//!
//! Ces tests passent hors ligne : sans modèles OCR (`DAWAL_MODELS_DIR` ou dossier de
//! configuration) ou sans police système, ils s'arrêtent sans échouer.
#![cfg(feature = "ocr")]

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use dawal_core::{DawalError, OcrMode, PdfDocument, SearchOptions, TextRect, ocr_models_available};
use hayro::hayro_interpret::TransformExt;
use hayro::kurbo::Affine;
use image::{GrayImage, Luma};
use lopdf::{Dictionary, Document, Object, Stream, dictionary};

/// Résolution du scan simulé.
const DPI: f32 = 200.0;

fn system_font() -> Option<FontVec> {
    [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok().and_then(|b| FontVec::try_from_vec(b).ok()))
}

fn ready() -> Option<FontVec> {
    if !ocr_models_available() {
        eprintln!("modèles OCR absents : test ignoré (voir `dawal ocr-models`)");
        return None;
    }
    let font = system_font();
    if font.is_none() {
        eprintln!("aucune police système trouvée : test ignoré");
    }
    font
}

/// Dessine `text` en noir ; renvoie son rectangle en pixels (x, y, largeur, hauteur).
fn draw_text(img: &mut GrayImage, font: &FontVec, text: &str, x: f32, y: f32, px: f32) -> (f32, f32, f32, f32) {
    let scaled = font.as_scaled(PxScale::from(px));
    let baseline = y + scaled.ascent();
    let mut caret = x;
    let mut prev = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            caret += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(caret, baseline));
        caret += scaled.h_advance(id);
        prev = Some(id);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let b = outlined.px_bounds();
            outlined.draw(|gx, gy, v| {
                let (px_x, px_y) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px_x >= 0 && px_y >= 0 && (px_x as u32) < img.width() && (px_y as u32) < img.height() {
                    let p = img.get_pixel_mut(px_x as u32, px_y as u32);
                    p.0[0] = p.0[0].min((255.0 * (1.0 - v)) as u8);
                }
            });
        }
    }
    (x, y, caret - x, scaled.ascent() - scaled.descent())
}

struct Scan {
    pdf: Vec<u8>,
    /// Rectangle attendu du mot « Facture », en points PDF (origine en haut à gauche affichée).
    expected: TextRect,
}

/// Page A4 portrait (ou paysage tournée de 90° si `rotate`), dont tout le contenu est une image.
fn scanned_pdf(font: &FontVec, rotate: bool) -> Scan {
    scanned_pdf_with(
        font,
        rotate,
        ("Facture", "numero 4521"),
        &[
            "Le présent document est une copie scannée.",
            "Montant total à payer avant le 31 janvier.",
            "Reçu à Dakar, Sénégal : merci de votre confiance !",
        ],
    )
}

fn scanned_pdf_with(font: &FontVec, rotate: bool, title: (&str, &str), body: &[&str]) -> Scan {
    let (w_pt, h_pt) = (595.0f32, 842.0f32);
    let (w, h) = ((w_pt * DPI / 72.0) as u32, (h_pt * DPI / 72.0) as u32);
    let mut img = GrayImage::from_pixel(w, h, Luma([255]));
    let k = DPI / 72.0;
    let fx = draw_text(&mut img, font, title.0, 72.0 * k, 90.0 * k, 22.0 * k);
    draw_text(&mut img, font, title.1, 72.0 * k + fx.2 + 6.0 * k, 90.0 * k, 22.0 * k);
    for (i, line) in body.iter().enumerate() {
        draw_text(&mut img, font, line, 72.0 * k, (160.0 + 24.0 * i as f32) * k, 13.0 * k);
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&img).unwrap();

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let image_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => w as i64,
            "Height" => h as i64,
            "ColorSpace" => "DeviceGray",
            "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
        },
        jpeg,
    ));
    // Page tournée : la MediaBox est en paysage et l'image y est posée de façon à apparaître
    // droite une fois /Rotate 90 appliqué à l'affichage (cm = affichage⁻¹ ∘ image→affichage).
    let media: Vec<Object> = if rotate {
        vec![0.into(), 0.into(), (h_pt as i64).into(), (w_pt as i64).into()]
    } else {
        vec![0.into(), 0.into(), (w_pt as i64).into(), (h_pt as i64).into()]
    };
    let cm = {
        let probe = probe_transform(&media, rotate);
        let to_display = Affine::new([w_pt as f64, 0.0, 0.0, -h_pt as f64, 0.0, h_pt as f64]);
        let c = (probe.inverse() * to_display).as_coeffs();
        format!("{} {} {} {} {} {} cm", c[0], c[1], c[2], c[3], c[4], c[5])
    };
    let content = doc.add_object(Stream::new(Dictionary::new(), format!("q {cm} /Im0 Do Q").into_bytes()));
    let mut page = dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => media,
        "Contents" => content,
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
    };
    if rotate {
        page.set("Rotate", 90);
    }
    let page_id = doc.add_object(page);
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let expected = TextRect { x: fx.0 / k, y: fx.1 / k, width: fx.2 / k, height: fx.3 / k };
    Scan { pdf, expected }
}

/// Transformation espace utilisateur → page affichée calculée par hayro pour une page vide.
fn probe_transform(media: &[Object], rotate: bool) -> Affine {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut page = dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => media.to_vec() };
    if rotate {
        page.set("Rotate", 90);
    }
    let page_id = doc.add_object(page);
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let pdf = hayro::hayro_syntax::Pdf::new(std::sync::Arc::new(pdf)).unwrap();
    pdf.pages()[0].initial_transform(true).to_kurbo()
}

fn overlap(a: &TextRect, b: &TextRect) -> f32 {
    let x = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let y = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    if x <= 0.0 || y <= 0.0 { 0.0 } else { x * y / (a.width * a.height).min(b.width * b.height) }
}

fn check_scan(rotate: bool) {
    let Some(font) = ready() else { return };
    let scan = scanned_pdf(&font, rotate);

    let mut doc = PdfDocument::from_bytes(scan.pdf.clone()).unwrap();
    assert_eq!(doc.pages_without_text().unwrap(), vec![0]);
    assert!(doc.search("Facture", &SearchOptions::default(), 10).unwrap().is_empty());

    let mut calls = Vec::new();
    let report = doc.ocr_pages(None, Some(&mut |done, total| calls.push((done, total)))).unwrap();
    assert_eq!(report.pages_done, vec![0]);
    assert!(report.words >= 10, "trop peu de mots : {report:?}");
    assert!(report.mean_confidence > 0.6, "confiance trop basse : {}", report.mean_confidence);
    assert_eq!(calls.last(), Some(&(1, 1)));
    assert!(doc.is_modified());
    assert!(doc.bytes().starts_with(&scan.pdf), "mise à jour incrémentale attendue");
    assert!(doc.pages_without_text().unwrap().is_empty());

    let hits = doc.search("Facture", &SearchOptions::default(), 10).unwrap();
    assert_eq!(hits.len(), 1, "{:?}", report.pages[0].text());
    let r = hits[0].rects[0];
    assert!(overlap(&r, &scan.expected) > 0.6, "surlignage mal placé : {r:?} au lieu de {:?}", scan.expected);
    assert!((r.width - scan.expected.width).abs() < scan.expected.width * 0.25, "{r:?} / {:?}", scan.expected);

    // Recherche sur plusieurs mots (espaces de la couche invisible) et dans le corps du texte.
    assert_eq!(doc.search("facture numero", &SearchOptions::default(), 10).unwrap().len(), 1);
    assert!(!doc.search("janvier", &SearchOptions::default(), 10).unwrap().is_empty());
    // Lettres accentuées reconnues telles quelles (PP-OCRv6).
    let text = report.pages[0].text();
    for word in ["présent", "scannée.", "à", "Reçu", "Sénégal"] {
        assert!(text.split_whitespace().any(|w| w == word), "« {word} » absent de : {text}");
    }
    assert_eq!(doc.search("Sénégal", &SearchOptions::default(), 10).unwrap().len(), 1);

    // Le résultat enregistré se relit tel quel.
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("ocr.pdf");
    doc.save_as(&out).unwrap();
    let reopened = PdfDocument::open(&out).unwrap();
    assert_eq!(reopened.search("Facture", &SearchOptions::default(), 10).unwrap().len(), 1);
    // L'aspect de la page ne change pas (texte invisible) : rendu identique.
    let before = PdfDocument::from_bytes(scan.pdf).unwrap().render_page(0, 0.5).unwrap();
    let after = reopened.render_page(0, 0.5).unwrap();
    assert_eq!(before.png, after.png, "la couche OCR ne doit pas être visible");
}

#[test]
fn ocr_page_scannee() {
    check_scan(false);
}

#[test]
fn ocr_page_scannee_tournee() {
    check_scan(true);
}

#[test]
fn ocr_sans_pages_a_traiter() {
    if !ocr_models_available() {
        return;
    }
    // Un PDF avec du texte n'a rien à reconnaître : document inchangé.
    let fixture = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|e| e == "pdf"));
    let Some(path) = fixture else { return };
    let mut doc = PdfDocument::open(&path).unwrap();
    if !doc.pages_without_text().unwrap().is_empty() {
        return;
    }
    let report = doc.ocr_pages(None, None).unwrap();
    assert!(report.pages_done.is_empty());
    assert!(!doc.is_modified());
}

/// « Rendre le texte modifiable » : le texte du scan devient du vrai texte visible, à la
/// même place, et l'image d'origine est recouverte sous chaque ligne.
#[test]
fn ocr_texte_modifiable() {
    let Some(font) = ready() else { return };
    let scan = scanned_pdf(&font, false);
    let mut doc = PdfDocument::from_bytes(scan.pdf.clone()).unwrap();
    let before = doc.render_page(0, 1.0).unwrap();
    let report = doc.ocr_pages_with(None, OcrMode::Editable, None).unwrap();
    assert!(report.words >= 10);
    assert!(doc.bytes().starts_with(&scan.pdf), "mise à jour incrémentale attendue");
    let bytes = doc.bytes().to_vec();
    // Vrai texte visible (mode 0) avec une police intégrée, plus de couche invisible.
    let lo = lopdf::Document::load_mem(&bytes).unwrap();
    let page = lo.get_pages()[&1];
    let fonts = lo.get_page_fonts(page).unwrap();
    assert!(fonts.contains_key(b"DawalScan".as_slice()), "police réelle attendue");
    let text = String::from_utf8_lossy(&lo.get_page_content(page)).to_string();
    assert!(text.contains("0 Tr") && text.contains(" re f"), "texte visible et fond recouvert attendus");
    // Le texte est retrouvé et extrait correctement.
    assert_eq!(doc.search("Sénégal", &SearchOptions::default(), 10).unwrap().len(), 1);
    let hits = doc.search("Facture", &SearchOptions::default(), 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(overlap(&hits[0].rects[0], &scan.expected) > 0.5, "{:?} / {:?}", hits[0].rects[0], scan.expected);
    // L'aspect change (texte réécrit) mais reste une page de texte noir sur blanc.
    let after = doc.render_page(0, 1.0).unwrap();
    assert_ne!(before.png, after.png);
}

/// Les pièces d'identité ne sont jamais réécrites ; la couche invisible reste possible.
#[test]
fn ocr_modifiable_refuse_piece_identite() {
    let Some(font) = ready() else { return };
    let scan = scanned_pdf_with(
        &font,
        false,
        ("CARTE", "D'IDENTITÉ"),
        &["Nom : DIOP", "Prénom : Awa", "Né le 01.01.1990 à Dakar"],
    );
    let mut doc = PdfDocument::from_bytes(scan.pdf.clone()).unwrap();
    let err = doc.ocr_pages_with(None, OcrMode::Editable, None).unwrap_err();
    assert!(matches!(err, DawalError::IdentityDocument), "{err:?}");
    assert!(!doc.is_modified());
    let report = doc.ocr_pages_with(None, OcrMode::Searchable, None).unwrap();
    assert!(report.words > 0);
}
