//! Tests d'intégration pour l'outil « Organiser les pages » (`dawal_core::organize`).

use dawal_core::*;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

fn make_pdf_bytes(label: &str, n: u32, width: i64, height: i64) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let res_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let mut kids = Vec::new();
    for i in 1..=n {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Td", vec![50.into(), 400.into()]),
                Operation::new("Tj", vec![Object::string_literal(format!("{label} {i}"))]),
                Operation::new("ET", vec![]),
            ],
        };
        let cid = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let pid = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => cid });
        kids.push(pid.into());
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => n as i64,
            "Resources" => res_id,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), height.into()],
        }),
    );
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn page_texts(bytes: &[u8]) -> Vec<String> {
    let doc = Document::load_mem(bytes).unwrap();
    let n = doc.get_pages().len() as u32;
    (1..=n).map(|i| doc.extract_text(&[i]).unwrap_or_default().trim().to_string()).collect()
}

#[test]
fn reordonner_supprimer_pivoter_dupliquer_et_inserer() {
    let a = make_pdf_bytes("A", 3, 595, 842);
    let b = make_pdf_bytes("B", 2, 400, 600);

    // Plan : A3 pivotée 90°, page vierge A4, B2, A1 (originale), A1 (dupliquée pivotée 270°)
    // A2 est supprimée !
    let plan = vec![
        PageSpec::existing_rotated(0, 2, 90),
        PageSpec::blank(595.0, 842.0),
        PageSpec::existing(1, 1),
        PageSpec::existing(0, 0),
        PageSpec::existing_rotated(0, 0, -90),
    ];

    let out = organize_pages_bytes(&[a, b], &plan).unwrap();
    assert_eq!(page_texts(&out), vec!["A 3", "", "B 2", "A 1", "A 1"]);

    let pdf = PdfDocument::from_bytes(out).unwrap();
    assert_eq!(pdf.page_count(), 5);
    // Page 0 (A3 pivotée 90°) : dimensions affichées inversées (842 × 595).
    assert_eq!(pdf.page_size(0).unwrap(), PageSize { width: 842.0, height: 595.0 });
    // Page 1 (vierge A4) : 595 × 842.
    assert_eq!(pdf.page_size(1).unwrap(), PageSize { width: 595.0, height: 842.0 });
    // Page 2 (B2) : 400 × 600.
    assert_eq!(pdf.page_size(2).unwrap(), PageSize { width: 400.0, height: 600.0 });
    // Page 3 (A1 normale) : 595 × 842.
    assert_eq!(pdf.page_size(3).unwrap(), PageSize { width: 595.0, height: 842.0 });
    // Page 4 (A1 dupliquée et pivotée -90° = 270°) : 842 × 595, sans affecter la page 3 !
    assert_eq!(pdf.page_size(4).unwrap(), PageSize { width: 842.0, height: 595.0 });

    for i in 0..5 {
        pdf.render_page(i, 0.5).unwrap();
    }
}

#[test]
fn rotations_cumulatives_et_normalisees() {
    let a = make_pdf_bytes("R", 1, 595, 842);
    let r1 = organize_pages_bytes(&[a], &[PageSpec::existing_rotated(0, 0, 90)]).unwrap();
    assert_eq!(PdfDocument::from_bytes(r1.clone()).unwrap().page_size(0).unwrap(), PageSize { width: 842.0, height: 595.0 });
    // +90° puis +270° = 360° -> retour à 0° (595 × 842).
    let r2 = organize_pages_bytes(&[r1], &[PageSpec::existing_rotated(0, 0, 270)]).unwrap();
    assert_eq!(PdfDocument::from_bytes(r2).unwrap().page_size(0).unwrap(), PageSize { width: 595.0, height: 842.0 });
}

