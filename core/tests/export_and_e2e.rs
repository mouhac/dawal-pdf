//! Tests d'intégration de l'export (Word .docx, Excel .xlsx, PNG, JPEG, HTML, Markdown, TXT)
//! et parcours complets de A à Z sur les vrais PDF (lecture seule sur les originaux).

use std::path::PathBuf;

use dawal_core::*;

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.exists())
}

fn out_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("DAWAL_EXPORT_OUT_DIR")?;
    let p = PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&p);
    Some(p)
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

#[test]
fn export_synthetic_rich_document_all_formats() {
    let blank = create_blank_pdf_bytes(&CreateBlankOptions {
        format: CreatePageFormat::A4,
        landscape: false,
        page_count: 1,
    })
    .unwrap();
    let mut doc = PdfDocument::from_bytes(blank).unwrap();

    // Titre H1
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 40.0, width: 480.0, height: 36.0 },
        text: "Rapport de Synthèse Dawal PDF".into(),
        font_family: "Arial".into(),
        font_size: 24.0,
        bold: true,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x0F172A,
        background_color: None,
        align: TextAlign::Left,
        line_spacing: 1.2,
        char_spacing: 0.0,
        spans: Vec::new(),
    })
    .unwrap();

    // Paragraphe normal
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 92.0, width: 480.0, height: 48.0 },
        text: "Ce document valide l'export complet vers Word, Excel, HTML, Markdown et texte.".into(),
        font_family: "Arial".into(),
        font_size: 11.0,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x1E293B,
        background_color: None,
        align: TextAlign::Left,
        line_spacing: 1.35,
        char_spacing: 0.0,
        spans: Vec::new(),
    })
    .unwrap();

    // Sous-titre H2
    doc.add_text_box(&RichTextBox {
        page: 0,
        rect: TextRect { x: 48.0, y: 146.0, width: 400.0, height: 24.0 },
        text: "Objectifs prioritaires".into(),
        font_family: "Arial".into(),
        font_size: 16.0,
        bold: true,
        italic: false,
        underline: false,
        strikethrough: false,
        color: 0x1E3A5F,
        background_color: None,
        align: TextAlign::Left,
        line_spacing: 1.2,
        char_spacing: 0.0,
        spans: Vec::new(),
    })
    .unwrap();

    // Liste à puces
    for (idx, item) in ["• Fidélité typographique totale", "• Tableaux Word et Excel structurés"].iter().enumerate() {
        doc.add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 56.0, y: 178.0 + idx as f32 * 20.0, width: 440.0, height: 18.0 },
            text: (*item).into(),
            font_family: "Arial".into(),
            font_size: 11.0,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0x1E293B,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.2,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .unwrap();
    }

    // Tableau structuré
    doc.add_table(&TableSpec {
        page: 0,
        x: 48.0,
        y: 235.0,
        width: 490.0,
        rows: vec![
            vec!["Poste".into(), "Quantité".into(), "Budget".into()],
            vec!["Développement MVP".into(), "1".into(), "1200000".into()],
            vec!["Hébergement".into(), "12".into(), "45000".into()],
        ],
        col_weights: vec![2.2, 0.8, 1.2],
        header_row: true,
        header_bg: 0x1E3A5F,
        header_text_color: 0xFFFFFF,
        cell_bg: Some(0xFFFFFF),
        zebra_bg: Some(0xF1F5F9),
        border_color: 0x94A3B8,
        border_width: 0.8,
        font_family: "Arial".into(),
        font_size: 10.5,
        text_color: 0x111827,
        bold: false,
        italic: false,
        underline: false,
        cell_padding: 5.0,
    })
    .unwrap();

    // Image PNG embarquée (logo couleur)
    let mut img = image::RgbaImage::from_pixel(120, 60, image::Rgba([20, 115, 230, 255]));
    for y in 10..50 {
        for x in 10..50 {
            img.put_pixel(x, y, image::Rgba([245, 190, 20, 255]));
        }
    }
    let mut png_bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .unwrap();
    doc.add_image(0, TextRect { x: 48.0, y: 360.0, width: 120.0, height: 60.0 }, &png_bytes)
        .unwrap();

    // DOCX
    let (docx, rep) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Docx, ..Default::default() }).unwrap();
    assert!(docx.starts_with(b"PK\x03\x04"), "DOCX doit être une archive ZIP valide");
    assert!(rep.tables_exported >= 1, "DOCX doit détecter le tableau synthétique");
    assert!(rep.images_exported >= 1, "DOCX doit extraire l'image embarquée");

    // XLSX
    let (xlsx, xrep) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Xlsx, ..Default::default() }).unwrap();
    assert!(xlsx.starts_with(b"PK\x03\x04"), "XLSX doit être une archive ZIP valide");
    assert!(xrep.tables_exported >= 1, "XLSX doit extraire le tableau synthétique");

    // HTML
    let (html_bytes, _) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Html, ..Default::default() }).unwrap();
    let html = String::from_utf8(html_bytes).unwrap();
    assert!(html.contains("Rapport de Synthèse"), "titre manquant en HTML");
    assert!(html.contains("<table"), "tableau manquant en HTML");
    assert!(html.contains("data:image/"), "image base64 manquante en HTML");
    assert!(html.contains("<ul>"), "liste à puces manquante en HTML");

    // Markdown
    let (md_bytes, _) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Markdown, ..Default::default() }).unwrap();
    let md = String::from_utf8(md_bytes).unwrap();
    assert!(md.contains("# Rapport de Synthèse"), "H1 manquant en Markdown : {md}");
    assert!(md.contains("| **Poste**") || md.contains("| Poste"), "tableau manquant en Markdown : {md}");
    assert!(md.contains("- Fidélité"), "liste manquante en Markdown : {md}");

    // TXT
    let (txt_bytes, _) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Text, ..Default::default() }).unwrap();
    let txt = String::from_utf8(txt_bytes).unwrap();
    assert!(txt.contains("Développement MVP"));

    // PNG & JPEG
    let tmp = tempfile::tempdir().unwrap();
    let png_out = tmp.path().join("page1.png");
    let jpg_out = tmp.path().join("page1.jpg");
    let pr = export_document(&doc, &png_out, &ExportOptions { format: ExportFormat::Png, dpi: 150, ..Default::default() }).unwrap();
    let jr = export_document(&doc, &jpg_out, &ExportOptions { format: ExportFormat::Jpeg, dpi: 150, jpeg_quality: 85, ..Default::default() }).unwrap();
    assert_eq!(pr.files.len(), 1);
    assert_eq!(jr.files.len(), 1);
    assert!(std::fs::read(&png_out).unwrap().starts_with(b"\x89PNG"));
    assert!(std::fs::read(&jpg_out).unwrap().starts_with(b"\xFF\xD8\xFF"));

    // Markdown : ligne vide obligatoire entre la liste et le tableau en GFM strict.
    assert!(md.contains("- Tableaux Word et Excel structurés\n\n| "), "ligne vide GFM manquante avant tableau : {md}");
    // Rejet d'un fichier image pour un export multi-pages.
    let multi = create_blank_pdf_bytes(&CreateBlankOptions {
        format: CreatePageFormat::A4,
        landscape: false,
        page_count: 2,
    })
    .unwrap();
    let multi_doc = PdfDocument::from_bytes(multi).unwrap();
    assert!(
        export_document(&multi_doc, tmp.path().join("bad.png"), &ExportOptions { format: ExportFormat::Png, ..Default::default() }).is_err(),
        "export multi-pages vers un chemin .png doit échouer"
    );
    // Page de couverture vectorielle courte (< 12 car.) : ne doit pas être classée comme scan.
    let mut cover = PdfDocument::from_bytes(
        create_blank_pdf_bytes(&CreateBlankOptions {
            format: CreatePageFormat::A4,
            landscape: false,
            page_count: 1,
        })
        .unwrap(),
    )
    .unwrap();
    cover
        .add_text_box(&RichTextBox {
            page: 0,
            rect: TextRect { x: 80.0, y: 200.0, width: 300.0, height: 40.0 },
            text: "CHAP 1".into(),
            font_family: "Arial".into(),
            font_size: 28.0,
            bold: true,
            italic: false,
            underline: false,
            strikethrough: false,
            color: 0x0F172A,
            background_color: None,
            align: TextAlign::Left,
            line_spacing: 1.2,
            char_spacing: 0.0,
            spans: Vec::new(),
        })
        .unwrap();
    let (_, cover_rep) = export_document_bytes(&cover, &ExportOptions { format: ExportFormat::Docx, ..Default::default() }).unwrap();
    assert_eq!(cover_rep.scanned_pages, 0, "une couverture vectorielle courte ne doit pas être traitée comme scan");

    if let Some(dir) = out_dir() {
        std::fs::write(dir.join("synthetic.docx"), &docx).unwrap();
        std::fs::write(dir.join("synthetic.xlsx"), &xlsx).unwrap();
        std::fs::write(dir.join("synthetic.html"), &html).unwrap();
        std::fs::write(dir.join("synthetic.md"), &md).unwrap();
        std::fs::write(dir.join("synthetic.txt"), &txt).unwrap();
    }
}

