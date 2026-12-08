//! Fichiers récents (et favoris), persistés en JSON dans le dossier de configuration de l'utilisateur
//! (`%APPDATA%\DawalPDF\recents.json` sous Windows).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{DawalError, Result, io_err};

/// Nombre maximal de fichiers gardés dans l'historique (les favoris ne sont jamais purgés).
pub const MAX_RECENTS: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentFile {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub page_count: u32,
    /// Secondes depuis le 1er janvier 1970 (UTC).
    pub last_opened: i64,
    #[serde(default)]
    pub favorite: bool,
}

/// Dossier de configuration de Dawal PDF.
pub fn config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("DAWAL_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.unwrap_or_else(std::env::temp_dir).join("DawalPDF")
}

/// Historique des fichiers ouverts, stocké dans un fichier JSON.
pub struct RecentStore {
    file: PathBuf,
}

impl Default for RecentStore {
    fn default() -> Self {
        Self::new(config_dir().join("recents.json"))
    }
}

impl RecentStore {
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self { file: file.into() }
    }

    /// Liste triée : favoris d'abord, puis du plus récent au plus ancien.
    /// Un fichier illisible ou absent donne une liste vide (jamais d'erreur bloquante).
    pub fn list(&self) -> Vec<RecentFile> {
        let mut items: Vec<RecentFile> = std::fs::read(&self.file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        items.sort_by(|a, b| b.favorite.cmp(&a.favorite).then(b.last_opened.cmp(&a.last_opened)));
        items
    }

    /// Ajoute ou rafraîchit `path` en tête de l'historique.
    pub fn touch(&self, path: impl AsRef<Path>, page_count: u32) -> Result<RecentFile> {
        let path = path.as_ref();
        let key = normalize(path);
        let meta = std::fs::metadata(path).map_err(io_err(path))?;
        let mut items = self.list();
        let favorite = items.iter().any(|r| normalize(Path::new(&r.path)) == key && r.favorite);
        items.retain(|r| normalize(Path::new(&r.path)) != key);
        let entry = RecentFile {
            path: path.to_string_lossy().into_owned(),
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size_bytes: meta.len(),
            page_count,
            last_opened: now(),
            favorite,
        };
        items.insert(0, entry.clone());
        self.save(items)?;
        Ok(entry)
    }

    pub fn set_favorite(&self, path: &str, favorite: bool) -> Result<()> {
        let key = normalize(Path::new(path));
        let mut items = self.list();
        for r in items.iter_mut().filter(|r| normalize(Path::new(&r.path)) == key) {
            r.favorite = favorite;
        }
        self.save(items)
    }

    pub fn remove(&self, path: &str) -> Result<()> {
        let key = normalize(Path::new(path));
        let mut items = self.list();
        items.retain(|r| normalize(Path::new(&r.path)) != key);
        self.save(items)
    }

    /// Efface l'historique mais garde les favoris.
    pub fn clear(&self) -> Result<()> {
        let items = self.list().into_iter().filter(|r| r.favorite).collect();
        self.save(items)
    }

    fn save(&self, mut items: Vec<RecentFile>) -> Result<()> {
        items.sort_by(|a, b| b.favorite.cmp(&a.favorite).then(b.last_opened.cmp(&a.last_opened)));
        let mut kept = 0;
        items.retain(|r| {
            if r.favorite {
                return true;
            }
            kept += 1;
            kept <= MAX_RECENTS
        });
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        let json = serde_json::to_vec_pretty(&items).map_err(|e| DawalError::Render(e.to_string()))?;
        // Écriture atomique : fichier temporaire puis renommage.
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(io_err(&tmp))?;
        std::fs::rename(&tmp, &self.file).map_err(io_err(&self.file))?;
        Ok(())
    }
}

/// Windows ne tient pas compte de la casse : `C:\A.pdf` et `c:\a.PDF` sont le même fichier.
fn normalize(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.to_lowercase().replace('/', "\\") } else { s.into_owned() }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_favorite_clear() {
        let dir = tempfile::tempdir().unwrap();
        let store = RecentStore::new(dir.path().join("r.json"));
        let a = dir.path().join("a.pdf");
        let b = dir.path().join("b.pdf");
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"yy").unwrap();
        assert!(store.list().is_empty());
        store.touch(&a, 3).unwrap();
        store.touch(&b, 1).unwrap();
        store.touch(&a, 3).unwrap(); // pas de doublon
        let l = store.list();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].name, "a.pdf");
        assert_eq!(l[1].size_bytes, 2);
        store.set_favorite(&b.to_string_lossy(), true).unwrap();
        assert_eq!(store.list()[0].name, "b.pdf"); // favori en tête
        store.clear().unwrap();
        let l = store.list();
        assert_eq!(l.len(), 1);
        assert!(l[0].favorite);
        store.remove(&b.to_string_lossy()).unwrap();
        assert!(store.list().is_empty());
    }

    #[test]
    fn corrupt_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("r.json");
        std::fs::write(&f, b"{pas du json").unwrap();
        assert!(RecentStore::new(&f).list().is_empty());
    }
}
