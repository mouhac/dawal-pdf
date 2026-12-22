//! Tests d'intégration OCR + édition en conditions réelles sur un vrai PDF scanné.
//!
//! Vérifie étape par étape :
//! 1. OCR « Consultable » : texte recherchable (1 hit), 0 bloc fantôme `3 Tr` exposé à
//!    l'édition, et 0 remplacement invisible via Rechercher/Remplacer (`Ctrl+H`).
//! 2. Passage « Consultable → Modifiable » sur le MÊME document : l'ancienne couche `3 Tr`
//!    est retirée (aucun doublon de recherche), pile `q`/`Q` équilibrée sans underflow,
//!    texte blanc sur fond noir intact, colonnes séparées, 0 faux positif graphique.
//! 3. Modifications réelles : remplacement (dont caractères hors sous-ensemble `W`, `Z`, `?`),
//!    Rechercher/Remplacer (`Ctrl+H`), bandeau noir `TOTAL TTC`, bas de page, déplacement
//!    conservant la condensation `Tz`, mise en forme (`restyle_block`) et suppression.

use std::path::PathBuf;

use dawal_core::{
    CreateBlankOptions, CreateFromImagesOptions, CreateOrientation, CreatePageFormat, OcrMode, PdfDocument, RichTextBox,
    SearchOptions, ShapeKind, ShapeSpec, TableSpec, TextAlign, TextRect, create_blank_pdf_bytes,
    create_pdf_from_images_bytes,
};

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_file())
}

fn diff_ratio_in_rect(png_a: &[u8], png_b: &[u8], scale: f32, r: dawal_core::TextRect) -> f32 {
    let a = image::load_from_memory(png_a).expect("decode png A").to_rgba8();
    let b = image::load_from_memory(png_b).expect("decode png B").to_rgba8();
    assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = a.dimensions();
    let x0 = ((r.x * scale).floor() as i64).clamp(0, w as i64 - 1) as u32;
    let y0 = ((r.y * scale).floor() as i64).clamp(0, h as i64 - 1) as u32;
    let x1 = (((r.x + r.width) * scale).ceil() as i64).clamp(x0 as i64 + 1, w as i64) as u32;
    let y1 = (((r.y + r.height) * scale).ceil() as i64).clamp(y0 as i64 + 1, h as i64) as u32;
    let mut changed = 0usize;
    let mut total = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let pa = a.get_pixel(x, y);
            let pb = b.get_pixel(x, y);
            let d = (pa[0] as i32 - pb[0] as i32)
                .abs()
                .max((pa[1] as i32 - pb[1] as i32).abs())
                .max((pa[2] as i32 - pb[2] as i32).abs());
            if d > 25 {
                changed += 1;
            }
            total += 1;
        }
    }
    changed as f32 / total.max(1) as f32
}

fn assert_q_balanced(pdf_bytes: &[u8]) {
    let doc = lopdf::Document::load_mem(pdf_bytes).expect("lopdf load");
    let page_id = *doc.get_pages().values().next().expect("page 0");
    let content_bytes = doc.get_page_content(page_id);
    let content = lopdf::content::Content::decode(&content_bytes).expect("decode ops");
    let mut depth = 0i64;
    let mut min_depth = 0i64;
    for op in &content.operations {
        match op.operator.as_str() {
            "q" => depth += 1,
            "Q" => {
                depth -= 1;
                min_depth = min_depth.min(depth);
            }
            _ => {}
        }
    }
    assert!(min_depth >= 0, "Underflow de pile graphique Q détecté (min_depth={min_depth}) !");
    assert_eq!(depth, 0, "Pile graphique q/Q non équilibrée en fin de page (depth={depth}) !");
}

fn save_side_by_side_crop(
    orig_png: &[u8],
    after_png: &[u8],
    scale: f32,
    r: dawal_core::TextRect,
    out_path: &std::path::Path,
) {
    let a = image::load_from_memory(orig_png).expect("orig png").to_rgba8();
    let b = image::load_from_memory(after_png).expect("after png").to_rgba8();
    let (w, h) = a.dimensions();
    let x0 = ((r.x * scale).floor() as i64).clamp(0, w as i64 - 1) as u32;
    let y0 = ((r.y * scale).floor() as i64).clamp(0, h as i64 - 1) as u32;
    let x1 = (((r.x + r.width) * scale).ceil() as i64).clamp(x0 as i64 + 1, w as i64) as u32;
    let y1 = (((r.y + r.height) * scale).ceil() as i64).clamp(y0 as i64 + 1, h as i64) as u32;
    let cw = x1 - x0;
    let ch = y1 - y0;
    let gap = 8u32;
    let mut canvas = image::RgbaImage::from_pixel(cw * 2 + gap, ch, image::Rgba([220, 40, 40, 255]));
    for y in 0..ch {
        for x in 0..cw {
            canvas.put_pixel(x, y, *a.get_pixel(x0 + x, y0 + y));
            canvas.put_pixel(cw + gap + x, y, *b.get_pixel(x0 + x, y0 + y));
        }
    }
    canvas.save(out_path).expect("save comparison crop");
}

