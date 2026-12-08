//! Remplacement avec la police d'origine installée sur l'ordinateur.
//!
//! Les tests ne dépendent pas des polices de la machine : on copie quelques polices libres
//! trouvées au moment du test dans un dossier temporaire désigné par `DAWAL_FONT_DIR`, et
//! `DAWAL_SYSTEM_FONTS=0` masque les polices du système. Sans police disponible, le test
//! est ignoré avec un message.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dawal_core::{PdfDocument, SearchOptions};
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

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
        }
        Some((tmp, copied))
    })
}

fn copied_font(name: &str) -> Option<PathBuf> {
    font_dir().as_ref()?.1.iter().find(|p| p.file_name().is_some_and(|n| n == name)).cloned()
}

fn post_script_name(data: &[u8]) -> String {
    let face = ttf_parser::Face::parse(data, 0).unwrap();
    face.names()
        .into_iter()
        .filter(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
        .find_map(|n| n.to_string())
        .unwrap()
}

/// PDF « façon Word » : police TrueType simple, encodage WinAnsi, marquée sous-ensemble
/// (`ABCDEF+…`) : seules les lettres déjà écrites sont réputées disponibles.
fn pdf_with_font(font_path: &Path, lines: &[&str]) -> Vec<u8> {
    pdf_with_font_named(font_path, lines, None)
}

/// Idem, avec un nom de police imposé (`None` : nom PostScript réel).
fn pdf_with_font_named(font_path: &Path, lines: &[&str], name: Option<&str>) -> Vec<u8> {
    let data = std::fs::read(font_path).unwrap();
    let face = ttf_parser::Face::parse(&data, 0).unwrap();
    let upem = face.units_per_em() as f64;
    let ps = name.map_or_else(|| post_script_name(&data), str::to_string);
    let cff = face.tables().cff.is_some();
    let scale = |v: i16| Object::Integer((v as f64 * 1000.0 / upem).round() as i64);

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let mut file_dict = dictionary! {};
    if cff {
        file_dict.set("Subtype", "OpenType");
    } else {
        file_dict.set("Length1", data.len() as i64);
    }
    let file = doc.add_object(Stream::new(file_dict, data.clone()));
    let bbox = face.global_bounding_box();
    let mut descriptor = dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => Object::Name(format!("ABCDEF+{ps}").into_bytes()),
        "Flags" => 32,
        "FontBBox" => vec![scale(bbox.x_min), scale(bbox.y_min), scale(bbox.x_max), scale(bbox.y_max)],
        "ItalicAngle" => 0,
        "Ascent" => scale(face.ascender()),
        "Descent" => scale(face.descender()),
        "CapHeight" => scale(face.capital_height().unwrap_or(700)),
        "StemV" => 80,
    };
    descriptor.set(if cff { "FontFile3" } else { "FontFile2" }, file);
    let descriptor = doc.add_object(descriptor);
    let used: std::collections::HashSet<char> = lines.iter().flat_map(|l| l.chars()).collect();
    let widths: Vec<Object> = (32u8..=126)
        .map(|b| {
            let c = b as char;
            let w = if used.contains(&c) {
                face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).unwrap_or(0) as f64 * 1000.0 / upem
            } else {
                0.0
            };
            Object::Integer(w.round() as i64)
        })
        .collect();
    let font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => Object::Name(format!("ABCDEF+{ps}").into_bytes()),
        "Encoding" => "WinAnsiEncoding",
        "FirstChar" => 32,
        "LastChar" => 126,
        "Widths" => widths,
        "FontDescriptor" => descriptor,
    });
    let mut ops = vec![Operation::new("BT", vec![]), Operation::new("Tf", vec!["F1".into(), 14.into()])];
    ops.push(Operation::new("TL", vec![22.into()]));
    ops.push(Operation::new("Td", vec![60.into(), 760.into()]));
    for line in lines {
        ops.push(Operation::new("Tj", vec![Object::string_literal(*line)]));
        ops.push(Operation::new("T*", vec![]));
    }
    ops.push(Operation::new("ET", vec![]));
    let content = doc.add_object(Stream::new(dictionary! {}, Content { operations: ops }.encode().unwrap()));
    let page = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => content,
        "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}}});
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()]}),
    );
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

/// Polices Type0 ajoutées par Dawal : (BaseFont, programme intégré, sous-type du programme).
fn embedded_fonts(pdf: &[u8]) -> Vec<(String, bool, &'static str)> {
    let doc = Document::load_mem(pdf).unwrap();
    let mut out = Vec::new();
    for obj in doc.objects.values() {
        let Ok(d) = obj.as_dict() else { continue };
        if d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Type0") {
            continue;
        }
        let base = String::from_utf8_lossy(d.get(b"BaseFont").and_then(Object::as_name).unwrap()).into_owned();
        let cid = d.get_deref(b"DescendantFonts", &doc).and_then(Object::as_array).unwrap()[0].as_reference().unwrap();
        let cid = doc.get_dictionary(cid).unwrap();
        let desc = cid.get_deref(b"FontDescriptor", &doc).and_then(Object::as_dict).unwrap();
        let (has, kind) = if desc.has(b"FontFile2") {
            (true, "FontFile2")
        } else if desc.has(b"FontFile3") {
            (true, "FontFile3")
        } else {
            (false, "")
        };
        assert!(d.has(b"ToUnicode"), "ToUnicode manquant");
        out.push((base, has, kind));
    }
    out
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
