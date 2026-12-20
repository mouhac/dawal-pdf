//! Tests d'intégration complets sur des PDF réels (scannés MRC + OCR, CMYK, normaux)
//! vérifiant la réduction de taille ET l'absence totale de perte de données.

use std::path::PathBuf;
use std::time::Instant;

use dawal_core::*;

fn mean_rgb_diff(png_a: &[u8], png_b: &[u8]) -> f64 {
    let a = image::load_from_memory(png_a).expect("decode png_a").to_rgb8();
    let b = image::load_from_memory(png_b).expect("decode png_b").to_rgb8();
    assert_eq!(a.dimensions(), b.dimensions(), "dimensions de rendu différentes: {:?} vs {:?}", a.dimensions(), b.dimensions());
    let mut sum = 0u64;
    let total = (a.width() as u64) * (a.height() as u64) * 3;
    for (pa, pb) in a.as_raw().iter().zip(b.as_raw().iter()) {
        sum += (*pa as i32 - *pb as i32).unsigned_abs() as u64;
    }
    sum as f64 / total.max(1) as f64
}

#[test]
fn compress_proforma_cmyk_real_pdf() {
    let Some(path) = std::env::var_os("DAWAL_TEST_PDF") else {
        eprintln!("DAWAL_TEST_PDF non défini : test ignoré");
        return;
    };
    let raw = std::fs::read(&path).expect("read PROFORMA");
    let orig_doc = PdfDocument::from_bytes(raw.clone()).expect("open orig");
    let orig_png = orig_doc.render_page(0, 1.5).expect("render orig").png;

    for (name, level) in [
        ("lossless", CompressLevel::Lossless),
        ("balanced", CompressLevel::Balanced),
        ("strong", CompressLevel::Strong),
    ] {
        let t0 = Instant::now();
        let (out, rep) = compress_pdf_bytes(&raw, &CompressOptions { level, strip_metadata: false })
            .expect("compress PROFORMA");
        let ms = t0.elapsed().as_millis();
        println!(
            "[PROFORMA {name:8}] {:.2} Mo → {:.2} Mo (-{:.1}%, {} img, {} flux, {} doublons) en {} ms",
            rep.original_bytes as f64 / 1_048_576.0,
            rep.compressed_bytes as f64 / 1_048_576.0,
            rep.saved_percent(),
            rep.images_optimized,
            rep.streams_recompressed,
            rep.duplicates_removed,
            ms
        );
        let doc = PdfDocument::from_bytes(out).expect("open compressed PROFORMA");
        assert_eq!(doc.page_count(), orig_doc.page_count());
        let png = doc.render_page(0, 1.5).expect("render compressed").png;
        let mdiff = mean_rgb_diff(&orig_png, &png);
        println!("  fidélité couleur moyenne RGB diff = {mdiff:.2} / 255");
        assert!(mdiff < 8.0, "PROFORMA {name} : dérive couleur trop élevée ({mdiff:.2}/255) !");

        if level != CompressLevel::Lossless {
            assert_eq!(rep.images_optimized, 1, "PROFORMA {name} doit optimiser l'image CMYK !");
            assert!(rep.saved_percent() > 70.0, "PROFORMA {name} attendu > 70% de gain, eu {:.1}%", rep.saved_percent());
        }

        if let Some(out_dir) = std::env::var_os("DAWAL_TEST_OUT_DIR") {
            let p = PathBuf::from(out_dir).join(format!("proforma_comp_{name}.png"));
            let _ = std::fs::write(p, &png);
        }
    }
}

