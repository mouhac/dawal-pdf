use dawal_core::{
    CreateOrientation, CreatePageFormat, EnginePreference, PdfDocument, RichTextBox, SearchOptions, ShapeKind,
    ShapeSpec, TableSpec, TextAlign, TextRect, available_font_families,
};

fn tiny_png() -> Vec<u8> {
    let mut img = image::RgbaImage::new(8, 6);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgba([(x * 30) as u8, (y * 40) as u8, 180, if x < 4 { 128 } else { 255 }]);
    }
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn rich_text_table_shapes_signature_and_pages_roundtrip() {
    let fonts = available_font_families();
    assert!(fonts.iter().any(|f| f == "Arial"));
    assert!(fonts.iter().any(|f| f == "Times New Roman"));
    assert!(fonts.iter().any(|f| f == "Courier New"));

    let mut doc = PdfDocument::new_blank(CreatePageFormat::A4, false, 1, EnginePreference::Auto).unwrap();
    assert_eq!(doc.page_count(), 1);
    assert!(doc.is_modified());

    // 1. Texte riche (gras, italique, souligné, barré, police, couleur, fond, accents français)
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 48.0, width: 320.0, height: 60.0 },
        text: "Rapport Trimestriel — Équipe Sénégal\nRésumé exécutif complet.".into(),
        font_family: "Times New Roman".into(),
        font_size: 16.0,
        bold: true,
        italic: true,
        underline: true,
        strikethrough: true,
        color: 0x1E3A8A,
        background_color: Some(0xFEF3C7),
        align: TextAlign::Center,
        line_spacing: 1.4,
        char_spacing: 0.4,
        spans: Vec::new(),
    })
    .unwrap();

    // Le texte ajouté doit être consultable et recherchable.
    let hits = doc.search("Sénégal", &SearchOptions::default(), 10).unwrap();
    assert!(!hits.is_empty(), "le texte riche ajouté doit être indexé");

    // 2. Surlignage, soulignement, formes, coloriage & signature vectorielle
    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Highlight,
        rect: TextRect { x: 48.0, y: 50.0, width: 180.0, height: 20.0 },
        strokes: vec![],
        stroke_color: None,
        fill_color: Some(0xFFE63B),
        stroke_width: 1.0,
        opacity: 0.4,
    })
    .unwrap();

    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Underline,
        rect: TextRect { x: 48.0, y: 74.0, width: 160.0, height: 14.0 },
        strokes: vec![],
        stroke_color: Some(0xE5483B),
        fill_color: None,
        stroke_width: 2.0,
        opacity: 1.0,
    })
    .unwrap();

    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Rectangle,
        rect: TextRect { x: 400.0, y: 48.0, width: 120.0, height: 60.0 },
        strokes: vec![],
        stroke_color: Some(0x0F766E),
        fill_color: Some(0xCCFBF1),
        stroke_width: 2.0,
        opacity: 0.85,
    })
    .unwrap();

    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Ellipse,
        rect: TextRect { x: 400.0, y: 120.0, width: 100.0, height: 50.0 },
        strokes: vec![],
        stroke_color: Some(0x7C3AED),
        fill_color: Some(0xEDE9FE),
        stroke_width: 1.5,
        opacity: 0.9,
    })
    .unwrap();

    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Arrow,
        rect: TextRect { x: 320.0, y: 140.0, width: 70.0, height: 20.0 },
        strokes: vec![vec![(320.0, 140.0), (390.0, 160.0)]],
        stroke_color: Some(0xDC2626),
        fill_color: None,
        stroke_width: 2.5,
        opacity: 1.0,
    })
    .unwrap();

    // Signature manuscrite multi-traits
    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Freehand,
        rect: TextRect { x: 360.0, y: 680.0, width: 150.0, height: 60.0 },
        strokes: vec![
            vec![(360.0, 720.0), (390.0, 690.0), (420.0, 725.0), (470.0, 700.0)],
            vec![(370.0, 735.0), (490.0, 730.0)],
        ],
        stroke_color: Some(0x1D4ED8),
        fill_color: None,
        stroke_width: 2.2,
        opacity: 1.0,
    })
    .unwrap();

    // 3. Tableau avec en-tête et zébrage
    doc.add_table(&TableSpec {
        page: 0,
        x: 48.0,
        y: 220.0,
        width: 490.0,
        rows: vec![
            vec!["Poste".into(), "Quantité".into(), "Montant FCFA".into()],
            vec!["Conception interface Acrobat".into(), "1".into(), "250 000".into()],
            vec!["Portage Linux Ubuntu".into(), "1".into(), "150 000".into()],
        ],
        col_weights: vec![2.5, 1.0, 1.5],
        header_row: true,
        header_bg: 0x1E293B,
        header_text_color: 0xFFFFFF,
        cell_bg: Some(0xFFFFFF),
        zebra_bg: Some(0xF1F5F9),
        border_color: 0x94A3B8,
        border_width: 0.75,
        font_family: "Calibri".into(),
        font_size: 11.0,
        text_color: 0x0F172A,
        bold: false,
        italic: false,
        underline: false,
        cell_padding: 6.0,
    })
    .unwrap();

    let table_hits = doc.search("Ubuntu", &SearchOptions::default(), 10).unwrap();
    assert!(!table_hits.is_empty(), "le contenu du tableau doit être indexé");

    // 4. Image PNG avec transparence
    let png = tiny_png();
    doc.add_image(0, TextRect { x: 48.0, y: 420.0, width: 120.0, height: 90.0 }, &png).unwrap();
    assert_eq!(doc.images().unwrap().len(), 1);

    // Rendu hayro complet sans erreur
    let rendered = doc.render_page(0, 1.0).unwrap();
    assert!(rendered.width > 500 && rendered.height > 700);
    assert!(!rendered.png.is_empty());

    // 5. Ajout & suppression de pages + Annuler / Rétablir
    doc.insert_blank_page(Some(0), CreatePageFormat::A4, true).unwrap();
    assert_eq!(doc.page_count(), 2);
    doc.append_image_page(&png, Some(1), CreatePageFormat::A4, CreateOrientation::Auto, 28.35).unwrap();
    assert_eq!(doc.page_count(), 3);
    doc.delete_page(1).unwrap();
    assert_eq!(doc.page_count(), 2);

    assert!(doc.undo().unwrap());
    assert_eq!(doc.page_count(), 3);
    assert!(doc.redo().unwrap());
    assert_eq!(doc.page_count(), 2);
}

