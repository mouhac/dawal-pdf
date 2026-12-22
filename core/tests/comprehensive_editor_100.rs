//! Batterie exhaustive de tests (T001 à T067) couvrant l'intégralité de l'éditeur de PDF :
//! - Création PDF vierge (« Créer un PDF »), alignements, interlignes, polices, accents, listes
//! - Formatage partiel par fragments (`TextSpanRun`) : couleur, police, taille, gras, italique,
//!   souligné, barré, surlignage partiel, espacement caractères, retour à la ligne multi-spans
//! - Scénarios exacts signalés par l'utilisateur : double-clic/copie/validation no-op, Backspace,
//!   agrandissement/raccourcissement, Undo/Redo bit-à-bit, zéro découpe en bas, zéro saut en haut
//! - Duplication (texte riche, formes, tableaux, images), rotation, en-têtes/pieds de page
//! - Vrais PDF réels (`contrat-libreoffice.pdf`, `contrat-chrome.pdf`, `ndimbal_test.pdf`, `proforma_test.pdf`)
//! - Génération de planches PNG haute résolution (150 DPI) pour inspection visuelle directe.

use std::path::PathBuf;

use dawal_core::{
    CreatePageFormat, EnginePreference, ExportFormat, ExportOptions, HeaderFooterSpec, PdfDocument, RichTextBox,
    SearchOptions, ShapeKind, ShapeSpec, TableSpec, TextAlign, TextRect, TextSpanRun, export_document,
};

fn blank_a4() -> PdfDocument {
    PdfDocument::new_blank(CreatePageFormat::A4, false, 1, EnginePreference::Auto).expect("new_blank A4")
}

fn plain_box(page: usize, x: f32, y: f32, w: f32, text: &str) -> RichTextBox {
    RichTextBox {
        page,
        rect: TextRect { x, y, width: w, height: 0.0 },
        text: text.to_string(),
        font_family: "Arial".into(),
        font_size: 14.0,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x111827,
        background_color: None,
        align: TextAlign::Left,
        line_spacing: 1.32,
        char_spacing: 0.0,
        spans: Vec::new(),
    }
}

fn span(text: &str) -> TextSpanRun {
    TextSpanRun {
        text: text.to_string(),
        font_family: "Arial".into(),
        font_size: 14.0,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x111827,
        background_color: None,
        char_spacing: 0.0,
    }
}

fn decode_rgba(png: &[u8]) -> image::RgbaImage {
    image::load_from_memory(png).expect("decode png").to_rgba8()
}

/// Compte les pixels non blancs (au moins un canal < 245) dans un rectangle en points PDF.
fn non_white_pixels_in_rect(img: &image::RgbaImage, scale: f32, r: TextRect) -> usize {
    let x0 = ((r.x * scale).floor() as i32).max(0) as u32;
    let y0 = ((r.y * scale).floor() as i32).max(0) as u32;
    let x1 = (((r.x + r.width) * scale).ceil() as u32).min(img.width());
    let y1 = (((r.y + r.height) * scale).ceil() as u32).min(img.height());
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y).0;
            if p[0] < 245 || p[1] < 245 || p[2] < 245 {
                n += 1;
            }
        }
    }
    n
}

/// Compte les pixels correspondant approximativement à une couleur RGB dans un rectangle en points PDF.
fn color_pixels_in_rect(img: &image::RgbaImage, scale: f32, r: TextRect, target: u32, tol: i32) -> usize {
    let tr = ((target >> 16) & 0xFF) as i32;
    let tg = ((target >> 8) & 0xFF) as i32;
    let tb = (target & 0xFF) as i32;
    let x0 = ((r.x * scale).floor() as i32).max(0) as u32;
    let y0 = ((r.y * scale).floor() as i32).max(0) as u32;
    let x1 = (((r.x + r.width) * scale).ceil() as u32).min(img.width());
    let y1 = (((r.y + r.height) * scale).ceil() as u32).min(img.height());
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y).0;
            if (p[0] as i32 - tr).abs() <= tol
                && (p[1] as i32 - tg).abs() <= tol
                && (p[2] as i32 - tb).abs() <= tol
            {
                n += 1;
            }
        }
    }
    n
}

/// Barycentre horizontal (en points PDF) des pixels non blancs dans une bande verticale.
fn ink_centroid_x_pt(img: &image::RgbaImage, scale: f32, y_pt: f32, h_pt: f32) -> Option<f64> {
    let y0 = ((y_pt * scale).floor() as i32).max(0) as u32;
    let y1 = (((y_pt + h_pt) * scale).ceil() as u32).min(img.height());
    let mut sum_x = 0.0f64;
    let mut count = 0usize;
    for y in y0..y1 {
        for x in 0..img.width() {
            let p = img.get_pixel(x, y).0;
            if p[0] < 230 || p[1] < 230 || p[2] < 230 {
                sum_x += x as f64 / scale as f64;
                count += 1;
            }
        }
    }
    (count > 0).then(|| sum_x / count as f64)
}

/// Boîte englobante réelle (en points PDF) de tous les pixels non blancs d'une zone.
fn ink_bbox_in_rect(img: &image::RgbaImage, scale: f32, r: TextRect) -> Option<(f32, f32, f32, f32)> {
    let x0 = ((r.x * scale).floor() as i32).max(0) as u32;
    let y0 = ((r.y * scale).floor() as i32).max(0) as u32;
    let x1 = (((r.x + r.width) * scale).ceil() as u32).min(img.width());
    let y1 = (((r.y + r.height) * scale).ceil() as u32).min(img.height());
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y).0;
            if p[0] < 235 || p[1] < 235 || p[2] < 235 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    (min_x <= max_x).then(|| {
        (
            min_x as f32 / scale,
            min_y as f32 / scale,
            max_x as f32 / scale,
            max_y as f32 / scale,
        )
    })
}

fn make_sample_png_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let border = x < 4 || y < 4 || x + 4 >= w || y + 4 >= h;
            let px = if border {
                [0x1D, 0x4E, 0xD8, 255]
            } else {
                [(x * 255 / w.max(1)) as u8, (y * 255 / h.max(1)) as u8, 180, 220]
            };
            img.put_pixel(x, y, image::Rgba(px));
        }
    }
    let mut buf = Vec::new();
    let mut cur = std::io::Cursor::new(&mut buf);
    img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
    buf
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

// ============================================================================
// GROUPE A (T001-T015) : Création PDF vierge & texte simple / multiligne
// ============================================================================

