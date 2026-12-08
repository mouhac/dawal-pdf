//! Remplacement avec la police d'origine installée sur l'ordinateur.
//!
//! Les tests ne dépendent pas des polices de la machine : on copie quelques polices libres
//! trouvées au moment du test dans un dossier temporaire désigné par `DAWAL_FONT_DIR`, et
//! `DAWAL_SYSTEM_FONTS=0` masque les polices du système. Sans police disponible, le test
//! est ignoré avec un message.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dawal_core::{PdfDocument, SearchOptions};
mod common;
use common::{embedded_fonts, pdf_with_font, pdf_with_font_named, post_script_name};

const FONT_DIRS: &[&str] = &[
    "/usr/share/fonts",
    "/usr/local/share/fonts",
    "/Library/Fonts",
    "/System/Library/Fonts",
    "C:\\Windows\\Fonts",
];

/// Fichiers de polices libres recherchés (le premier trouvé de chaque groupe est copié).
const CANDIDATES: &[&str] = &[
    "LiberationSans-Regular.ttf",
    "Carlito-Regular.ttf",
    "Caladea-Regular.ttf",
    "DejaVuSans.ttf",
    "LiberationSerif-Regular.ttf",
    "Inter-Regular.otf",
];

fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Some(p);
        }
    }
    if depth == 0 {
        return None;
    }
    subdirs.into_iter().find_map(|d| find_file(&d, name, depth - 1))
}

/// Dossier temporaire de polices, créé une fois pour tout le processus de test
/// (la base de polices de Dawal est elle-même chargée une seule fois).
fn font_dir() -> &'static Option<(tempfile::TempDir, Vec<PathBuf>)> {
    static DIR: OnceLock<Option<(tempfile::TempDir, Vec<PathBuf>)>> = OnceLock::new();
    DIR.get_or_init(|| {
        let tmp = tempfile::tempdir().ok()?;
        let mut copied = Vec::new();
        for name in CANDIDATES {
            if let Some(src) = FONT_DIRS.iter().find_map(|d| find_file(Path::new(d), name, 4)) {
                let dst = tmp.path().join(name);
                if std::fs::copy(&src, &dst).is_ok() {
                    copied.push(dst);
                }
            }
        }
        // SAFETY : variables posées avant tout chargement de la base de polices, une seule
        // fois, et lues uniquement par Dawal.
        unsafe {
            std::env::set_var("DAWAL_FONT_DIR", tmp.path());
            std::env::set_var("DAWAL_SYSTEM_FONTS", "0");
            // Polices intégrées testées à part (tests/bundled_fonts.rs).
            std::env::set_var("DAWAL_BUNDLED_FONTS", "0");
        }
        Some((tmp, copied))
    })
}

fn copied_font(name: &str) -> Option<PathBuf> {
    font_dir().as_ref()?.1.iter().find(|p| p.file_name().is_some_and(|n| n == name)).cloned()
}

const LINES: &[&str] = &[
    "Contrat entre Mouhamed Cisse et le client.",
    "Mouhamed Cisse s'engage a livrer le rapport.",
    "Le present contrat est signe a Dakar par Mouhamed Cisse.",
];

