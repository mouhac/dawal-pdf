//! Intégration à Windows : association des fichiers `.pdf` et « application par défaut ».
//!
//! Depuis Windows 10, aucune application n'a le droit de se déclarer *elle-même* lecteur par
//! défaut : Windows protège ce choix par un hachage. La méthode officielle est donc :
//! 1. enregistrer Dawal PDF comme application capable d'ouvrir les `.pdf` (clés `HKCU`,
//!    sans droits administrateur) — fait par [`register_pdf_handler`] ;
//! 2. ouvrir la page *Paramètres > Applications par défaut* de Dawal PDF, où l'utilisateur
//!    confirme d'un clic — fait par [`open_default_apps_settings`].

use crate::error::{DawalError, Result};

/// Identifiant de type (ProgID) utilisé dans le registre.
pub const PROG_ID: &str = "DawalPDF.Document";
/// Nom affiché dans « Ouvrir avec » et dans les Paramètres Windows.
pub const APP_NAME: &str = "Dawal PDF";

/// État de l'intégration, pour l'afficher dans les Préférences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfHandlerStatus {
    /// Dawal PDF apparaît dans « Ouvrir avec » / Applications par défaut.
    pub registered: bool,
    /// Dawal PDF est le lecteur PDF choisi par l'utilisateur.
    pub is_default: bool,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::path::Path;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    const CAPABILITIES: &str = r"Software\DawalPDF\Capabilities";

    fn reg_err(e: std::io::Error) -> DawalError {
        DawalError::System(format!("registre Windows : {e}"))
    }

    pub fn register(exe: &Path) -> Result<()> {
        let exe = exe.to_string_lossy();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let set = |path: &str, name: &str, value: &str| -> Result<()> {
            let (key, _) = hkcu.create_subkey(path).map_err(reg_err)?;
            key.set_value(name, &value).map_err(reg_err)
        };

        // Type de document « Dawal PDF » : icône + commande d'ouverture.
        set(&format!(r"Software\Classes\{PROG_ID}"), "", "Document PDF")?;
        set(&format!(r"Software\Classes\{PROG_ID}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
        set(&format!(r"Software\Classes\{PROG_ID}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""))?;

        // Propose Dawal PDF dans « Ouvrir avec » pour les .pdf.
        set(r"Software\Classes\.pdf\OpenWithProgids", PROG_ID, "")?;
        let app_key = r"Software\Classes\Applications\dawal_pdf.exe";
        set(app_key, "FriendlyAppName", APP_NAME)?;
        set(&format!(r"{app_key}\SupportedTypes"), ".pdf", "")?;
        set(&format!(r"{app_key}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""))?;

        // Déclaration auprès de « Applications par défaut ».
        set(CAPABILITIES, "ApplicationName", APP_NAME)?;
        set(
            CAPABILITIES,
            "ApplicationDescription",
            "Lecteur et éditeur PDF natif : lire, fusionner, diviser, organiser.",
        )?;
        set(&format!(r"{CAPABILITIES}\FileAssociations"), ".pdf", PROG_ID)?;
        set(r"Software\RegisteredApplications", APP_NAME, CAPABILITIES)?;
        Ok(())
    }

    pub fn unregister() -> Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\{PROG_ID}"));
        let _ = hkcu.delete_subkey_all(r"Software\Classes\Applications\dawal_pdf.exe");
        let _ = hkcu.delete_subkey_all(r"Software\DawalPDF");
        if let Ok(k) = hkcu.open_subkey_with_flags(r"Software\Classes\.pdf\OpenWithProgids", winreg::enums::KEY_WRITE) {
            let _ = k.delete_value(PROG_ID);
        }
        if let Ok(k) = hkcu.open_subkey_with_flags(r"Software\RegisteredApplications", winreg::enums::KEY_WRITE) {
            let _ = k.delete_value(APP_NAME);
        }
        Ok(())
    }

    pub fn status() -> PdfHandlerStatus {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let registered = hkcu
            .open_subkey(r"Software\RegisteredApplications")
            .and_then(|k| k.get_value::<String, _>(APP_NAME))
            .is_ok();
        // Windows 11 récent écrit le choix dans « UserChoiceLatest », les versions
        // précédentes dans « UserChoice ».
        let is_default = ["UserChoiceLatest", "UserChoice"].iter().any(|key| {
            hkcu.open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.pdf\{key}"))
                .and_then(|k| k.get_value::<String, _>("ProgId"))
                .map(|p| p.eq_ignore_ascii_case(PROG_ID) || p.to_lowercase().contains("dawal_pdf.exe"))
                .unwrap_or(false)
        });
        PdfHandlerStatus { registered, is_default }
    }

    pub fn open_settings() -> Result<()> {
        // Ouvre directement la fiche de Dawal PDF dans Paramètres > Applications par défaut.
        // « explorer.exe <uri> » ouvre le dossier Documents quand l'URI contient « ? » :
        // on passe par le lanceur de protocoles de Windows (comme un clic sur un lien).
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let uri = "ms-settings:defaultapps?registeredAppUser=Dawal%20PDF";
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", uri])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| DawalError::System(e.to_string()))
    }
}

/// Enregistre Dawal PDF (exécutable `exe`) comme application capable d'ouvrir les PDF.
/// Ne nécessite pas de droits administrateur (écrit uniquement dans `HKEY_CURRENT_USER`).
pub fn register_pdf_handler(exe: impl AsRef<std::path::Path>) -> Result<()> {
    #[cfg(windows)]
    return imp::register(exe.as_ref());
    #[cfg(not(windows))]
    {
        let _ = exe;
        Err(DawalError::System("disponible uniquement sous Windows".into()))
    }
}

/// Retire toutes les clés créées par [`register_pdf_handler`].
pub fn unregister_pdf_handler() -> Result<()> {
    #[cfg(windows)]
    return imp::unregister();
    #[cfg(not(windows))]
    Ok(())
}

pub fn pdf_handler_status() -> PdfHandlerStatus {
    #[cfg(windows)]
    return imp::status();
    #[cfg(not(windows))]
    PdfHandlerStatus { registered: false, is_default: false }
}

/// Ouvre *Paramètres > Applications par défaut > Dawal PDF* pour que l'utilisateur confirme.
pub fn open_default_apps_settings() -> Result<()> {
    #[cfg(windows)]
    return imp::open_settings();
    #[cfg(not(windows))]
    Err(DawalError::System("disponible uniquement sous Windows".into()))
}