#[test]
fn t001_to_t005_blank_text_multiline_accents_tabs_and_bounds() {
    // T001 : texte simple + géométrie exacte (zéro débordement haut/bas)
    let mut doc = blank_a4();
    doc.add_text_box(&plain_box(0, 60.0, 80.0, 300.0, "Bonjour Dawal PDF gpqyj")).unwrap();
    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks.len(), 1);
    let b = &blocks[0];
    assert!(b.is_dawal_box);
    assert_eq!(b.text, "Bonjour Dawal PDF gpqyj");
    assert!((b.rect.x - 60.0).abs() < 0.1);
    assert!((b.rect.y - 80.0).abs() < 0.1);
    assert!((b.rect.width - 300.0).abs() < 0.1);
    let img = decode_rgba(&doc.render_page(0, 2.0).unwrap().png);
    let bbox = ink_bbox_in_rect(&img, 2.0, TextRect { x: 50.0, y: 60.0, width: 320.0, height: 60.0 }).expect("ink");
    assert!(bbox.1 >= b.rect.y - 1.0, "encre au-dessus du cadre: top={} rect.y={}", bbox.1, b.rect.y);
    assert!(bbox.3 <= b.rect.y + b.rect.height + 1.0, "jambages coupés en bas: bottom={} rect_bottom={}", bbox.3, b.rect.y + b.rect.height);

    // T002 : multiligne avec retour auto en paysage + descenders
    let mut land = PdfDocument::new_blank(CreatePageFormat::A4, true, 1, EnginePreference::Auto).unwrap();
    let long_para = "Un paragraphe complet avec plusieurs jambages g, p, q, y, j pour vérifier que le retour à la ligne automatique ne coupe jamais le bas de la dernière ligne.";
    land.add_text_box(&plain_box(0, 50.0, 70.0, 220.0, long_para)).unwrap();
    let b2 = &land.text_blocks(0).unwrap()[0];
    assert!(b2.line_count >= 3, "devrait tenir sur >=3 lignes, reçu {}", b2.line_count);
    let img2 = decode_rgba(&land.render_page(0, 2.0).unwrap().png);
    let bbox2 = ink_bbox_in_rect(&img2, 2.0, TextRect { x: 40.0, y: 60.0, width: 250.0, height: 220.0 }).expect("ink2");
    assert!(bbox2.3 <= b2.rect.y + b2.rect.height + 1.5, "dernière ligne dépassant la boîte: {} > {}", bbox2.3, b2.rect.y + b2.rect.height);

    // T003 : retours explicites & lignes vides (\n\n)
    let mut doc3 = blank_a4();
    doc3.add_text_box(&plain_box(0, 60.0, 80.0, 300.0, "Ligne 1\n\nLigne 3\n\n\nLigne 6")).unwrap();
    let b3 = &doc3.text_blocks(0).unwrap()[0];
    assert_eq!(b3.text, "Ligne 1\n\nLigne 3\n\n\nLigne 6");
    assert!(b3.line_count >= 6, "line_count doit refléter les lignes vides: {}", b3.line_count);

    // T004 : accents français, guillemets, œ, €, symboles
    let mut doc4 = blank_a4();
    let fr = "Éàèêëîïôùûçœæ€ « Bonjour ! » — 100 %";
    doc4.add_text_box(&plain_box(0, 60.0, 80.0, 420.0, fr)).unwrap();
    assert_eq!(doc4.text_blocks(0).unwrap()[0].text, fr);
    assert!(!doc4.search("Bonjour", &SearchOptions::default(), 10).unwrap().is_empty());

    // T005 : normalisation \r\n et \t identique entre add_text_box et replace_block_in_box
    let mut doc5 = blank_a4();
    doc5.add_text_box(&plain_box(0, 60.0, 80.0, 350.0, "A\tB\r\nC")).unwrap();
    let b5 = &doc5.text_blocks(0).unwrap()[0];
    assert_eq!(b5.text, "A    B\nC");
    let rep = doc5.replace_block_in_box(0, b5.index, &b5.text, "A\tB\r\nC", None, 0.0).unwrap();
    assert_eq!(rep.replaced, 0, "tab/CRLF identique après normalisation doit être un no-op");
}

#[test]
fn t006_to_t010_alignments_line_spacings_char_spacings_fonts_and_decorations() {
    // T006 : alignements Gauche / Centre / Droite / Justifié
    let mut doc = blank_a4();
    for (idx, align) in [TextAlign::Left, TextAlign::Center, TextAlign::Right].into_iter().enumerate() {
        let mut spec = plain_box(0, 60.0, 60.0 + idx as f32 * 50.0, 460.0, "Texte court");
        spec.align = align;
        doc.add_text_box(&spec).unwrap();
    }
    let mut just = plain_box(
        0,
        60.0,
        240.0,
        300.0,
        "La justification répartit les espaces proprement entre tous les mots jusqu'à la marge droite de la zone de texte.",
    );
    just.align = TextAlign::Justify;
    doc.add_text_box(&just).unwrap();
    let img = decode_rgba(&doc.render_page(0, 2.0).unwrap().png);
    let cx_left = ink_centroid_x_pt(&img, 2.0, 58.0, 30.0).unwrap();
    let cx_center = ink_centroid_x_pt(&img, 2.0, 108.0, 30.0).unwrap();
    let cx_right = ink_centroid_x_pt(&img, 2.0, 158.0, 30.0).unwrap();
    assert!(cx_left < cx_center - 80.0 && cx_center < cx_right - 80.0, "alignements incohérents: L={cx_left} C={cx_center} R={cx_right}");

    // T007 : tous les interlignes (0.85 à 2.5) sans découpe en bas ni espace géant en haut
    for &ls in &[0.85f32, 1.0, 1.15, 1.32, 1.5, 2.0, 2.5] {
        let mut d = blank_a4();
        let mut spec = plain_box(0, 60.0, 100.0, 300.0, "Ligne 1 gpqyj\nLigne 2 gpqyj\nLigne 3 gpqyj");
        spec.line_spacing = ls;
        spec.underline = true;
        spec.background_color = Some(0xF1F5F9);
        d.add_text_box(&spec).unwrap();
        let b = &d.text_blocks(0).unwrap()[0];
        let png = d.render_page(0, 2.0).unwrap().png;
        let rgba = decode_rgba(&png);
        // Encre du texte foncé dans la boîte entière : rien ne doit dépasser en bas
        let ink_below = non_white_pixels_in_rect(
            &rgba,
            2.0,
            TextRect { x: 55.0, y: b.rect.y + b.rect.height + 2.0, width: 310.0, height: 25.0 },
        );
        assert_eq!(ink_below, 0, "interligne {ls}: encre débordant sous la boîte!");
        // Première ligne proche du haut (jamais un gouffre > 18pt au-dessus de la 1re ligne)
        let dark_top = color_pixels_in_rect(
            &rgba,
            2.0,
            TextRect { x: 60.0, y: 100.0, width: 200.0, height: 20.0 },
            0x111827,
            80,
        );
        assert!(dark_top > 15, "interligne {ls}: 1re ligne trop basse (faux espace en haut)!");
    }

    // T008 : espacement des caractères (-0.5 à 4.0)
    let mut prev_right = 0.0f32;
    for &cs in &[-0.5f32, 0.0, 0.5, 1.5, 4.0] {
        let mut d = blank_a4();
        let mut spec = plain_box(0, 60.0, 80.0, 450.0, "ABCDEFGHIJ");
        spec.char_spacing = cs;
        d.add_text_box(&spec).unwrap();
        let rgba = decode_rgba(&d.render_page(0, 2.0).unwrap().png);
        let bbox = ink_bbox_in_rect(&rgba, 2.0, TextRect { x: 55.0, y: 75.0, width: 460.0, height: 40.0 }).unwrap();
        assert!(bbox.2 > prev_right, "char_spacing {cs} doit élargir le texte: {} <= {}", bbox.2, prev_right);
        prev_right = bbox.2;
    }

    // T009 : toutes les familles de polices + B/I/BI
    let mut dfonts = blank_a4();
    let families = ["Arial", "Calibri", "Times New Roman", "Cambria", "Courier New", "Georgia"];
    for (i, fam) in families.iter().enumerate() {
        let mut spec = plain_box(0, 50.0, 50.0 + i as f32 * 40.0, 450.0, &format!("Police {fam} — Ééàç 123"));
        spec.font_family = (*fam).to_string();
        spec.bold = i % 2 == 1;
        spec.italic = i % 3 == 2;
        dfonts.add_text_box(&spec).unwrap();
    }
    assert_eq!(dfonts.text_blocks(0).unwrap().len(), families.len());
    assert!(!dfonts.render_page(0, 1.5).unwrap().png.is_empty());

    // T010 : souligné + barré + fond coloré
    let mut ddec = blank_a4();
    let mut spec = plain_box(0, 60.0, 100.0, 300.0, "Texte souligné et barré");
    spec.underline = true;
    spec.strikethrough = true;
    spec.color = 0xDC2626;
    spec.background_color = Some(0xFEF08A);
    ddec.add_text_box(&spec).unwrap();
    let rgba = decode_rgba(&ddec.render_page(0, 2.0).unwrap().png);
    assert!(color_pixels_in_rect(&rgba, 2.0, TextRect { x: 60.0, y: 100.0, width: 300.0, height: 30.0 }, 0xFEF08A, 25) > 200);
    assert!(color_pixels_in_rect(&rgba, 2.0, TextRect { x: 60.0, y: 100.0, width: 300.0, height: 30.0 }, 0xDC2626, 60) > 80);
}

