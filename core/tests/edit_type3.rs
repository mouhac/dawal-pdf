//! Tests de non-régression pour l'outil « Modifier un PDF » :
//! - polices Type3 (Chromium/Skia pour les polices variables) avec /FontMatrix ≠ 1/1000
//!   et largeurs entières (/Widths) + positionnement glyphe par glyphe (Td + Tj) ;
//! - fonds arrondis pleins (pilules de code m/l/c + f) qui ne doivent pas être pris pour
//!   des filets de tableau ;
//! - PDF balisés avec éléments inline (/Link, /Span) dans un même /P ;
//! - conservation du trait d'union dans les URL coupées en fin de ligne.

use dawal_core::*;
use lopdf::{Dictionary, Document, Object, Stream, dictionary};

/// Construit un PDF Type3 minimal reproduisant la sortie Chromium/Skia :
/// - `/FontMatrix [1/2048 0 0 -1/2048 0 0]`
/// - `/Widths` entièrement en entiers
/// - `/FontDescriptor` avec `/FontName`, `/FontWeight 700` (sans `/BaseFont`)
/// - chaque glyphe placé par `dx 0 Td <code_hex> Tj`
/// - une ligne contenant un fond arrondi plein (`m`/`l`/`c` + `f`) derrière un mot
/// - un paragraphe contenant une URL coupée sur un tiret
fn make_type3_chromium_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    // Caractères ASCII 32..=122 utilisés dans le test, avec largeurs réalistes en unités 1/2048.
    let first_char = 32i64;
    let last_char = 122i64;
    let mut widths: Vec<Object> = Vec::new();
    let mut char_procs = Dictionary::new();
    let mut diffs: Vec<Object> = vec![Object::Integer(first_char)];
    let mut tounicode = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin begincmap\n\
         /CMapName /TestType3 def /CMapType 2 def\n\
         1 begincodespacerange <20> <7A> endcodespacerange\n\
         91 beginbfchar\n",
    );

    let width_of = |b: u8| -> i64 {
        match b {
            b' ' => 532,
            b'i' | b'l' | b'I' | b'.' | b':' | b'/' => 625,
            b'f' | b't' | b'r' | b'-' => 820,
            b'm' | b'w' | b'M' | b'W' => 1850,
            _ => 1210,
        }
    };

    for code in first_char..=last_char {
        let b = code as u8;
        let w = width_of(b);
        widths.push(Object::Integer(w));
        let gname = format!("g{code:02X}");
        diffs.push(Object::Name(gname.as_bytes().to_vec()));
        // Glyphe Type3 minimal (simple rectangle d0/d1).
        let proc_stream = Stream::new(Dictionary::new(), format!("{w} 0 d0 0 0 100 100 re f").into_bytes());
        let proc_id = doc.add_object(proc_stream);
        char_procs.set(gname, Object::Reference(proc_id));
        tounicode.push_str(&format!("<{b:02X}> <{b:04X}>\n"));
    }
    tounicode.push_str("endbfchar\nendcmap CMapName currentdict /CMap defineresource pop end end\n");
    let tounicode_id = doc.add_object(Stream::new(Dictionary::new(), tounicode.into_bytes()));

    let desc_bold_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontFamily" => Object::string_literal("Open Sans"),
        "FontName" => Object::Name(b"AAAAAA+OpenSans-Regular".to_vec()),
        "FontWeight" => 700,
        "ItalicAngle" => 0,
        "Flags" => 4,
    });
    let font_bold_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type3",
        "FontMatrix" => vec![0.00048828125.into(), 0.into(), 0.into(), (-0.00048828125).into(), 0.into(), 0.into()],
        "FirstChar" => first_char,
        "LastChar" => last_char,
        "FontBBox" => vec![(-100).into(), 500.into(), 2000.into(), (-1900).into()],
        "ToUnicode" => tounicode_id,
        "FontDescriptor" => desc_bold_id,
        "Widths" => widths.clone(),
        "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => diffs.clone() },
        "CharProcs" => char_procs.clone(),
    });

    let desc_reg_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontFamily" => Object::string_literal("Open Sans"),
        "FontName" => Object::Name(b"BAAAAA+OpenSans-Regular".to_vec()),
        "FontWeight" => 400,
        "ItalicAngle" => 0,
        "Flags" => 4,
    });
    let font_reg_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type3",
        "FontMatrix" => vec![0.00048828125.into(), 0.into(), 0.into(), (-0.00048828125).into(), 0.into(), 0.into()],
        "FirstChar" => first_char,
        "LastChar" => last_char,
        "FontBBox" => vec![(-100).into(), 500.into(), 2000.into(), (-1900).into()],
        "ToUnicode" => tounicode_id,
        "FontDescriptor" => desc_reg_id,
        "Widths" => widths,
        "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => diffs },
        "CharProcs" => char_procs,
    });

    // Helper : émet une chaîne glyphe par glyphe comme Chromium/Skia (dx 0 Td <xx> Tj).
    let emit_line = |out: &mut String, font: &str, size: f64, x: f64, y: f64, text: &str| {
        out.push_str(&format!("BT /{font} {size:.4} Tf 1 0 0 -1 {x:.3} {y:.3} Tm\n"));
        for (i, b) in text.bytes().enumerate() {
            if i > 0 {
                let prev = text.as_bytes()[i - 1];
                let dx = width_of(prev) as f64 / 2048.0 * size;
                out.push_str(&format!("{dx:.4} 0 Td "));
            }
            out.push_str(&format!("<{b:02X}> Tj\n"));
        }
        out.push_str("ET\n");
    };

    // Coordonnées Y-down comme Chromium (0.75 scale).
    let mut stream = String::from("0.75 0 0 -0.75 0 842 cm\n");
    // 1. Titre gras Type3
    emit_line(&mut stream, "F4", 32.0, 72.0, 100.0, "Le langage de programmation Rust");

    // 2. Pilule arrondie pleine (m/l/c + f) autour d'un mot sur la ligne suivante :
    //    ne doit PAS créer de filet vertical VRule coupant la ligne !
    stream.push_str(
        "0.95 0.92 0.90 rg\n\
         210 155 m 310 155 l 314 155 314 159 314 163 c 314 175 l 314 179 310 179 306 179 c \
         210 179 l 206 179 206 175 206 171 c 206 159 l 206 155 210 155 210 155 c f\n\
         0 0 0 rg\n",
    );
    emit_line(&mut stream, "F6", 14.0, 72.0, 172.0, "Avec edition 2024 dans Cargo.toml de tous");
    emit_line(&mut stream, "F6", 14.0, 72.0, 192.0, "les projets voir https://rust-");
    emit_line(&mut stream, "F6", 14.0, 72.0, 212.0, "book.cs.brown.edu pour plus.");

    let content_id = doc.add_object(Stream::new(Dictionary::new(), stream.into_bytes()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! {
            "Font" => dictionary! { "F4" => font_bold_id, "F6" => font_reg_id }
        },
        "Contents" => content_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn type3_fontmatrix_et_pilule_arrondie_ne_decoupent_pas_les_mots() {
    let bytes = make_type3_chromium_pdf();
    let mut doc = PdfDocument::from_bytes(bytes).unwrap();

    let lines = doc.text_lines(0).unwrap();
    assert_eq!(lines.len(), 4, "4 lignes complètes attendues, pas de mots découpés : {lines:#?}");
    assert_eq!(lines[0].text, "Le langage de programmation Rust");
    assert!(lines[0].bold, "FontWeight 700 du FontDescriptor doit être détecté comme gras");
    assert_eq!(lines[0].font_name, "OpenSans-Regular");
    assert_eq!(lines[1].text, "Avec edition 2024 dans Cargo.toml de tous");

    let blocks = doc.text_blocks(0).unwrap();
    assert_eq!(blocks.len(), 2, "titre + paragraphe de 3 lignes : {blocks:#?}");
    assert_eq!(blocks[0].text, "Le langage de programmation Rust");
    assert!(blocks[0].bold);
    assert_eq!(blocks[1].line_count, 3);
    assert!(
        blocks[1].text.contains("https://rust-book.cs.brown.edu"),
        "le tiret dans une URL coupée en fin de ligne doit être préservé : {:?}",
        blocks[1].text
    );

    // Modification en place du titre Type3 et vérification de la relecture + rendu.
    let title = blocks[0].clone();
    let report = doc.replace_block(0, title.index, &title.text, "Le langage Rust (Edition 2026)").unwrap();
    assert_eq!(report.replaced, 1);
    let after = doc.text_blocks(0).unwrap();
    assert_eq!(after[0].text, "Le langage Rust (Edition 2026)");
    doc.render_page(0, 1.0).unwrap();
}

/// PDF minimal avec espaces en début de page / début de ligne / début de cellule, et
/// bordures de tableau tracées en un seul chemin composé (`re ... re f`).
#[test]
fn espaces_en_tete_et_tableau_a_bordures_composees() {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });

    // 1. Bordures de tableau en un seul chemin composé rempli (`f`) : 2 lignes horizontales
    //    et 1 filet vertical au milieu (x = 200) -> ne doivent PAS être ignorés !
    // 2. Texte commençant par un espace en tout début de page, en début de 2e ligne, et en
    //    début de 2e cellule après le filet vertical.
    let stream = "\
        0 0 0 rg\n\
        50 720 300 0.8 re\n\
        50 695 300 0.8 re\n\
        200 695 0.8 25 re\n\
        f\n\
        BT /F1 12 Tf 60 704 Td ( ) Tj (Cellule A) Tj ET\n\
        BT /F1 12 Tf 206 704 Td ( ) Tj (Cellule B) Tj ET\n\
        BT /F1 12 Tf 60 670 Td ( ) Tj (Ligne suivante) Tj ET\n";

    let content_id = doc.add_object(Stream::new(Dictionary::new(), stream.as_bytes().to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
        "Contents" => content_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();

    let pdf = PdfDocument::from_bytes(bytes).unwrap();
    let lines = pdf.text_lines(0).unwrap();
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, vec!["Cellule A", "Cellule B", "Ligne suivante"]);
}
