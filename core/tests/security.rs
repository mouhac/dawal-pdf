//! Outil « Protéger » de bout en bout : protéger, enregistrer, rouvrir avec ou sans mot de
//! passe, droits respectés, rechiffrement à l'identique après modification.

use dawal_core::{DawalError, EnginePreference, PdfDocument, PdfPermissions, ProtectOptions, SearchOptions};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/contrat-libreoffice.pdf");

fn first_word(doc: &PdfDocument) -> String {
    let index = doc.text_index().unwrap();
    index.pages[0].text().split_whitespace().find(|w| w.chars().count() >= 5 && w.chars().all(char::is_alphabetic)).unwrap().to_string()
}

#[test]
fn proteger_enregistrer_rouvrir() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("protege.pdf");
    let mut doc = PdfDocument::open(FIXTURE).unwrap();
    let word = first_word(&doc);
    assert!(!doc.security().encrypted);
    doc.protect(&ProtectOptions {
        open_password: Some("Teranga".into()),
        owner_password: Some("Patron-2026".into()),
        permissions: Some(PdfPermissions { modify: false, copy: false, ..PdfPermissions::ALL }),
    })
    .unwrap();
    assert!(doc.security().encrypted && doc.is_modified());
    doc.save_as(&out).unwrap();

    // Sans mot de passe, ou avec un mauvais : refus clair.
    assert!(matches!(PdfDocument::open(&out), Err(DawalError::PasswordRequired)));
    assert!(matches!(
        PdfDocument::open_with_password(&out, Some("faux"), EnginePreference::Auto),
        Err(DawalError::WrongPassword)
    ));

    // Mot de passe d'ouverture : lecture, rendu et recherche, mais pas de modification.
    let mut doc = PdfDocument::open_with_password(&out, Some("Teranga"), EnginePreference::Auto).unwrap();
    let s = doc.security();
    assert!(s.encrypted && s.open_password && !s.owner && s.method == "AES 256 bits");
    assert!(!s.permissions.modify && !s.permissions.copy && s.permissions.print);
    assert!(doc.render_page(0, 0.5).is_ok());
    assert_eq!(doc.search(&word, &SearchOptions::default(), 5).unwrap().is_empty(), false);
    assert!(!doc.can_modify());
    assert!(matches!(doc.replace(&word, "X", &SearchOptions::default(), None), Err(DawalError::PermissionDenied(_))));
    assert!(matches!(doc.remove_protection(), Err(DawalError::PermissionDenied(_))));

    // Le mot de passe des droits lève les restrictions ; la protection est gardée à l'enregistrement.
    assert!(matches!(doc.unlock_permissions("faux"), Err(DawalError::WrongPassword)));
    doc.unlock_permissions("Patron-2026").unwrap();
    assert!(doc.can_modify() && doc.security().owner);
    let report = doc.replace(&word, "Remplacé", &SearchOptions::default(), None).unwrap();
    assert!(report.replaced > 0);
    let out2 = dir.path().join("modifie.pdf");
    doc.save_as(&out2).unwrap();
    assert!(matches!(PdfDocument::open(&out2), Err(DawalError::PasswordRequired)));
    let doc2 = PdfDocument::open_with_password(&out2, Some("Teranga"), EnginePreference::Auto).unwrap();
    assert!(!doc2.security().permissions.copy);
    assert!(!doc2.search("Remplacé", &SearchOptions::default(), 5).unwrap().is_empty());

    // Retirer la protection (droits du propriétaire).
    let mut doc3 = PdfDocument::open_with_password(&out2, Some("Patron-2026"), EnginePreference::Auto).unwrap();
    doc3.remove_protection().unwrap();
    let out3 = dir.path().join("libre.pdf");
    doc3.save_as(&out3).unwrap();
    let doc4 = PdfDocument::open(&out3).unwrap();
    assert!(!doc4.security().encrypted && doc4.can_modify());
}

#[test]
fn droits_seuls_sans_mot_de_passe_d_ouverture() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("lecture-seule.pdf");
    let mut doc = PdfDocument::open(FIXTURE).unwrap();
    doc.protect(&ProtectOptions {
        open_password: None,
        owner_password: Some("chef".into()),
        permissions: Some(PdfPermissions { print: false, print_high_quality: false, ..PdfPermissions::ALL }),
    })
    .unwrap();
    doc.save_as(&out).unwrap();
    let doc = PdfDocument::open(&out).unwrap();
    let s = doc.security();
    assert!(s.encrypted && !s.open_password && !s.owner);
    assert!(!s.permissions.print && s.permissions.modify);
    assert!(doc.can_modify());
}