#[test]
fn validation_erreurs_et_ecrasement_sur_place() {
    let a = make_pdf_bytes("X", 2, 595, 842);
    // Plan vide refusé.
    assert!(matches!(organize_pages_bytes(std::slice::from_ref(&a), &[]), Err(DawalError::NothingToDo)));
    // Rotation non multiple de 90 refusée.
    assert!(organize_pages_bytes(std::slice::from_ref(&a), &[PageSpec::existing_rotated(0, 0, 45)]).is_err());
    // Page hors bornes refusée.
    assert!(matches!(
        organize_pages_bytes(std::slice::from_ref(&a), &[PageSpec::existing(0, 5)]),
        Err(DawalError::PageOutOfRange { .. })
    ));
    // Page vierge de taille invalide refusée.
    assert!(organize_pages_bytes(std::slice::from_ref(&a), &[PageSpec::blank(0.0, 842.0)]).is_err());

    // PDF chiffré (mot de passe propriétaire seul) refusé.
    let restricted = protect_pdf(
        &a,
        &ProtectOptions {
            open_password: None,
            owner_password: Some("secret".into()),
            permissions: Some(PdfPermissions {
                print: true,
                print_high_quality: true,
                modify: true,
                copy: true,
                annotate: true,
                fill_forms: true,
                assemble: false,
            }),
        },
    )
    .unwrap();
    assert!(matches!(
        organize_pages_bytes(&[restricted], &[PageSpec::existing(0, 0)]),
        Err(DawalError::Encrypted)
    ));

    // Écrasement sur place sur disque (output == input).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.pdf");
    std::fs::write(&path, &a).unwrap();
    let count = organize_pages(&[&path], &[PageSpec::existing(0, 1), PageSpec::existing(0, 0)], &path).unwrap();
    assert_eq!(count, 2);
    assert_eq!(page_texts(&std::fs::read(&path).unwrap()), vec!["X 2", "X 1"]);

    // Mot de passe d'ouverture refusé.
    let open_locked = protect_pdf(
        &a,
        &ProtectOptions { open_password: Some("open".into()), owner_password: None, permissions: None },
    )
    .unwrap();
    assert!(matches!(
        organize_pages_bytes(&[open_locked], &[PageSpec::existing(0, 0)]),
        Err(DawalError::Encrypted)
    ));

    // Source hors bornes, dimensions NaN / > 14400 refusées.
    assert!(organize_pages_bytes(std::slice::from_ref(&a), &[PageSpec::existing(3, 0)]).is_err());
    assert!(organize_pages_bytes(std::slice::from_ref(&a), &[PageSpec::blank(f32::NAN, 842.0)]).is_err());
    assert!(organize_pages_bytes(std::slice::from_ref(&a), &[PageSpec::blank(20_000.0, 842.0)]).is_err());

    // Source inutilisée absente sur disque : ne doit pas faire échouer organize_pages.
    let missing = dir.path().join("introuvable.pdf");
    let out_unused = dir.path().join("only_a.pdf");
    let n = organize_pages(&[&path, &missing], &[PageSpec::existing(0, 0)], &out_unused).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn duplication_annots_indirectes_page_vierge_pivotee_et_heritage() {
    // PDF avec /Rotate et /CropBox hérités + tableau /Annots INDIRECT.
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let annot_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Link",
        "Rect" => vec![10.into(), 10.into(), 100.into(), 40.into()],
        "P" => page_id,
    });
    let annots_arr_id = doc.add_object(Object::Array(vec![annot_id.into()]));
    doc.objects.insert(
        page_id,
        Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Annots" => annots_arr_id,
        }),
    );
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "CropBox" => vec![20.into(), 20.into(), 575.into(), 822.into()],
            "Rotate" => 90,
        }),
    );
    let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    // Duplique la page + ajoute une page vierge pivotée à 90°.
    let plan = vec![
        PageSpec::existing(0, 0),
        PageSpec::existing(0, 0),
        PageSpec { source: PageSource::Blank { width: 595.0, height: 842.0 }, rotate_delta: 90 },
    ];
    let out = organize_pages_bytes(&[bytes], &plan).unwrap();
    let res = Document::load_mem(&out).unwrap();
    let pages = res.get_pages();
    assert_eq!(pages.len(), 3);

    // Les deux copies de la page 1 doivent avoir des objets d'annotation distincts pointant chacun vers sa propre page (/P).
    let p1_id = pages[&1];
    let p2_id = pages[&2];
    assert_ne!(p1_id, p2_id);
    let a1_id = res.get_dictionary(p1_id).unwrap().get_deref(b"Annots", &res).unwrap().as_array().unwrap()[0].as_reference().unwrap();
    let a2_id = res.get_dictionary(p2_id).unwrap().get_deref(b"Annots", &res).unwrap().as_array().unwrap()[0].as_reference().unwrap();
    assert_ne!(a1_id, a2_id, "la page dupliquée doit cloner ses annotations indirectes");
    assert_eq!(res.get_dictionary(a1_id).unwrap().get(b"P").unwrap().as_reference().unwrap(), p1_id);
    assert_eq!(res.get_dictionary(a2_id).unwrap().get(b"P").unwrap().as_reference().unwrap(), p2_id);

    // /CropBox et /Rotate hérités ont survécu, et la page vierge pivotée à 90° est en paysage (842 × 595).
    assert!(res.get_dictionary(p1_id).unwrap().has(b"CropBox"));
    assert_eq!(res.get_dictionary(p1_id).unwrap().get(b"Rotate").unwrap().as_i64().unwrap(), 90);
    let pdf = PdfDocument::from_bytes(out).unwrap();
    assert_eq!(pdf.page_size(2).unwrap(), PageSize { width: 842.0, height: 595.0 });
}
