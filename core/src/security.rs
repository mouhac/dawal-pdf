//! Protection des PDF (outil « Protéger ») : mot de passe d'ouverture, mot de passe des
//! droits (propriétaire), permissions (impression, copie, modification…), chiffrement
//! **AES-256** (PDF 2.0, révision 6), et ouverture des PDF protégés.
//!
//! Le chiffrement est fait par lopdf (Rust pur). À l'ouverture, un PDF chiffré est déchiffré
//! en mémoire ; son état de chiffrement d'origine est gardé pour le rechiffrer à l'identique
//! à l'enregistrement (mêmes mots de passe, mêmes droits), même quand on ne connaît que le
//! mot de passe d'ouverture.

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, LoadOptions, Object, Permissions};

use crate::error::{DawalError, Result};

/// Droits accordés à qui ouvre le document sans le mot de passe des droits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfPermissions {
    /// Imprimer.
    pub print: bool,
    /// Imprimer en haute qualité (sinon impression dégradée).
    pub print_high_quality: bool,
    /// Modifier le contenu.
    pub modify: bool,
    /// Copier le texte et les images.
    pub copy: bool,
    /// Ajouter des commentaires et remplir les formulaires.
    pub annotate: bool,
    /// Remplir les formulaires existants (même sans commentaires).
    pub fill_forms: bool,
    /// Insérer, supprimer, faire pivoter des pages.
    pub assemble: bool,
}

impl PdfPermissions {
    pub const ALL: Self = Self {
        print: true,
        print_high_quality: true,
        modify: true,
        copy: true,
        annotate: true,
        fill_forms: true,
        assemble: true,
    };

    pub fn is_unrestricted(&self) -> bool {
        *self == Self::ALL
    }

    fn to_lopdf(self) -> Permissions {
        let mut p = Permissions::COPYABLE_FOR_ACCESSIBILITY;
        let flags = [
            (self.print, Permissions::PRINTABLE),
            (self.print && self.print_high_quality, Permissions::PRINTABLE_IN_HIGH_QUALITY),
            (self.modify, Permissions::MODIFIABLE),
            (self.copy, Permissions::COPYABLE),
            (self.annotate, Permissions::ANNOTABLE),
            (self.fill_forms || self.annotate, Permissions::FILLABLE),
            (self.assemble, Permissions::ASSEMBLABLE),
        ];
        for (on, flag) in flags {
            if on {
                p |= flag;
            }
        }
        p
    }

    fn from_lopdf(p: Permissions, revision: i64) -> Self {
        let print = p.contains(Permissions::PRINTABLE);
        Self {
            print,
            // Révision 2 : pas de distinction de qualité.
            print_high_quality: print && (revision < 3 || p.contains(Permissions::PRINTABLE_IN_HIGH_QUALITY)),
            modify: p.contains(Permissions::MODIFIABLE),
            copy: p.contains(Permissions::COPYABLE),
            annotate: p.contains(Permissions::ANNOTABLE),
            fill_forms: p.contains(Permissions::FILLABLE) || p.contains(Permissions::ANNOTABLE),
            assemble: if revision < 3 { p.contains(Permissions::MODIFIABLE) } else { p.contains(Permissions::ASSEMBLABLE) },
        }
    }
}

/// Réglages de l'outil « Protéger ».
#[derive(Debug, Clone, Default)]
pub struct ProtectOptions {
    /// Mot de passe demandé à l'ouverture (`None` ou vide : le document s'ouvre librement).
    pub open_password: Option<String>,
    /// Mot de passe des droits, nécessaire pour lever les restrictions. Obligatoire si des
    /// droits sont retirés ; sinon, le mot de passe d'ouverture est réutilisé.
    pub owner_password: Option<String>,
    pub permissions: Option<PdfPermissions>,
}

/// État de sécurité d'un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityInfo {
    /// Le document est (ou sera, à l'enregistrement) chiffré.
    pub encrypted: bool,
    /// Un mot de passe est demandé à l'ouverture.
    pub open_password: bool,
    /// Méthode lisible, ex. « AES 256 bits ».
    pub method: String,
    /// Droits effectifs de la personne qui a ouvert le document.
    pub permissions: PdfPermissions,
    /// Droits enregistrés dans le fichier (ce qu'obtient qui n'a pas le mot de passe des droits).
    pub stored_permissions: PdfPermissions,
    /// Le mot de passe des droits a été donné (ou le document vient d'être protégé ici) :
    /// toutes les actions sont permises, y compris retirer la protection.
    pub owner: bool,
}

