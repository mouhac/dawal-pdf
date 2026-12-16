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

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const DESKTOP_FILE: &str = "dawal-pdf.desktop";

    fn user_apps_dir() -> Result<PathBuf> {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| DawalError::System("dossier HOME introuvable".into()))?;
        Ok(base.join("applications"))
    }

    fn user_desktop_path() -> Result<PathBuf> {
        Ok(user_apps_dir()?.join(DESKTOP_FILE))
    }

    pub fn register(exe: &Path) -> Result<()> {
        let apps_dir = user_apps_dir()?;
        std::fs::create_dir_all(&apps_dir).map_err(|e| DawalError::System(e.to_string()))?;
        let desktop_path = apps_dir.join(DESKTOP_FILE);
        let exe_str = exe.to_string_lossy().replace('"', "\\\"");
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name={APP_NAME}\n\
             Comment=Lecteur et éditeur PDF natif (cœur Rust, interface Flutter)\n\
             Exec=\"{exe_str}\" %F\n\
             Icon=dawal-pdf\n\
             Terminal=false\n\
             Categories=Office;Viewer;Utility;\n\
             MimeType=application/pdf;\n\
             StartupWMClass=com.eurekadigital.dawalpdf\n"
        );
        std::fs::write(&desktop_path, content).map_err(|e| DawalError::System(e.to_string()))?;

        // Définit immédiatement Dawal PDF comme lecteur PDF par défaut via xdg-mime.
        let status = Command::new("xdg-mime")
            .args(["default", DESKTOP_FILE, "application/pdf"])
            .status()
            .map_err(|e| DawalError::System(format!("xdg-mime introuvable : {e}")))?;
        if !status.success() {
            return Err(DawalError::System("xdg-mime n'a pas pu définir Dawal PDF par défaut".into()));
        }
        let _ = Command::new("update-desktop-database").arg(&apps_dir).status();
        Ok(())
    }

    pub fn unregister() -> Result<()> {
        if let Ok(path) = user_desktop_path() {
            let _ = std::fs::remove_file(&path);
            if let Some(dir) = path.parent() {
                let _ = Command::new("update-desktop-database").arg(dir).status();
            }
        }
        Ok(())
    }

    pub fn status() -> PdfHandlerStatus {
        let system_desktop = Path::new("/usr/share/applications").join(DESKTOP_FILE).is_file();
        let user_desktop = user_desktop_path().is_ok_and(|p| p.is_file());
        let registered = system_desktop || user_desktop;
        let is_default = Command::new("xdg-mime")
            .args(["query", "default", "application/pdf"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().eq_ignore_ascii_case(DESKTOP_FILE))
            .unwrap_or(false);
        PdfHandlerStatus { registered, is_default }
    }

    pub fn open_settings() -> Result<()> {
        // Sur Ubuntu / Linux, `xdg-mime default` applique déjà le choix immédiatement.
        Ok(())
    }
}

/// Enregistre Dawal PDF (exécutable `exe`) comme application capable d'ouvrir les PDF.
/// Ne nécessite pas de droits administrateur (`HKCU` sous Windows, `~/.local/share/applications` sous Linux).
pub fn register_pdf_handler(exe: impl AsRef<std::path::Path>) -> Result<()> {
    #[cfg(any(windows, target_os = "linux"))]
    return imp::register(exe.as_ref());
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = exe;
        Err(DawalError::System("disponible uniquement sous Windows et Linux".into()))
    }
}

/// Retire les entrées créées par [`register_pdf_handler`].
pub fn unregister_pdf_handler() -> Result<()> {
    #[cfg(any(windows, target_os = "linux"))]
    return imp::unregister();
    #[cfg(not(any(windows, target_os = "linux")))]
    Ok(())
}

pub fn pdf_handler_status() -> PdfHandlerStatus {
    #[cfg(any(windows, target_os = "linux"))]
    return imp::status();
    #[cfg(not(any(windows, target_os = "linux")))]
    PdfHandlerStatus { registered: false, is_default: false }
}

/// Ouvre *Paramètres > Applications par défaut > Dawal PDF* (Windows) ou valide le réglage (Linux).
pub fn open_default_apps_settings() -> Result<()> {
    #[cfg(any(windows, target_os = "linux"))]
    return imp::open_settings();
    #[cfg(not(any(windows, target_os = "linux")))]
    Err(DawalError::System("disponible uniquement sous Windows et Linux".into()))
}
