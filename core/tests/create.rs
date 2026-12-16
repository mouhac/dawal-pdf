//! Tests d'intégration pour la création de PDF (`dawal_core::create`).

use std::io::Cursor;

use dawal_core::*;
use image::{ColorType, ImageFormat, Rgba, RgbaImage};
use lopdf::Document;

fn make_png(w: u32, h: u32, transparent: bool) -> Vec<u8> {
    let mut img = RgbaImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        let a = if transparent && x < w / 2 { 128 } else { 255 };
        *p = Rgba([(x * 255 / w.max(1)) as u8, (y * 255 / h.max(1)) as u8, 180, a]);
    }
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png).unwrap();
    buf.into_inner()
}

fn make_jpeg(w: u32, h: u32) -> Vec<u8> {
    let mut buf = Vec::new();
    let pixels = vec![120u8; (w * h * 3) as usize];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80)
        .encode(&pixels, w, h, ColorType::Rgb8.into())
        .unwrap();
    buf
}

#[test]
fn creer_pdf_depuis_images_auto_orientation_et_transparence() {
    // 1re image portrait (PNG avec transparence), 2e image paysage (JPEG direct).
    let png = make_png(300, 500, true);
    let jpg = make_jpeg(600, 300);

    let bytes = create_pdf_from_images_bytes(&[png.clone(), jpg.clone()], &CreateFromImagesOptions::default()).unwrap();
    let pdf = PdfDocument::from_bytes(bytes.clone()).unwrap();
    assert_eq!(pdf.page_count(), 2);

    // Orientation Auto : page 1 portrait A4, page 2 paysage A4.
    let s0 = pdf.page_size(0).unwrap();
    let s1 = pdf.page_size(1).unwrap();
    assert!(s0.height > s0.width, "page 1 portrait attendue : {s0:?}");
    assert!(s1.width > s1.height, "page 2 paysage attendue : {s1:?}");

    // Vérifier que le JPEG est inséré directement (DCTDecode) et que le PNG transparent a un /SMask.
    let lo = Document::load_mem(&bytes).unwrap();
    let imgs = pdf.images().unwrap();
    assert_eq!(imgs.len(), 2);
    assert_eq!(imgs[0].filter, "FlateDecode");
    assert_eq!(imgs[1].filter, "DCTDecode");
    let p0_img = lo.get_object(imgs[0].object).unwrap().as_stream().unwrap();
    assert!(p0_img.dict.has(b"SMask"), "transparence PNG doit produire un /SMask");

    pdf.render_page(0, 0.5).unwrap();
    pdf.render_page(1, 0.5).unwrap();

    // Mode FitImage : dimensions exactes de chaque image.
    let fit = create_pdf_from_images_bytes(
        &[png, jpg],
        &CreateFromImagesOptions {
            format: CreatePageFormat::FitImage,
            orientation: CreateOrientation::Auto,
            margin_pt: 0.0,
        },
    )
    .unwrap();
    let fit_pdf = PdfDocument::from_bytes(fit).unwrap();
    assert_eq!(fit_pdf.page_size(0).unwrap(), PageSize { width: 300.0, height: 500.0 });
    assert_eq!(fit_pdf.page_size(1).unwrap(), PageSize { width: 600.0, height: 300.0 });
}

#[test]
fn creer_pdf_pages_vierges() {
    let bytes = create_blank_pdf_bytes(&CreateBlankOptions {
        page_count: 3,
        format: CreatePageFormat::Letter,
        landscape: true,
    })
    .unwrap();
    let pdf = PdfDocument::from_bytes(bytes).unwrap();
    assert_eq!(pdf.page_count(), 3);
    assert_eq!(pdf.page_size(0).unwrap(), PageSize { width: 792.0, height: 612.0 });
    pdf.render_page(2, 0.5).unwrap();

    assert!(create_blank_pdf_bytes(&CreateBlankOptions { page_count: 0, ..Default::default() }).is_err());
    assert!(create_blank_pdf_bytes(&CreateBlankOptions { page_count: 501, ..Default::default() }).is_err());
}