impl SecurityInfo {
    pub fn none() -> Self {
        Self {
            encrypted: false,
            open_password: false,
            method: String::new(),
            permissions: PdfPermissions::ALL,
            stored_permissions: PdfPermissions::ALL,
            owner: true,
        }
    }
}

/// Sécurité d'un document déchiffré en mémoire, gardée pour le rechiffrer à l'enregistrement.
#[derive(Clone)]
pub(crate) struct Security {
    state: EncryptionState,
    /// `/ID` du fichier d'origine (la clé des révisions 2 à 4 en dépend).
    id: Option<Object>,
    pub owner: bool,
    pub open_password: bool,
}

impl std::fmt::Debug for Security {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Security").field("owner", &self.owner).field("open_password", &self.open_password).finish()
    }
}

impl Security {
    pub fn info(&self) -> SecurityInfo {
        let stored = PdfPermissions::from_lopdf(self.state.permissions(), self.state.revision());
        SecurityInfo {
            encrypted: true,
            open_password: self.open_password,
            method: method_label(&self.state),
            permissions: if self.owner { PdfPermissions::ALL } else { stored },
            stored_permissions: stored,
            owner: self.owner,
        }
    }

    pub fn can_modify(&self) -> bool {
        self.owner || self.state.permissions().contains(Permissions::MODIFIABLE)
    }
}

fn method_label(state: &EncryptionState) -> String {
    match (state.version(), state.revision()) {
        (5, _) => "AES 256 bits".into(),
        (4, _) => {
            let aes = state.crypt_filters().values().any(|f| f.method() == b"AESV2");
            if aes { "AES 128 bits".into() } else { "RC4 128 bits".into() }
        }
        (1, _) => "RC4 40 bits".into(),
        (_, _) => format!("RC4 {} bits", state.key_length().unwrap_or(40)),
    }
}

fn map_load_error(e: lopdf::Error) -> DawalError {
    match e {
        lopdf::Error::InvalidPassword => DawalError::WrongPassword,
        lopdf::Error::Decryption(_) => DawalError::Encrypted,
        other => DawalError::Structure(other),
    }
}

/// Le fichier a-t-il un dictionnaire de chiffrement ?
pub(crate) fn is_encrypted_file(data: &[u8]) -> bool {
    // Recherche rapide avant toute analyse : `/Encrypt` apparaît dans le trailer.
    data.windows(8).any(|w| w == b"/Encrypt")
        && Document::load_mem_with_options(data, LoadOptions::default())
            .map(|d| d.is_encrypted() || d.encryption_state.is_some())
            .unwrap_or(true)
}

/// Déchiffre un PDF protégé. Renvoie les octets en clair (réécrits) et la sécurité à
/// réappliquer. `password` peut être le mot de passe d'ouverture ou celui des droits.
pub(crate) fn unlock(data: &[u8], password: Option<&str>) -> Result<(Vec<u8>, Security)> {
    let password = password.unwrap_or("");
    let options = if password.is_empty() { LoadOptions::default() } else { LoadOptions::with_password(password) };
    let mut doc = Document::load_mem_with_options(data, options).map_err(|e| match map_load_error(e) {
        DawalError::WrongPassword if password.is_empty() => DawalError::PasswordRequired,
        other => other,
    })?;
    if doc.is_encrypted() {
        // lopdf n'a pas pu déchiffrer : mot de passe absent ou faux.
        return Err(if password.is_empty() { DawalError::PasswordRequired } else { DawalError::WrongPassword });
    }
    let Some(state) = doc.encryption_state.clone() else {
        return Err(DawalError::Edit("ce document n'est pas chiffré".into()));
    };
    let id = doc.trailer.get(b"ID").ok().cloned();

    // Qui est-on ? On rejoue l'authentification sur un document minimal qui porte le
    // dictionnaire de chiffrement d'origine.
    let mut probe = Document::with_version("1.7");
    let enc = state.encode().map_err(|e| DawalError::Edit(format!("chiffrement illisible : {e}")))?;
    let enc_id = probe.add_object(Object::Dictionary(enc));
    probe.trailer.set("Encrypt", Object::Reference(enc_id));
    if let Some(id) = &id {
        probe.trailer.set("ID", id.clone());
    }
    let open_password = probe.authenticate_user_password("").is_err();
    let owner = !password.is_empty() && probe.authenticate_owner_password(password).is_ok()
        // Mot de passe des droits vide (fréquent) : tout le monde est propriétaire.
        || probe.authenticate_owner_password("").is_ok();

    doc.encryption_state = None;
    let mut plain = Vec::with_capacity(data.len());
    doc.save_to(&mut plain).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok((plain, Security { state, id, owner, open_password }))
}

