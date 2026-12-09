//! Outil « Modifier », étape 3 : déplacer, redimensionner et supprimer une image.

use dawal_core::*;

/// Page avec une image rouge 2×2 placée dans un rectangle de 200×100 pt (et rotation
/// de page facultative).
fn pdf_with_image(rotate: i64) -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let img = doc.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 2,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8},
        vec![255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0],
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
    let page = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c, "Rotate" => rotate,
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

fn close(a: TextRect, b: TextRect) -> bool {
    (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01 && (a.width - b.width).abs() < 0.01 && (a.height - b.height).abs() < 0.01
}

/// Couleur du pixel au point (x, y) en points PDF, rendu à l'échelle 1.
fn pixel(doc: &PdfDocument, x: f32, y: f32) -> [u8; 3] {
    let png = doc.render_page(0, 1.0).unwrap().png;
    let img = image::load_from_memory(&png).unwrap().to_rgb8();
    img.get_pixel(x as u32, y as u32).0
}

#[test]
fn deplacer_et_redimensionner() {
    for rotate in [0, 90] {
        let original = pdf_with_image(rotate);
        let mut doc = PdfDocument::from_bytes(original.clone()).unwrap();
        let im = doc.images().unwrap()[0].clone();
        let target = TextRect { x: 120.0, y: 300.0, width: 150.0, height: 60.0 };
        doc.transform_image(0, im.placement, &im.name, Some(target)).unwrap();
        assert!(doc.bytes().starts_with(&original));
        let after = doc.images().unwrap();
        assert_eq!(after.len(), 1);
        assert!(close(after[0].rect, target), "rotation {rotate} : {:?}", after[0].rect);
        // Le rendu suit : rouge au centre de la nouvelle place, blanc à l'ancienne.
        assert_eq!(pixel(&doc, 195.0, 330.0), [255, 0, 0], "rotation {rotate}");
        let old = im.rect;
        let (ox, oy) = (old.x + old.width / 2.0, old.y + old.height / 2.0);
        if !(ox > 120.0 && ox < 270.0 && oy > 300.0 && oy < 360.0) {
            assert_eq!(pixel(&doc, ox, oy), [255, 255, 255], "rotation {rotate}");
        }
        // Deuxième déplacement sur le résultat, puis annulation pas à pas.
        let im2 = after[0].clone();
        let t2 = TextRect { x: 10.0, y: 10.0, width: 40.0, height: 40.0 };
        doc.transform_image(0, im2.placement, &im2.name, Some(t2)).unwrap();
        assert!(close(doc.images().unwrap()[0].rect, t2));
        assert_eq!(doc.undo_label(), Some("Déplacer l'image"));
        doc.undo().unwrap();
        assert!(close(doc.images().unwrap()[0].rect, target));
        doc.undo().unwrap();
        assert!(close(doc.images().unwrap()[0].rect, old));
    }
}

#[test]
fn supprimer_une_image() {
    let mut doc = PdfDocument::from_bytes(pdf_with_image(0)).unwrap();
    let im = doc.images().unwrap()[0].clone();
    doc.transform_image(0, im.placement, &im.name, None).unwrap();
    assert!(doc.images().unwrap().is_empty());
    let c = im.rect;
    assert_eq!(pixel(&doc, c.x + c.width / 2.0, c.y + c.height / 2.0), [255, 255, 255]);
    doc.undo().unwrap();
    assert_eq!(doc.images().unwrap().len(), 1);
}

#[test]
fn placement_perime_refuse() {
    let mut doc = PdfDocument::from_bytes(pdf_with_image(0)).unwrap();
    let im = doc.images().unwrap()[0].clone();
    assert!(doc.transform_image(0, im.placement + 1, &im.name, None).is_err());
    assert!(doc.transform_image(0, im.placement, "Autre", None).is_err());
    assert!(!doc.is_modified());
}