#[test]
fn diagnostic_proforma_ocr_and_edit() {
    let Some(pdf_path) = env_path("DAWAL_TEST_PDF") else {
        eprintln!("DAWAL_TEST_PDF non défini : test ignoré.");
        return;
    };

    // Rendu de l'original intact (AVANT OCR) pour comparaison visuelle & pixel.
    let orig_doc = PdfDocument::open(&pdf_path).expect("ouverture original");
    let png_original = orig_doc.render_page(0, 2.0).expect("rendu original").png;
    drop(orig_doc);

    // --- ÉTAPE 1 : OCR Consultable (Searchable) ---
    let mut doc = PdfDocument::open(&pdf_path).expect("ouverture PDF");
    let s_rep = doc.ocr_pages_with(Some(&[0]), OcrMode::Searchable, None).expect("OCR Searchable");
    assert!(s_rep.words > 150, "trop peu de mots en mode consultable : {}", s_rep.words);
    let s_hits = doc
        .search("Deux Cent Cinquante", &SearchOptions::default(), 10)
        .expect("recherche OCR consultable");
    assert_eq!(s_hits.len(), 1, "attendu 1 hit consultable, trouvé {}", s_hits.len());
    let s_blocks = doc.text_blocks(0).expect("text_blocks searchable");
    assert!(s_blocks.is_empty(), "Le texte invisible 3 Tr ne doit PAS apparaître dans text_blocks");
    let rep_invisible = doc
        .replace("Deux Cent", "Trois Cent", &SearchOptions::default(), None)
        .expect("replace sur consultable");
    assert_eq!(
        rep_invisible.replaced, 0,
        "Rechercher/Remplacer ne doit jamais modifier du texte invisible 3 Tr !"
    );
    println!("[OK] Étape 1 (Consultable) : {} mots, 0 bloc fantôme, 0 remplacement invisible.", s_rep.words);

    // --- ÉTAPE 2 : Passage Consultable → Modifiable sur le MÊME document ---
    let report = doc.ocr_pages_with(Some(&[0]), OcrMode::Editable, None).expect("OCR Editable upgrade");
    println!(
        "=== OCR MODIFIABLE (UPGRADE) : {} mots, confiance moyenne {:.1}% ({} ms) ===",
        report.words,
        report.mean_confidence * 100.0,
        report.pages.first().map(|p| p.millis).unwrap_or(0)
    );

    // Vérifier qu'aucun doublon de l'ancienne couche Searchable ne subsiste !
    let hits_after_upgrade = doc
        .search("Deux Cent Cinquante", &SearchOptions::default(), 10)
        .expect("recherche après upgrade");
    assert_eq!(
        hits_after_upgrade.len(),
        1,
        "Doublon détecté après passage Consultable → Modifiable : {} hits !",
        hits_after_upgrade.len()
    );

    let blocks = doc.text_blocks(0).expect("text_blocks");
    println!("--- TEXT BLOCKS EDITABLES ({}) ---", blocks.len());
    for b in &blocks {
        println!(
            "  B{:02} lines={} size={:4.1}pt bold={:<5} font={:<16} color=#{:06X} rect=({:5.1},{:5.1} {:5.1}x{:5.1}) {:?}",
            b.index,
            b.line_count,
            b.font_size,
            b.bold,
            b.font_name,
            b.color,
            b.rect.x,
            b.rect.y,
            b.rect.width,
            b.rect.height,
            b.text
        );
    }

    assert!(blocks.iter().all(|b| b.font_name != "Helvetica"), "Aucun bloc ne doit utiliser Helvetica invisible");
    assert!(!blocks.iter().any(|b| matches!(b.text.trim(), "O" | "X" | "C")), "Faux positifs graphiques détectés");

    let montant_lettres = blocks
        .iter()
        .find(|b| b.text.contains("Deux Cent Cinquante"))
        .expect("bloc 'Deux Cent Cinquante' introuvable");
    assert!(montant_lettres.bold, "'Deux Cent Cinquante' doit être reconnu en gras");
    assert!(
        montant_lettres.font_size <= 16.0 && montant_lettres.font_size >= 9.0,
        "Taille anormale : {} pt",
        montant_lettres.font_size
    );
    assert!(montant_lettres.rect.height < 30.0, "Cadre trop grand : {:?}", montant_lettres.rect);

    let total_ttc = blocks.iter().find(|b| b.text.contains("250.000")).expect("bloc '250.000' introuvable");
    assert_eq!(total_ttc.color, 0xFFFFFF, "TOTAL TTC / 250.000 doit être en blanc (#FFFFFF)");

    let total_flyers = blocks.iter().find(|b| b.text.contains("37.500")).expect("bloc '37.500 Frs' introuvable");
    assert!(!total_flyers.text.contains("250"), "Les colonnes du tableau ont été fusionnées");

    assert!(blocks.iter().any(|b| b.text.contains("77 244 14 38")));
    assert!(blocks.iter().any(|b| b.text.contains("77 323 98 25")));
    assert!(blocks.iter().any(|b| b.text.contains("lianecommunication@gmail.com")));
    assert!(blocks.iter().any(|b| b.text.contains("N.I.N.E.A")));
    assert!(blocks.iter().any(|b| b.text.contains("Dieuppeul")));

    // Vérifier la balance q/Q sur le PDF sauvegardé après upgrade
    let tmp_dir = std::env::var("DAWAL_TEST_OUT_DIR").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let _ = std::fs::create_dir_all(&tmp_dir);
    let upgrade_pdf_path = tmp_dir.join("proforma_upgrade_v4.pdf");
    doc.save_as(&upgrade_pdf_path).expect("save upgrade pdf");
    let upgrade_bytes = std::fs::read(&upgrade_pdf_path).expect("read upgrade pdf");
    assert_q_balanced(&upgrade_bytes);
    println!("[OK] Étape 2 (Upgrade Consultable → Modifiable) : 0 doublon, pile q/Q équilibrée.");

    let png_before = doc.render_page(0, 2.0).expect("rendu avant éditions").png;
    // Vérification stricte de préservation du logo LIANE COM + slogan + hexagones (AVANT vs APRÈS OCR) !
    let logo_diff = diff_ratio_in_rect(
        &png_original,
        &png_before,
        2.0,
        TextRect { x: 25.0, y: 12.0, width: 255.0, height: 82.0 },
    );
    let top_hex_diff = diff_ratio_in_rect(
        &png_original,
        &png_before,
        2.0,
        TextRect { x: 400.0, y: 0.0, width: 195.0, height: 130.0 },
    );
    let bot_hex_diff = diff_ratio_in_rect(
        &png_original,
        &png_before,
        2.0,
        TextRect { x: 0.0, y: 730.0, width: 155.0, height: 111.0 },
    );
    println!(
        "=== DIFF AVANT/APRÈS OCR : logo={:.2}% | top_hex={:.2}% | bot_hex={:.2}% ===",
        logo_diff * 100.0,
        top_hex_diff * 100.0,
        bot_hex_diff * 100.0
    );
    assert!(
        logo_diff < 0.002,
        "Le logo LIANE COM a été altéré par l'OCR (diff={:.2}%) !",
        logo_diff * 100.0
    );
    assert!(
        top_hex_diff < 0.002,
        "Les hexagones en haut à droite ont été altérés (diff={:.2}%) !",
        top_hex_diff * 100.0
    );
    // Le logo reste quand même recherchable via Ctrl+F (couche invisible conservée).
    let logo_search = doc.search("LIANE", &SearchOptions::default(), 5).expect("search LIANE");
    assert!(!logo_search.is_empty(), "Le texte du logo 'LIANE' doit rester recherchable !");

    if std::env::var_os("DAWAL_TEST_OUT_DIR").is_some() {
        std::fs::write(tmp_dir.join("proforma_original.png"), &png_original).expect("save original png");
        std::fs::write(tmp_dir.join("proforma_after_ocr_v5.png"), &png_before).expect("save v5 png");
        save_side_by_side_crop(
            &png_original,
            &png_before,
            2.0,
            TextRect { x: 0.0, y: 0.0, width: 310.0, height: 118.0 },
            &tmp_dir.join("compare_logo.png"),
        );
        save_side_by_side_crop(
            &png_original,
            &png_before,
            2.0,
            TextRect { x: 0.0, y: 720.0, width: 595.0, height: 121.0 },
            &tmp_dir.join("compare_footer.png"),
        );
    }

    // --- ÉTAPE 3 : Éditions réelles complètes ---
    // 3a. Remplacement plus long + caractères hors sous-ensemble ('W', 'Z', '?')
    {
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("Deux Cent Cinquante")).unwrap();
        let rect = b.rect;
        let orig_size = b.font_size;
        doc.replace_block(0, b.index, &b.text, "Wagon Zéro — Quatre Cent Mille Francs CFA ?")
            .expect("replace hors sous-ensemble");
        let after = doc.text_blocks(0).unwrap();
        let edited = after.iter().find(|x| x.text.contains("Wagon Zéro")).expect("texte hors sous-ensemble introuvable");
        assert!((edited.font_size - orig_size).abs() < 0.5, "Taille changée : {} vs {}", edited.font_size, orig_size);
        let stale = doc.search("Deux Cent Cinquante", &SearchOptions::default(), 5).unwrap();
        assert!(stale.is_empty(), "L'ancien texte ne doit plus apparaître dans la recherche !");
        let png_now = doc.render_page(0, 2.0).unwrap().png;
        let diff = diff_ratio_in_rect(&png_before, &png_now, 2.0, rect);
        assert!(diff > 0.02, "Modification invisible (diff={diff:.4}) !");
        println!("[OK] 3a. Remplacement hors sous-ensemble + 0 hit résiduel (diff={:.1}%).", diff * 100.0);
    }

    // 3b. Rechercher/Remplacer (Ctrl+H) sur texte visible : FLYERS → BROCHURES
    {
        let png_prev = doc.render_page(0, 2.0).unwrap().png;
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("FLYERS")).unwrap();
        let rect = b.rect;
        let rep = doc.replace("FLYERS", "BROCHURES", &SearchOptions::default(), None).expect("Ctrl+H replace");
        assert_eq!(rep.replaced, 1, "Ctrl+H devait remplacer 1 occurrence");
        let png_now = doc.render_page(0, 2.0).unwrap().png;
        let diff = diff_ratio_in_rect(&png_prev, &png_now, 2.0, rect);
        assert!(diff > 0.02, "Ctrl+H invisible (diff={diff:.4}) !");
        println!("[OK] 3b. Rechercher/Remplacer FLYERS → BROCHURES (diff={:.1}%).", diff * 100.0);
    }

    // 3c. Bandeau noir TOTAL TTC 250.000 → 300.000
    {
        let png_prev = doc.render_page(0, 2.0).unwrap().png;
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("250.000")).unwrap();
        let rect = b.rect;
        let new_txt = b.text.replace("250.000", "300.000");
        doc.replace_block(0, b.index, &b.text, &new_txt).expect("replace 250.000");
        let png_now = doc.render_page(0, 2.0).unwrap().png;
        let diff = diff_ratio_in_rect(&png_prev, &png_now, 2.0, rect);
        assert!(diff > 0.01, "Modification bandeau TOTAL TTC invisible (diff={diff:.4}) !");
        println!("[OK] 3c. Bandeau noir TOTAL TTC → '{}' (diff={:.1}%).", new_txt, diff * 100.0);
    }

    // 3d. Téléphone bas de page
    {
        let png_prev = doc.render_page(0, 2.0).unwrap().png;
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("323 98 25")).unwrap();
        let rect = b.rect;
        doc.replace_block(0, b.index, &b.text, "+221 77 999 88 77").expect("replace phone 2");
        let png_now = doc.render_page(0, 2.0).unwrap().png;
        let diff = diff_ratio_in_rect(&png_prev, &png_now, 2.0, rect);
        assert!(diff > 0.02, "Modification téléphone invisible (diff={diff:.4}) !");
        println!("[OK] 3d. Téléphone bas de page modifié (diff={:.1}%).", diff * 100.0);
    }

    // 3e. Déplacement du pied de page condensé N.I.N.E.A (préservation de Tz)
    {
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("N.I.N.E.A")).unwrap();
        let old_y = b.rect.y;
        let old_w = b.rect.width;
        doc.move_block(0, b.index, &b.text, 0.0, -5.0).expect("move NINEA");
        let moved = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("N.I.N.E.A")).unwrap();
        assert!((moved.rect.y - (old_y - 5.0)).abs() < 2.0, "NINEA non déplacé");
        assert!(
            (moved.rect.width - old_w).abs() <= old_w * 0.25,
            "La condensation Tz n'a pas été préservée lors du déplacement : {:.1} vs {:.1}",
            moved.rect.width,
            old_w
        );
        println!("[OK] 3e. NINEA déplacé en gardant sa largeur condensée ({:.1} → {:.1} pt).", old_w, moved.rect.width);
    }

    // 3f. Restyle (changer couleur + italique) sur « Arrêtée la présente facture... »
    {
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("Arrêtée la présente")).unwrap();
        let spec = RichTextBox {
            page: 0,
            rect: b.rect,
            text: b.text.clone(),
            font_family: "Arial".into(),
            font_size: b.font_size,
            bold: false,
            italic: true,
            underline: false,
            strikethrough: false,
            color: 0x1473E6,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.2,
            char_spacing: 0.0,
            spans: Vec::new(),
        };
        doc.restyle_block(0, b.index, &b.text, &spec).expect("restyle_block");
        let restyled = doc.text_blocks(0).unwrap().into_iter().find(|x| x.text.contains("Arrêtée la présente")).unwrap();
        assert_eq!(restyled.color, 0x1473E6, "Couleur restylée attendue #1473E6");
        println!("[OK] 3f. Restyle en bleu italique validé.");
    }

    // 3g. Suppression « Dieuppeul »
    {
        let b = doc.text_blocks(0).unwrap().into_iter().find(|b| b.text.contains("Dieuppeul")).unwrap();
        doc.delete_block(0, b.index, &b.text).expect("delete Dieuppeul");
        assert!(!doc.text_blocks(0).unwrap().iter().any(|b| b.text.contains("Dieuppeul")));
        println!("[OK] 3g. Bloc 'Dieuppeul' supprimé.");
    }

    // 3h. Scénario exact utilisateur v0.6.5 :
    //     1) « Impression: numérique\nFormat: Standard\nPapier: Autocollant » garde ses '\n' à l'ouverture
    //     2) Élargir le délimiteur de texte à 240 pt et modifier la ligne 1 en « Impression: numérique une couleur »
    //        (y compris après suppression/réécriture de l'espace) → ZERO étirement horizontal Tz, reste sur 3 lignes !
    {
        let b = doc
            .text_blocks(0)
            .unwrap()
            .into_iter()
            .find(|b| b.text.contains("Impression: numérique") && b.text.contains("Autocollant"))
            .expect("bloc Impression/Format/Papier introuvable");
        assert!(
            b.text.contains('\n'),
            "Le bloc multi-lignes structuré doit préserver ses sauts de ligne '\\n', eu: {:?}",
            b.text
        );
        assert_eq!(b.line_count, 3, "Attendu 3 lignes dans le bloc Impression/Format/Papier");
        let orig_w = b.rect.width;
        let orig_size = b.font_size;
        let updated = b.text.replacen("Impression: numérique", "Impression: numérique une couleur", 1);
        doc.replace_block_in_box(0, b.index, &b.text, &updated, Some(240.0), 0.0)
            .expect("replace Impression élargi");
        let after = doc
            .text_blocks(0)
            .unwrap()
            .into_iter()
            .find(|x| x.text.contains("numérique une couleur"))
            .expect("bloc modifié 'numérique une couleur' introuvable");
        assert_eq!(after.line_count, 3, "Avec délimiteur élargi à 240 pt, le bloc doit rester sur 3 lignes !");
        assert!(after.text.contains("Format: Standard") && after.text.contains("Autocollant"));
        assert!((after.font_size - orig_size).abs() < 0.6, "Taille modifiée: {} vs {}", after.font_size, orig_size);
        assert!(
            after.rect.width > orig_w && after.rect.width <= 245.0,
            "Largeur attendue entre {:.1} et 245 pt (sans étirement Tz !), eu {:.1} pt",
            orig_w,
            after.rect.width
        );
        // Vérifie aussi qu'aucun opérateur de texte VISIBLE (hors couche invisible 3 Tr du logo)
        // n'utilise un Tz aberrant (> 135 ou < 70) dans le flux de la page.
        let ldoc = lopdf::Document::load_mem(doc.bytes()).expect("lopdf load");
        let pid = *ldoc.get_pages().values().next().unwrap();
        let raw_content = lopdf::content::Content::decode(&ldoc.get_page_content(pid)).expect("decode ops");
        let mut cur_tr = 0i64;
        let mut cur_tz = 100.0f32;
        for op in &raw_content.operations {
            match op.operator.as_str() {
                "Tr" => {
                    if let Some(v) = op.operands.first().and_then(|o| o.as_i64().ok()) {
                        cur_tr = v;
                    }
                }
                "Tz" => {
                    if let Some(v) = op
                        .operands
                        .first()
                        .and_then(|o| o.as_float().ok().or_else(|| o.as_i64().ok().map(|i| i as f32)))
                    {
                        cur_tz = v;
                    }
                }
                "Tj" | "TJ" if cur_tr != 3 && cur_tr != 7 => {
                    assert!(
                        (70.0..=135.0).contains(&cur_tz),
                        "Opérateur de texte visible avec Tz aberrant détecté dans le flux PDF : {cur_tz} Tz"
                    );
                }
                _ => {}
            }
        }
        println!(
            "[OK] 3h. 'Impression: numérique une couleur' sur 3 lignes dans 240 pt ({:.1} → {:.1} pt, 0 Tz aberrant).",
            orig_w, after.rect.width
        );
    }

    // 3i. Rétrécir le délimiteur du paragraphe fluide « Les montages videos... » sans changer le texte
    {
        let b = doc
            .text_blocks(0)
            .unwrap()
            .into_iter()
            .find(|b| b.text.contains("Les montages"))
            .expect("bloc 'Les montages' introuvable");
        assert_eq!(b.line_count, 2, "Attendu 2 lignes avant rétrécissement");
        doc.replace_block_in_box(0, b.index, &b.text, &b.text, Some(250.0), 0.0)
            .expect("rétrécir délimiteur");
        let narrow = doc
            .text_blocks(0)
            .unwrap()
            .into_iter()
            .find(|b| b.text.contains("Les montages"))
            .expect("bloc rétréci introuvable");
        assert!(narrow.line_count >= 3, "Attendu >= 3 lignes après rétrécissement à 250 pt, eu {}", narrow.line_count);
        assert!(narrow.rect.width <= 265.0, "Largeur attendue <= 265 pt, eu {:.1}", narrow.rect.width);
        // Annulation en 1 étape pour garder le tableau lisible dans l'aperçu final.
        assert!(doc.undo().expect("undo rétrécissement"));
        println!("[OK] 3i. Rétrécissement délimiteur 'Les montages' ({} → {} lignes) + undo 1 étape.", b.line_count, narrow.line_count);
    }

    // 3j. Retour à la ligne (touche Entrée) dans un titre gras 1 ligne
    {
        let b = doc
            .text_blocks(0)
            .unwrap()
            .into_iter()
            .find(|b| b.text.contains("BROCHURES"))
            .expect("bloc BROCHURES introuvable");
        let new_txt = format!("{}\nFormat spécial", b.text);
        doc.replace_block(0, b.index, &b.text, &new_txt).expect("ajout ligne Entrée");
        let after = doc
            .text_blocks(0)
            .unwrap()
            .into_iter()
            .find(|b| b.text.contains("BROCHURES"))
            .expect("bloc BROCHURES modifié introuvable");
        assert_eq!(after.line_count, 2, "Attendu 2 lignes après ajout '\\n'");
        assert!(after.text.contains('\n'), "Le saut de ligne '\\n' doit être préservé");
        assert!(after.bold, "Le style gras doit être conservé");
        println!("[OK] 3j. Retour à la ligne '\\n' sur titre gras validé.");
    }

    if std::env::var_os("DAWAL_TEST_OUT_DIR").is_some() {
        let png_after = doc.render_page(0, 2.0).expect("rendu après éditions").png;
        std::fs::write(tmp_dir.join("proforma_after_edits_v6.png"), &png_after).expect("save edits png");
        doc.save_as(tmp_dir.join("proforma_edited_v6.pdf")).expect("save edited pdf");
        println!("PNG après éditions v6 écrit : {}", tmp_dir.join("proforma_after_edits_v6.png").display());
    }
}