#[test]
fn creer_pdf_depuis_texte_unicode_multipages() {
    let long_para = "Dawal PDF crée des documents propres avec accents français : é, è, ê, à, ç, œ, « guillemets » et cœur Rust. ".repeat(35);
    let (bytes, pages) = create_pdf_from_text_bytes(&CreateFromTextOptions {
        title: Some("Rapport d'activité — Été 2026".into()),
        body: format!("{long_para}\n\nhttps://exemple.dawal.pdf/chemin-tres-long-sans-aucun-espace-qui-doit-etre-coupe-proprement-sans-depasser-la-marge"),
        format: CreatePageFormat::A4,
        landscape: false,
        font_size: 12.0,
        margin_pt: 56.7,
    })
    .unwrap();

    assert!(pages >= 2, "le long texte doit paginer sur plusieurs pages ({pages})");
    let pdf = PdfDocument::from_bytes(bytes).unwrap();
    assert_eq!(pdf.page_count(), pages);
    // Texte consultable et accentué relu par hayro.
    assert!(!pdf.search("Rapport d'activité", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(!pdf.search("accents français", &SearchOptions::default(), 5).unwrap().is_empty());
    for i in 0..pages {
        pdf.render_page(i, 0.5).unwrap();
    }
}

#[test]
fn creer_pdf_erreurs_et_disque() {
    assert!(matches!(
        create_pdf_from_images_bytes(&[], &CreateFromImagesOptions::default()),
        Err(DawalError::NothingToDo)
    ));
    assert!(create_pdf_from_images_bytes(&[b"pas une image".to_vec()], &CreateFromImagesOptions::default()).is_err());
    assert!(matches!(
        create_pdf_from_text_bytes(&CreateFromTextOptions::default()),
        Err(DawalError::NothingToDo)
    ));
    assert!(
        create_pdf_from_images_bytes(
            &[make_jpeg(100, 100)],
            &CreateFromImagesOptions { margin_pt: 400.0, ..Default::default() }
        )
        .is_err()
    );

    let dir = tempfile::tempdir().unwrap();
    let img_path = dir.path().join("photo.png");
    let out_img = dir.path().join("from_img.pdf");
    let out_txt = dir.path().join("from_txt.pdf");
    let out_blank = dir.path().join("blank.pdf");
    std::fs::write(&img_path, make_png(200, 150, false)).unwrap();

    assert_eq!(create_pdf_from_images(&[&img_path], &out_img, &CreateFromImagesOptions::default()).unwrap(), 1);
    assert_eq!(
        create_pdf_from_text(&out_txt, &CreateFromTextOptions { title: None, body: "Bonjour Dawal !".into(), ..Default::default() }).unwrap(),
        1
    );
    assert_eq!(create_blank_pdf(&out_blank, &CreateBlankOptions { page_count: 2, ..Default::default() }).unwrap(), 2);

    assert_eq!(PdfDocument::open(&out_img).unwrap().page_count(), 1);
    assert_eq!(PdfDocument::open(&out_txt).unwrap().page_count(), 1);
    assert_eq!(PdfDocument::open(&out_blank).unwrap().page_count(), 2);

    // Marges NaN / négatives refusées.
    assert!(
        create_pdf_from_images_bytes(
            &[make_jpeg(50, 50)],
            &CreateFromImagesOptions { margin_pt: f32::NAN, ..Default::default() }
        )
        .is_err()
    );
    assert!(
        create_pdf_from_images_bytes(
            &[make_jpeg(50, 50)],
            &CreateFromImagesOptions { margin_pt: -10.0, ..Default::default() }
        )
        .is_err()
    );
    // FitImage sur pages vierges / texte retombe proprement sur A4.
    let blank_fit = create_blank_pdf_bytes(&CreateBlankOptions {
        page_count: 1,
        format: CreatePageFormat::FitImage,
        landscape: false,
    })
    .unwrap();
    let sz = PdfDocument::from_bytes(blank_fit).unwrap().page_size(0).unwrap();
    assert!((sz.width - 595.28).abs() < 0.5 && (sz.height - 841.89).abs() < 0.5);
}

#[test]
fn texte_nfd_bom_emoji_indentation_et_lignes_vides_initiales() {
    // 1. NFD ("e\u{0301}") + emoji (absent d'Arimo) + BOM + titre avec retour à la ligne + tabulations.
    let nfd_with_emoji = "\u{FEFF}Cafe\u{0301} 😀\n\tLigne indentée\n    Quatre espaces";
    let (bytes, pages) = create_pdf_from_text_bytes(&CreateFromTextOptions {
        title: Some("Titre\navec\tretour".into()),
        body: nfd_with_emoji.into(),
        format: CreatePageFormat::A4,
        landscape: false,
        font_size: 12.0,
        margin_pt: 56.7,
    })
    .unwrap();
    assert_eq!(pages, 1);
    let pdf = PdfDocument::from_bytes(bytes).unwrap();
    let txt = pdf.text_index().unwrap().pages[0].text();
    assert!(txt.contains("Café"), "accent NFD doit être normalisé NFC même en présence d'un emoji : {txt:?}");
    assert!(!txt.contains('\u{FEFF}'), "le BOM ne doit pas rester dans le PDF");
    assert!(txt.contains("Titre avec"), "le titre avec saut de ligne doit être aplati : {txt:?}");
    assert!(txt.contains("Ligne indentée"));
    pdf.render_page(0, 0.5).unwrap();

    // 2. Plus d'une page entière de lignes vides en tête : le texte final doit rester DANS la page !
    let many_blanks = format!("{}Texte visible après lignes vides", "\n".repeat(80));
    let (bytes2, pages2) = create_pdf_from_text_bytes(&CreateFromTextOptions {
        title: None,
        body: many_blanks,
        format: CreatePageFormat::A4,
        landscape: false,
        font_size: 12.0,
        margin_pt: 56.7,
    })
    .unwrap();
    assert!(pages2 >= 2, "80 lignes vides doivent paginer sur ≥ 2 pages ({pages2})");
    let pdf2 = PdfDocument::from_bytes(bytes2).unwrap();
    let hits = pdf2.search("Texte visible", &SearchOptions::default(), 5).unwrap();
    assert_eq!(hits.len(), 1);
    let rect = hits[0].rects[0];
    assert!(rect.y >= 40.0 && rect.y <= 800.0, "le texte ne doit jamais sortir hors de la page : {rect:?}");
    pdf2.render_page(pages2 - 1, 0.5).unwrap();
}

#[test]
fn fit_image_ignore_orientation_forcee() {
    let wide = make_png(100, 50, false);
    let fit = create_pdf_from_images_bytes(
        &[wide],
        &CreateFromImagesOptions {
            format: CreatePageFormat::FitImage,
            orientation: CreateOrientation::Portrait,
            margin_pt: 0.0,
        },
    )
    .unwrap();
    assert_eq!(PdfDocument::from_bytes(fit).unwrap().page_size(0).unwrap(), PageSize { width: 100.0, height: 50.0 });
}
