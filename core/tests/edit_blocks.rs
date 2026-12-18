//! Outil « Modifier le texte », étape 2 : paragraphes avec retour à la ligne automatique.

use dawal_core::*;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

const FILES: [&str; 2] = ["contrat-libreoffice.pdf", "contrat-chrome.pdf"];
const PARA: &str = "Entre la société EVA Services, représentée par Mouhamed Cisse, et le client. L'école de Thiès confie à Mouhamed Cisse la visite technique.";
const LONG: &str = "Entre la société EVA Services, représentée par son directeur Mouhamed Cisse, et le client, l'école de Thiès, il est convenu ce qui suit : l'école confie à EVA Services la visite technique complète de ses quatre véhicules avant la fin du mois de décembre.";

fn block<'a>(blocks: &'a [TextBlock], start: &str) -> &'a TextBlock {
    blocks.iter().find(|b| b.text.starts_with(start)).unwrap_or_else(|| panic!("paragraphe « {start} » introuvable"))
}

fn texts(doc: &PdfDocument) -> Vec<String> {
    doc.text_blocks(0).unwrap().into_iter().map(|b| b.text).collect()
}

#[test]
fn paragraphes_detectes() {
    for f in FILES {
        let doc = PdfDocument::open(fixture(f)).unwrap();
        let blocks = doc.text_blocks(0).unwrap();
        let p = block(&blocks, "Entre la");
        assert_eq!(p.text, PARA, "{f}");
        assert_eq!(p.line_count, 2, "{f}");
        assert!(p.leading > 12.0 && p.leading < 15.0, "{f}");
        // Les cellules du tableau restent des blocs séparés (pas de colonne fusionnée).
        assert_eq!(blocks.iter().filter(|b| b.text == "Mouhamed Cisse").count(), 7, "{f}");
        assert_eq!(block(&blocks, "Contrat").line_count, 1);
    }
}

#[test]
fn allonger_un_paragraphe_ajoute_des_lignes() {
    for f in FILES {
        let original = std::fs::read(fixture(f)).unwrap();
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let before = texts(&doc);
        let p = block(&doc.text_blocks(0).unwrap(), "Entre la").clone();
        let r = doc.replace_block(0, p.index, &p.text, LONG).unwrap();
        assert_eq!(r.replaced, 1);
        assert!(doc.bytes().starts_with(&original));
        let blocks = doc.text_blocks(0).unwrap();
        let q = block(&blocks, "Entre la");
        assert_eq!(q.text, LONG, "{f}");
        assert_eq!(q.line_count, 3, "{f}");
        assert!((q.rect.x - p.rect.x).abs() < 1.0 && (q.rect.y - p.rect.y).abs() < 1.0, "{f}");
        assert!(q.rect.width <= p.rect.width + 2.0, "{f} : le texte reste dans la largeur");
        // Les autres paragraphes sont intacts.
        let after = texts(&doc);
        assert_eq!(after.len(), before.len(), "{f}");
        for (a, b) in before.iter().zip(&after) {
            if !a.starts_with("Entre la") {
                assert_eq!(a, b, "{f}");
            }
        }
        // Contrôle par hayro.
        assert_eq!(doc.search("quatre véhicules avant la fin", &SearchOptions::default(), 5).unwrap().len(), 1, "{f}");
        doc.render_page(0, 1.0).unwrap();
        // Une seule étape d'annulation.
        doc.undo().unwrap();
        assert_eq!(texts(&doc), before);
        doc.redo().unwrap();

        // Le paragraphe allongé se modifie à nouveau (la ligne ajoutée lui appartient).
        let q = block(&doc.text_blocks(0).unwrap(), "Entre la").clone();
        let shorter = "Entre la société EVA Services et l'école de Thiès.";
        doc.replace_block(0, q.index, &q.text, shorter).unwrap();
        let blocks = doc.text_blocks(0).unwrap();
        let s = block(&blocks, "Entre la");
        assert_eq!(s.text, shorter, "{f}");
        assert_eq!(s.line_count, 1, "{f}");
        assert_eq!(blocks.len(), before.len(), "{f}");
    }
}

#[test]
fn raccourcir_et_enregistrer() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let p = block(&doc.text_blocks(0).unwrap(), "Mouhamed Cisse s'engage").clone();
        doc.replace_block(0, p.index, &p.text, "Mouhamed Cisse s'engage à livrer le rapport.").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("p.pdf");
        doc.save_as(&out).unwrap();
        let again = PdfDocument::open(&out).unwrap();
        let q = block(&again.text_blocks(0).unwrap(), "Mouhamed Cisse s'engage").clone();
        assert_eq!(q.text, "Mouhamed Cisse s'engage à livrer le rapport.", "{f}");
        assert_eq!(q.line_count, 1, "{f}");
    }
}

#[test]
fn retour_a_la_ligne_explicite() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let p = block(&doc.text_blocks(0).unwrap(), "Contrat").clone();
        doc.replace_block(0, p.index, &p.text, "Contrat de prestation\nEVA Services").unwrap();
        let blocks = doc.text_blocks(0).unwrap();
        let q = block(&blocks, "Contrat");
        assert_eq!(q.line_count, 2, "{f}");
        assert_eq!(q.text, "Contrat de prestation\nEVA Services", "{f}");
        assert!(q.bold);
    }
}

#[test]
fn redimensionner_delimiteur_de_texte() {
    for f in FILES {
        let mut doc = PdfDocument::open(fixture(f)).unwrap();
        let p = block(&doc.text_blocks(0).unwrap(), "Entre la").clone();
        let orig_w = p.rect.width;
        assert_eq!(p.line_count, 2, "{f}");

        // Rétrécir le délimiteur sans changer le texte doit recalculer les retours à la ligne.
        let r = doc
            .replace_block_in_box(0, p.index, &p.text, &p.text, Some(orig_w * 0.52), 0.0)
            .unwrap();
        assert_eq!(r.replaced, 1, "{f}");
        let narrow = block(&doc.text_blocks(0).unwrap(), "Entre la").clone();
        assert!(narrow.line_count >= 3, "{f}: attendu >= 3 lignes après rétrécissement, eu {}", narrow.line_count);
        assert!(narrow.rect.width <= orig_w * 0.62, "{f}: largeur attendue réduite, eu {}", narrow.rect.width);

        // Annuler revient en 1 seule étape à l'état d'origine.
        assert!(doc.undo().unwrap());
        let restored = block(&doc.text_blocks(0).unwrap(), "Entre la").clone();
        assert_eq!(restored.line_count, 2, "{f}");

        // Déplacer la poignée gauche (dx_pt = -20) tout en élargissant d'un bloc d'une ligne.
        let title = block(&doc.text_blocks(0).unwrap(), "Contrat").clone();
        let orig_x = title.rect.x;
        let r2 = doc
            .replace_block_in_box(0, title.index, &title.text, "Contrat élargi à gauche", Some(320.0), -20.0)
            .unwrap();
        assert_eq!(r2.replaced, 1, "{f}");
        let shifted = block(&doc.text_blocks(0).unwrap(), "Contrat élargi").clone();
        assert!((shifted.rect.x - (orig_x - 20.0)).abs() < 2.0, "{f}: x={} attendu {}", shifted.rect.x, orig_x - 20.0);
        assert_eq!(shifted.line_count, 1, "{f}");
    }
}
