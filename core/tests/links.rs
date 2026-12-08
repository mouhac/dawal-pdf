//! Liens cliquables et signets.

use dawal_core::*;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, StringFormat, dictionary};

/// Deux pages A4 (595×842) : la page 1 porte trois annotations /Link et une adresse
/// écrite en clair ; le document a un sommaire à deux niveaux.
fn sample_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
    let resources = doc.add_object(dictionary! {"Font" => dictionary! {"F1" => font}});
    let text_page = |lines: &[&str]| {
        let mut ops = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 14.into()]),
            Operation::new("TL", vec![20.into()]),
            Operation::new("Td", vec![72.into(), 760.into()]),
        ];
        for l in lines {
            ops.push(Operation::new("Tj", vec![Object::string_literal(*l)]));
            ops.push(Operation::new("T*", vec![]));
        }
        ops.push(Operation::new("ET", vec![]));
        Content { operations: ops }.encode().unwrap()
    };
    let c1 = doc.add_object(Stream::new(
        dictionary! {},
        text_page(&["Bienvenue", "Site : www.exemple.sn, ecrire a contact@exemple.sn.", "Voir page 2"]),
    ));
    let c2 = doc.add_object(Stream::new(dictionary! {}, text_page(&["Page deux"])));
    let p1 = doc.new_object_id();
    let p2 = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => c2});

    let uri = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![72.into(), 750.into(), 200.into(), 775.into()],
        "A" => dictionary! {"S" => "URI", "URI" => Object::String(b"https://dawal.example/docs".to_vec(), StringFormat::Literal)},
    });
    let goto = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![72.into(), 710.into(), 200.into(), 730.into()],
        "Dest" => vec![p2.into(), "XYZ".into(), 0.into(), 700.into(), Object::Null],
    });
    let named = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![300.into(), 100.into(), 400.into(), 140.into()],
        "A" => dictionary! {"S" => "GoTo", "D" => Object::string_literal("chapitre2")},
    });
    // Action dangereuse : doit être ignorée.
    let launch = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![300.into(), 200.into(), 400.into(), 240.into()],
        "A" => dictionary! {"S" => "Launch", "F" => Object::string_literal("calc.exe")},
    });
    doc.objects.insert(
        p1,
        Object::Dictionary(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => c1,
            "Annots" => vec![uri.into(), goto.into(), named.into(), launch.into()],
        }),
    );
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![p1.into(), p2.into()], "Count" => 2,
            "Resources" => resources, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        }),
    );

    // Sommaire : « Introduction » (→ p1) avec un enfant « Détails » (→ p2 /FitH 400), puis « Annexe » (→ chapitre2).
    let outlines = doc.new_object_id();
    let intro = doc.new_object_id();
    let details = doc.new_object_id();
    let annexe = doc.new_object_id();
    doc.objects.insert(
        intro,
        Object::Dictionary(dictionary! {
            "Title" => Object::string_literal("Introduction"), "Parent" => outlines, "Next" => annexe,
            "First" => details, "Last" => details, "Count" => 1,
            "Dest" => vec![p1.into(), "Fit".into()],
        }),
    );
    doc.objects.insert(
        details,
        Object::Dictionary(dictionary! {
            "Title" => lopdf::text_string("Détails"), "Parent" => intro,
            "Dest" => vec![p2.into(), "FitH".into(), 400.into()],
        }),
    );
    doc.objects.insert(
        annexe,
        Object::Dictionary(dictionary! {
            "Title" => Object::string_literal("Annexe"), "Parent" => outlines, "Prev" => intro,
            "A" => dictionary! {"S" => "GoTo", "D" => Object::string_literal("chapitre2")},
        }),
    );
    doc.objects.insert(
        outlines,
        Object::Dictionary(dictionary! {"Type" => "Outlines", "First" => intro, "Last" => annexe, "Count" => 2}),
    );
    let dests = doc.add_object(dictionary! {
        "Names" => vec![Object::string_literal("chapitre2"), vec![p2.into(), "XYZ".into(), 0.into(), 842.into(), 0.into()].into()],
    });
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages_id, "Outlines" => outlines,
        "Names" => dictionary! {"Dests" => dests},
    });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn annotation_and_text_links() {
    let doc = PdfDocument::from_bytes(sample_pdf()).unwrap();
    let links = doc.links().unwrap();
    let uris: Vec<_> = links
        .iter()
        .filter_map(|l| match &l.target {
            LinkTarget::Uri(u) => Some((u.as_str(), l.detected)),
            _ => None,
        })
        .collect();
    assert!(uris.contains(&("https://dawal.example/docs", false)), "{links:#?}");
    assert!(uris.contains(&("https://www.exemple.sn", true)), "{links:#?}");
    assert!(uris.contains(&("mailto:contact@exemple.sn", true)), "{links:#?}");
    // Pas de lien « Launch ».
    assert_eq!(links.iter().filter(|l| !l.detected).count(), 3, "{links:#?}");

    // Renvoi interne /XYZ 0 700 → page 2, 142 pt sous le haut de la page.
    let goto = links.iter().find(|l| matches!(l.target, LinkTarget::Page { top: Some(_), .. }) && l.rect.y > 60.0 && l.rect.y < 140.0).unwrap();
    assert_eq!(goto.target, LinkTarget::Page { page: 1, top: Some(142.0) });
    // Rectangle en coordonnées d'affichage : [72 710 200 730] → y = 842 - 730 = 112.
    assert!((goto.rect.x - 72.0).abs() < 0.01 && (goto.rect.y - 112.0).abs() < 0.01, "{goto:?}");
    assert!((goto.rect.width - 128.0).abs() < 0.01 && (goto.rect.height - 20.0).abs() < 0.01);

    // Destination nommée (arbre /Names) → page 2, haut de page.
    assert!(links.iter().any(|l| l.target == LinkTarget::Page { page: 1, top: Some(0.0) }), "{links:#?}");

    // L'adresse détectée couvre bien « www.exemple.sn » (sans la virgule) sur la 2e ligne.
    let www = links.iter().find(|l| l.target == LinkTarget::Uri("https://www.exemple.sn".into())).unwrap();
    assert!(www.rect.y > 90.0 && www.rect.y < 110.0, "{www:?}");
    assert!(www.rect.width > 80.0 && www.rect.width < 130.0, "{www:?}");
}

#[test]
fn outline_tree() {
    let doc = PdfDocument::from_bytes(sample_pdf()).unwrap();
    let items = doc.outline().unwrap();
    let flat: Vec<_> = items.iter().map(|i| (i.title.as_str(), i.level, i.target.clone())).collect();
    assert_eq!(
        flat,
        vec![
            ("Introduction", 0, Some(LinkTarget::Page { page: 0, top: None })),
            ("Détails", 1, Some(LinkTarget::Page { page: 1, top: Some(442.0) })),
            ("Annexe", 0, Some(LinkTarget::Page { page: 1, top: Some(0.0) })),
        ]
    );
}

#[test]
fn only_safe_urls_are_opened() {
    assert_eq!(normalize_uri("www.site.sn").as_deref(), Some("https://www.site.sn"));
    assert!(normalize_uri("mailto:a@b.sn").is_some());
    assert!(normalize_uri("file:///C:/Windows/System32/calc.exe").is_none());
    assert!(normalize_uri("javascript:alert(1)").is_none());
    assert!(open_url("C:\\Windows\\System32\\calc.exe").is_err());
}