#[test]
fn t011_to_t015_narrow_box_dark_bg_extremes_errors_and_lists() {
    // T011 : mot très long dans une boîte étroite (ne déborde pas à droite)
    let mut d = blank_a4();
    d.add_text_box(&plain_box(0, 60.0, 80.0, 60.0, "Anticonstitutionnellement")).unwrap();
    let rgba = decode_rgba(&d.render_page(0, 2.0).unwrap().png);
    let outside_right = non_white_pixels_in_rect(&rgba, 2.0, TextRect { x: 130.0, y: 70.0, width: 200.0, height: 200.0 });
    assert_eq!(outside_right, 0, "le mot long a débordé hors de la boîte étroite!");

    // T012 : texte blanc sur fond noir
    let mut d2 = blank_a4();
    let mut w = plain_box(0, 60.0, 80.0, 260.0, "BANDEAU BLANC SUR NOIR");
    w.color = 0xFFFFFF;
    w.background_color = Some(0x111827);
    w.bold = true;
    d2.add_text_box(&w).unwrap();
    let r2 = decode_rgba(&d2.render_page(0, 2.0).unwrap().png);
    assert!(color_pixels_in_rect(&r2, 2.0, TextRect { x: 60.0, y: 80.0, width: 260.0, height: 35.0 }, 0x111827, 25) > 300);

    // T013 : tailles extrêmes (4pt, 48pt, 120pt) + refus tailles invalides
    let mut d3 = blank_a4();
    for (i, sz) in [4.0f32, 48.0, 120.0].into_iter().enumerate() {
        let mut s = plain_box(0, 40.0, 40.0 + i as f32 * 160.0, 500.0, "Test");
        s.font_size = sz;
        d3.add_text_box(&s).unwrap();
    }
    assert_eq!(d3.text_blocks(0).unwrap().len(), 3);
    let mut bad = plain_box(0, 40.0, 40.0, 200.0, "Bad");
    bad.font_size = 0.0;
    assert!(d3.add_text_box(&bad).is_err());
    bad.font_size = 300.0;
    assert!(d3.add_text_box(&bad).is_err());
    bad.font_size = f32::NAN;
    assert!(d3.add_text_box(&bad).is_err());

    // T014 : texte vide & coordonnées NaN refusés
    assert!(d3.add_text_box(&plain_box(0, 40.0, 40.0, 200.0, "   \n  ")).is_err());
    let mut nan_box = plain_box(0, f32::NAN, 40.0, 200.0, "Hi");
    assert!(d3.add_text_box(&nan_box).is_err());
    nan_box.rect.x = 40.0;
    nan_box.rect.width = f32::INFINITY;
    assert!(d3.add_text_box(&nan_box).is_err());

    // T015 : listes à puces & numérotées
    let mut d5 = blank_a4();
    d5.add_text_box(&plain_box(0, 60.0, 80.0, 300.0, "• Premier point\n• Second point\n• Troisième point")).unwrap();
    d5.add_text_box(&plain_box(0, 60.0, 200.0, 300.0, "1. Étape un\n2. Étape deux\n3. Étape trois")).unwrap();
    let bl = d5.text_blocks(0).unwrap();
    assert_eq!(bl.len(), 2);
    assert_eq!(bl[0].text, "• Premier point\n• Second point\n• Troisième point");
    assert_eq!(bl[1].text, "1. Étape un\n2. Étape deux\n3. Étape trois");
}

// ============================================================================
// GROUPE B (T016-T033) : Formatage partiel par fragments (Rich Text Spans)
// ============================================================================

#[test]
fn t016_to_t026_partial_span_styling_colors_underline_fonts_sizes_highlights_and_wrap() {
    // T016 : un seul mot rouge dans un paragraphe noir
    let mut doc = blank_a4();
    let mut s_red = span("ROUGE");
    s_red.color = 0xDC2626;
    s_red.bold = true;
    let mut box1 = plain_box(0, 60.0, 80.0, 420.0, "Debut normal ROUGE fin normale");
    box1.spans = vec![span("Debut normal "), s_red, span(" fin normale")];
    doc.add_text_box(&box1).unwrap();
    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].spans.len(), 3);
    assert_eq!(blocks[0].spans[0].color, 0x111827);
    assert_eq!(blocks[0].spans[1].color, 0xDC2626);
    assert!(blocks[0].spans[1].bold);
    assert_eq!(blocks[0].spans[2].color, 0x111827);
    let img = decode_rgba(&doc.render_page(0, 2.0).unwrap().png);
    // Zone gauche (noir, 0 pixels rouges)
    assert_eq!(color_pixels_in_rect(&img, 2.0, TextRect { x: 60.0, y: 78.0, width: 75.0, height: 22.0 }, 0xDC2626, 45), 0);
    // Zone centrale (pixels rouges bien présents!)
    assert!(color_pixels_in_rect(&img, 2.0, TextRect { x: 135.0, y: 78.0, width: 80.0, height: 22.0 }, 0xDC2626, 55) > 25);
    // Zone droite (noir, 0 pixels rouges)
    assert_eq!(color_pixels_in_rect(&img, 2.0, TextRect { x: 225.0, y: 78.0, width: 120.0, height: 22.0 }, 0xDC2626, 45), 0);

    // T017 + T018 + T019 + T020 : souligné partiel + barré partiel + 3 polices différentes sur la même ligne
    let mut doc2 = blank_a4();
    let mut s_u = span("souligne");
    s_u.underline = true;
    s_u.color = 0x2563EB;
    let mut s_st = span("barre");
    s_st.strikethrough = true;
    s_st.font_family = "Times New Roman".into();
    s_st.italic = true;
    let mut s_mono = span("CODE()");
    s_mono.font_family = "Courier New".into();
    s_mono.bold = true;
    let mut box2 = plain_box(0, 50.0, 80.0, 480.0, "Normal souligne barre CODE()");
    box2.spans = vec![span("Normal "), s_u, span(" "), s_st, span(" "), s_mono];
    doc2.add_text_box(&box2).unwrap();
    let b2 = &doc2.text_blocks(0).unwrap()[0];
    assert_eq!(b2.spans.len(), 6);
    assert!(b2.spans[1].underline && !b2.spans[0].underline && !b2.spans[3].underline);
    assert!(b2.spans[3].strikethrough && b2.spans[3].font_family == "Times New Roman");
    assert!(b2.spans[5].bold && b2.spans[5].font_family == "Courier New");
    let img2 = decode_rgba(&doc2.render_page(0, 2.0).unwrap().png);
    // Bleu uniquement sous "souligne", pas sous "Normal"
    assert_eq!(color_pixels_in_rect(&img2, 2.0, TextRect { x: 50.0, y: 78.0, width: 42.0, height: 24.0 }, 0x2563EB, 50), 0);
    assert!(color_pixels_in_rect(&img2, 2.0, TextRect { x: 92.0, y: 78.0, width: 70.0, height: 24.0 }, 0x2563EB, 60) > 25);

    // T021 : tailles mélangées (10 pt + 28 pt + 12 pt) sur 2 lignes sans chevauchement vertical
    let mut doc3 = blank_a4();
    let mut big = span("GRAND");
    big.font_size = 28.0;
    big.bold = true;
    let mut small = span("petit ");
    small.font_size = 10.0;
    let mut box3 = plain_box(0, 60.0, 80.0, 400.0, "petit GRAND suite\nDeuxieme ligne GRAND bis");
    box3.spans = vec![small.clone(), big.clone(), span(" suite\nDeuxieme ligne "), big, span(" bis")];
    doc3.add_text_box(&box3).unwrap();
    let b3 = &doc3.text_blocks(0).unwrap()[0];
    assert!(b3.rect.height >= 65.0, "boîte multi-tailles trop petite: {}", b3.rect.height);
    let img3 = decode_rgba(&doc3.render_page(0, 2.0).unwrap().png);
    let below3 = non_white_pixels_in_rect(&img3, 2.0, TextRect { x: 55.0, y: b3.rect.y + b3.rect.height + 2.0, width: 410.0, height: 30.0 });
    assert_eq!(below3, 0, "les grandes tailles ont débordé sous la boîte!");

    // T022 : surlignage partiel (background_color sur 1 fragment uniquement)
    let mut doc4 = blank_a4();
    let mut hi = span("SURBRILLANCE");
    hi.background_color = Some(0xFFE63B);
    let mut box4 = plain_box(0, 60.0, 80.0, 420.0, "Avant SURBRILLANCE apres");
    box4.spans = vec![span("Avant "), hi, span(" apres")];
    doc4.add_text_box(&box4).unwrap();
    let img4 = decode_rgba(&doc4.render_page(0, 2.0).unwrap().png);
    assert_eq!(color_pixels_in_rect(&img4, 2.0, TextRect { x: 60.0, y: 78.0, width: 35.0, height: 22.0 }, 0xFFE63B, 30), 0);
    assert!(color_pixels_in_rect(&img4, 2.0, TextRect { x: 95.0, y: 78.0, width: 130.0, height: 22.0 }, 0xFFE63B, 35) > 200);
    assert_eq!(color_pixels_in_rect(&img4, 2.0, TextRect { x: 250.0, y: 78.0, width: 100.0, height: 22.0 }, 0xFFE63B, 30), 0);

    // T023 : mot bicolore ("bon" noir + "jour" rouge) collé lors du retour à la ligne
    let mut doc5 = blank_a4();
    let mut jour = span("jour");
    jour.color = 0xDC2626;
    let mut box5 = plain_box(0, 60.0, 80.0, 145.0, "Voici un tres beau bonjour ici");
    box5.spans = vec![span("Voici un tres beau bon"), jour, span(" ici")];
    doc5.add_text_box(&box5).unwrap();
    let blocks5 = doc5.text_blocks(0).unwrap();
    assert_eq!(blocks5[0].text, "Voici un tres beau bonjour ici");
    assert!(!doc5.search("bonjour", &SearchOptions::default(), 5).unwrap().is_empty());

    // T024 + T025 + T026 : justification multi-spans + \n\n + char_spacing isolé (Tc remis à 0)
    let mut doc6 = blank_a4();
    let mut spaced = span("ESPACE");
    spaced.char_spacing = 3.5;
    spaced.color = 0x16A34A;
    let mut box6 = plain_box(
        0,
        60.0,
        80.0,
        280.0,
        "Paragraphe justifie avec mot ESPACE suivi de texte normal qui revient a la ligne.\n\nSecond paragraphe normal.",
    );
    box6.align = TextAlign::Justify;
    box6.spans = vec![
        span("Paragraphe justifie avec mot "),
        spaced,
        span(" suivi de texte normal qui revient a la ligne.\n\nSecond paragraphe normal."),
    ];
    doc6.add_text_box(&box6).unwrap();
    let b6 = &doc6.text_blocks(0).unwrap()[0];
    assert_eq!(b6.spans.len(), 3);
    assert!((b6.spans[1].char_spacing - 3.5).abs() < 0.01);
    assert!(b6.spans[2].char_spacing.abs() < 0.01);
    assert!(!doc6.render_page(0, 1.5).unwrap().png.is_empty());
}

