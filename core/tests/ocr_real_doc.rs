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

use dawal_core::{OcrMode, PdfDocument, RichTextBox, SearchOptions, TextAlign};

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

#[test]
fn diagnostic_proforma_ocr_and_edit() {
    let Some(pdf_path) = env_path("DAWAL_TEST_PDF") else {
        eprintln!("DAWAL_TEST_PDF non défini : test ignoré.");
        return;
    };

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
    if std::env::var_os("DAWAL_TEST_OUT_DIR").is_some() {
        std::fs::write(tmp_dir.join("proforma_after_ocr_v4.png"), &png_before).expect("save v4 png");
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

    if std::env::var_os("DAWAL_TEST_OUT_DIR").is_some() {
        let png_after = doc.render_page(0, 2.0).expect("rendu après éditions").png;
        std::fs::write(tmp_dir.join("proforma_after_edits_v4.png"), &png_after).expect("save edits png");
        doc.save_as(tmp_dir.join("proforma_edited_v4.pdf")).expect("save edited pdf");
        println!("PNG après éditions v4 écrit : {}", tmp_dir.join("proforma_after_edits_v4.png").display());
    }
}
