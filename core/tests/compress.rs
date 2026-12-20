//! Tests d'intégration pour la compression de PDF (`dawal_core::compress`).

use dawal_core::*;
use lopdf::{Dictionary, Document, Object, Stream, dictionary};

/// Fabrique un PDF contenant une grande image RGB non compressée (gradient réaliste 900×900)
/// affichée sur une zone de 216×216 pt (3×3 pouces → 300 DPI), éventuellement dupliquée
/// sur une 2e page, plus des métadonnées /Info et /Metadata.
fn make_heavy_pdf(duplicate_image: bool, with_smask: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    let (w, h) = (600u32, 600u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w) as u8;
            let g = ((y * 255) / h) as u8;
            let b = (((x + y) * 127) / (w + h)) as u8;
            rgb.push(r);
            rgb.push(g);
            rgb.push(b);
        }
    }

    let make_img = |doc: &mut Document, rgb: &[u8], with_smask: bool| {
        let mut dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => w as i64,
            "Height" => h as i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
        };
        if with_smask {
            let mask = Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => w as i64,
                    "Height" => h as i64,
                    "ColorSpace" => "DeviceGray",
                    "BitsPerComponent" => 8,
                },
                vec![200u8; (w * h) as usize],
            );
            let mask_id = doc.add_object(mask);
            dict.set("SMask", Object::Reference(mask_id));
        }
        doc.add_object(Stream::new(dict, rgb.to_vec()))
    };

    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });

    let img1 = make_img(&mut doc, &rgb, with_smask);
    // Contenu non compressé volontairement verbeux (répétitions de texte) pour tester Flate.
    let mut c1_str = String::from("q 216 0 0 216 72 500 cm /Im0 Do Q\nBT /F1 12 Tf 72 450 Td (Rapport Dawal PDF) Tj ET\n");
    for i in 0..40 {
        c1_str.push_str(&format!("BT /F1 10 Tf 72 {} Td (Ligne de test compression {i}) Tj ET\n", 420 - i * 10));
    }
    let c1 = doc.add_object(Stream::new(Dictionary::new(), c1_str.into_bytes()));
    let page1 = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "XObject" => dictionary! { "Im0" => img1 },
        },
        "Contents" => c1,
    });

    let mut kids = vec![page1.into()];
    if duplicate_image {
        let img2 = make_img(&mut doc, &rgb, with_smask);
        let c2 = doc.add_object(Stream::new(
            Dictionary::new(),
            b"q 216 0 0 216 72 500 cm /Im0 Do Q\nBT /F1 12 Tf 72 450 Td (Page deux) Tj ET\n".to_vec(),
        ));
        let page2 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => dictionary! {
                "Font" => dictionary! { "F1" => font_id },
                "XObject" => dictionary! { "Im0" => img2 },
            },
            "Contents" => c2,
        });
        kids.push(page2.into());
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids.clone(),
            "Count" => kids.len() as i64,
        }),
    );

    let meta_id = doc.add_object(Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        b"<x:xmpmeta>metadata test</x:xmpmeta>".to_vec(),
    ));
    let info_id = doc.add_object(dictionary! {
        "Title" => Object::string_literal("Document secret"),
        "Author" => Object::string_literal("Test"),
    });
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "Metadata" => meta_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.trailer.set("Info", info_id);

    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn compression_sans_perte_dedoublonne_et_compresse() {
    let raw = make_heavy_pdf(true, false);
    let (out, report) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Lossless, strip_metadata: false }).unwrap();
    assert!(report.compressed_bytes < report.original_bytes / 10, "gain sans perte attendu : {report:?}");
    assert_eq!(report.images_optimized, 0, "sans perte ne réencode pas en JPEG");
    assert!(report.duplicates_removed >= 1, "image dupliquée dédoublonnée : {report:?}");
    assert!(report.streams_recompressed >= 1);

    let doc = PdfDocument::from_bytes(out).unwrap();
    assert_eq!(doc.page_count(), 2);
    assert_eq!(doc.search("Rapport Dawal PDF", &SearchOptions::default(), 5).unwrap().len(), 1);
    doc.render_page(0, 1.0).unwrap();
    doc.render_page(1, 1.0).unwrap();
}