#[test]
fn t027_to_t033_spans_edit_restyle_save_reopen_search_export_and_validation() {
    let mut doc = blank_a4();
    let mut red = span("IMPORTANT");
    red.color = 0xDC2626;
    red.bold = true;
    red.underline = true;
    let mut box1 = plain_box(0, 60.0, 80.0, 380.0, "Debut IMPORTANT fin");
    box1.spans = vec![span("Debut "), red.clone(), span(" fin")];
    doc.add_text_box(&box1).unwrap();

    // T027 : replace_block_in_box conserve les spans non touchés
    let b = doc.text_blocks(0).unwrap()[0].clone();
    doc.replace_block_in_box(0, b.index, &b.text, "Debut IMPORTANT modifie", None, 0.0).unwrap();
    let b_after = &doc.text_blocks(0).unwrap()[0];
    assert_eq!(b_after.text, "Debut IMPORTANT modifie");
    assert_eq!(b_after.spans.len(), 3);
    assert_eq!(b_after.spans[1].text, "IMPORTANT");
    assert_eq!(b_after.spans[1].color, 0xDC2626);
    assert!(b_after.spans[1].underline);

    // T028 : restyle d'un bloc plain en multi-spans atomique en 1 cran Undo
    doc.add_text_box(&plain_box(0, 60.0, 160.0, 340.0, "Bloc simple a enrichir")).unwrap();
    let b2 = doc.text_blocks(0).unwrap()[1].clone();
    let mut rich2 = plain_box(0, b2.rect.x, b2.rect.y, b2.rect.width, "Bloc simple a enrichir");
    let mut enr = span("enrichir");
    enr.color = 0x7C3AED;
    enr.italic = true;
    rich2.spans = vec![span("Bloc simple a "), enr];
    doc.restyle_block(0, b2.index, &b2.text, &rich2).unwrap();
    assert_eq!(doc.text_blocks(0).unwrap()[1].spans.len(), 2);
    assert!(doc.undo().unwrap());
    assert!(doc.text_blocks(0).unwrap()[1].spans.is_empty());
    assert!(doc.redo().unwrap());
    assert_eq!(doc.text_blocks(0).unwrap()[1].spans.len(), 2);

    // T029 : sauvegarde disque + réouverture → tous les spans intacts
    let tmp_pdf = std::env::temp_dir().join("dawal_t029_spans.pdf");
    doc.save_as(&tmp_pdf).unwrap();
    let reopened = PdfDocument::open(&tmp_pdf).unwrap();
    let rblocks = reopened.text_blocks(0).unwrap();
    assert_eq!(rblocks.len(), 2);
    assert_eq!(rblocks[0].spans.len(), 3);
    assert_eq!(rblocks[0].spans[1].color, 0xDC2626);
    assert_eq!(rblocks[1].spans.len(), 2);
    assert_eq!(rblocks[1].spans[1].color, 0x7C3AED);

    // T030 : recherche sur le texte multi-spans
    assert!(!reopened.search("IMPORTANT", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(!reopened.search("enrichir", &SearchOptions::default(), 5).unwrap().is_empty());

    // T031 : export DOCX / HTML / TXT / MD d'un document multi-spans
    for (ext, fmt) in [
        ("docx", ExportFormat::Docx),
        ("html", ExportFormat::Html),
        ("txt", ExportFormat::Text),
        ("md", ExportFormat::Markdown),
    ] {
        let out_p = std::env::temp_dir().join(format!("dawal_t031_spans.{ext}"));
        let opts = ExportOptions { format: fmt, ..ExportOptions::default() };
        let rep = export_document(&reopened, &out_p, &opts).unwrap();
        assert!(!rep.files.is_empty());
        let _ = std::fs::remove_file(&out_p);
    }
    let _ = std::fs::remove_file(&tmp_pdf);

    // T032 : span avec taille invalide refusé proprement
    let mut bad_span = span("Bad");
    bad_span.font_size = 500.0;
    let mut bad_box = plain_box(0, 60.0, 260.0, 200.0, "Bad");
    bad_box.spans = vec![bad_span];
    assert!(doc.add_text_box(&bad_box).is_err());

    // T033 : multi-spans sur fond sombre
    let mut s1 = span("Titre ");
    s1.color = 0xFFFFFF;
    s1.bold = true;
    let mut s2 = span("accent");
    s2.color = 0xFACC15;
    let mut dark = plain_box(0, 60.0, 260.0, 280.0, "Titre accent");
    dark.background_color = Some(0x0F172A);
    dark.spans = vec![s1, s2];
    doc.add_text_box(&dark).unwrap();
    assert!(!doc.render_page(0, 1.5).unwrap().png.is_empty());
}

// ============================================================================
// GROUPE C (T034-T050) : Scénarios exacts utilisateur (No-op, Backspace, Undo, Dupliquer)
// ============================================================================

#[test]
fn t034_to_t043_exact_user_bug_scenarios_noop_undo_backspace_drift_resize_move() {
    let mut doc = blank_a4();
    let mut spec = plain_box(
        0,
        72.0,
        90.0,
        320.0,
        "Ligne 1 : Voici un texte normal\nLigne 2 : Deuxieme ligne complete\nLigne 3 : Troisieme ligne gpqyj",
    );
    spec.font_size = 14.0;
    spec.line_spacing = 1.32;
    doc.add_text_box(&spec).unwrap();
    let png_initial = doc.render_page(0, 2.0).unwrap().png;
    let bytes_initial = doc.bytes().to_vec();
    let b0 = doc.text_blocks(0).unwrap()[0].clone();

    // T034 : double-clic + copier + valider sans modif (replace_block_in_box no-op)
    let rep = doc.replace_block_in_box(0, b0.index, &b0.text, &b0.text, None, 0.0).unwrap();
    assert_eq!(rep.replaced, 0);
    assert_eq!(doc.bytes(), bytes_initial.as_slice(), "un no-op ne doit pas modifier le PDF");
    assert_eq!(doc.render_page(0, 2.0).unwrap().png, png_initial, "rendu PNG doit être identique bit-à-bit");

    // T035 : restyle_block no-op strict (aucune modification → 0 octets changés, 0 Undo fantôme)
    let noop_spec = RichTextBox {
        page: 0,
        rect: TextRect { x: b0.rect.x, y: b0.rect.y, width: b0.rect.width, height: 0.0 },
        text: b0.text.clone(),
        font_family: b0.font_name.clone(),
        font_size: b0.font_size,
        bold: b0.bold,
        italic: b0.italic,
        underline: b0.underline,
        strikethrough: b0.strikethrough,
        color: b0.color,
        background_color: b0.background_color,
        align: b0.align,
        line_spacing: b0.line_spacing,
        char_spacing: b0.char_spacing,
        spans: b0.spans.clone(),
    };
    doc.restyle_block(0, b0.index, &b0.text, &noop_spec).unwrap();
    assert_eq!(doc.bytes(), bytes_initial.as_slice(), "restyle no-op ne doit pas pousser d'étape");
    assert_eq!(doc.render_page(0, 2.0).unwrap().png, png_initial);

    // T035b : restyle_block no-op même quand Flutter envoie spans=[1 span uniforme] pour un bloc stocké avec spans=[]
    let mut noop_single_span = noop_spec.clone();
    noop_single_span.spans = vec![TextSpanRun {
        text: b0.text.clone(),
        font_family: b0.font_name.clone(),
        font_size: b0.font_size,
        bold: b0.bold,
        italic: b0.italic,
        underline: b0.underline,
        strikethrough: b0.strikethrough,
        color: b0.color,
        background_color: None,
        char_spacing: b0.char_spacing,
    }];
    doc.restyle_block(0, b0.index, &b0.text, &noop_single_span).unwrap();
    assert_eq!(doc.bytes(), bytes_initial.as_slice(), "1 span uniforme identique doit aussi être un no-op strict");

    // T036 : édition réelle + Undo → PNG identique bit-à-bit (zéro grossissement/déplacement/déformation!)
    doc.replace_block_in_box(0, b0.index, &b0.text, "Texte completement change", None, 0.0).unwrap();
    let png_edited = doc.render_page(0, 2.0).unwrap().png;
    assert_ne!(png_edited, png_initial);
    assert!(doc.undo().unwrap());
    assert_eq!(doc.render_page(0, 2.0).unwrap().png, png_initial, "après Undo le rendu doit être 100% identique!");
    let b_restored = &doc.text_blocks(0).unwrap()[0];
    assert_eq!(b_restored.text, b0.text);
    assert!((b_restored.font_size - b0.font_size).abs() < 0.01);
    assert!((b_restored.rect.x - b0.rect.x).abs() < 0.01);
    assert!((b_restored.rect.y - b0.rect.y).abs() < 0.01);
    assert!(doc.redo().unwrap());
    assert_eq!(doc.render_page(0, 2.0).unwrap().png, png_edited);
    assert!(doc.undo().unwrap());

    // T037 : boucle 10x Undo / Redo bit-à-bit
    for _ in 0..10 {
        assert!(doc.redo().unwrap());
        assert_eq!(doc.render_page(0, 1.5).unwrap().png, doc.render_page(0, 1.5).unwrap().png);
        assert!(doc.undo().unwrap());
        assert_eq!(doc.render_page(0, 2.0).unwrap().png, png_initial);
    }

    // T038 : Backspace raccourcissement (3 lignes → 1 ligne → suppression) sans fantôme
    let cur = doc.text_blocks(0).unwrap()[0].clone();
    let old_h = cur.rect.height;
    doc.replace_block_in_box(0, cur.index, &cur.text, "Une seule ligne restante", None, 0.0).unwrap();
    let b_short = &doc.text_blocks(0).unwrap()[0];
    assert!(b_short.rect.height < old_h * 0.55, "hauteur doit diminuer après Backspace: {} vs {}", b_short.rect.height, old_h);
    let rgba_short = decode_rgba(&doc.render_page(0, 2.0).unwrap().png);
    let ghost = non_white_pixels_in_rect(
        &rgba_short,
        2.0,
        TextRect { x: 60.0, y: b_short.rect.y + b_short.rect.height + 4.0, width: 340.0, height: 80.0 },
    );
    assert_eq!(ghost, 0, "pixels fantômes des lignes effacées encore visibles!");

    // T039 : allongement (1 ligne → 6 lignes) sans aucune découpe en bas
    let cur2 = doc.text_blocks(0).unwrap()[0].clone();
    let six = "Ligne 1\nLigne 2\nLigne 3\nLigne 4\nLigne 5\nLigne 6 finale gpqyj";
    doc.replace_block_in_box(0, cur2.index, &cur2.text, six, None, 0.0).unwrap();
    let b_long = &doc.text_blocks(0).unwrap()[0];
    assert_eq!(b_long.line_count, 6);
    let rgba_long = decode_rgba(&doc.render_page(0, 2.0).unwrap().png);
    let bottom_ink = non_white_pixels_in_rect(
        &rgba_long,
        2.0,
        TextRect { x: 70.0, y: b_long.rect.y + b_long.rect.height - 20.0, width: 320.0, height: 22.0 },
    );
    assert!(bottom_ink > 30, "la 6e ligne doit être bien rendue dans la boîte");
    let leak_below = non_white_pixels_in_rect(
        &rgba_long,
        2.0,
        TextRect { x: 70.0, y: b_long.rect.y + b_long.rect.height + 2.0, width: 320.0, height: 30.0 },
    );
    assert_eq!(leak_below, 0, "la 6e ligne déborde sous la boîte!");

    // T040 : 10 éditions successives sans aucune dérive de (x, y, width, font_size)
    let orig_rect = doc.text_blocks(0).unwrap()[0].rect;
    for k in 1..=10 {
        let cur_b = doc.text_blocks(0).unwrap()[0].clone();
        doc.replace_block_in_box(0, cur_b.index, &cur_b.text, &format!("Iteration numero {k}"), None, 0.0).unwrap();
    }
    let after10 = &doc.text_blocks(0).unwrap()[0];
    assert!((after10.rect.x - orig_rect.x).abs() < 0.01, "dérive X après 10 éditions");
    assert!((after10.rect.y - orig_rect.y).abs() < 0.01, "dérive Y après 10 éditions");
    assert!((after10.rect.width - orig_rect.width).abs() < 0.01, "dérive W après 10 éditions");
    assert!((after10.font_size - 14.0).abs() < 0.01, "dérive taille après 10 éditions");

    // T041 + T042 : redimensionnement poignée droite & gauche
    let cur_r = doc.text_blocks(0).unwrap()[0].clone();
    doc.replace_block_in_box(0, cur_r.index, &cur_r.text, "Texte assez long pour tester le redimensionnement", Some(160.0), 0.0).unwrap();
    let b_narrow = doc.text_blocks(0).unwrap()[0].clone();
    assert!((b_narrow.rect.width - 160.0).abs() < 0.5);
    assert!((b_narrow.rect.x - orig_rect.x).abs() < 0.5);
    doc.replace_block_in_box(0, b_narrow.index, &b_narrow.text, &b_narrow.text, Some(220.0), -20.0).unwrap();
    let b_left = doc.text_blocks(0).unwrap()[0].clone();
    assert!((b_left.rect.x - (orig_rect.x - 20.0)).abs() < 0.5);
    assert!((b_left.rect.width - 220.0).abs() < 0.5);

    // T043 : déplacement + garde no-op (<0.25 pt)
    let before_noop_move = doc.bytes().to_vec();
    doc.move_block(0, b_left.index, &b_left.text, 0.1, -0.1).unwrap();
    assert_eq!(doc.bytes(), before_noop_move.as_slice());
    doc.move_block(0, b_left.index, &b_left.text, 40.0, 55.0).unwrap();
    let b_moved = &doc.text_blocks(0).unwrap()[0];
    assert!((b_moved.rect.x - (b_left.rect.x + 40.0)).abs() < 0.5);
    assert!((b_moved.rect.y - (b_left.rect.y + 55.0)).abs() < 0.5);
}

#[test]
fn t044_to_t050_duplicate_text_shapes_tables_images_rotation_and_multipage() {
    let mut doc = blank_a4();

    // T044 : dupliquer un bloc texte riche (avec spans) → 2 blocs indépendants
    let mut s_hi = span("DUPLIQUE");
    s_hi.color = 0x2563EB;
    s_hi.bold = true;
    s_hi.underline = true;
    let mut orig = plain_box(0, 60.0, 60.0, 280.0, "Bloc DUPLIQUE original");
    orig.spans = vec![span("Bloc "), s_hi, span(" original")];
    doc.add_text_box(&orig).unwrap();
    let b0 = doc.text_blocks(0).unwrap()[0].clone();
    let mut dup = orig.clone();
    dup.rect.y = b0.rect.y + b0.rect.height + 12.0;
    doc.add_text_box(&dup).unwrap();
    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].spans.len(), 3);
    assert_eq!(blocks[1].spans.len(), 3);
    assert_eq!(blocks[1].spans[1].color, 0x2563EB);
    // Modifier le duplicata ne touche pas l'original
    doc.replace_block_in_box(0, blocks[1].index, &blocks[1].text, "Copie modifiee", None, 0.0).unwrap();
    assert_eq!(doc.text_blocks(0).unwrap()[0].text, "Bloc DUPLIQUE original");
    assert_eq!(doc.text_blocks(0).unwrap()[1].text, "Copie modifiee");

    // T045 + T048 : formes (surlignage, souligné, barré, rectangle, ellipse, ligne, flèche, crayon)
    // + ajout, duplication, déplacement, suppression et Undo
    let shapes = [
        (ShapeKind::Highlight, None, Some(0xFFE63B), 0.4f32, vec![]),
        (ShapeKind::Underline, Some(0xE5483B), None, 1.0, vec![]),
        (ShapeKind::Strikethrough, Some(0xDC2626), None, 1.0, vec![]),
        (ShapeKind::Rectangle, Some(0x2563EB), Some(0xDBEAFE), 1.0, vec![]),
        (ShapeKind::Ellipse, Some(0x16A34A), Some(0xDCFCE7), 1.0, vec![]),
        (ShapeKind::Line, Some(0x111827), None, 1.0, vec![vec![(60.0, 240.0), (220.0, 260.0)]]),
        (ShapeKind::Arrow, Some(0x7C3AED), None, 1.0, vec![vec![(240.0, 240.0), (380.0, 270.0)]]),
        (ShapeKind::Freehand, Some(0xEA580C), None, 1.0, vec![vec![(60.0, 290.0), (95.0, 310.0), (140.0, 285.0), (185.0, 315.0)]]),
    ];
    for (i, (kind, sc, fc, op, strokes)) in shapes.into_iter().enumerate() {
        doc.add_shape(&ShapeSpec {
            page: 0,
            kind,
            rect: TextRect { x: 60.0 + (i % 4) as f32 * 115.0, y: 170.0 + (i / 4) as f32 * 70.0, width: 95.0, height: 26.0 },
            strokes,
            stroke_color: sc,
            fill_color: fc,
            stroke_width: 2.2,
            opacity: op,
        })
        .unwrap();
    }
    assert_eq!(doc.page_annotations(0).unwrap().len(), 8);
    // Dupliquer le rectangle (#3)
    doc.duplicate_annotation(0, 3, 25.0, 35.0).unwrap();
    let anns = doc.page_annotations(0).unwrap();
    assert_eq!(anns.len(), 9);
    assert_eq!(anns[8].kind, "rectangle");
    assert!((anns[8].rect.x - (anns[3].rect.x + 25.0)).abs() < 0.5);
    assert!((anns[8].rect.y - (anns[3].rect.y + 35.0)).abs() < 0.5);
    // Supprimer le surlignage (#0) puis Undo
    doc.delete_annotation(0, 0).unwrap();
    assert_eq!(doc.page_annotations(0).unwrap().len(), 8);
    assert!(doc.undo().unwrap());
    assert_eq!(doc.page_annotations(0).unwrap().len(), 9);

    // T046 : tableau + duplication + modification en place indépendante
    let tbl = TableSpec {
        page: 0,
        x: 60.0,
        y: 360.0,
        width: 440.0,
        rows: vec![
            vec!["Article".into(), "Qté".into(), "Prix".into()],
            vec!["Impression".into(), "10".into(), "25 000 FCFA".into()],
        ],
        col_weights: vec![2.0, 1.0, 1.5],
        header_row: true,
        header_bg: 0x1E3A5F,
        header_text_color: 0xFFFFFF,
        cell_bg: Some(0xFFFFFF),
        zebra_bg: Some(0xF1F5F9),
        border_color: 0x94A3B8,
        border_width: 0.75,
        font_family: "Arial".into(),
        font_size: 11.0,
        text_color: 0x111827,
        bold: false,
        italic: false,
        underline: false,
        cell_padding: 6.0,
    };
    doc.add_table(&tbl).unwrap();
    let tbl_idx = doc.page_annotations(0).unwrap().len() - 1;
    doc.duplicate_annotation(0, tbl_idx, 0.0, 95.0).unwrap();
    let dup_idx = doc.page_annotations(0).unwrap().len() - 1;
    let mut dup_spec = doc.table_spec(0, dup_idx).unwrap();
    dup_spec.rows[1][0] = "Reliure modifiee".into();
    doc.replace_table(0, dup_idx, &dup_spec).unwrap();
    assert_eq!(doc.table_spec(0, tbl_idx).unwrap().rows[1][0], "Impression");
    assert_eq!(doc.table_spec(0, dup_idx).unwrap().rows[1][0], "Reliure modifiee");

    // T047 : image PNG avec alpha + duplication réutilisant le même XObject
    let png_bytes = make_sample_png_rgba(64, 48);
    doc.add_image(0, TextRect { x: 60.0, y: 600.0, width: 100.0, height: 75.0 }, &png_bytes).unwrap();
    let imgs1 = doc.images().unwrap();
    assert_eq!(imgs1.len(), 1);
    let size_before_dup = doc.bytes().len();
    doc.duplicate_image(
        0,
        imgs1[0].placement,
        &imgs1[0].name,
        TextRect { x: 200.0, y: 600.0, width: 100.0, height: 75.0 },
    )
    .unwrap();
    let imgs2 = doc.images().unwrap();
    assert_eq!(imgs2.len(), 2);
    assert_eq!(imgs2[0].object, imgs2[1].object, "dupliquer une image doit réutiliser le même XObject");
    assert!(doc.bytes().len() < size_before_dup + png_bytes.len() + 8192);
    assert!(doc.undo().unwrap());
    assert_eq!(doc.images().unwrap().len(), 1);
    assert!(doc.redo().unwrap());
    assert_eq!(doc.images().unwrap().len(), 2);

    // T049 : rotation 90° × 4 = 360°
    for _ in 0..4 {
        doc.rotate_page(0, 90).unwrap();
        assert!(!doc.render_page(0, 1.0).unwrap().png.is_empty());
    }

    // T050 : multipage + en-tête / pied de page {page}/{total} + delete_page + Undo
    doc.insert_blank_page(Some(0), CreatePageFormat::A4, false).unwrap();
    assert_eq!(doc.page_count(), 2);
    doc.add_text_box(&plain_box(1, 60.0, 90.0, 300.0, "Contenu de la page 2")).unwrap();
    doc.set_header_footer(&HeaderFooterSpec {
        header_left: "Dawal PDF".into(),
        header_center: "Test Complet".into(),
        header_right: "{date}".into(),
        footer_left: "Confidentiel".into(),
        footer_center: "Page {page} / {total}".into(),
        footer_right: String::new(),
        font_family: "Arial".into(),
        font_size: 9.0,
        color: 0x475569,
        bold: false,
        italic: false,
        margin_top_pt: 56.7,
        margin_bottom_pt: 56.7,
        margin_x_pt: 56.7,
        header_rule: true,
        footer_rule: true,
        skip_first_page: false,
        start_page_number: 1,
        date_text: "22/12/2026".into(),
    })
    .unwrap();
    assert!(!doc.search("Page 2 / 2", &SearchOptions::default(), 5).unwrap().is_empty());
    doc.delete_page(1).unwrap();
    assert_eq!(doc.page_count(), 1);
    assert!(doc.undo().unwrap());
    assert_eq!(doc.page_count(), 2);
}

