//! Polices compatibles livrées avec Dawal : quand la police d'origine n'est pas installée,
//! le texte de remplacement est écrit avec une police libre aux mêmes largeurs (Carlito
//! pour Calibri…) plutôt qu'avec Helvetica.
//!
//! `DAWAL_SYSTEM_FONTS=0` masque les polices de la machine : seules les polices intégrées
//! au cœur sont disponibles.
#![cfg(feature = "bundled-fonts")]

use std::path::PathBuf;
use std::sync::Once;

use dawal_core::{PdfDocument, SearchOptions};

mod common;
use common::{embedded_fonts, pdf_with_font_named};

fn setup() {
    static ONCE: Once = Once::new();
    // SAFETY : posée avant tout chargement de la base de polices, une seule fois.
    ONCE.call_once(|| unsafe { std::env::set_var("DAWAL_SYSTEM_FONTS", "0") });
}

fn font(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts").join(file)
}

const LINES: &[&str] = &[
    "Contrat entre Mouhamed Cisse et le client.",
    "Mouhamed Cisse s'engage a livrer le rapport.",
    "Le present contrat est signe a Dakar par Mouhamed Cisse.",
];

/// Remplace dans un PDF dont la police (sous-ensemble) s'appelle `name`, et renvoie le
/// nom de la police ajoutée par Dawal.
fn replace_with(program: &str, name: &str) -> String {
    setup();
    let pdf = pdf_with_font_named(&font(program), LINES, Some(name));
    let mut doc = PdfDocument::from_bytes(pdf).unwrap();
    // « A », « w », « N », « y », « W », « f », « é » sont absents du sous-ensemble.
    let report = doc.replace("Mouhamed Cisse", "Awa Ndiaye Wolof Sénégal", &SearchOptions::default(), None).unwrap();
    assert_eq!(report.replaced, 3, "{name}: {report:?}");
    assert_eq!(report.compatible_font, 3, "{name}: {report:?}");
    assert_eq!(report.system_font, 0, "{name}: {report:?}");
    assert_eq!(report.substituted, 0, "{name}: {report:?}");
    assert_eq!(doc.search("Awa Ndiaye Wolof Sénégal", &SearchOptions::default(), 10).unwrap().len(), 3);
    doc.render_page(0, 1.0).unwrap();
    let fonts = embedded_fonts(doc.bytes());
    assert_eq!(fonts.len(), 1, "{fonts:?}");
    assert!(fonts[0].1, "programme de police manquant");
    fonts[0].0.clone()
}

#[test]
fn calibri_devient_carlito() {
    let base = replace_with("Carlito-Regular.ttf", "Calibri");
    assert!(base.ends_with("+Carlito-Regular"), "{base}");
}

#[test]
fn calibri_gras_devient_carlito_gras() {
    let base = replace_with("Carlito-Bold.ttf", "Calibri-Bold");
    assert!(base.ends_with("+Carlito-Bold"), "{base}");
}

#[test]
fn cambria_devient_caladea() {
    let base = replace_with("Caladea-Regular.ttf", "Cambria");
    assert!(base.ends_with("+Caladea-Regular"), "{base}");
}

#[test]
fn arial_devient_arimo() {
    let base = replace_with("Arimo-Regular.ttf", "ArialMT");
    assert!(base.ends_with("+Arimo"), "{base}");
}

#[test]
fn times_italique_devient_tinos_italique() {
    let base = replace_with("Tinos-Italic.ttf", "TimesNewRomanPS-ItalicMT");
    assert!(base.ends_with("+Tinos-Italic"), "{base}");
}

#[test]
fn arial_narrow_devient_heros_condense() {
    let base = replace_with("texgyreheroscn-regular.otf", "ArialNarrow");
    assert!(base.ends_with("+TeXGyreHerosCondensed-Regular"), "{base}");
}

#[test]
fn police_inconnue_a_empattement_devient_tinos() {
    let base = replace_with("Tinos-Regular.ttf", "AGaramondPro-Regular");
    assert!(base.ends_with("+Tinos"), "{base}");
}

#[test]
fn police_inconnue_sans_empattement_devient_arimo() {
    let base = replace_with("Arimo-Regular.ttf", "PoliceInconnue");
    assert!(base.ends_with("+Arimo"), "{base}");
}