#[test]
fn compression_equilibree_et_maximale_optimisent_les_images() {
    let raw = make_heavy_pdf(false, false);
    let (lossless, r_lossless) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Lossless, strip_metadata: false }).unwrap();
    let (balanced, r_bal) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Balanced, strip_metadata: false }).unwrap();
    let (strong, r_strong) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Strong, strip_metadata: true }).unwrap();

    assert_eq!(r_bal.images_optimized, 1);
    assert_eq!(r_strong.images_optimized, 1);
    assert!(r_bal.compressed_bytes < r_lossless.compressed_bytes, "équilibré < sans perte : {r_bal:?} vs {r_lossless:?}");
    assert!(r_strong.compressed_bytes <= r_bal.compressed_bytes, "maximum <= équilibré : {r_strong:?} vs {r_bal:?}");

    // Les trois documents restent valides et rendables.
    for bytes in [lossless, balanced, strong] {
        let doc = PdfDocument::from_bytes(bytes).unwrap();
        assert_eq!(doc.page_count(), 1);
        doc.render_page(0, 1.0).unwrap();
    }
}

#[test]
fn transparence_smask_preservee() {
    let raw = make_heavy_pdf(false, true);
    let (out, report) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Strong, strip_metadata: false }).unwrap();
    assert_eq!(report.images_optimized, 0, "une image avec /SMask ne doit pas être convertie en JPEG");
    assert!(report.compressed_bytes < report.original_bytes);
    let doc = PdfDocument::from_bytes(out).unwrap();
    doc.render_page(0, 1.0).unwrap();
}

#[test]
fn suppression_des_metadonnees_optionnelle() {
    let raw = make_heavy_pdf(false, false);
    let (kept, _) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Lossless, strip_metadata: false }).unwrap();
    let (stripped, _) = compress_pdf_bytes(&raw, &CompressOptions { level: CompressLevel::Lossless, strip_metadata: true }).unwrap();

    let d_kept = Document::load_mem(&kept).unwrap();
    assert!(d_kept.trailer.has(b"Info"));
    assert!(d_kept.catalog().unwrap().has(b"Metadata"));

    let d_stripped = Document::load_mem(&stripped).unwrap();
    assert!(!d_stripped.trailer.has(b"Info"));
    assert!(!d_stripped.catalog().unwrap().has(b"Metadata"));
}

#[test]
fn pdf_protege_refuse_et_fichier_sur_disque() {
    let raw = make_heavy_pdf(false, false);
    let protected = protect_pdf(
        &raw,
        &ProtectOptions { open_password: Some("secret".into()), owner_password: None, permissions: None },
    )
    .unwrap();
    assert!(matches!(
        compress_pdf_bytes(&protected, &CompressOptions::default()),
        Err(DawalError::Encrypted)
    ));

    let dir = tempfile::tempdir().unwrap();
    let inp = dir.path().join("in.pdf");
    let out = dir.path().join("out.pdf");
    std::fs::write(&inp, &raw).unwrap();
    let report = compress_pdf(&inp, &out, &CompressOptions::default()).unwrap();
    assert!(report.compressed_bytes < report.original_bytes);
    assert_eq!(std::fs::metadata(&out).unwrap().len(), report.compressed_bytes);

    // Écrasement sur place (input == output) fonctionne proprement.
    let report_inplace = compress_pdf(&inp, &inp, &CompressOptions::default()).unwrap();
    assert_eq!(std::fs::metadata(&inp).unwrap().len(), report_inplace.compressed_bytes);
    PdfDocument::open(&inp).unwrap().render_page(0, 1.0).unwrap();
}