// ============================================================================
// GROUPE D (T051-T066) : Vrais PDF (LibreOffice, Chrome, Ndimbal 19p, Proforma CMYK)
// ============================================================================

#[test]
fn t051_to_t058_real_fixtures_libreoffice_and_chrome_full_cycle() {
    for name in ["contrat-libreoffice.pdf", "contrat-chrome.pdf"] {
        let mut doc = PdfDocument::open(fixture(name)).expect(name);
        let orig_png = doc.render_page(0, 1.5).unwrap().png;
        let blocks = doc.text_blocks(0).unwrap();
        assert!(!blocks.is_empty(), "{name}: aucun bloc texte");
        let target = blocks.iter().find(|b| b.text.len() >= 10).unwrap_or(&blocks[0]).clone();

        // No-op strict
        let bytes0 = doc.bytes().to_vec();
        let rep0 = doc.replace_block_in_box(0, target.index, &target.text, &target.text, None, 0.0).unwrap();
        assert_eq!(rep0.replaced, 0);
        assert_eq!(doc.bytes(), bytes0.as_slice());

        // Edition + retour à la ligne auto si trop long sur une ligne unique
        let edited_text = format!("{} — texte rallonge pour verifier le retour a la ligne propre sur la page", target.text);
        doc.replace_block_in_box(0, target.index, &target.text, &edited_text, None, 0.0).unwrap();
        assert!(!doc.render_page(0, 1.5).unwrap().png.is_empty());

        // Undo restaure l'image bit-à-bit
        assert!(doc.undo().unwrap());
        assert_eq!(doc.render_page(0, 1.5).unwrap().png, orig_png, "{name}: Undo doit restaurer les pixels exacts");

        // Restyle en multi-spans (1 seul mot en rouge souligné!)
        let mut red = span("MODIFIE");
        red.color = 0xDC2626;
        red.bold = true;
        red.underline = true;
        let mut rspec = plain_box(0, target.rect.x, target.rect.y, target.rect.width.max(180.0), "Debut MODIFIE suite");
        rspec.font_size = target.font_size.clamp(8.0, 24.0);
        rspec.spans = vec![span("Debut "), red, span(" suite")];
        doc.restyle_block(0, target.index, &target.text, &rspec).unwrap();
        assert!(!doc.search("MODIFIE", &SearchOptions::default(), 5).unwrap().is_empty());

        // Undo remet tout d'origine
        assert!(doc.undo().unwrap());
        assert_eq!(doc.render_page(0, 1.5).unwrap().png, orig_png);
    }
}

