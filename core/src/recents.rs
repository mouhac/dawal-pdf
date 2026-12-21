//! Fichiers récents (et favoris), persistés en JSON dans le dossier de configuration de l'utilisateur
//! (`%APPDATA%\DawalPDF\recents.json` sous Windows).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{DawalError, Result, io_err};

/// Nombre maximal de fichiers non-favoris gardés dans l'historique (les favoris ne sont jamais purgés).
pub const MAX_RECENTS: usize = 50;

/// Sérialise tous les accès à `recents.json` dans le processus afin d'éviter les écritures
/// concurrentes et les erreurs Windows `ERROR_SHARING_VIOLATION` / `ERROR_ACCESS_DENIED`
/// lors d'un `rename` pendant qu'une lecture est en cours.
static STORE_LOCK: Mutex<()> = Mutex::new(());
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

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

    /// Liste triée strictement du **plus récent au plus ancien** (`last_opened` décroissant).
    /// Les favoris ont leur propre onglet « Favoris » et conservent leur étoile sans jamais
    /// épingler un ancien fichier au sommet des « Récents ».
    /// Un fichier illisible ou absent donne une liste vide (jamais d'erreur bloquante).
    pub fn list(&self) -> Vec<RecentFile> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.read_unlocked()
    }

    /// Ajoute ou rafraîchit `path` en tête de l'historique.
    pub fn touch(&self, path: impl AsRef<Path>, page_count: u32) -> Result<RecentFile> {
        let path = path.as_ref();
        let meta = std::fs::metadata(path).map_err(io_err(path))?;
        let key = normalize(path);

        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut items = self.read_unlocked();
        let favorite = items.iter().any(|r| normalize(Path::new(&r.path)) == key && r.favorite);
        let prev_max = items.iter().map(|r| r.last_opened).max().unwrap_or(0);
        items.retain(|r| normalize(Path::new(&r.path)) != key);
        // Garantit que le fichier qu'on vient d'ouvrir passe strictement en tête même si deux
        // ouvertures surviennent dans la même seconde, sans dériver si l'horloge système recule.
        let cur = now();
        let ts = if prev_max >= cur && prev_max <= cur + 10 { prev_max + 1 } else { cur };
        let entry = RecentFile {
            path: path.to_string_lossy().into_owned(),
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size_bytes: meta.len(),
            page_count,
            last_opened: ts,
            favorite,
        };
        items.insert(0, entry.clone());
        self.save_unlocked(items)?;
        Ok(entry)
    }

    pub fn set_favorite(&self, path: &str, favorite: bool) -> Result<()> {
        let key = normalize(Path::new(path));
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut items = self.read_unlocked();
        for r in items.iter_mut().filter(|r| normalize(Path::new(&r.path)) == key) {
            r.favorite = favorite;
        }
        self.save_unlocked(items)
    }

    pub fn remove(&self, path: &str) -> Result<()> {
        let key = normalize(Path::new(path));
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut items = self.read_unlocked();
        items.retain(|r| normalize(Path::new(&r.path)) != key);
        self.save_unlocked(items)
    }

    /// Efface l'historique mais garde les favoris.
    pub fn clear(&self) -> Result<()> {
        let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let items = self.read_unlocked().into_iter().filter(|r| r.favorite).collect();
        self.save_unlocked(items)
    }

    fn read_unlocked(&self) -> Vec<RecentFile> {
        let mut items: Vec<RecentFile> = std::fs::read(&self.file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        items.sort_by(|a, b| b.last_opened.cmp(&a.last_opened));
        items
    }

    fn save_unlocked(&self, mut items: Vec<RecentFile>) -> Result<()> {
        items.sort_by(|a, b| b.last_opened.cmp(&a.last_opened));
        let mut kept_non_fav = 0usize;
        items.retain(|r| {
            if r.favorite {
                return true;
            }
            kept_non_fav += 1;
            kept_non_fav <= MAX_RECENTS
        });
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        let json = serde_json::to_vec_pretty(&items).map_err(|e| DawalError::Render(e.to_string()))?;

        // Écriture atomique avec nom temporaire unique + plusieurs essais sous Windows
        // (un antivirus ou l'indexeur peut brièvement verrouiller `recents.json`).
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let tmp = self.file.with_extension(format!("json.{pid}.{seq}.tmp"));
        std::fs::write(&tmp, &json).map_err(io_err(&tmp))?;

        let mut last_err = None;
        for attempt in 0..6 {
            match std::fs::rename(&tmp, &self.file) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 5 {
                        std::thread::sleep(Duration::from_millis(15 * (attempt + 1) as u64));
                    }
                }
            }
        }
        // Ultime repli sous Windows si le renommage reste bloqué par un verrou externe :
        // écriture directe dans `recents.json` pour ne JAMAIS perdre l'historique.
        let _ = std::fs::remove_file(&tmp);
        if std::fs::write(&self.file, &json).is_ok() {
            return Ok(());
        }
        Err(io_err(&self.file)(last_err.unwrap()))
    }
}

/// Windows ne tient pas compte de la casse ni du séparateur (`/` vs `\`).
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
        store.touch(&a, 3).unwrap(); // pas de doublon, passe strictement en tête
        let l = store.list();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].name, "a.pdf");
        assert_eq!(l[1].name, "b.pdf");
        assert_eq!(l[1].size_bytes, 2);
        // Marquer un ancien fichier en favori ne l'épingle PAS au-dessus du plus récent dans « Récents ».
        store.set_favorite(&b.to_string_lossy(), true).unwrap();
        let l = store.list();
        assert_eq!(l[0].name, "a.pdf");
        assert_eq!(l[1].name, "b.pdf");
        assert!(l[1].favorite);
        // Mais `clear()` préserve toujours les favoris.
        store.clear().unwrap();
        let l = store.list();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].name, "b.pdf");
        assert!(l[0].favorite);
        store.remove(&b.to_string_lossy()).unwrap();
        assert!(store.list().is_empty());
    }

    #[test]
    fn concurrent_touches_never_lose_entries() {
        let dir = tempfile::tempdir().unwrap();
        let json_path = dir.path().join("recents.json");
        let mut files = Vec::new();
        for i in 0..16 {
            let p = dir.path().join(format!("doc_{i:02}.pdf"));
            std::fs::write(&p, format!("pdf-{i}")).unwrap();
            files.push(p);
        }
        std::thread::scope(|s| {
            for (i, p) in files.iter().enumerate() {
                let jp = json_path.clone();
                s.spawn(move || {
                    let st = RecentStore::new(&jp);
                    let _ = st.list();
                    st.touch(p, (i + 1) as u32).expect("concurrent touch must succeed");
                    let _ = st.list();
                });
            }
        });
        let final_list = RecentStore::new(&json_path).list();
        assert_eq!(final_list.len(), 16, "aucun fichier ne doit être perdu en écriture concurrente");
    }

    #[test]
    fn corrupt_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("r.json");
        std::fs::write(&f, b"{pas du json").unwrap();
        assert!(RecentStore::new(&f).list().is_empty());
    }
}
