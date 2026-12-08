//! Outils partagés des tests de polices.
#![allow(dead_code)]

use std::path::Path;

use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

pub fn post_script_name(data: &[u8]) -> String {
    let face = ttf_parser::Face::parse(data, 0).unwrap();
    face.names()
        .into_iter()
        .filter(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
        .find_map(|n| n.to_string())
        .unwrap()
}

/// PDF « façon Word » : police TrueType simple, encodage WinAnsi, marquée sous-ensemble
/// (`ABCDEF+…`) : seules les lettres déjà écrites sont réputées disponibles.
pub fn pdf_with_font(font_path: &Path, lines: &[&str]) -> Vec<u8> {
    pdf_with_font_named(font_path, lines, None)
}

/// Idem, avec un nom de police imposé (`None` : nom PostScript réel).
pub fn pdf_with_font_named(font_path: &Path, lines: &[&str], name: Option<&str>) -> Vec<u8> {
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
pub fn embedded_fonts(pdf: &[u8]) -> Vec<(String, bool, &'static str)> {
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