#[test]
fn t059_to_t066_real_pdfs_ndimbal_and_proforma_if_present() {
    if let Ok(raw_p) = std::env::var("DAWAL_TEST_NDIMBAL") {
        let ndimbal_path = raw_p.trim();
        if std::path::Path::new(ndimbal_path).exists() {
            let mut doc = PdfDocument::open(ndimbal_path).expect("open ndimbal");
        assert_eq!(doc.page_count(), 19);
        let p0_orig = doc.render_page(0, 1.5).unwrap().png;
        let blocks = doc.text_blocks(0).unwrap();
        assert!(!blocks.is_empty());

        // Ajout d'un encadré multi-spans + surlignage + tableau + duplication
        let mut accent = span("VALIDÉ v0.8.2");
        accent.color = 0x16A34A;
        accent.bold = true;
        accent.underline = true;
        let mut note = plain_box(0, 60.0, 740.0, 380.0, "Statut du rapport : VALIDÉ v0.8.2 — contrôle complet.");
        note.background_color = Some(0xF0FDF4);
        note.spans = vec![span("Statut du rapport : "), accent, span(" — contrôle complet.")];
        doc.add_text_box(&note).unwrap();
        doc.add_shape(&ShapeSpec {
            page: 0,
            kind: ShapeKind::Highlight,
            rect: TextRect { x: 60.0, y: 120.0, width: 220.0, height: 18.0 },
            strokes: vec![],
            stroke_color: None,
            fill_color: Some(0xFFE63B),
            stroke_width: 1.0,
            opacity: 0.4,
        })
        .unwrap();
        doc.set_header_footer(&HeaderFooterSpec {
            header_left: "Rapport Ndimbal".into(),
            header_center: String::new(),
            header_right: "Révision QA".into(),
            footer_left: String::new(),
            footer_center: "Page {page} sur {total}".into(),
            footer_right: "22/12/2026".into(),
            font_family: "Arial".into(),
            font_size: 9.0,
            color: 0x475569,
            bold: false,
            italic: false,
            margin_top_pt: 36.0,
            margin_bottom_pt: 36.0,
            margin_x_pt: 50.0,
            header_rule: true,
            footer_rule: true,
            skip_first_page: false,
            start_page_number: 1,
            date_text: "22/12/2026".into(),
        })
        .unwrap();
        let tmp = std::env::temp_dir().join("dawal_t060_ndimbal_out.pdf");
        doc.save_as(&tmp).unwrap();
        let reopened = PdfDocument::open(&tmp).unwrap();
        assert_eq!(reopened.page_count(), 19);
        assert!(!reopened.search("Page 19 sur 19", &SearchOptions::default(), 5).unwrap().is_empty());
        let _ = std::fs::remove_file(&tmp);

        // Undo 3 fois → page 0 bit-à-bit identique à l'original!
        assert!(doc.undo().unwrap());
        assert!(doc.undo().unwrap());
        assert!(doc.undo().unwrap());
        assert_eq!(doc.render_page(0, 1.5).unwrap().png, p0_orig);
        }
    }

    if let Ok(raw_p) = std::env::var("DAWAL_TEST_PROFORMA") {
        let proforma_path = raw_p.trim();
        if std::path::Path::new(proforma_path).exists() {
            let mut doc = PdfDocument::open(proforma_path).expect("open proforma");
        let p0_orig = doc.render_page(0, 1.5).unwrap().png;
        let mut badge = span("BON POUR ACCORD");
        badge.color = 0x16A34A;
        badge.bold = true;
        badge.font_size = 16.0;
        let mut box_p = plain_box(0, 80.0, 680.0, 320.0, "Mention : BON POUR ACCORD (signé)");
        box_p.spans = vec![span("Mention : "), badge, span(" (signé)")];
        doc.add_text_box(&box_p).unwrap();
        doc.add_shape(&ShapeSpec {
            page: 0,
            kind: ShapeKind::Freehand,
            rect: TextRect { x: 80.0, y: 710.0, width: 120.0, height: 35.0 },
            strokes: vec![vec![(85.0, 735.0), (110.0, 715.0), (145.0, 740.0), (190.0, 720.0)]],
            stroke_color: Some(0x1D4ED8),
            fill_color: None,
            stroke_width: 2.4,
            opacity: 1.0,
        })
        .unwrap();
        assert!(!doc.render_page(0, 1.5).unwrap().png.is_empty());
        assert!(doc.undo().unwrap());
        assert!(doc.undo().unwrap());
        assert_eq!(doc.render_page(0, 1.5).unwrap().png, p0_orig);
        }
    }
}