/// Construit une sécurité AES-256 neuve.
pub(crate) fn new_security(options: &ProtectOptions) -> Result<Security> {
    let open = options.open_password.clone().unwrap_or_default();
    let permissions = options.permissions.unwrap_or(PdfPermissions::ALL);
    let owner = match options.owner_password.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None if !permissions.is_unrestricted() => {
            return Err(DawalError::Edit(
                "un mot de passe des droits est nécessaire pour limiter l'impression, la copie ou la modification".into(),
            ));
        }
        None if open.is_empty() => {
            return Err(DawalError::Edit("indiquez au moins un mot de passe".into()));
        }
        None => open.clone(),
    };
    if owner == open && !permissions.is_unrestricted() {
        return Err(DawalError::Edit(
            "le mot de passe des droits doit être différent du mot de passe d'ouverture".into(),
        ));
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| DawalError::System(format!("générateur aléatoire indisponible : {e}")))?;
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let crypt_filters = BTreeMap::from([(b"StdCF".to_vec(), filter)]);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters,
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: &owner,
        user_password: &open,
        permissions: permissions.to_lopdf(),
    })
    .map_err(|e| DawalError::Edit(format!("chiffrement impossible : {e}")))?;
    Ok(Security { state, id: None, owner: true, open_password: !open.is_empty() })
}

/// Chiffre des octets PDF en clair avec la sécurité donnée (réécriture complète).
pub(crate) fn encrypt(plain: &[u8], security: &Security) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).map_err(map_load_error)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }
    match &security.id {
        Some(id) => doc.trailer.set("ID", id.clone()),
        None => {
            if !doc.trailer.has(b"ID") {
                let mut id = [0u8; 16];
                let _ = getrandom::fill(&mut id);
                let id = Object::String(id.to_vec(), lopdf::StringFormat::Hexadecimal);
                doc.trailer.set("ID", vec![id.clone(), id]);
            }
        }
    }
    // Version minimale pour AES-256 (révision 6).
    if security.state.version() >= 5 && doc.version.as_str() < "1.7" {
        doc.version = "1.7".into();
    }
    doc.encrypt(&security.state).map_err(|e| DawalError::Edit(format!("chiffrement impossible : {e}")))?;
    let mut out = Vec::with_capacity(plain.len() + 4096);
    doc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok(out)
}

/// Protège un fichier PDF non chiffré (outil en ligne de commande / traitement par lot).
pub fn protect_pdf(data: &[u8], options: &ProtectOptions) -> Result<Vec<u8>> {
    let plain = if is_encrypted_file(data) {
        let (plain, sec) = unlock(data, None)?;
        if !sec.owner {
            return Err(DawalError::PermissionDenied("changer la protection".into()));
        }
        plain
    } else {
        data.to_vec()
    };
    encrypt(&plain, &new_security(options)?)
}

/// Retire la protection d'un fichier (il faut le mot de passe des droits, ou le mot de passe
/// d'ouverture si aucun droit n'est restreint).
pub fn remove_protection(data: &[u8], password: &str) -> Result<Vec<u8>> {
    let (plain, sec) = unlock(data, Some(password))?;
    if !sec.owner && !sec.info().stored_permissions.is_unrestricted() {
        return Err(DawalError::PermissionDenied("retirer la protection sans le mot de passe des droits".into()));
    }
    Ok(plain)
}

/// Le fichier demande-t-il un mot de passe pour s'ouvrir ?
pub fn pdf_needs_password(data: &[u8]) -> bool {
    is_encrypted_file(data) && matches!(unlock(data, None), Err(DawalError::PasswordRequired))
}