#[test]
fn export_fixtures_contrat_libreoffice_and_chrome() {
    for (stem, file) in [
        ("contrat_libreoffice", "contrat-libreoffice.pdf"),
        ("contrat_chrome", "contrat-chrome.pdf"),
    ] {
        let doc = PdfDocument::open(fixture(file)).expect("open fixture");
        let (docx, drep) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Docx, ..Default::default() }).unwrap();
        let (xlsx, xrep) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Xlsx, ..Default::default() }).unwrap();
        let (html, _) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Html, ..Default::default() }).unwrap();
        let (md, _) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Markdown, ..Default::default() }).unwrap();
        let (txt, _) = export_document_bytes(&doc, &ExportOptions { format: ExportFormat::Text, ..Default::default() }).unwrap();
        assert!(docx.starts_with(b"PK\x03\x04"));
        assert!(xlsx.starts_with(b"PK\x03\x04"));
        assert!(!txt.is_empty());
        println!(
            "[FIXTURE {stem}] pages={} tables={} xlsx_tables={} images={} docx={}B xlsx={}B",
            drep.pages_exported, drep.tables_exported, xrep.tables_exported, drep.images_exported, docx.len(), xlsx.len()
        );
        assert!(drep.tables_exported >= 1, "{stem} DOCX doit détecter le tableau");
        assert!(xrep.tables_exported >= 1, "{stem} XLSX doit détecter le tableau");
        if let Some(dir) = out_dir() {
            std::fs::write(dir.join(format!("{stem}.docx")), &docx).unwrap();
            std::fs::write(dir.join(format!("{stem}.xlsx")), &xlsx).unwrap();
            std::fs::write(dir.join(format!("{stem}.html")), &html).unwrap();
            std::fs::write(dir.join(format!("{stem}.md")), &md).unwrap();
            std::fs::write(dir.join(format!("{stem}.txt")), &txt).unwrap();
        }
    }
}