// ============================================================================
// T067 : Génération des 4 planches PNG d'audit visuel (inspectées directement)
// ============================================================================

#[test]
fn t067_generate_visual_audit_png_sheets() {
    let Ok(out_dir) = std::env::var("DAWAL_VISUAL_AUDIT_DIR") else {
        return;
    };
    let dir = PathBuf::from(out_dir.trim());
    std::fs::create_dir_all(&dir).unwrap();

    // Planche 1 : Spans riches multi-couleurs, multi-polices, multi-tailles, surlignage partiel,
    // alignements et interlignes serrés (0.85, 1.0, 1.32, 2.0)
    let mut doc1 = blank_a4();
    let mut title_box = plain_box(0, 56.0, 48.0, 483.0, "Audit Visuel v0.8.2 — Texte Riche par Sélection");
    title_box.font_size = 20.0;
    title_box.bold = true;
    title_box.color = 0x1E3A5F;
    doc1.add_text_box(&title_box).unwrap();

    let mut red_u = span("rouge souligné");
    red_u.color = 0xDC2626;
    red_u.bold = true;
    red_u.underline = true;
    let mut blue_i = span("bleu italique Times");
    blue_i.color = 0x2563EB;
    blue_i.font_family = "Times New Roman".into();
    blue_i.italic = true;
    let mut hi_span = span("surligné jaune");
    hi_span.background_color = Some(0xFFE63B);
    hi_span.bold = true;
    let mut big_span = span("GRAND 22pt");
    big_span.font_size = 22.0;
    big_span.color = 0x7C3AED;
    big_span.bold = true;
    let mut strike = span("mot barré");
    strike.strikethrough = true;
    strike.color = 0x64748B;
    let mut code = span("Courier_Code()");
    code.font_family = "Courier New".into();
    code.background_color = Some(0xE2E8F0);

    let mut p1 = plain_box(
        0,
        56.0,
        92.0,
        483.0,
        "Dans ce paragraphe, seul ce passage est rouge souligné, puis celui-ci est en bleu italique Times, suivi d'un texte surligné jaune, d'un mot GRAND 22pt, d'un mot barré et d'un extrait Courier_Code() sans jamais altérer le reste du texte normal !",
    );
    p1.spans = vec![
        span("Dans ce paragraphe, seul ce passage est "),
        red_u,
        span(", puis celui-ci est en "),
        blue_i,
        span(", suivi d'un texte "),
        hi_span,
        span(", d'un mot "),
        big_span,
        span(", d'un "),
        strike,
        span(" et d'un extrait "),
        code,
        span(" sans jamais altérer le reste du texte normal !"),
    ];
    p1.background_color = Some(0xF8FAFC);
    doc1.add_text_box(&p1).unwrap();

    // Test interlignes 0.85, 1.0, 1.32, 2.0 avec jambages gpqyj + souligné
    for (i, ls) in [0.85f32, 1.0, 1.32, 2.0].into_iter().enumerate() {
        let mut bx = plain_box(
            0,
            56.0 + (i % 2) as f32 * 248.0,
            270.0 + (i / 2) as f32 * 115.0,
            232.0,
            &format!("Interligne {ls:.2} :\nLigne 2 gpqyj soulignée\nLigne 3 finale gpqyj"),
        );
        bx.line_spacing = ls;
        bx.underline = true;
        bx.background_color = Some(0xEFF6FF);
        doc1.add_text_box(&bx).unwrap();
    }

    // Alignement justifié multi-spans + liste à puces
    let mut jb = plain_box(
        0,
        56.0,
        530.0,
        483.0,
        "Paragraphe justifié avec plusieurs mots pour contrôler la répartition homogène sur toute la largeur entre les marges gauche et droite sans aucune découpe en bas de la boîte.",
    );
    jb.align = TextAlign::Justify;
    jb.background_color = Some(0xFEFCE8);
    doc1.add_text_box(&jb).unwrap();

    let list_box = plain_box(0, 56.0, 625.0, 483.0, "• Point un avec accents : été, naïve, cœur, 150 €\n• Point deux : retour à la ligne propre\n• Point trois : jambages g, p, q, y, j");
    doc1.add_text_box(&list_box).unwrap();
    let png1 = doc1.render_page(0, 2.0).unwrap().png;
    std::fs::write(dir.join("01_rich_spans_and_alignments.png"), &png1).unwrap();

    // Planche 2 : Duplication (texte riche, tableau modifié en place, formes, image) + En-tête/Pied de page
    let mut doc2 = blank_a4();
    let mut orig_t = plain_box(0, 56.0, 75.0, 483.0, "Original : Ce bloc a un mot VERT et sera dupliqué ci-dessous.");
    let mut green = span("VERT");
    green.color = 0x16A34A;
    green.bold = true;
    orig_t.spans = vec![span("Original : Ce bloc a un mot "), green, span(" et sera dupliqué ci-dessous.")];
    orig_t.background_color = Some(0xF0FDF4);
    doc2.add_text_box(&orig_t).unwrap();
    let b0 = doc2.text_blocks(0).unwrap()[0].clone();
    let mut dup_t = orig_t.clone();
    dup_t.rect.y = b0.rect.y + b0.rect.height + 12.0;
    doc2.add_text_box(&dup_t).unwrap();

    // Formes + surlignage + pinceau
    doc2.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Rectangle,
        rect: TextRect { x: 56.0, y: 170.0, width: 120.0, height: 50.0 },
        strokes: vec![],
        stroke_color: Some(0x2563EB),
        fill_color: Some(0xDBEAFE),
        stroke_width: 2.0,
        opacity: 1.0,
    })
    .unwrap();
    doc2.duplicate_annotation(0, 0, 140.0, 0.0).unwrap();
    doc2.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Arrow,
        rect: TextRect { x: 340.0, y: 175.0, width: 160.0, height: 40.0 },
        strokes: vec![vec![(340.0, 195.0), (500.0, 195.0)]],
        stroke_color: Some(0xDC2626),
        fill_color: None,
        stroke_width: 2.5,
        opacity: 1.0,
    })
    .unwrap();
    doc2.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Freehand,
        rect: TextRect { x: 56.0, y: 240.0, width: 200.0, height: 45.0 },
        strokes: vec![vec![(60.0, 275.0), (90.0, 245.0), (130.0, 280.0), (180.0, 250.0), (240.0, 270.0)]],
        stroke_color: Some(0x7C3AED),
        fill_color: None,
        stroke_width: 3.0,
        opacity: 1.0,
    })
    .unwrap();

    // Tableau + duplication + édition en place du 2e tableau
    let tbl = TableSpec {
        page: 0,
        x: 56.0,
        y: 310.0,
        width: 483.0,
        rows: vec![
            vec!["Désignation".into(), "Quantité".into(), "Montant".into()],
            vec!["Développement".into(), "5 jours".into(), "500 000 FCFA".into()],
            vec!["Tests & QA".into(), "2 jours".into(), "200 000 FCFA".into()],
        ],
        col_weights: vec![2.2, 1.0, 1.4],
        header_row: true,
        header_bg: 0x1E3A5F,
        header_text_color: 0xFFFFFF,
        cell_bg: Some(0xFFFFFF),
        zebra_bg: Some(0xF1F5F9),
        border_color: 0x94A3B8,
        border_width: 0.75,
        font_family: "Arial".into(),
        font_size: 11.0,
        text_color: 0x111827,
        bold: false,
        italic: false,
        underline: false,
        cell_padding: 6.0,
    };
    doc2.add_table(&tbl).unwrap();
    let t_idx = doc2.page_annotations(0).unwrap().len() - 1;
    doc2.duplicate_annotation(0, t_idx, 0.0, 120.0).unwrap();
    let t2_idx = doc2.page_annotations(0).unwrap().len() - 1;
    let mut t2_spec = doc2.table_spec(0, t2_idx).unwrap();
    t2_spec.header_bg = 0x0F766E;
    t2_spec.rows[1][0] = "Tableau dupliqué & modifié en place".into();
    doc2.replace_table(0, t2_idx, &t2_spec).unwrap();

    // Image + duplication
    let sample_img = make_sample_png_rgba(80, 60);
    doc2.add_image(0, TextRect { x: 56.0, y: 580.0, width: 120.0, height: 90.0 }, &sample_img).unwrap();
    let im = doc2.images().unwrap()[0].clone();
    doc2.duplicate_image(0, im.placement, &im.name, TextRect { x: 210.0, y: 580.0, width: 120.0, height: 90.0 }).unwrap();

    // En-tête & pied de page
    doc2.set_header_footer(&HeaderFooterSpec {
        header_left: "Dawal PDF v0.8.2".into(),
        header_center: "Planche d'audit #2".into(),
        header_right: "22/12/2026".into(),
        footer_left: "Normes PDF 20 mm".into(),
        footer_center: "Page {page} / {total}".into(),
        footer_right: "100 % Rust".into(),
        font_family: "Arial".into(),
        font_size: 9.0,
        color: 0x475569,
        bold: false,
        italic: false,
        margin_top_pt: 56.7,
        margin_bottom_pt: 56.7,
        margin_x_pt: 56.7,
        header_rule: true,
        footer_rule: true,
        skip_first_page: false,
        start_page_number: 1,
        date_text: "22/12/2026".into(),
    })
    .unwrap();
    let png2 = doc2.render_page(0, 2.0).unwrap().png;
    std::fs::write(dir.join("02_duplicate_shapes_table_image_hf.png"), &png2).unwrap();

    // Planche 3 : Vrai PDF Ndimbal modifié (si présent)
    if let Ok(raw_p) = std::env::var("DAWAL_TEST_NDIMBAL") {
        let ndimbal_path = raw_p.trim();
        if std::path::Path::new(ndimbal_path).exists() {
            let mut doc3 = PdfDocument::open(ndimbal_path).unwrap();
        let mut ok_span = span("CONTRÔLE VISUEL OK");
        ok_span.color = 0x16A34A;
        ok_span.bold = true;
        ok_span.underline = true;
        let mut banner = plain_box(0, 56.0, 745.0, 483.0, "Audit v0.8.2 : CONTRÔLE VISUEL OK sur vrai PDF 19 pages.");
        banner.background_color = Some(0xF0FDF4);
        banner.spans = vec![span("Audit v0.8.2 : "), ok_span, span(" sur vrai PDF 19 pages.")];
        doc3.add_text_box(&banner).unwrap();
        let png3 = doc3.render_page(0, 1.8).unwrap().png;
        std::fs::write(dir.join("03_real_pdf_ndimbal_edited.png"), &png3).unwrap();
        }
    }
}