/// État de sécurité d'un fichier, sans mot de passe (ce que voit qui l'ouvre librement).
pub fn security_info(data: &[u8]) -> SecurityInfo {
    if !is_encrypted_file(data) {
        return SecurityInfo::none();
    }
    match unlock(data, None) {
        Ok((_, sec)) => sec.info(),
        Err(_) => SecurityInfo {
            encrypted: true,
            open_password: true,
            method: String::new(),
            permissions: PdfPermissions::ALL,
            stored_permissions: PdfPermissions::ALL,
            owner: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, Stream, dictionary};

    fn sample_pdf(text: &str) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let content = format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET");
        let content = doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn opts(open: &str, owner: &str, perms: PdfPermissions) -> ProtectOptions {
        ProtectOptions {
            open_password: Some(open.into()),
            owner_password: Some(owner.into()),
            permissions: Some(perms),
        }
    }

    #[test]
    fn mot_de_passe_d_ouverture_aes256() {
        let data = sample_pdf("Secret Dakar");
        let protected = protect_pdf(&data, &opts("ouvrir", "", PdfPermissions::ALL)).unwrap();
        assert!(!protected.windows(12).any(|w| w == b"Secret Dakar"), "le texte ne doit plus être lisible");
        assert!(is_encrypted_file(&protected));
        assert!(matches!(unlock(&protected, None), Err(DawalError::PasswordRequired)));
        assert!(matches!(unlock(&protected, Some("faux")), Err(DawalError::WrongPassword)));
        let (plain, sec) = unlock(&protected, Some("ouvrir")).unwrap();
        assert!(sec.owner, "sans mot de passe des droits distinct, l'ouverture donne tous les droits");
        let info = sec.info();
        assert_eq!(info.method, "AES 256 bits");
        assert!(info.open_password);
        let doc = Document::load_mem(&plain).unwrap();
        assert!(!doc.is_encrypted());
        let text = doc.extract_text(&[1]).unwrap();
        assert!(text.contains("Secret Dakar"), "{text}");
        // hayro (moteur de rendu) ouvre aussi le fichier avec le mot de passe.
        let pdf = hayro::hayro_syntax::Pdf::new_with_password(Arc::new(protected.clone()), "ouvrir");
        assert!(pdf.is_ok());
        assert!(hayro::hayro_syntax::Pdf::new(Arc::new(protected)).is_err());
    }

    #[test]
    fn droits_restreints_et_mot_de_passe_des_droits() {
        let data = sample_pdf("Contrat");
        let perms = PdfPermissions { print: true, print_high_quality: false, modify: false, copy: false, ..PdfPermissions::ALL };
        let protected = protect_pdf(&data, &opts("", "patron", perms)).unwrap();
        // Ouverture libre, droits limités.
        let info = security_info(&protected);
        assert!(info.encrypted && !info.open_password && !info.owner);
        assert!(info.permissions.print && !info.permissions.print_high_quality);
        assert!(!info.permissions.copy && !info.permissions.modify);
        let (_, sec) = unlock(&protected, None).unwrap();
        assert!(!sec.can_modify());
        // Retirer la protection exige le mot de passe des droits.
        assert!(matches!(remove_protection(&protected, ""), Err(DawalError::PermissionDenied(_))));
        let plain = remove_protection(&protected, "patron").unwrap();
        assert!(!is_encrypted_file(&plain));
        assert!(security_info(&plain).permissions.is_unrestricted());
    }

    #[test]
    fn rechiffrement_a_l_identique() {
        let data = sample_pdf("Facture");
        let perms = PdfPermissions { copy: false, ..PdfPermissions::ALL };
        let protected = protect_pdf(&data, &opts("lire", "admin", perms)).unwrap();
        let (plain, sec) = unlock(&protected, Some("lire")).unwrap();
        assert!(!sec.owner);
        let again = encrypt(&plain, &sec).unwrap();
        // Mêmes mots de passe, mêmes droits.
        assert!(matches!(unlock(&again, None), Err(DawalError::PasswordRequired)));
        let (_, s2) = unlock(&again, Some("admin")).unwrap();
        assert!(s2.owner);
        assert!(!s2.info().stored_permissions.copy);
    }

    #[test]
    fn refus_sans_mot_de_passe_des_droits() {
        let perms = PdfPermissions { print: false, ..PdfPermissions::ALL };
        assert!(new_security(&ProtectOptions { open_password: Some("a".into()), owner_password: None, permissions: Some(perms) }).is_err());
        assert!(new_security(&ProtectOptions::default()).is_err());
    }
}
