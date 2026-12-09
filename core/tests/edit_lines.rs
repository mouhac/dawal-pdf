//! Outil « Modifier le texte » : édition ligne par ligne, en place, sur de vrais PDF
//! (LibreOffice : TrueType sous-ensemble balisé ; Chrome : CID Identity-H, tableau à filets).

use dawal_core::*;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

const FILES: [&str; 2] = ["contrat-libreoffice.pdf", "contrat-chrome.pdf"];

fn line_with<'a>(lines: &'a [TextLine], text: &str) -> &'a TextLine {
    lines.iter().find(|l| l.text == text).unwrap_or_else(|| panic!("ligne « {text} » introuvable"))
}

#[test]
fn lignes_detectees_avec_cellules_separees() {
    for f in FILES {
        let doc = PdfDocument::open(fixture(f)).unwrap();
        let lines = doc.text_lines(0).unwrap();
        let size = doc.page_size(0).unwrap();
        let title = line_with(&lines, "Contrat de prestation – EVA Services");
        assert!(title.bold, "{f}");
        assert!((title.font_size - 24.0).abs() < 0.5, "{f}");
        // Chaque cellule du tableau est une boîte à part (comme Acrobat).
        let cells = lines.iter().filter(|l| l.text == "Mouhamed Cisse").count();
        assert_eq!(cells, 7, "{f}");
        assert_eq!(lines.iter().filter(|l| l.text == "Dakar").count(), 7, "{f}");
        for l in &lines {
            let r = l.rect;
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.width <= size.width + 1.0 && r.y + r.height <= size.height, "{f} {l:?}");
            assert!(!l.text.ends_with(' '));
            assert!(l.angle.abs() < 0.5);
        }
    }
}

fn texts(doc: &PdfDocument) -> Vec<String> {
    doc.text_lines(0).unwrap().into_iter().map(|l| l.text).collect()
}

/// Modifie une ligne et vérifie : nouveau texte relu, autres lignes intactes, fichier
/// d'origine conservé (mise à jour incrémentale), rendu possible.
fn edit_and_check(f: &str, old: &str, new: &str) -> ReplaceReport {
    let original = std::fs::read(fixture(f)).unwrap();
    let mut doc = PdfDocument::open(fixture(f)).unwrap();
    let before = texts(&doc);
    let line = line_with(&doc.text_lines(0).unwrap(), old).clone();
    let report = doc.replace_line(0, line.index, &line.text, new).unwrap();
    assert_eq!(report.replaced, 1, "{f}");
    assert!(doc.is_modified());
    assert!(doc.bytes().starts_with(&original), "{f} : la révision d'origine doit rester intacte");
    let after = texts(&doc);
    assert_eq!(after.len(), before.len(), "{f} : {after:#?}");
    for (i, (a, b)) in before.iter().zip(&after).enumerate() {
        if i == line.index {
            assert_eq!(b, new, "{f}");
        } else {
            assert_eq!(a, b, "{f} : ligne {i} modifiée par erreur");
        }
    }
    // Contrôle indépendant par l'extraction de hayro (moteur de rendu).
    assert!(doc.search(new, &SearchOptions { case_sensitive: true, ..Default::default() }, 10).unwrap().len() >= 1, "{f}");
    // Position conservée.
    let moved = &doc.text_lines(0).unwrap()[line.index];
    assert!((moved.rect.x - line.rect.x).abs() < 1.0 && (moved.rect.y - line.rect.y).abs() < 1.0, "{f}");
    doc.render_page(0, 1.0).unwrap();
    report
}

#[test]
fn modifier_une_cellule_de_tableau() {
    for f in FILES {
        let r = edit_and_check(f, "12500 FCFA", "15000 FCFA");
        assert_eq!(r.substituted, 0, "{f} : chiffres présents dans le sous-ensemble");
    }
}

#[test]
fn modifier_le_milieu_d_une_phrase() {
    for f in FILES {
        let old = if f.contains("chrome") { "Mouhamed Cisse la visite technique." } else { "confie à Mouhamed Cisse la visite technique." };
        let new = old.replace("la visite technique", "le contrôle technique complet");
        edit_and_check(f, old, &new);
    }
}