#[test]
fn compress_dictionnaire_wolof_zero_data_loss() {
    let Some(path) = std::env::var_os("DAWAL_COMPRESS_TEST_PDF") else {
        eprintln!("DAWAL_COMPRESS_TEST_PDF non défini : test ignoré");
        return;
    };
    let raw = std::fs::read(&path).expect("read dictionnaire");
    let orig_doc = PdfDocument::from_bytes(raw.clone()).expect("open orig dictionnaire");
    let orig_pages = orig_doc.page_count();
    let orig_sizes = orig_doc.page_sizes().to_vec();
    let orig_outline_len = orig_doc.outline().map(|o| o.len()).unwrap_or(0);
    assert_eq!(orig_pages, 408, "Attendu 408 pages dans dictionnairevolo00kobs");

    // Mots-clés OCR répartis du début à la fin du livre (pages 0, 20, 200, etc.).
    let queries = ["DICTIONNAIRE", "MAISONNEUVE", "chercher", "brouillon", "Congrégation", "querelleur"];
    let orig_hits: Vec<Vec<usize>> = queries
        .iter()
        .map(|q| {
            orig_doc
                .search(q, &SearchOptions::default(), 500)
                .expect("search orig")
                .into_iter()
                .map(|h| h.page)
                .collect()
        })
        .collect();
    for (q, h) in queries.iter().zip(&orig_hits) {
        assert!(!h.is_empty(), "Le mot OCR '{q}' devrait exister dans le PDF original");
        println!("  OCR original '{q}': {} occurrences", h.len());
    }

    let sample_pages = [0usize, 20, 200, 407];
    let orig_renders: Vec<Vec<u8>> = sample_pages
        .iter()
        .map(|&p| orig_doc.render_page(p, 1.5).expect("render orig page").png)
        .collect();

    for (name, level) in [
        ("lossless", CompressLevel::Lossless),
        ("balanced", CompressLevel::Balanced),
        ("strong", CompressLevel::Strong),
    ] {
        let t0 = Instant::now();
        let (out, rep) = compress_pdf_bytes(&raw, &CompressOptions { level, strip_metadata: false })
            .expect("compress dictionnaire");
        let secs = t0.elapsed().as_secs_f64();
        println!(
            "[DICTIONNAIRE {name:8}] {:.2} Mo → {:.2} Mo (-{:.1}%, {} img, {} flux, {} doublons) en {:.2}s",
            rep.original_bytes as f64 / 1_048_576.0,
            rep.compressed_bytes as f64 / 1_048_576.0,
            rep.saved_percent(),
            rep.images_optimized,
            rep.streams_recompressed,
            rep.duplicates_removed,
            secs
        );

        // 1. Vérification intégrité structurelle : 408/408 pages + dimensions identiques + signets.
        let doc = PdfDocument::from_bytes(out.clone()).expect("open compressed dictionnaire");
        assert_eq!(doc.page_count(), orig_pages, "{name}: nombre de pages altéré !");
        let new_sizes = doc.page_sizes();
        assert_eq!(new_sizes.len(), orig_sizes.len());
        for (i, (a, b)) in orig_sizes.iter().zip(new_sizes).enumerate() {
            assert!(
                (a.width - b.width).abs() < 0.5 && (a.height - b.height).abs() < 0.5,
                "{name}: taille page {i} modifiée ({:?} vs {:?})",
                a,
                b
            );
        }
        assert_eq!(doc.outline().map(|o| o.len()).unwrap_or(0), orig_outline_len);

        // 2. Vérification ZÉRO PERTE OCR : exact mêmes occurrences sur toutes les pages.
        for (q, expected) in queries.iter().zip(&orig_hits) {
            let got: Vec<usize> = doc
                .search(q, &SearchOptions::default(), 500)
                .expect("search compressed")
                .into_iter()
                .map(|h| h.page)
                .collect();
            assert_eq!(
                &got, expected,
                "{name}: perte/altération OCR détectée sur '{q}' ({} vs {}) !",
                got.len(),
                expected.len()
            );
        }

        // 3. Vérification visuelle sur 4 pages réparties (couverture, début, milieu, fin).
        for (idx, &p) in sample_pages.iter().enumerate() {
            let png = doc.render_page(p, 1.5).expect("render compressed page").png;
            let mdiff = mean_rgb_diff(&orig_renders[idx], &png);
            println!("  page {p:3} : diff visuelle moyenne = {mdiff:.2} / 255");
            assert!(mdiff < 12.0, "{name} page {p}: écart visuel trop grand ({mdiff:.2}/255) !");
            if let Some(out_dir) = std::env::var_os("DAWAL_TEST_OUT_DIR") {
                let png_path = PathBuf::from(&out_dir).join(format!("dict_{name}_p{p}.png"));
                let _ = std::fs::write(png_path, &png);
            }
        }

        if level == CompressLevel::Balanced {
            assert!(rep.images_optimized >= 380, "Balanced devait optimiser >= 380 images JPX, eu {}", rep.images_optimized);
            assert!(rep.saved_percent() >= 35.0, "Balanced attendu >= 35% de gain, eu {:.1}%", rep.saved_percent());
        }
        if level == CompressLevel::Strong {
            assert!(rep.images_optimized >= 400, "Strong devait optimiser >= 400 pages/images, eu {}", rep.images_optimized);
            assert!(rep.saved_percent() >= 40.0, "Strong attendu >= 40% de gain, eu {:.1}%", rep.saved_percent());
            assert!(rep.compressed_bytes < 21 * 1024 * 1024, "Strong devait descendre sous 21 Mo");
        }

        if let Some(out_dir) = std::env::var_os("DAWAL_TEST_OUT_DIR")
            && level != CompressLevel::Lossless
        {
            let pdf_path = PathBuf::from(&out_dir).join(format!("dictionnaire_{name}.pdf"));
            let _ = std::fs::write(pdf_path, &out);
        }
    }
}