#[test]
fn pdf_protege_par_mot_de_passe_proprietaire_seul_refuse() {
    let raw = make_heavy_pdf(false, false);
    let restricted = protect_pdf(
        &raw,
        &ProtectOptions {
            open_password: None,
            owner_password: Some("droits".into()),
            permissions: Some(PdfPermissions {
                print: true,
                print_high_quality: true,
                modify: false,
                copy: true,
                annotate: true,
                fill_forms: true,
                assemble: true,
            }),
        },
    )
    .unwrap();
    assert!(matches!(
        compress_pdf_bytes(&restricted, &CompressOptions::default()),
        Err(DawalError::Encrypted)
    ));
}

#[test]
fn image_pivotee_90_degres_conserve_sa_resolution() {
    // Image panoramique 300×1200 affichée pivotée à 90° sur 144×576 pt (2×8 pouces → 150 DPI exact).
    // Avant correction, l'inversion largeur/hauteur écrasait l'image à ~36×144 px !
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let (w, h) = (300u32, 1200u32);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            rgb.push(((x * 255) / w) as u8);
            rgb.push(((y * 255) / h) as u8);
            rgb.push(120);
        }
    }
    let img_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
        },
        rgb,
    ));
    // CTM pivotée de 90° : (1,0) -> (0, 144) (hauteur 144 pt), (0,1) -> (-576, 0) (largeur 576 pt).
    let content = doc.add_object(Stream::new(
        Dictionary::new(),
        b"q 0 144 -576 0 580 100 cm /Im0 Do Q\n".to_vec(),
    ));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id } },
        "Contents" => content,
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
        "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
    }));
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let (out, report) = compress_pdf_bytes(&bytes, &CompressOptions { level: CompressLevel::Balanced, strip_metadata: false }).unwrap();
    assert_eq!(report.images_optimized, 1);
    let after = Document::load_mem(&out).unwrap();
    let img = after
        .objects
        .values()
        .find_map(|o| match o {
            Object::Stream(s) if s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image") => Some(s),
            _ => None,
        })
        .unwrap();
    let nw = img.dict.get(b"Width").unwrap().as_i64().unwrap();
    let nh = img.dict.get(b"Height").unwrap().as_i64().unwrap();
    assert_eq!((nw, nh), (300, 1200), "une image déjà à 150 DPI pivotée à 90° ne doit pas être écrasée");
}

#[test]
fn dct_avec_decodeparms_icc_cmyk_et_minimal_preserves() {
    // 1. DCTDecode avec /DecodeParms (/ColorTransform 0) et image CMYK : ne jamais toucher.
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let cmyk_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => 100, "Height" => 100,
            "ColorSpace" => "DeviceCMYK", "BitsPerComponent" => 8,
        },
        vec![10u8; 100 * 100 * 4],
    ));
    let dct_dp_id = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => 100, "Height" => 100,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            "Filter" => "DCTDecode",
            "DecodeParms" => dictionary! { "ColorTransform" => 0 },
        },
        vec![0xFFu8; 8192],
    ));
    let content = doc.add_object(Stream::new(Dictionary::new(), b"q 100 0 0 100 0 0 cm /Im0 Do /Im1 Do Q\n".to_vec()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => cmyk_id, "Im1" => dct_dp_id } },
        "Contents" => content,
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
        "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
    }));
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let (_, report) = compress_pdf_bytes(&bytes, &CompressOptions { level: CompressLevel::Strong, strip_metadata: false }).unwrap();
    assert_eq!(report.images_optimized, 1, "CMYK est optimisé en RGB tandis que DCTDecode+/ColorTransform 0 reste intact");

    // 2. Garantie de non-grossissement sur un PDF déjà minimal.
    let mut tiny = Document::with_version("1.7");
    let pid = tiny.new_object_id();
    let p = tiny.add_object(dictionary! {
        "Type" => "Page", "Parent" => pid,
        "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
    });
    tiny.objects.insert(pid, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![p.into()], "Count" => 1 }));
    let c = tiny.add_object(dictionary! { "Type" => "Catalog", "Pages" => pid });
    tiny.trailer.set("Root", c);
    let mut tiny_bytes = Vec::new();
    tiny.save_to(&mut tiny_bytes).unwrap();
    let (out_tiny, rep_tiny) = compress_pdf_bytes(&tiny_bytes, &CompressOptions::default()).unwrap();
    assert!(out_tiny.len() <= tiny_bytes.len());
    assert_eq!(rep_tiny.compressed_bytes, out_tiny.len() as u64);
}