fn check_generated(file: &str, expect_program: &str) {
    let Some(path) = copied_font(file) else {
        eprintln!("test ignoré : police {file} introuvable sur cette machine");
        return;
    };
    let data = std::fs::read(&path).unwrap();
    let ps = post_script_name(&data);
    let pdf = pdf_with_font(&path, LINES);
    let mut doc = PdfDocument::from_bytes(pdf).unwrap();
    // « A », « w », « N », « y », « W », « f » sont absents du sous-ensemble.
    let report = doc.replace("Mouhamed Cisse", "Awa Ndiaye Wolof", &SearchOptions::default(), None).unwrap();
    assert_eq!(report.replaced, 3, "{file}");
    assert_eq!(report.system_font, 3, "{file}");
    assert_eq!(report.substituted, 0, "{file}");
    assert_eq!(doc.search("Awa Ndiaye Wolof", &SearchOptions::default(), 10).unwrap().len(), 3, "{file}");
    assert_eq!(doc.search("Wolof s'engage a livrer", &SearchOptions::default(), 10).unwrap().len(), 1, "{file}");
    assert_eq!(doc.search("mouhamed", &SearchOptions::default(), 10).unwrap().len(), 0, "{file}");
    doc.render_page(0, 1.0).unwrap();

    let fonts = embedded_fonts(doc.bytes());
    assert_eq!(fonts.len(), 1, "{file} : {fonts:?}");
    let (base, has_program, kind) = &fonts[0];
    assert!(base.ends_with(&format!("+{ps}")), "{base}");
    assert!(has_program);
    assert_eq!(*kind, expect_program);

    // Démonstration visuelle facultative.
    if let Some(dir) = std::env::var_os("DAWAL_DEMO_DIR") {
        let stem = file.split('.').next().unwrap();
        std::fs::write(Path::new(&dir).join(format!("{stem}-avant.pdf")), pdf_with_font(&path, LINES)).unwrap();
        std::fs::write(Path::new(&dir).join(format!("{stem}-apres.pdf")), doc.bytes()).unwrap();
    }

    // Un second remplacement sur le fichier déjà modifié réutilise la police intégrée
    // (sous-ensemble Type0 avec ToUnicode) ou en ajoute une sous un nouveau nom.
    let report = doc.replace("Ndiaye", "Wade Fall", &SearchOptions::default(), None).unwrap();
    assert_eq!(report.replaced, 3, "{file}");
    assert_eq!(report.substituted, 0, "{file}");
    assert_eq!(doc.search("Awa Wade Fall Wolof", &SearchOptions::default(), 10).unwrap().len(), 3, "{file}");
    doc.render_page(0, 1.0).unwrap();
}

#[test]
fn police_truetype_installee() {
    for file in ["Carlito-Regular.ttf", "Caladea-Regular.ttf", "DejaVuSans.ttf", "LiberationSerif-Regular.ttf"] {
        check_generated(file, "FontFile2");
    }
}

#[test]
fn police_cff_installee() {
    check_generated("Inter-Regular.otf", "FontFile3");
}

#[test]
fn contrat_libreoffice_garde_liberation_sans() {
    let Some(_) = copied_font("LiberationSans-Regular.ttf") else {
        eprintln!("test ignoré : LiberationSans-Regular.ttf introuvable sur cette machine");
        return;
    };
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contrat-libreoffice.pdf");
    let mut doc = PdfDocument::open(&path).unwrap();
    let report = doc.replace("Mouhamed Cisse", "Awa Ndiaye Wolof", &SearchOptions::default(), None).unwrap();
    assert_eq!(report.replaced, 13);
    assert!(report.system_font > 0, "{report:?}");
    assert_eq!(report.substituted, 0);
    assert_eq!(doc.search("Awa Ndiaye Wolof", &SearchOptions::default(), 100).unwrap().len(), 13);
    assert_eq!(doc.search("mouhamed", &SearchOptions::default(), 100).unwrap().len(), 0);
    doc.render_page(0, 1.0).unwrap();
    let fonts = embedded_fonts(doc.bytes());
    assert!(!fonts.is_empty());
    for (base, has_program, kind) in fonts {
        assert!(base.contains("LiberationSans"), "{base}");
        assert!(has_program);
        assert_eq!(kind, "FontFile2");
    }
}

#[test]
fn sans_police_installee_on_garde_la_substitution() {
    // Police au nom inconnu : repli sur la police standard.
    let Some(path) = copied_font("DejaVuSans.ttf").or_else(|| copied_font("LiberationSans-Regular.ttf")) else {
        eprintln!("test ignoré : aucune police libre trouvée");
        return;
    };
    let bytes = pdf_with_font_named(&path, LINES, Some("PoliceInconnue"));
    let mut doc = PdfDocument::from_bytes(bytes).unwrap();
    let report = doc.replace("Mouhamed Cisse", "Awa Ndiaye", &SearchOptions::default(), None).unwrap();
    assert_eq!(report.replaced, 3);
    assert_eq!(report.system_font, 0);
    assert_eq!(report.substituted, 3);
    assert_eq!(doc.search("Awa Ndiaye", &SearchOptions::default(), 10).unwrap().len(), 3);
}
