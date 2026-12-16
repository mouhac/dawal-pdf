//! API « application » : fichiers récents, préférences système, intégration Windows.

use dawal_core::{RecentStore, pdf_handler_status};
use flutter_rust_bridge::frb;

/// Fichier récent tel qu'affiché sur la page d'accueil.
pub struct RecentFileDto {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub page_count: u32,
    /// Secondes depuis le 1er janvier 1970 (UTC).
    pub last_opened: i64,
    pub favorite: bool,
    /// `false` si le fichier a été déplacé ou supprimé depuis.
    pub exists: bool,
}

impl From<dawal_core::RecentFile> for RecentFileDto {
    fn from(r: dawal_core::RecentFile) -> Self {
        let exists = std::path::Path::new(&r.path).is_file();
        Self {
            path: r.path,
            name: r.name,
            size_bytes: r.size_bytes,
            page_count: r.page_count,
            last_opened: r.last_opened,
            favorite: r.favorite,
            exists,
        }
    }
}

pub fn recent_files() -> Vec<RecentFileDto> {
    RecentStore::default().list().into_iter().map(Into::into).collect()
}

pub fn recent_touch(path: String, page_count: u32) -> anyhow::Result<()> {
    RecentStore::default().touch(&path, page_count)?;
    Ok(())
}

pub fn recent_set_favorite(path: String, favorite: bool) -> anyhow::Result<()> {
    Ok(RecentStore::default().set_favorite(&path, favorite)?)
}

pub fn recent_remove(path: String) -> anyhow::Result<()> {
    Ok(RecentStore::default().remove(&path)?)
}

/// Efface l'historique (les favoris sont conservés).
pub fn recent_clear() -> anyhow::Result<()> {
    Ok(RecentStore::default().clear()?)
}

/// État de l'association .pdf sur le système (Windows et Linux).
pub struct PdfHandlerStatusDto {
    pub supported: bool,
    pub registered: bool,
    pub is_default: bool,
}

#[frb(sync)]
pub fn pdf_handler_state() -> PdfHandlerStatusDto {
    let s = pdf_handler_status();
    PdfHandlerStatusDto {
        supported: cfg!(any(windows, target_os = "linux")),
        registered: s.registered,
        is_default: s.is_default,
    }
}

/// Enregistre l'exécutable courant comme lecteur PDF puis ouvre la page des Paramètres Windows
/// où l'utilisateur confirme « Dawal PDF » comme application par défaut.
pub fn make_default_pdf_app() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    dawal_core::register_pdf_handler(&exe)?;
    dawal_core::open_default_apps_settings()?;
    Ok(())
}

pub fn remove_pdf_association() -> anyhow::Result<()> {
    Ok(dawal_core::unregister_pdf_handler()?)
}

/// Miniature PNG de la première page de `path`, mise en cache sur disque
/// (`%APPDATA%\DawalPDF\thumbs`). La clé tient compte de la date de modification :
/// si le PDF change, une nouvelle miniature est produite.
pub fn file_thumbnail(path: String, max_width: u32) -> anyhow::Result<Vec<u8>> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(&path)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    max_width.hash(&mut h);
    let dir = dawal_core::config_dir().join("thumbs");
    let file = dir.join(format!("{:016x}.png", h.finish()));
    if let Ok(bytes) = std::fs::read(&file) {
        return Ok(bytes);
    }
    let doc = dawal_core::PdfDocument::open(&path)?;
    let png = doc.render_thumbnail(0, max_width)?.png;
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&file, &png); // un échec de cache n'est pas bloquant
    Ok(png)
}
