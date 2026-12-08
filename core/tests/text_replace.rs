//! Recherche et remplacement sur de vrais PDF (LibreOffice : TrueType sous-ensemble,
//! Chrome : polices CID Identity-H avec positionnement Td).

use dawal_core::*;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

const FILES: [&str; 2] = ["contrat-libreoffice.pdf", "contrat-chrome.pdf"];

#[test]
fn recherche_compte_et_positionne() {
    for f in FILES {
        let doc = PdfDocument::open(fixture(f)).unwrap();
        let hits = doc.search("mouhamed cisse", &SearchOptions::default(), 1000).unwrap();
        assert_eq!(hits.len(), 13, "{f}");
        let size = doc.page_size(0).unwrap();
        for h in &hits {
            assert!(!h.rects.is_empty());
            let r = h.rects[0];
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.width <= size.width && r.y + r.height <= size.height);
        }
        // Mot entier + casse exacte.
        let strict = SearchOptions { case_sensitive: true, whole_word: true, ..Default::default() };
        assert_eq!(doc.search("MOUHAMED", &strict, 1000).unwrap().len(), 1, "{f}");
        // Accents ignorés par défaut.
        assert_eq!(doc.search("ecole", &SearchOptions::default(), 1000).unwrap().len(), 1, "{f}");
    }
}

#[test]
fn remplacer_tout_puis_relire() {
    for f in FILES {
        let original = std::fs::read(fixture(f)).unwrap();
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let opts = SearchOptions { preserve_case: true, ..Default::default() };
        let report = doc.replace("Mouhamed Cisse", "Moussa Diop", &opts, None).unwrap();
        assert_eq!(report.replaced, 13, "{f}");
        assert!(doc.is_modified());
        assert_eq!(doc.search("mouhamed", &SearchOptions::default(), 100).unwrap().len(), 0);
        assert_eq!(doc.search("Moussa Diop", &SearchOptions::default(), 100).unwrap().len(), 13);
        assert_eq!(doc.search("MOUSSA DIOP", &SearchOptions { case_sensitive: true, ..Default::default() }, 100).unwrap().len(), 1);
        // Mise à jour incrémentale : le fichier d'origine est conservé tel quel au début.
        assert!(doc.bytes().starts_with(&original), "{f}");
        doc.render_page(0, 1.0).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("modifie.pdf");
        doc.save_as(&out).unwrap();
        assert!(!doc.is_modified());
        let again = PdfDocument::open(&out).unwrap();
        assert_eq!(again.search("moussa diop", &SearchOptions::default(), 100).unwrap().len(), 13);
    }
}

#[test]
fn remplacer_une_seule_occurrence() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let target = [ReplaceTarget { page: 0, nth: 2 }];
        let report = doc.replace("mouhamed cisse", "Awa Ndiaye", &SearchOptions::default(), Some(&target)).unwrap();
        assert_eq!(report.replaced, 1, "{f}");
        let hits = doc.search("mouhamed cisse", &SearchOptions::default(), 100).unwrap();
        assert_eq!(hits.len(), 12);
        assert_eq!(doc.search("awa ndiaye", &SearchOptions::default(), 100).unwrap().len(), 1);
    }
}

#[test]
fn pas_de_signature_dans_les_exemples() {
    let doc = PdfDocument::open(fixture(FILES[0])).unwrap();
    assert!(!doc.signature_info().signed);
}