#[test]
fn export_and_e2e_real_pdfs() {
    let Some(dir) = out_dir() else {
        eprintln!("DAWAL_EXPORT_OUT_DIR non défini : exports réels ignorés");
        return;
    };

    // 1. Ndimbal (19 pages, titres, listes, signets, tableaux)
    if let Some(ndimbal_path) = env_path("DAWAL_NDIMBAL_PDF") {
        let doc = PdfDocument::open(&ndimbal_path).expect("open ndimbal");
        assert_eq!(doc.page_count(), 19);
        let outline = doc.outline().expect("outline ndimbal");
        assert!(!outline.is_empty(), "Ndimbal doit avoir des signets");
        let links = doc.links().expect("links ndimbal");
        println!("[NDIMBAL] {} pages, {} signets, {} liens", doc.page_count(), outline.len(), links.len());

        // Exports complets
        for (ext, fmt) in [
            ("docx", ExportFormat::Docx),
            ("xlsx", ExportFormat::Xlsx),
            ("html", ExportFormat::Html),
            ("md", ExportFormat::Markdown),
            ("txt", ExportFormat::Text),
        ] {
            let target = dir.join(format!("ndimbal.{ext}"));
            let rep = export_document(
                &doc,
                &target,
                &ExportOptions { format: fmt, dpi: 150, ..Default::default() },
            )
            .unwrap_or_else(|e| panic!("export ndimbal.{ext}: {e}"));
            println!(
                "  [NDIMBAL → {ext}] {}B pages={} tables={} images={} scans={}",
                rep.total_bytes, rep.pages_exported, rep.tables_exported, rep.images_exported, rep.scanned_pages
            );
        }
        // Plage PNG/JPEG (pages 1-2)
        let img_dir = dir.join("ndimbal_imgs");
        let pr = export_document(
            &doc,
            &img_dir,
            &ExportOptions {
                format: ExportFormat::Png,
                ranges: Some(parse_page_ranges("1-2", 19).unwrap()),
                dpi: 150,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(pr.files.len(), 2);

        // E2E : Split, Merge, Organize, Compress, Protect, Search/Replace, Recents
        let split_dir = dir.join("ndimbal_split");
        let _ = std::fs::create_dir_all(&split_dir);
        let parts = split_pdf(&ndimbal_path, &parse_page_ranges("1-3, 4-6", 19).unwrap(), &split_dir).unwrap();
        assert_eq!(parts.len(), 2);
        let merged = dir.join("ndimbal_merged.pdf");
        let merged_pages = merge_pdfs(&parts, &merged).unwrap();
        assert_eq!(merged_pages, 6);

        let organized = dir.join("ndimbal_organized.pdf");
        let plan = vec![
            PageSpec { source: PageSource::Existing { source_index: 0, page_index: 1 }, rotate_delta: 90 },
            PageSpec { source: PageSource::Blank { width: 595.0, height: 842.0 }, rotate_delta: 0 },
            PageSpec { source: PageSource::Existing { source_index: 0, page_index: 0 }, rotate_delta: 0 },
        ];
        let org_pages = organize_pages(&[ndimbal_path.clone()], &plan, &organized).unwrap();
        assert_eq!(org_pages, 3);
        let org_doc = PdfDocument::open(&organized).unwrap();
        assert_eq!(org_doc.page_count(), 3);
        assert!(org_doc.page_size(0).unwrap().width > org_doc.page_size(0).unwrap().height, "page pivotée à 90°");

        let compressed = dir.join("ndimbal_comp.pdf");
        let crep = compress_pdf(&ndimbal_path, &compressed, &CompressOptions { level: CompressLevel::Balanced, strip_metadata: true }).unwrap();
        println!("  [NDIMBAL compress] {} → {}B (-{:.1}%)", crep.original_bytes, crep.compressed_bytes, crep.saved_percent());
        assert_eq!(PdfDocument::open(&compressed).unwrap().page_count(), 19);

        let protected = dir.join("ndimbal_protected.pdf");
        let raw_n = std::fs::read(&ndimbal_path).unwrap();
        let enc_bytes = protect_pdf(
            &raw_n,
            &ProtectOptions {
                open_password: Some("dawal2026".into()),
                owner_password: Some("admin2026".into()),
                permissions: Some(PdfPermissions {
                    print: true,
                    print_high_quality: false,
                    modify: false,
                    copy: false,
                    annotate: true,
                    fill_forms: true,
                    assemble: false,
                }),
            },
        )
        .unwrap();
        std::fs::write(&protected, &enc_bytes).unwrap();
        assert!(pdf_needs_password(&enc_bytes));
        let unlocked = PdfDocument::open_with_password(&protected, Some("dawal2026"), EnginePreference::Auto).unwrap();
        assert_eq!(unlocked.page_count(), 19);
        assert!(!unlocked.can_modify());
        let plain_bytes = remove_protection(&enc_bytes, "admin2026").unwrap();
        assert!(!pdf_needs_password(&plain_bytes));

        // Search & Replace
        let mut edit_doc = PdfDocument::open(&ndimbal_path).unwrap();
        let hits = edit_doc.search("Ndimbal", &SearchOptions::default(), 500).unwrap();
        assert!(!hits.is_empty());
        let rep = edit_doc.replace("Sénégal", "Senegal", &SearchOptions::default(), None).unwrap();
        println!("  [NDIMBAL search/replace] hits('Ndimbal')={} replaced('Sénégal')={}", hits.len(), rep.replaced);

        // Recents (store temporaire)
        let recents_path = dir.join("recents_test.json");
        let store = RecentStore::new(recents_path);
        store.touch(&ndimbal_path, 19).unwrap();
        store.set_favorite(ndimbal_path.to_str().unwrap(), true).unwrap();
        assert_eq!(store.list().len(), 1);
        assert!(store.list()[0].favorite);
    }

    // 2. PROFORMA (1 page scan CMYK)
    if let Some(proforma_path) = env_path("DAWAL_PROFORMA_PDF") {
        let doc = PdfDocument::open(&proforma_path).expect("open proforma");
        let target = dir.join("proforma.docx");
        let rep = export_document(&doc, &target, &ExportOptions { format: ExportFormat::Docx, dpi: 200, ..Default::default() }).unwrap();
        println!(
            "[PROFORMA → docx] {}B pages={} images={} scans={}",
            rep.total_bytes, rep.pages_exported, rep.images_exported, rep.scanned_pages
        );
        assert_eq!(rep.scanned_pages, 1);
        assert_eq!(rep.images_exported, 1);

        let html_out = dir.join("proforma.html");
        export_document(&doc, &html_out, &ExportOptions { format: ExportFormat::Html, dpi: 150, ..Default::default() }).unwrap();
        let jpg_out = dir.join("proforma.jpg");
        export_document(&doc, &jpg_out, &ExportOptions { format: ExportFormat::Jpeg, dpi: 200, jpeg_quality: 85, ..Default::default() }).unwrap();
    }

    // 3. Dictionnaire Wolof (extrait pages 1-3, 21 — scan MRC JP2 + JBIG2 + OCR)
    if let Some(dict_path) = env_path("DAWAL_DICT_PDF") {
        let doc = PdfDocument::open(&dict_path).expect("open dictionnaire");
        assert_eq!(doc.page_count(), 408);
        let ranges = parse_page_ranges("1-3, 21", 408).unwrap();
        let docx_out = dir.join("dictionnaire_extrait.docx");
        let rep = export_document(
            &doc,
            &docx_out,
            &ExportOptions {
                format: ExportFormat::Docx,
                ranges: Some(ranges.clone()),
                dpi: 150,
                scanned_mode: ScannedPageMode::ImageAndOcr,
                ..Default::default()
            },
        )
        .unwrap();
        println!(
            "[DICT → docx (4p)] {}B pages={} images={} scans={}",
            rep.total_bytes, rep.pages_exported, rep.images_exported, rep.scanned_pages
        );
        assert_eq!(rep.pages_exported, 4);
        assert_eq!(rep.images_exported, 4);

        let txt_out = dir.join("dictionnaire_extrait.txt");
        let trep = export_document(
            &doc,
            &txt_out,
            &ExportOptions {
                format: ExportFormat::Text,
                ranges: Some(ranges),
                detect_tables: false,
                ..Default::default()
            },
        )
        .unwrap();
        let txt_content = std::fs::read_to_string(&txt_out).unwrap();
        assert!(txt_content.contains("DICTIONNAIRE") || txt_content.len() > 200, "texte OCR attendu");
        assert!(!txt_content.contains("Texte reconnu (OCR)"), "le fast path TXT ne doit pas injecter de bandeau OCR");
        println!("[DICT → txt (4p)] {}B len={}", trep.total_bytes, txt_content.len());
    }
}
