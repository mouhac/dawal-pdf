//! Tests de bout en bout (A → Z) de l'éditeur complet « Modifier un PDF » :
//! - création complète d'un document riche de zéro (titres, sous-titres, paragraphes justifiés,
//!   listes à puces et numérotées, gras/italique/souligné/barré, couleurs, fonds, interlignes,
//!   espacements de caractères, étirement/rétrécissement des poignées, déplacement, suppression,
//!   surlignages, formes pleines et vides, coloriage au pinceau, flèches, tableaux, signatures,
//!   images PNG avec transparence, opérations sur les pages) ;
//! - déplacement et suppression d'annotations (`/DawalObj`) sans résidus ;
//! - vérification d'intégrité complète sur Annuler (Ctrl+Z) / Rétablir (Ctrl+Y) à chaque étape ;
//! - tests sur de vrais PDF + test de stress de 35 opérations consécutives vérifiant la profondeur `q/Q`.

use std::path::PathBuf;

use dawal_core::{
    CreateOrientation, CreatePageFormat, EnginePreference, HeaderFooterSpec, PdfDocument, RichTextBox, SearchOptions,
    ShapeKind, ShapeSpec, TableSpec, TextAlign, TextRect,
};
use lopdf::Document;
use lopdf::content::Content;

fn tiny_png() -> Vec<u8> {
    let mut img = image::RgbaImage::new(16, 12);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = image::Rgba([(x * 15) as u8, (y * 20) as u8, 200, if x < 6 { 140 } else { 255 }]);
    }
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn max_q_depth(pdf_bytes: &[u8], page: usize) -> (i32, i32) {
    let doc = Document::load_mem(pdf_bytes).expect("PDF valide");
    let page_id = doc.get_pages().into_values().nth(page).expect("page présente");
    let raw = doc.get_page_content(page_id);
    let content = Content::decode(&raw).expect("flux décodable");
    let mut depth = 0i32;
    let mut max_d = 0i32;
    for op in &content.operations {
        match op.operator.as_str() {
            "q" => {
                depth += 1;
                if depth > max_d {
                    max_d = depth;
                }
            }
            "Q" => depth -= 1,
            _ => {}
        }
    }
    (max_d, depth)
}

fn count_bdc_tag(pdf_bytes: &[u8], page: usize, tag: &[u8]) -> usize {
    let doc = Document::load_mem(pdf_bytes).expect("PDF valide");
    let page_id = doc.get_pages().into_values().nth(page).expect("page présente");
    let raw = doc.get_page_content(page_id);
    let content = Content::decode(&raw).expect("flux décodable");
    content
        .operations
        .iter()
        .filter(|op| op.operator == "BDC" && op.operands.first().and_then(|o| o.as_name().ok()) == Some(tag))
        .count()
}

#[derive(Debug, Clone, PartialEq)]
struct StepSnapshot {
    label: &'static str,
    page_count: usize,
    blocks: Vec<String>,
    annotations: Vec<String>,
    images: usize,
}

fn snapshot(doc: &PdfDocument, label: &'static str) -> StepSnapshot {
    let blocks = doc.text_blocks(0).unwrap().into_iter().map(|b| b.text).collect();
    let annotations = doc.page_annotations(0).unwrap().into_iter().map(|a| a.kind).collect();
    let images = doc.images().unwrap().len();
    StepSnapshot { label, page_count: doc.page_count(), blocks, annotations, images }
}

