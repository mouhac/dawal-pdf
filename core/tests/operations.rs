use dawal_core::*;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use std::path::{Path, PathBuf};

/// Génère un PDF de `n` pages ; la page i contient le texte « <label> i ».
/// La MediaBox est héritée de l'arbre de pages pour tester la matérialisation.
fn make_pdf(path: &Path, label: &str, n: u32, width: i64) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
    let resources_id = doc.add_object(dictionary! {"Font" => dictionary! {"F1" => font_id}});
    let mut kids = vec![];
    for i in 1..=n {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 36.into()]),
                Operation::new("Td", vec![50.into(), 400.into()]),
                Operation::new("Tj", vec![Object::string_literal(format!("{label} {i}"))]),
                Operation::new("ET", vec![]),
            ],
        };
        let c = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let p = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c});
        kids.push(p.into());
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => n,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), 842.into()],
        }),
    );
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", cat);
    doc.save(path).unwrap();
}

fn texts(path: &Path) -> Vec<String> {
    let doc = Document::load(path).unwrap();
    let n = doc.get_pages().len() as u32;
    (1..=n).map(|i| doc.extract_text(&[i]).unwrap().trim().to_string()).collect()
}

fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.pdf");
    let b = dir.path().join("b.pdf");
    make_pdf(&a, "A", 3, 595);
    make_pdf(&b, "B", 2, 300);
    (dir, a, b)
}

#[test]
fn open_and_render() {
    let (_d, a, _) = setup();
    let doc = PdfDocument::open(&a).unwrap();
    assert_eq!(doc.page_count(), 3);
    assert_eq!(doc.page_size(0).unwrap(), PageSize { width: 595.0, height: 842.0 });
    let img = doc.render_page(1, 1.0).unwrap();
    assert_eq!((img.width, img.height), (595, 842));
    assert_eq!(&img.png[1..4], b"PNG");
    let thumb = doc.render_thumbnail(0, 120).unwrap();
    assert!(thumb.width <= 120);
    assert!(matches!(doc.render_page(3, 1.0), Err(DawalError::PageOutOfRange { .. })));
}

#[test]
fn reject_garbage() {
    assert!(matches!(PdfDocument::from_bytes(b"pas un pdf".to_vec()), Err(DawalError::InvalidPdf)));
}

#[test]
fn merge_keeps_order_and_sizes() {
    let (d, a, b) = setup();
    let out = d.path().join("fusion.pdf");
    let n = merge_pdfs(&[&b, &a, &b], &out).unwrap();
    assert_eq!(n, 7);
    assert_eq!(texts(&out), ["B 1", "B 2", "A 1", "A 2", "A 3", "B 1", "B 2"]);
    let doc = PdfDocument::open(&out).unwrap();
    let widths: Vec<f32> = doc.page_sizes().iter().map(|s| s.width).collect();
    assert_eq!(widths, [300.0, 300.0, 595.0, 595.0, 595.0, 300.0, 300.0]);
    // Le fichier fusionné doit être rendu sans erreur.
    doc.render_page(4, 0.5).unwrap();
}

#[test]
fn split_by_ranges() {
    let (d, a, _) = setup();
    let ranges = parse_page_ranges("1, 2-3", 3).unwrap();
    let outs = split_pdf(&a, &ranges, d.path().join("parts")).unwrap();
    assert_eq!(outs.len(), 2);
    assert!(outs[0].ends_with("a_p1.pdf"));
    assert!(outs[1].ends_with("a_p2-3.pdf"));
    assert_eq!(texts(&outs[0]), ["A 1"]);
    assert_eq!(texts(&outs[1]), ["A 2", "A 3"]);
    // Les attributs hérités (MediaBox) doivent survivre.
    assert_eq!(PdfDocument::open(&outs[1]).unwrap().page_size(0).unwrap().width, 595.0);
}

#[test]
fn split_every_n() {
    let (d, a, _) = setup();
    let outs = split_every(&a, 2, d.path()).unwrap();
    assert_eq!(outs.len(), 2);
    assert_eq!(texts(&outs[1]), ["A 3"]);
}

#[test]
fn split_out_of_range() {
    let (d, a, _) = setup();
    let r = split_pdf(&a, &[PageRange::new(2, 9).unwrap()], d.path());
    assert!(matches!(r, Err(DawalError::PageOutOfRange { .. })));
}

/// Vérifie le moteur de secours. Ignoré si PDFium n'est pas installé
/// (définir `DAWAL_PDFIUM_DIR` vers le dossier contenant pdfium.dll / libpdfium.so).
#[cfg(feature = "pdfium")]
#[test]
fn pdfium_backend_matches_hayro() {
    if !pdfium_available() {
        eprintln!("PDFium absent : test ignoré");
        return;
    }
    let (_d, a, _) = setup();
    let h = PdfDocument::open_with(&a, EnginePreference::Only(RenderBackend::Hayro)).unwrap();
    let p = PdfDocument::open_with(&a, EnginePreference::Only(RenderBackend::Pdfium)).unwrap();
    assert_eq!(p.backend(), RenderBackend::Pdfium);
    assert_eq!(h.page_sizes(), p.page_sizes());
    let img = p.render_page(0, 1.0).unwrap();
    assert_eq!((img.width, img.height), (595, 842));
}

#[test]
fn auto_prefers_hayro() {
    let (_d, a, _) = setup();
    assert_eq!(PdfDocument::open(&a).unwrap().backend(), RenderBackend::Hayro);
}

#[test]
fn forced_pdfium_without_library_is_a_clear_error() {
    if pdfium_available() {
        return;
    }
    let (_d, a, _) = setup();
    let r = PdfDocument::open_with(&a, EnginePreference::Only(RenderBackend::Pdfium));
    assert!(matches!(r, Err(DawalError::EngineUnavailable(_))));
}

/// Régression : le catalogue ajouté pendant la fusion ne doit écraser aucun objet
/// (les polices/ressources de la première page doivent survivre).
#[test]
fn merge_does_not_clobber_objects() {
    let (d, a, b) = setup();
    let src = Document::load(&a).unwrap();
    let out = d.path().join("m.pdf");
    merge_pdfs(&[&a, &b], &out).unwrap();
    let merged = Document::load(&out).unwrap();
    assert!(merged.objects.len() >= src.objects.len());
    let first = merged.get_pages()[&1];
    let page = merged.get_dictionary(first).unwrap();
    let res = page.get_deref(b"Resources", &merged).unwrap().as_dict().unwrap();
    let fonts = res.get_deref(b"Font", &merged).unwrap().as_dict().unwrap();
    let font = fonts.get_deref(b"F1", &merged).unwrap().as_dict().unwrap();
    assert_eq!(font.get(b"BaseFont").unwrap().as_name().unwrap(), b"Helvetica");
}