/// Construit un document PDF « scanné » complet contenant :
/// - un logo graphique multicolore (emblème + nom d'entreprise multicolore)
/// - un bandeau image dégradé avec texte par-dessus
/// - un tableau structuré à 3 colonnes avec bordures et en-tête foncé
/// - du texte courant normal et gras
/// Puis teste : OCR modifiable (logo & dégradé intacts, tableau éditable),
/// édition de cellule de tableau, insertion d'un nouveau tableau, insertion et déplacement
/// d'un nouveau logo image, et équilibre q/Q.
#[test]
fn synthetic_logo_gradient_table_and_image_ops() {
    if !dawal_core::ocr_models_available() {
        eprintln!("Modèles OCR absents : test synthétique ignoré.");
        return;
    }

    // 1. Générer un PDF vectoriel propre avec logo multicolore, bandeau dégradé, tableau et texte.
    let blank = create_blank_pdf_bytes(&CreateBlankOptions {
        format: CreatePageFormat::A4,
        landscape: false,
        page_count: 1,
    })
    .expect("blank pdf");
    let mut builder = PdfDocument::from_bytes(blank).expect("open blank");

    // Logo multicolore (emblème 3 couleurs + wordmark multicolore « NOVA » + « LAB »).
    let mut logo_img = image::RgbaImage::from_pixel(240, 120, image::Rgba([255, 255, 255, 255]));
    for y in 15..105 {
        for x in 15..95 {
            let dx = x as i32 - 55;
            let dy = y as i32 - 60;
            if dx * dx + dy * dy <= 34 * 34 {
                let col = if dx < 0 && dy < 0 {
                    image::Rgba([0, 160, 230, 255])
                } else if dx >= 0 && dy < 0 {
                    image::Rgba([245, 190, 20, 255])
                } else {
                    image::Rgba([180, 50, 150, 255])
                };
                logo_img.put_pixel(x, y, col);
            }
        }
    }
    let mut logo_png = Vec::new();
    image::DynamicImage::ImageRgba8(logo_img)
        .write_to(&mut std::io::Cursor::new(&mut logo_png), image::ImageFormat::Png)
        .expect("encode logo");
    builder
        .add_image(0, TextRect { x: 40.0, y: 36.0, width: 66.0, height: 36.0 }, &logo_png)
        .expect("add logo emblem");
    builder
        .add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 108.0, y: 40.0, width: 110.0, height: 36.0 },
            text: "NOVA".into(),
            font_family: "Arial".into(),
            font_size: 26.0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0x111111,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.1,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .expect("add NOVA");
    builder
        .add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 192.0, y: 40.0, width: 90.0, height: 36.0 },
            text: "LAB".into(),
            font_family: "Arial".into(),
            font_size: 26.0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0x0088DD,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.1,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .expect("add LAB");

    // Image dégradée colorée (photo/bannière) avec texte imprimé par-dessus.
    let mut grad_img = image::RgbaImage::new(360, 72);
    for y in 0..72 {
        for x in 0..360 {
            let r = (30 + x * 200 / 360) as u8;
            let g = (120 + y * 110 / 72) as u8;
            let b = (220 - x * 160 / 360) as u8;
            grad_img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    let mut grad_png = Vec::new();
    image::DynamicImage::ImageRgba8(grad_img)
        .write_to(&mut std::io::Cursor::new(&mut grad_png), image::ImageFormat::Png)
        .expect("encode grad");
    builder
        .add_image(0, TextRect { x: 330.0, y: 36.0, width: 220.0, height: 48.0 }, &grad_png)
        .expect("add gradient banner");
    builder
        .add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 350.0, y: 50.0, width: 180.0, height: 24.0 },
            text: "PROMO ETE".into(),
            font_family: "Arial".into(),
            font_size: 15.0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0xFFFFFF,
            background_color: None,
            align: TextAlign::Center,
            line_spacing: 1.1,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .expect("add text on gradient");

    // Tableau structuré (en-tête noir + 3 lignes de facture).
    builder
        .add_table(&TableSpec {
            page: 0,
            x: 42.0,
            y: 130.0,
            width: 500.0,
            rows: vec![
                vec!["Article".into(), "Quantite".into(), "Montant".into()],
                vec!["Impression flyers A5".into(), "500".into(), "45.000 Frs".into()],
                vec!["Cartes de visite mat".into(), "200".into(), "18.000 Frs".into()],
            ],
            col_weights: vec![2.6, 0.9, 1.5],
            header_row: true,
            header_bg: 0x111111,
            header_text_color: 0xFFFFFF,
            cell_bg: Some(0xFFFFFF),
            zebra_bg: None,
            border_color: 0x222222,
            border_width: 1.0,
            font_family: "Arial".into(),
            font_size: 12.0,
            text_color: 0x111111,
            bold: false,
            italic: false,
            underline: false,
            cell_padding: 6.0,
        })
        .expect("add table");

    // Bandeau foncé TOTAL + paragraphe normal.
    builder
        .add_shape(&ShapeSpec {
            page: 0,
            kind: ShapeKind::Rectangle,
            rect: TextRect { x: 340.0, y: 235.0, width: 202.0, height: 28.0 },
            strokes: vec![],
            stroke_color: Some(0x111111),
            fill_color: Some(0x111111),
            stroke_width: 0.0,
            opacity: 1.0,
        })
        .expect("add total bar");
    builder
        .add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 350.0, y: 241.0, width: 185.0, height: 20.0 },
            text: "TOTAL 63.000 FCFA".into(),
            font_family: "Arial".into(),
            font_size: 14.0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0xFFFFFF,
            background_color: None,
            align: TextAlign::Center,
            line_spacing: 1.1,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .expect("add total text");
    builder
        .add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 42.0, y: 295.0, width: 400.0, height: 24.0 },
            text: "Merci pour votre confiance et bonne reception.".into(),
            font_family: "Arial".into(),
            font_size: 12.5,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0x111111,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.2,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .expect("add footer note");

    // 2. Rasteriser en PDF scanné (image pure, 0 texte) puis lancer l'OCR Modifiable !
    let scan_png = builder.render_page(0, 3.0).expect("render scan").png;
    let scan_pdf = create_pdf_from_images_bytes(
        &[scan_png],
        &CreateFromImagesOptions {
            format: CreatePageFormat::A4,
            orientation: CreateOrientation::Portrait,
            margin_pt: 0.0,
        },
    )
    .expect("create scanned pdf");
    let mut doc = PdfDocument::from_bytes(scan_pdf).expect("open scanned pdf");
    let orig_png = doc.render_page(0, 2.0).expect("render scan orig").png;

    let report = doc.ocr_pages_with(Some(&[0]), OcrMode::Editable, None).expect("OCR editable synthetic");
    assert!(report.words >= 15, "trop peu de mots reconnus : {}", report.words);

    let after_ocr_png = doc.render_page(0, 2.0).expect("render after ocr").png;
    // Vérifier que le logo multicolore (NOVA LAB + emblème 3 couleurs) et la bannière dégradée
    // n'ont PAS été abîmés par l'OCR !
    let syn_logo_diff = diff_ratio_in_rect(
        &orig_png,
        &after_ocr_png,
        2.0,
        TextRect { x: 35.0, y: 30.0, width: 255.0, height: 55.0 },
    );
    let syn_grad_diff = diff_ratio_in_rect(
        &orig_png,
        &after_ocr_png,
        2.0,
        TextRect { x: 328.0, y: 34.0, width: 224.0, height: 52.0 },
    );
    println!(
        "=== TEST SYNTHÉTIQUE (LOGO + DÉGRADÉ + TABLEAU) : logo_diff={:.2}% | grad_diff={:.2}% ===",
        syn_logo_diff * 100.0,
        syn_grad_diff * 100.0
    );
    assert!(syn_logo_diff < 0.005, "Le logo NOVA LAB a été modifié ({:.2}%) !", syn_logo_diff * 100.0);
    assert!(syn_grad_diff < 0.005, "La bannière dégradée a été tachée ({:.2}%) !", syn_grad_diff * 100.0);

    // Vérifier que le tableau et le texte normal sont éditables, et modifier une cellule + le total !
    let blocks = doc.text_blocks(0).expect("blocks synthetic");
    let price_block = blocks.iter().find(|b| b.text.contains("45.000")).expect("cellule 45.000 introuvable");
    doc.replace_block(0, price_block.index, &price_block.text, "55.000 Frs").expect("edit table cell");
    assert!(doc.text_blocks(0).unwrap().iter().any(|b| b.text.contains("55.000")));

    // Ajouter un nouveau tableau et un nouveau logo déplaçable sur le PDF déjà OCRisé !
    doc.add_table(&TableSpec {
        page: 0,
        x: 42.0,
        y: 360.0,
        width: 300.0,
        rows: vec![
            vec!["Option".into(), "Tarif".into()],
            vec!["Livraison express".into(), "5.000 Frs".into()],
        ],
        col_weights: vec![1.8, 1.2],
        header_row: true,
        header_bg: 0x224488,
        header_text_color: 0xFFFFFF,
        cell_bg: Some(0xFFFFFF),
        zebra_bg: None,
        border_color: 0x333333,
        border_width: 0.8,
        font_family: "Arial".into(),
        font_size: 11.0,
        text_color: 0x111111,
        bold: false,
        italic: false,
        underline: false,
        cell_padding: 5.0,
    })
    .expect("add second table");

    doc.add_image(0, TextRect { x: 420.0, y: 360.0, width: 90.0, height: 48.0 }, &logo_png)
        .expect("insert second logo");
    let imgs = doc.images().expect("list images");
    let last_img = imgs.last().expect("inserted logo present");
    doc.transform_image(
        0,
        last_img.placement,
        &last_img.name,
        Some(TextRect { x: 450.0, y: 420.0, width: 100.0, height: 54.0 }),
    )
    .expect("move inserted logo");

    let tmp_dir = std::env::var("DAWAL_TEST_OUT_DIR").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let out_pdf = tmp_dir.join("synthetic_logo_table_v5.pdf");
    doc.save_as(&out_pdf).expect("save synthetic pdf");
    let saved_bytes = std::fs::read(&out_pdf).expect("read synthetic pdf");
    assert_q_balanced(&saved_bytes);
    if std::env::var_os("DAWAL_TEST_OUT_DIR").is_some() {
        let final_png = doc.render_page(0, 2.0).expect("render final synthetic").png;
        std::fs::write(tmp_dir.join("synthetic_logo_table_v5.png"), &final_png).expect("save synthetic png");
    }
    println!("[OK] Test synthétique logo + dégradé + tableau + déplacement d'image réussi !");
}