#[test]
fn create_complete_pdf_a_to_z_all_options_and_undo_redo_integrity() {
    let mut doc = PdfDocument::new_blank(CreatePageFormat::A4, false, 1, EnginePreference::Auto).unwrap();
    let mut history_snaps: Vec<StepSnapshot> = vec![snapshot(&doc, "initial")];

    // 1. Titre principal centré (24 pt gras)
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 40.0, width: 499.0, height: 34.0 },
        text: "Rapport Complet Dawal PDF v0.8".into(),
        font_family: "Arial".into(),
        font_size: 24.0,
        bold: true,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x1E3A8A,
        background_color: None,
        align: TextAlign::Center,
        line_spacing: 1.2,
        char_spacing: 0.0,
        spans: Vec::new(),
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_title"));

    // 2. Sous-titre (18 pt gras italique)
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 84.0, width: 499.0, height: 24.0 },
        text: "Validation exhaustive de l'éditeur de texte et des annotations".into(),
        font_family: "Times New Roman".into(),
        font_size: 18.0,
        bold: true,
        italic: true,
        underline: false,
        strikethrough: false,
        color: 0xE5483B,
        background_color: None,
        align: TextAlign::Left,
        line_spacing: 1.25,
        char_spacing: 0.2,
        spans: Vec::new(),
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_subtitle"));

    // 3. Paragraphe justifié avec sauts de ligne explicites (\n et \n\n), interligne 1.5, espacement 0.8 pt
    let para_text = "Ce document démontre la création complète d'un fichier PDF professionnel directement dans Dawal PDF avec gestion exacte de la justification, des retours à la ligne et des styles.\n\nSecond paragraphe distinct avec saut de ligne volontaire.";
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 120.0, width: 460.0, height: 80.0 },
        text: para_text.into(),
        font_family: "Arial".into(),
        font_size: 12.0,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x111827,
        background_color: None,
        align: TextAlign::Justify,
        line_spacing: 1.5,
        char_spacing: 0.8,
        spans: Vec::new(),
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_justified_para"));

    // Vérifie la fidélité complète des métadonnées /DawalText
    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks.len(), 3);
    let para_blk = blocks.iter().find(|b| b.text.starts_with("Ce document")).unwrap().clone();
    assert_eq!(para_blk.text, para_text);
    assert_eq!(para_blk.align, TextAlign::Justify);
    assert!((para_blk.line_spacing - 1.5).abs() < 0.01);
    assert!((para_blk.char_spacing - 0.8).abs() < 0.01);
    assert!(para_blk.is_dawal_box);
    assert!((para_blk.rect.width - 460.0).abs() < 1.0);

    // 4. Rétrécir le cadre (460 -> 210 pt) puis le ré-élargir (210 -> 480 pt) : aucune compression !
    doc.replace_block_in_box(0, para_blk.index, &para_blk.text, &para_blk.text, Some(210.0), 0.0)
        .unwrap();
    history_snaps.push(snapshot(&doc, "narrow_para"));
    let narrowed = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.starts_with("Ce document")).unwrap();
    assert!(narrowed.line_count > para_blk.line_count, "le rétrécissement doit augmenter le nombre de lignes");
    assert_eq!(narrowed.text, para_text, "le texte brut ne doit pas être altéré par le retour à la ligne");
    assert!((narrowed.rect.width - 210.0).abs() < 1.0);

    doc.replace_block_in_box(0, narrowed.index, &narrowed.text, &narrowed.text, Some(480.0), -10.0)
        .unwrap();
    history_snaps.push(snapshot(&doc, "widen_para_left_handle"));
    let widened = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.starts_with("Ce document")).unwrap();
    assert!(widened.line_count < narrowed.line_count, "l'élargissement doit déplier les lignes proprement");
    assert_eq!(widened.text, para_text, "texte intact après ré-élargissement");
    assert!((widened.rect.x - 38.0).abs() < 1.0, "poignée gauche décalée de -10 pt");
    assert!((widened.rect.width - 480.0).abs() < 1.0);
    assert_eq!(widened.align, TextAlign::Justify);

    // 5. Liste à puces
    let bullet_text = "• Vérifier la typographie complète\n• Tester les couleurs et les fonds\n• Contrôler Annuler / Rétablir";
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 230.0, width: 240.0, height: 60.0 },
        text: bullet_text.into(),
        font_family: "Calibri".into(),
        font_size: 12.0,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x0F172A,
        background_color: None,
        align: TextAlign::Left,
        line_spacing: 1.32,
        char_spacing: 0.0,
        spans: Vec::new(),
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_bullets"));

    // 6. Liste numérotée avec fond coloré, souligné et barré
    let num_text = "1. Préparer la maquette\n2. Éditer chaque bloc\n3. Valider la sortie";
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 310.0, y: 230.0, width: 230.0, height: 60.0 },
        text: num_text.into(),
        font_family: "Courier New".into(),
        font_size: 11.0,
        bold: false,
        italic: false,
        underline: true,
        strikethrough: true,
        color: 0x16A34A,
        background_color: Some(0xFEF3C7),
        align: TextAlign::Right,
        line_spacing: 1.4,
        char_spacing: 0.5,
        spans: Vec::new(),
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_numbered_styled"));

    // 7. Restyler la liste numérotée (augmenter taille 11 -> 15 pt, changer couleur/fond, enlever barré)
    let num_blk = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.starts_with("1. Préparer")).unwrap();
    assert!(num_blk.underline && num_blk.strikethrough);
    assert_eq!(num_blk.background_color, Some(0xFEF3C7));
    assert_eq!(num_blk.align, TextAlign::Right);

    doc.restyle_block(
        0,
        num_blk.index,
        &num_blk.text,
        &RichTextBox {
            page: 0,
            rect: TextRect { x: num_blk.rect.x, y: num_blk.rect.y, width: 250.0, height: 0.0 },
            text: "1. Préparer la maquette\n2. Éditer chaque bloc (ok)\n3. Valider la sortie".into(),
            font_family: "Arial".into(),
            font_size: 15.0,
            bold: true,
            italic: false,
            underline: true,
            strikethrough: false,
            color: 0x7C3AED,
            background_color: Some(0xEDE9FE),
            align: TextAlign::Left,
            line_spacing: 1.6,
            char_spacing: 1.0,
            spans: Vec::new(),
        },
    )
    .unwrap();
    history_snaps.push(snapshot(&doc, "restyle_numbered"));

    // Vérifie qu'aucun fantôme /DawalText ne reste (toujours exactement 5 blocs)
    assert_eq!(count_bdc_tag(doc.bytes(), 0, b"DawalText"), 5);
    let restyled = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("(ok)")).unwrap();
    assert!((restyled.font_size - 15.0).abs() < 0.01);
    assert!(restyled.bold && restyled.underline && !restyled.strikethrough);
    assert_eq!(restyled.color, 0x7C3AED);
    assert_eq!(restyled.background_color, Some(0xEDE9FE));
    assert!((restyled.line_spacing - 1.6).abs() < 0.01);
    assert!((restyled.char_spacing - 1.0).abs() < 0.01);

    // 8. Déplacer le bloc stylé (avec fond + souligné) : pas de résidu à l'ancienne position
    let old_x = restyled.rect.x;
    let old_y = restyled.rect.y;
    doc.move_block(0, restyled.index, &restyled.text, 12.0, 25.0).unwrap();
    history_snaps.push(snapshot(&doc, "move_styled_box"));
    assert_eq!(count_bdc_tag(doc.bytes(), 0, b"DawalText"), 5);
    let moved = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("(ok)")).unwrap();
    assert!((moved.rect.x - (old_x + 12.0)).abs() < 0.5);
    assert!((moved.rect.y - (old_y + 25.0)).abs() < 0.5);
    assert_eq!(moved.background_color, Some(0xEDE9FE));

    // 9. Ajouter puis supprimer un bloc temporaire (fond + souligné + barré) : 0 fantôme
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 315.0, width: 180.0, height: 24.0 },
        text: "Bloc temporaire à effacer".into(),
        font_family: "Arial".into(),
        font_size: 12.0,
        bold: true,
        italic: false,
        underline: true,
        strikethrough: true,
        color: 0xDC2626,
        background_color: Some(0xFCA5A5),
        align: TextAlign::Left,
        line_spacing: 1.32,
        char_spacing: 0.0,
        spans: Vec::new(),
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_temp_box"));
    assert_eq!(count_bdc_tag(doc.bytes(), 0, b"DawalText"), 6);

    let temp_blk = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text == "Bloc temporaire à effacer").unwrap();
    doc.delete_block(0, temp_blk.index, &temp_blk.text).unwrap();
    history_snaps.push(snapshot(&doc, "delete_temp_box"));
    assert_eq!(count_bdc_tag(doc.bytes(), 0, b"DawalText"), 5);
    assert!(!doc.text_blocks(0).unwrap().iter().any(|b| b.text.contains("temporaire")));

    // 10. Toutes les annotations graphiques : surlignage, souligné, barré, pinceau, rectangle (contour + plein),
    // ellipse pleine, ligne, flèche, tableau, signature manuscrite, signature saisie, image PNG
    let shapes = vec![
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Highlight,
            rect: TextRect { x: 48.0, y: 84.0, width: 220.0, height: 22.0 },
            strokes: vec![],
            stroke_color: None,
            fill_color: Some(0xFFE63B),
            stroke_width: 1.0,
            opacity: 0.35,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Underline,
            rect: TextRect { x: 48.0, y: 112.0, width: 180.0, height: 10.0 },
            strokes: vec![],
            stroke_color: Some(0xE5483B),
            fill_color: None,
            stroke_width: 2.5,
            opacity: 1.0,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Strikethrough,
            rect: TextRect { x: 250.0, y: 112.0, width: 140.0, height: 10.0 },
            strokes: vec![],
            stroke_color: Some(0xEA580C),
            fill_color: None,
            stroke_width: 2.0,
            opacity: 0.9,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Freehand,
            rect: TextRect { x: 48.0, y: 340.0, width: 120.0, height: 45.0 },
            strokes: vec![
                vec![(50.0, 355.0), (80.0, 342.0), (115.0, 378.0), (160.0, 350.0)],
                vec![(60.0, 380.0), (155.0, 382.0)],
            ],
            stroke_color: Some(0x7C3AED),
            fill_color: None,
            stroke_width: 4.0,
            opacity: 0.75,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Rectangle,
            rect: TextRect { x: 190.0, y: 340.0, width: 100.0, height: 55.0 },
            strokes: vec![],
            stroke_color: Some(0x2563EB),
            fill_color: None,
            stroke_width: 2.0,
            opacity: 1.0,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Rectangle,
            rect: TextRect { x: 305.0, y: 340.0, width: 100.0, height: 55.0 },
            strokes: vec![],
            stroke_color: Some(0x0D9488),
            fill_color: Some(0xCCFBF1),
            stroke_width: 2.0,
            opacity: 0.85,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Ellipse,
            rect: TextRect { x: 425.0, y: 340.0, width: 110.0, height: 55.0 },
            strokes: vec![],
            stroke_color: Some(0xDB2777),
            fill_color: Some(0xFCE7F3),
            stroke_width: 1.5,
            opacity: 0.9,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Line,
            rect: TextRect { x: 48.0, y: 410.0, width: 200.0, height: 2.0 },
            strokes: vec![vec![(48.0, 410.0), (248.0, 412.0)]],
            stroke_color: Some(0x475569),
            fill_color: None,
            stroke_width: 3.0,
            opacity: 1.0,
        },
        ShapeSpec {
            page: 0,
            kind: ShapeKind::Arrow,
            rect: TextRect { x: 265.0, y: 405.0, width: 120.0, height: 24.0 },
            strokes: vec![vec![(265.0, 418.0), (385.0, 408.0)]],
            stroke_color: Some(0xDC2626),
            fill_color: None,
            stroke_width: 2.5,
            opacity: 1.0,
        },
    ];

    for spec in &shapes {
        doc.add_shape(spec).unwrap();
        history_snaps.push(snapshot(&doc, "add_shape"));
    }

    // 11. Tableau 4x3 complet
    doc.add_table(&TableSpec {
        page: 0,
        x: 48.0,
        y: 440.0,
        width: 495.0,
        rows: vec![
            vec!["Module".into(), "Statut".into(), "Notes".into()],
            vec!["Éditeur texte riche".into(), "Validé".into(), "Justification + métadonnées".into()],
            vec!["Formes & annotations".into(), "Validé".into(), "Déplaçables et supprimables".into()],
            vec!["Historique Ctrl+Z/Y".into(), "Validé".into(), "Intégrité 100 % vérifiée".into()],
        ],
        col_weights: vec![1.6, 0.8, 2.0],
        header_row: true,
        header_bg: 0x1E3A5F,
        header_text_color: 0xFFFFFF,
        cell_bg: Some(0xFFFFFF),
        zebra_bg: Some(0xF1F5F9),
        border_color: 0x94A3B8,
        border_width: 1.0,
        font_family: "Arial".into(),
        font_size: 11.0,
        text_color: 0x0F172A,
        bold: false,
        italic: false,
        underline: false,
        cell_padding: 6.0,
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_table"));

    // 12. Signature manuscrite + signature saisie + image PNG avec alpha
    doc.add_shape(&ShapeSpec {
        page: 0,
        kind: ShapeKind::Freehand,
        rect: TextRect { x: 370.0, y: 690.0, width: 150.0, height: 55.0 },
        strokes: vec![
            vec![(375.0, 725.0), (405.0, 698.0), (435.0, 730.0), (495.0, 705.0)],
            vec![(385.0, 738.0), (505.0, 735.0)],
        ],
        stroke_color: Some(0x1D4ED8),
        fill_color: None,
        stroke_width: 2.2,
        opacity: 1.0,
    })
    .unwrap();
    history_snaps.push(snapshot(&doc, "add_drawn_sig"));

    let png = tiny_png();
    doc.add_image(0, TextRect { x: 48.0, y: 650.0, width: 110.0, height: 82.0 }, &png).unwrap();
    history_snaps.push(snapshot(&doc, "add_image"));

    // Vérification des 11 objets /DawalObj (9 formes + tableau + signature manuscrite)
    let annots = doc.page_annotations(0).unwrap();
    assert_eq!(annots.len(), 11);
    assert_eq!(annots[0].kind, "highlight");
    assert_eq!(annots[9].kind, "table");
    assert_eq!(annots[10].kind, "freehand");

    // 13. Déplacer une forme deux fois de suite (vérifie la fusion de `cm` + coordonnées exactes)
    let rect_before = annots[4].rect;
    doc.move_annotation(0, 4, 15.0, 10.0).unwrap();
    history_snaps.push(snapshot(&doc, "move_rect_1"));
    doc.move_annotation(0, 4, -5.0, 12.0).unwrap();
    history_snaps.push(snapshot(&doc, "move_rect_2"));
    let rect_after = doc.page_annotations(0).unwrap()[4].rect;
    assert!((rect_after.x - (rect_before.x + 10.0)).abs() < 0.5);
    assert!((rect_after.y - (rect_before.y + 22.0)).abs() < 0.5);

    // 14. Supprimer une annotation (strikethrough index 2)
    doc.delete_annotation(0, 2).unwrap();
    history_snaps.push(snapshot(&doc, "delete_annot"));
    assert_eq!(doc.page_annotations(0).unwrap().len(), 10);

    // 15. Déplacer / redimensionner l'image insérée
    let im = doc.images().unwrap()[0].clone();
    doc.transform_image(
        0,
        im.placement,
        &im.name,
        Some(TextRect { x: 68.0, y: 660.0, width: 130.0, height: 97.0 }),
    )
    .unwrap();
    history_snaps.push(snapshot(&doc, "transform_image"));
    let im_after = doc.images().unwrap()[0].clone();
    assert!((im_after.rect.x - 68.0).abs() < 1.5);
    assert!((im_after.rect.width - 130.0).abs() < 1.5);

    // 16. Opérations sur les pages : ajout vierge paysage, ajout image, rotation 90°, suppression
    doc.insert_blank_page(Some(0), CreatePageFormat::A4, true).unwrap();
    history_snaps.push(snapshot(&doc, "insert_blank_page"));
    let p1_size_before = doc.page_size(1).unwrap();
    assert!(p1_size_before.width > p1_size_before.height, "page 2 doit être en paysage");

    doc.rotate_page(1, 90).unwrap();
    history_snaps.push(snapshot(&doc, "rotate_page"));
    let p1_size_after = doc.page_size(1).unwrap();
    assert!(p1_size_after.height > p1_size_after.width, "page 2 pivotée doit devenir portrait");

    doc.append_image_page(&png, Some(1), CreatePageFormat::A4, CreateOrientation::Auto, 28.35)
        .unwrap();
    history_snaps.push(snapshot(&doc, "append_image_page"));
    assert_eq!(doc.page_count(), 3);

    doc.delete_page(2).unwrap();
    history_snaps.push(snapshot(&doc, "delete_page"));
    assert_eq!(doc.page_count(), 2);

    // 17. Enregistrer sur disque, rouvrir et vérifier que TOUT survit (métadonnées + rendu)
    let dir = tempfile::tempdir().unwrap();
    let out_path = dir.path().join("dawal_complete_a_to_z.pdf");
    doc.save_as(&out_path).unwrap();

    let reopened = PdfDocument::open(&out_path).unwrap();
    assert_eq!(reopened.page_count(), 2);
    assert_eq!(reopened.page_annotations(0).unwrap().len(), 10);
    assert_eq!(reopened.images().unwrap().len(), 1);
    let reopened_para = reopened.text_blocks(0).unwrap().into_iter().find(|b| b.text.starts_with("Ce document")).unwrap();
    assert_eq!(reopened_para.text, para_text);
    assert_eq!(reopened_para.align, TextAlign::Justify);
    assert!((reopened_para.rect.width - 480.0).abs() < 1.0);
    assert!(!reopened.search("Justification", &SearchOptions::default(), 10).unwrap().is_empty());

    let r0 = reopened.render_page(0, 1.5).unwrap();
    let r1 = reopened.render_page(1, 1.0).unwrap();
    assert!(r0.width > 800 && !r0.png.is_empty());
    assert!(r1.width > 500 && !r1.png.is_empty());

    // Vérifie la profondeur q/Q sur la page 0 (doit rester très basse, loin de la limite ISO 28)
    let (max_d, final_d) = max_q_depth(reopened.bytes(), 0);
    assert_eq!(final_d, 0, "les opérateurs q/Q doivent être parfaitement équilibrés");
    assert!(max_d <= 4, "profondeur q/Q trop élevée : {max_d}");

    // 18. Annuler TOUTES les étapes une par une jusqu'à la page vierge initiale !
    for expected in history_snaps.iter().rev().skip(1) {
        assert!(doc.undo().unwrap(), "undo attendu avant {}", expected.label);
        let cur = snapshot(&doc, expected.label);
        assert_eq!(cur, *expected, "divergence après undo vers {}", expected.label);
    }
    assert!(!doc.undo().unwrap(), "l'historique undo doit être vide");

    // 19. Rétablir TOUTES les étapes une par une jusqu'à l'état final complet !
    for expected in history_snaps.iter().skip(1) {
        assert!(doc.redo().unwrap(), "redo attendu vers {}", expected.label);
        let cur = snapshot(&doc, expected.label);
        assert_eq!(cur, *expected, "divergence après redo vers {}", expected.label);
    }
    assert!(!doc.redo().unwrap(), "l'historique redo doit être vide");
}

#[test]
fn edit_real_pdfs_undo_redo_and_q_depth_stress() {
    let mut test_files = vec![fixture("contrat-libreoffice.pdf"), fixture("contrat-chrome.pdf")];
    if let Ok(p) = std::env::var("DAWAL_TEST_NDIMBAL") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            test_files.push(pb);
        }
    }

    for path in test_files {
        let orig_bytes = std::fs::read(&path).unwrap();
        let mut doc = PdfDocument::open(&path).unwrap();
        let orig_blocks: Vec<String> = doc.text_blocks(0).unwrap().into_iter().map(|b| b.text).collect();
        assert!(!orig_blocks.is_empty(), "blocs attendus sur {:?}", path);

        // 1. Modifier un bloc natif, vérifier le résultat, puis Annuler → texte 100 % intact !
        let target = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.chars().count() >= 8).unwrap();
        let edited_text = format!("{} (vérifié)", target.text);
        let rep = doc.replace_block(0, target.index, &target.text, &edited_text).unwrap();
        assert_eq!(rep.replaced, 1);
        assert!(doc.text_blocks(0).unwrap().iter().any(|b| b.text == edited_text));

        assert!(doc.undo().unwrap());
        assert_eq!(doc.bytes(), orig_bytes.as_slice(), "undo doit restaurer les octets exacts d'origine");
        let after_undo: Vec<String> = doc.text_blocks(0).unwrap().into_iter().map(|b| b.text).collect();
        assert_eq!(after_undo, orig_blocks);

        assert!(doc.redo().unwrap());
        assert!(doc.text_blocks(0).unwrap().iter().any(|b| b.text == edited_text));
        assert!(doc.undo().unwrap());

        // 2. Stress test : 35 opérations alternées (ajout texte, déplacement, redimensionnement,
        //    forme, surlignage) → la profondeur q/Q doit rester très inférieure à la limite ISO 28 !
        doc.add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 40.0, y: 40.0, width: 200.0, height: 24.0 },
            text: "Note de révision".into(),
            font_family: "Arial".into(),
            font_size: 12.0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0xDC2626,
            background_color: Some(0xFEF3C7),
            align: TextAlign::Left,
            line_spacing: 1.32,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .unwrap();

        for step in 0..17 {
            let note = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.starts_with("Note de")).unwrap();
            doc.move_block(0, note.index, &note.text, 2.0, 1.5).unwrap();
            doc.add_shape(&ShapeSpec {
                page: 0,
                kind: ShapeKind::Rectangle,
                rect: TextRect { x: 40.0 + step as f32 * 4.0, y: 80.0, width: 24.0, height: 14.0 },
                strokes: vec![],
                stroke_color: Some(0x2563EB),
                fill_color: None,
                stroke_width: 1.0,
                opacity: 0.8,
            })
            .unwrap();
        }

        let (max_d, final_d) = max_q_depth(doc.bytes(), 0);
        assert_eq!(final_d, 0, "q/Q déséquilibré sur {:?}", path);
        assert!(
            max_d <= 8,
            "profondeur q/Q excessive après 35 opérations sur {:?} : {max_d} (limite ISO = 28)",
            path
        );
        let rendered = doc.render_page(0, 1.0).unwrap();
        assert!(!rendered.png.is_empty());
    }

    // 3. Test sur un PDF scanné CMYK réel (`DAWAL_TEST_PROFORMA` si fourni) : ajout texte riche,
    //    surlignage, déplacement, Annuler/Rétablir jusqu'aux octets d'origine.
    if let Ok(p) = std::env::var("DAWAL_TEST_PROFORMA") {
        let proforma = PathBuf::from(p);
        if proforma.exists() {
            let orig = std::fs::read(&proforma).unwrap();
            let mut doc = PdfDocument::open(&proforma).unwrap();
            doc.add_text_box(&RichTextBox {
                page: 0,
                rect: TextRect { x: 60.0, y: 120.0, width: 220.0, height: 30.0 },
                text: "BON POUR ACCORD\nValidé le 22/12/2026".into(),
                font_family: "Arial".into(),
                font_size: 14.0,
                bold: true,
                italic: false,
                underline: true,
                strikethrough: false,
                color: 0x16A34A,
                background_color: Some(0xDCFCE7),
                align: TextAlign::Center,
                line_spacing: 1.32,
                char_spacing: 0.5,
                spans: Vec::new(),
            })
            .unwrap();
            doc.add_shape(&ShapeSpec {
                page: 0,
                kind: ShapeKind::Highlight,
                rect: TextRect { x: 60.0, y: 200.0, width: 200.0, height: 24.0 },
                strokes: vec![],
                stroke_color: None,
                fill_color: Some(0xFFE63B),
                stroke_width: 1.0,
                opacity: 0.4,
            })
            .unwrap();
            let blk = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.starts_with("BON POUR")).unwrap();
            doc.move_block(0, blk.index, &blk.text, 30.0, 20.0).unwrap();
            let annots = doc.page_annotations(0).unwrap();
            assert_eq!(annots.len(), 1);
            doc.move_annotation(0, 0, 15.0, -10.0).unwrap();

            let (max_d, final_d) = max_q_depth(doc.bytes(), 0);
            assert_eq!(final_d, 0);
            assert!(max_d <= 6);
            assert!(!doc.render_page(0, 1.0).unwrap().png.is_empty());

            for _ in 0..4 {
                assert!(doc.undo().unwrap());
            }
            assert_eq!(doc.bytes(), orig.as_slice());
        }
    }

    // 4. Vérifie les garde-fous : NaN rejetés, rotation mettant à jour `/DawalObj`, et mouvements
    //    sous le seuil (< 0.25 pt) ne créant pas d'étape Undo fantôme.
    let mut guard_doc = PdfDocument::new_blank(CreatePageFormat::A4, false, 1, EnginePreference::Auto).unwrap();
    let page_h = guard_doc.page_size(0).unwrap().height;
    guard_doc
        .add_shape(&ShapeSpec {
            page: 0,
            kind: ShapeKind::Rectangle,
            rect: TextRect { x: 50.0, y: 100.0, width: 80.0, height: 40.0 },
            strokes: vec![],
            stroke_color: Some(0x2563EB),
            fill_color: None,
            stroke_width: 2.0,
            opacity: 1.0,
        })
        .unwrap();
    assert!(guard_doc.move_annotation(0, 0, f32::NAN, 10.0).is_err());
    // Déplacement nul → ne doit pas polluer l'historique Undo
    let undo_before = guard_doc.undo_label();
    guard_doc.move_annotation(0, 0, 0.1, 0.0).unwrap();
    assert_eq!(guard_doc.undo_label(), undo_before);
    // Rotation +90° : le cadre `/DawalObj` doit suivre la nouvelle géométrie affichée
    guard_doc.rotate_page(0, 90).unwrap();
    let rot_annot = guard_doc.page_annotations(0).unwrap()[0].rect;
    assert!((rot_annot.x - (page_h - 140.0)).abs() < 1.5, "x après +90° attendu ~{}, eu {}", page_h - 140.0, rot_annot.x);
    assert!((rot_annot.y - 50.0).abs() < 1.5, "y après +90° attendu ~50, eu {}", rot_annot.y);
    assert!((rot_annot.width - 40.0).abs() < 1.5);
    assert!((rot_annot.height - 80.0).abs() < 1.5);
}

