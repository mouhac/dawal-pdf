//! Recherche et remplacement sur de vrais PDF (LibreOffice : TrueType sous-ensemble,
//! Chrome : polices CID Identity-H avec positionnement Td).

use dawal_core::*;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

const FILES: [&str; 2] = ["contrat-libreoffice.pdf", "contrat-chrome.pdf"];

#[test]
fn recherche_compte_et_positionne() {
    for f in FILES {
        let doc = PdfDocument::open(fixture(f)).unwrap();
        let hits = doc.search("mouhamed cisse", &SearchOptions::default(), 1000).unwrap();
        assert_eq!(hits.len(), 13, "{f}");
        let size = doc.page_size(0).unwrap();
        for h in &hits {
            assert!(!h.rects.is_empty());
            let r = h.rects[0];
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.width <= size.width && r.y + r.height <= size.height);
        }
        // Mot entier + casse exacte.
        let strict = SearchOptions { case_sensitive: true, whole_word: true, ..Default::default() };
        assert_eq!(doc.search("MOUHAMED", &strict, 1000).unwrap().len(), 1, "{f}");
        // Accents ignorés par défaut.
        assert_eq!(doc.search("ecole", &SearchOptions::default(), 1000).unwrap().len(), 1, "{f}");
    }
}

#[test]
fn remplacer_tout_puis_relire() {
    for f in FILES {
        let original = std::fs::read(fixture(f)).unwrap();
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let opts = SearchOptions { preserve_case: true, ..Default::default() };
        let report = doc.replace("Mouhamed Cisse", "Moussa Diop", &opts, None).unwrap();
        assert_eq!(report.replaced, 13, "{f}");
        assert!(doc.is_modified());
        assert_eq!(doc.search("mouhamed", &SearchOptions::default(), 100).unwrap().len(), 0);
        assert_eq!(doc.search("Moussa Diop", &SearchOptions::default(), 100).unwrap().len(), 13);
        assert_eq!(doc.search("MOUSSA DIOP", &SearchOptions { case_sensitive: true, ..Default::default() }, 100).unwrap().len(), 1);
        // Mise à jour incrémentale : le fichier d'origine est conservé tel quel au début.
        assert!(doc.bytes().starts_with(&original), "{f}");
        doc.render_page(0, 1.0).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("modifie.pdf");
        doc.save_as(&out).unwrap();
        assert!(!doc.is_modified());
        let again = PdfDocument::open(&out).unwrap();
        assert_eq!(again.search("moussa diop", &SearchOptions::default(), 100).unwrap().len(), 13);
    }
}

#[test]
fn remplacer_une_seule_occurrence() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let target = [ReplaceTarget { page: 0, nth: 2 }];
        let report = doc.replace("mouhamed cisse", "Awa Ndiaye", &SearchOptions::default(), Some(&target)).unwrap();
        assert_eq!(report.replaced, 1, "{f}");
        let hits = doc.search("mouhamed cisse", &SearchOptions::default(), 100).unwrap();
        assert_eq!(hits.len(), 12);
        assert_eq!(doc.search("awa ndiaye", &SearchOptions::default(), 100).unwrap().len(), 1);
    }
}

#[test]
fn pas_de_signature_dans_les_exemples() {
    let doc = PdfDocument::open(fixture(FILES[0])).unwrap();
    assert!(!doc.signature_info().signed);
}

/// Page avec une image 2×2 placée dans un rectangle de 200×100 pt.
fn pdf_with_image() -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let img = doc.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 2,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8},
        vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0],
    ));
    let content = Content {
        operations: vec![
            Operation::new("q", vec![]),
            Operation::new("cm", vec![200.into(), 0.into(), 0.into(), 100.into(), 50.into(), 600.into()]),
            Operation::new("Do", vec![Object::Name(b"Im1".to_vec())]),
            Operation::new("Q", vec![]),
        ],
    };
    let c = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c,
        "Resources" => dictionary! {"XObject" => dictionary! {"Im1" => img}}});
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()]}),
    );
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", cat);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn images_detectees_et_remplacees() {
    let mut doc = PdfDocument::from_bytes(pdf_with_image()).unwrap();
    let images = doc.images().unwrap();
    assert_eq!(images.len(), 1);
    let im = &images[0];
    assert_eq!((im.name.as_str(), im.pixel_width, im.pixel_height), ("Im1", 2, 2));
    // Origine en haut à gauche : y = 842 - 600 - 100.
    assert_eq!((im.rect.x, im.rect.y, im.rect.width, im.rect.height), (50.0, 142.0, 200.0, 100.0));

    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 4, image::Rgba([10, 20, 30, 128]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    doc.replace_image(im.object, &png).unwrap();
    let after = doc.images().unwrap();
    assert_eq!((after[0].pixel_width, after[0].pixel_height), (8, 4));
    assert_eq!(after[0].rect.width, 200.0);
    doc.render_page(0, 1.0).unwrap();
}

/// Façon Word : chaque mot (et chaque espace) dans son propre bloc BT…ET positionné par Tm.
#[test]
fn expression_decoupee_en_plusieurs_blocs() {
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding"});
    let mut ops = vec![];
    let mut x = 50.0;
    for word in ["DBL", " ", "-", " ", "City", " ", "view", "   ", "BB"] {
        ops.extend([
            Operation::new("q", vec![]),
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), Object::Real(x), 700.into()]),
            Operation::new("TJ", vec![Object::Array(vec![Object::string_literal(word)])]),
            Operation::new("ET", vec![]),
            Operation::new("Q", vec![]),
        ]);
        x += word.len() as f64 * 6.67;
    }
    let c = doc.add_object(Stream::new(dictionary! {}, Content { operations: ops }.encode().unwrap()));
    let page = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c,
        "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}}});
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()]}),
    );
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let mut pdf = PdfDocument::from_bytes(bytes).unwrap();
    assert_eq!(pdf.search("city view", &SearchOptions::default(), 10).unwrap().len(), 1);
    let r = pdf.replace("City view", "Haram view", &SearchOptions::default(), None).unwrap();
    assert_eq!(r.replaced, 1);
    assert_eq!(pdf.search("DBL - Haram view", &SearchOptions::default(), 10).unwrap().len(), 1);
    assert_eq!(pdf.search("city", &SearchOptions::default(), 10).unwrap().len(), 0);
}