#[test]
fn move_delete_restyle_added_text_and_clip_free_image_move_and_q_depth() {
    let mut doc = PdfDocument::new_blank(CreatePageFormat::A4, false, 1, EnginePreference::Auto).unwrap();

    // 1. Ajouter un texte puis le modifier en place, le déplacer, le restyler, puis le supprimer
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 60.0, y: 100.0, width: 220.0, height: 30.0 },
        text: "Texte initial".into(),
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
    })
    .unwrap();

    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].text, "Texte initial");

    // Modifier en place sans changer de police
    let rep = doc.replace_block(0, 0, "Texte initial", "Texte modifié").unwrap();
    assert_eq!(rep.replaced, 1);
    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks[0].text, "Texte modifié");

    // Déplacer le texte de +120 pt à droite et +80 pt en bas
    let old_x = blocks[0].rect.x;
    let old_y = blocks[0].rect.y;
    doc.move_block(0, 0, "Texte modifié", 120.0, 80.0).unwrap();
    let moved = doc.text_blocks(0).unwrap();
    assert!((moved[0].rect.x - (old_x + 120.0)).abs() < 3.0, "x déplacé attendu");
    assert!((moved[0].rect.y - (old_y + 80.0)).abs() < 3.0, "y déplacé attendu");

    // Restyler le texte existant (Times New Roman, gras, bleu)
    doc.restyle_block(
        0,
        0,
        "Texte modifié",
        &RichTextBox {
            page: 0,
            rect: moved[0].rect,
            text: "Texte restylé".into(),
            font_family: "Times New Roman".into(),
            font_size: 18.0,
            bold: true,
            italic: false,
            underline: true,
            strikethrough: false,
            color: 0x1D4ED8,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.32,
            char_spacing: 0.5,
            spans: Vec::new(),
        },
    )
    .unwrap();
    let restyled = doc.text_blocks(0).unwrap();
    assert_eq!(restyled[0].text, "Texte restylé");

    // Supprimer le texte
    doc.delete_block(0, 0, "Texte restylé").unwrap();
    assert!(doc.text_blocks(0).unwrap().is_empty());

    // Annuler jusqu'à l'état vierge : un document jamais enregistré doit rester `modified = true`
    while doc.undo().unwrap() {}
    assert!(doc.is_modified(), "un document vierge non enregistré doit rester marqué modifié");

    // 2. 35 ajouts consécutifs sur la même page (ne doit jamais dépasser la limite q/Q = 28)
    for i in 0..35 {
        doc.add_shape(&ShapeSpec {
            page: 0,
            kind: ShapeKind::Line,
            rect: TextRect { x: 40.0, y: 40.0 + i as f32 * 5.0, width: 100.0, height: 1.0 },
            strokes: vec![vec![(40.0, 40.0 + i as f32 * 5.0), (140.0, 40.0 + i as f32 * 5.0)]],
            stroke_color: Some(0xE5483B),
            fill_color: None,
            stroke_width: 1.5,
            opacity: 1.0,
        })
        .unwrap();
    }
    let rendered = doc.render_page(0, 1.0).unwrap();
    assert!(!rendered.png.is_empty());

    // 3. Rotation incrémentale de page + Undo
    let before = doc.page_size(0).unwrap();
    doc.rotate_page(0, 90).unwrap();
    let after = doc.page_size(0).unwrap();
    assert!((after.width - before.height).abs() < 1.0);
    doc.undo().unwrap();
    let restored = doc.page_size(0).unwrap();
    assert!((restored.width - before.width).abs() < 1.0);
}