#[test]
fn table_in_place_edit_and_header_footer_on_blank_and_real_pdfs() {
    // A. Document vierge 3 pages : tableau édité en place (jamais dupliqué) + en-têtes/pieds de page
    let mut doc = PdfDocument::new_blank(CreatePageFormat::A4, false, 3, EnginePreference::Auto).unwrap();
    let initial_table = TableSpec {
        page: 0,
        x: 56.7,
        y: 100.0,
        width: 480.0,
        rows: vec![
            vec!["Poste".into(), "Montant".into()],
            vec!["Audit initial".into(), "100 000".into()],
        ],
        col_weights: vec![],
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
    doc.add_table(&initial_table).unwrap();
    assert_eq!(doc.page_annotations(0).unwrap().len(), 1);

    // Déplacer le tableau puis vérifier que `table_spec` reflète sa nouvelle position (x, y)
    doc.move_annotation(0, 0, 20.0, 35.0).unwrap();
    let read_back = doc.table_spec(0, 0).unwrap();
    assert!((read_back.x - 76.7).abs() < 1.0);
    assert!((read_back.y - 135.0).abs() < 1.0);
    assert_eq!(read_back.rows.len(), 2);

    // Modifier le tableau EN PLACE (ajout d'une 3e ligne + nouveau texte + bordure 1.5 pt)
    let mut edited_table = read_back.clone();
    edited_table.rows[1][0] = "Audit complet validé".into();
    edited_table.rows.push(vec!["Déploiement".into(), "250 000".into()]);
    edited_table.border_width = 1.5;
    doc.replace_table(0, 0, &edited_table).unwrap();

    // Toujours EXACTEMENT 1 tableau (zéro doublon), ancien texte remplacé, nouveau texte indexé
    let annots = doc.page_annotations(0).unwrap();
    assert_eq!(annots.len(), 1, "la modification d'un tableau ne doit jamais créer un second tableau");
    assert_eq!(annots[0].kind, "table");
    assert!((annots[0].rect.x - 76.7).abs() < 1.0);
    assert!((annots[0].rect.y - 135.0).abs() < 1.0);
    assert!(doc.search("Audit initial", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(!doc.search("Audit complet validé", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(!doc.search("Déploiement", &SearchOptions::default(), 5).unwrap().is_empty());

    // Annuler / Rétablir la modification du tableau
    assert!(doc.undo().unwrap());
    assert!(!doc.search("Audit initial", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(doc.search("Déploiement", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(doc.redo().unwrap());
    assert_eq!(doc.table_spec(0, 0).unwrap().rows.len(), 3);

    // En-tête et pied de page avec saut de la page 1, variables {page}/{total}/{date} et filets
    let hf = HeaderFooterSpec {
        header_left: "Dawal PDF — Rapport".into(),
        header_center: "".into(),
        header_right: "{date}".into(),
        footer_left: "Confidentiel".into(),
        footer_center: "Page {page} / {total}".into(),
        footer_right: "".into(),
        font_family: "Arial".into(),
        font_size: 9.5,
        color: 0x475569,
        bold: false,
        italic: false,
        margin_top_pt: 56.7,
        margin_bottom_pt: 56.7,
        margin_x_pt: 56.7,
        header_rule: true,
        footer_rule: true,
        skip_first_page: true,
        start_page_number: 1,
        date_text: "22/12/2026".into(),
    };
    doc.set_header_footer(&hf).unwrap();
    assert_eq!(doc.header_footer().unwrap(), Some(hf.clone()));
    assert_eq!(count_bdc_tag(doc.bytes(), 0, b"DawalHF"), 0, "page 1 doit être ignorée (skip_first_page)");
    assert_eq!(count_bdc_tag(doc.bytes(), 1, b"DawalHF"), 1);
    assert_eq!(count_bdc_tag(doc.bytes(), 2, b"DawalHF"), 1);
    assert!(!doc.search("Page 2 / 3", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(!doc.search("Page 3 / 3", &SearchOptions::default(), 5).unwrap().is_empty());

    // Mise à jour de l'en-tête/pied de page sans doublon (désormais aussi sur page 1)
    let mut hf2 = hf.clone();
    hf2.skip_first_page = false;
    hf2.footer_center = "P.{page}/{total}".into();
    doc.set_header_footer(&hf2).unwrap();
    for p in 0..3 {
        assert_eq!(count_bdc_tag(doc.bytes(), p, b"DawalHF"), 1, "aucun doublon /DawalHF sur page {p}");
        let (max_d, final_d) = max_q_depth(doc.bytes(), p);
        assert_eq!(final_d, 0);
        assert!(max_d <= 4);
    }
    assert!(!doc.search("P.1/3", &SearchOptions::default(), 5).unwrap().is_empty());
    assert!(doc.search("Page 2 / 3", &SearchOptions::default(), 5).unwrap().is_empty());

    // Suppression de l'en-tête/pied de page + Undo
    doc.remove_header_footer().unwrap();
    assert_eq!(doc.header_footer().unwrap(), None);
    for p in 0..3 {
        assert_eq!(count_bdc_tag(doc.bytes(), p, b"DawalHF"), 0);
    }
    assert!(doc.undo().unwrap());
    assert_eq!(doc.header_footer().unwrap(), Some(hf2));

    // Enregistrement + réouverture : le tableau éditable et l'en-tête survivent parfaitement
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("table_hf_roundtrip.pdf");
    doc.save_as(&out).unwrap();
    let reopened = PdfDocument::open(&out).unwrap();
    assert_eq!(reopened.table_spec(0, 0).unwrap().rows.len(), 3);
    assert!(reopened.header_footer().unwrap().is_some());
    assert!(!reopened.render_page(0, 1.0).unwrap().png.is_empty());

    // B. Vrais PDF (contrat-libreoffice + ndimbal_test.pdf 19 pages + proforma_test.pdf CMYK)
    let mut real_paths = vec![fixture("contrat-libreoffice.pdf")];
    for var in ["DAWAL_TEST_NDIMBAL", "DAWAL_TEST_PROFORMA"] {
        if let Ok(p) = std::env::var(var) {
            let pb = PathBuf::from(p);
            if pb.exists() {
                real_paths.push(pb);
            }
        }
    }
    for path in real_paths {
        let orig = std::fs::read(&path).unwrap();
        let mut rdoc = PdfDocument::open(&path).unwrap();
        let n_pages = rdoc.page_count();
        let real_hf = HeaderFooterSpec {
            header_left: "Dawal QA".into(),
            header_center: "".into(),
            header_right: "{date}".into(),
            footer_left: "".into(),
            footer_center: "Page {page} / {total}".into(),
            footer_right: "".into(),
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
        };
        rdoc.set_header_footer(&real_hf).unwrap();
        assert_eq!(rdoc.header_footer().unwrap(), Some(real_hf.clone()));
        assert!(!rdoc.search(&format!("Page {n_pages} / {n_pages}"), &SearchOptions::default(), 5).unwrap().is_empty());

        // Ajout + édition en place d'un tableau sur le vrai PDF
        rdoc.add_table(&initial_table).unwrap();
        let mut t2 = rdoc.table_spec(0, 0).unwrap();
        t2.rows[0][0] = "Colonne mise à jour".into();
        rdoc.replace_table(0, 0, &t2).unwrap();
        assert_eq!(rdoc.page_annotations(0).unwrap().len(), 1);
        assert!(!rdoc.search("Colonne mise à jour", &SearchOptions::default(), 5).unwrap().is_empty());
        assert!(!rdoc.render_page(0, 1.0).unwrap().png.is_empty());
        let (max_d, final_d) = max_q_depth(rdoc.bytes(), 0);
        assert_eq!(final_d, 0, "q/Q déséquilibré sur {:?}", path);
        assert!(max_d <= 8, "q/Q trop profond sur {:?} : {max_d}", path);

        // 3 Undo → retour octet par octet à l'original !
        for _ in 0..3 {
            assert!(rdoc.undo().unwrap());
        }
        assert_eq!(rdoc.bytes(), orig.as_slice(), "undo intégral attendu sur {:?}", path);
    }

    // C. Cas limites QA : petites marges (5 mm / 14.17 pt → pas de panic), 1 page avec skip_first_page (no-op sans Undo),
    //    et modification d'un tableau après rotation +90° (doit rester dans les limites de la page).
    let mut edge = PdfDocument::new_blank(CreatePageFormat::A4, false, 1, EnginePreference::Auto).unwrap();
    let tiny_margin_hf = HeaderFooterSpec {
        header_left: "Test 5mm".into(),
        header_center: "".into(),
        header_right: "{page}/{total}".into(),
        footer_left: "Bas".into(),
        footer_center: "{page}".into(),
        footer_right: "".into(),
        font_family: "Arial".into(),
        font_size: 14.0,
        color: 0x111827,
        bold: false,
        italic: false,
        margin_top_pt: 14.17,
        margin_bottom_pt: 14.17,
        margin_x_pt: 14.17,
        header_rule: true,
        footer_rule: true,
        skip_first_page: true,
        start_page_number: 1,
        date_text: "22/12/2026".into(),
    };
    // 1 page + skip_first_page = true → no-op, aucune étape Undo créée
    edge.set_header_footer(&tiny_margin_hf).unwrap();
    assert_eq!(edge.undo_label(), None);

    // Maintenant avec skip_first_page = false et marges minuscules (5 mm) + police 14 pt : aucun panic !
    let mut active_tiny = tiny_margin_hf;
    active_tiny.skip_first_page = false;
    edge.set_header_footer(&active_tiny).unwrap();
    assert!(!edge.render_page(0, 1.0).unwrap().png.is_empty());

    // Tableau sur page pivotée à +90° puis modifié en place : doit rester dans les limites affichées
    edge.add_table(&initial_table).unwrap();
    edge.rotate_page(0, 90).unwrap();
    let pw_rot = edge.page_size(0).unwrap().width;
    let rot_tbl = edge.table_spec(0, 0).unwrap();
    edge.replace_table(0, 0, &rot_tbl).unwrap();
    let clamped_annot = edge.page_annotations(0).unwrap()[0].rect;
    assert!(
        clamped_annot.x + clamped_annot.width <= pw_rot + 1.0,
        "le tableau édité après rotation ne doit pas dépasser la page ({} + {} > {})",
        clamped_annot.x,
        clamped_annot.width,
        pw_rot
    );
}