#[test]
fn icc_indexed_flate_predictor_et_mask_array() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let (w, h) = (300u32, 300u32);

    // 1. Image RGB avec espace [/ICCBased N=3] : doit être optimisée ET garder son profil ICC.
    let icc_id = doc.add_object(Stream::new(dictionary! { "N" => 3 }, vec![0u8; 128]));
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            rgb.push(((x * 255) / w) as u8);
            rgb.push(((y * 255) / h) as u8);
            rgb.push((((x + y) * 255) / (w + h)) as u8);
        }
    }
    let icc_img = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => vec![Object::Name(b"ICCBased".to_vec()), Object::Reference(icc_id)],
            "BitsPerComponent" => 8,
        },
        rgb.clone(),
    ));

    // 2. Image [/Indexed /DeviceRGB 255 <palette>] : palette étendue en RGB puis compressée.
    let mut palette = Vec::with_capacity(256 * 3);
    for i in 0..=255u8 {
        palette.extend_from_slice(&[i, 255 - i, (i / 2).saturating_add(60)]);
    }
    let idx_pixels: Vec<u8> = (0..(w * h)).map(|k| ((k * 7) % 256) as u8).collect();
    let idx_img = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => vec![
                Object::Name(b"Indexed".to_vec()),
                Object::Name(b"DeviceRGB".to_vec()),
                Object::Integer(255),
                Object::String(palette, lopdf::StringFormat::Hexadecimal),
            ],
            "BitsPerComponent" => 8,
        },
        idx_pixels,
    ));

    // 3. Image avec /Mask tableau indirect (chroma-key par référence) : NE DOIT PAS être convertie en JPEG.
    let mask_arr_id = doc.add_object(Object::Array(vec![
        0.into(), 0.into(), 0.into(), 0.into(), 0.into(), 0.into(),
    ]));
    let chroma_img = doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image",
            "Width" => w as i64, "Height" => h as i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Mask" => Object::Reference(mask_arr_id),
        },
        rgb,
    ));

    let content = doc.add_object(Stream::new(
        Dictionary::new(),
        b"q 144 0 0 144 20 500 cm /Im0 Do Q\nq 144 0 0 144 200 500 cm /Im1 Do Q\nq 144 0 0 144 380 500 cm /Im2 Do Q\n".to_vec(),
    ));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! {
            "XObject" => dictionary! { "Im0" => icc_img, "Im1" => idx_img, "Im2" => chroma_img }
        },
        "Contents" => content,
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
        "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
    }));
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let (out, rep) = compress_pdf_bytes(&bytes, &CompressOptions { level: CompressLevel::Balanced, strip_metadata: false }).unwrap();
    assert_eq!(rep.images_optimized, 2, "ICCBased + Indexed doivent être optimisées, chroma-key /Mask [...] préservée");
    let after = Document::load_mem(&out).unwrap();
    // Vérifie que l'image ICCBased a conservé son profil [/ICCBased ...].
    let has_icc = after.objects.values().any(|o| match o {
        Object::Stream(s) => s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
            && matches!(s.dict.get(b"ColorSpace"), Ok(Object::Array(a)) if a.first().and_then(|x| x.as_name().ok()) == Some(b"ICCBased")),
        _ => false,
    });
    assert!(has_icc, "Le profil ColorSpace [/ICCBased ...] doit être conservé après compression !");
    PdfDocument::from_bytes(out).unwrap().render_page(0, 1.0).unwrap();
}