#[test]
fn modifier_le_titre_en_gras() {
    for f in FILES {
        edit_and_check(f, "Contrat de prestation – EVA Services", "Contrat de service – EVA Services");
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let line = line_with(&doc.text_lines(0).unwrap(), "Contrat de prestation – EVA Services").clone();
        doc.replace_line(0, line.index, &line.text, "Contrat de service – EVA Services").unwrap();
        let title = line_with(&doc.text_lines(0).unwrap(), "Contrat de service – EVA Services").clone();
        assert!(title.bold, "{f} : le titre reste en gras");
    }
}

#[test]
fn inserer_supprimer_et_vider() {
    for f in FILES {
        edit_and_check(f, "Signature : Mouhamed Cisse — ﬁnance et efficacité.", "Signature : Mouhamed Cisse — ﬁnance et efficacité. Merci !");
        edit_and_check(f, "Mouhamed Cisse", "Awa Sy");
        edit_and_check(f, "12500 FCFA", "12500");
        // Ligne vidée : elle disparaît de la page.
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let n = doc.text_lines(0).unwrap().len();
        let line = line_with(&doc.text_lines(0).unwrap(), "12500 FCFA").clone();
        doc.replace_line(0, line.index, &line.text, "").unwrap();
        assert_eq!(doc.text_lines(0).unwrap().len(), n - 1, "{f}");
    }
}

#[test]
fn modifications_successives_et_enregistrement() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        for (old, new) in [("Dakar", "Thiès"), ("Mouhamed Cisse", "Awa Ndiaye"), ("Thiès", "Fatick")] {
            let line = line_with(&doc.text_lines(0).unwrap(), old).clone();
            doc.replace_line(0, line.index, &line.text, new).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("modifie.pdf");
        doc.save_as(&out).unwrap();
        let again = PdfDocument::open(&out).unwrap();
        let lines = again.text_lines(0).unwrap();
        line_with(&lines, "Fatick");
        line_with(&lines, "Awa Ndiaye");
        assert_eq!(lines.iter().filter(|l| l.text == "Dakar").count(), 6, "{f}");
    }
}

#[test]
fn ligne_perimee_refusee() {
    let mut doc = PdfDocument::open(fixture(FILES[0])).unwrap();
    let line = line_with(&doc.text_lines(0).unwrap(), "Dakar").clone();
    assert!(doc.replace_line(0, line.index, "autre texte", "X").is_err());
    assert!(!doc.is_modified());
    // Texte identique : rien à faire.
    let r = doc.replace_line(0, line.index, &line.text, &line.text).unwrap();
    assert_eq!(r.replaced, 0);
    assert!(!doc.is_modified());
}

#[test]
fn annuler_et_retablir() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let original = texts(&doc);
        assert!(!doc.undo().unwrap() && doc.undo_label().is_none());
        let line = line_with(&doc.text_lines(0).unwrap(), "Dakar").clone();
        doc.replace_line(0, line.index, &line.text, "Thiès").unwrap();
        let line2 = line_with(&doc.text_lines(0).unwrap(), "12500 FCFA").clone();
        doc.replace_line(0, line2.index, &line2.text, "15000 FCFA").unwrap();
        let edited = texts(&doc);
        assert_eq!(doc.undo_label(), Some("Modifier le texte"));

        assert!(doc.undo().unwrap());
        assert!(doc.undo().unwrap());
        assert_eq!(texts(&doc), original, "{f}");
        assert!(!doc.is_modified(), "{f} : retour à l'état ouvert");
        assert_eq!(doc.bytes(), std::fs::read(fixture(f)).unwrap().as_slice());

        assert!(doc.redo().unwrap());
        assert!(doc.redo().unwrap());
        assert!(!doc.redo().unwrap());
        assert_eq!(texts(&doc), edited, "{f}");
        assert!(doc.is_modified());

        // Enregistrer puis annuler : le document redevient « modifié ».
        let dir = tempfile::tempdir().unwrap();
        doc.save_as(dir.path().join("a.pdf")).unwrap();
        assert!(!doc.is_modified());
        doc.undo().unwrap();
        assert!(doc.is_modified());
        doc.redo().unwrap();
        assert!(!doc.is_modified());

        // Une nouvelle modification efface « Rétablir ».
        doc.undo().unwrap();
        let line = line_with(&doc.text_lines(0).unwrap(), "Mouhamed Cisse").clone();
        doc.replace_line(0, line.index, &line.text, "Awa Sy").unwrap();
        assert!(doc.redo_label().is_none());
    }
}
