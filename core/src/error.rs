use std::path::PathBuf;

/// Erreurs du cœur Dawal. Les messages sont en français car ils remontent jusqu'à l'interface.
#[derive(Debug, thiserror::Error)]
pub enum DawalError {
    #[error("Impossible de lire le fichier « {path} » : {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Le fichier n'est pas un PDF valide ou il est endommagé.")]
    InvalidPdf,
    #[error("Ce PDF est protégé par un mot de passe ou son chiffrement n'est pas pris en charge.")]
    Encrypted,
    #[error("Ce PDF est protégé : saisissez son mot de passe pour l'ouvrir.")]
    PasswordRequired,
    #[error("Mot de passe incorrect.")]
    WrongPassword,
    #[error("Action non autorisée par le propriétaire du document : {0}. Saisissez le mot de passe des droits.")]
    PermissionDenied(String),
    #[error("Ce document ressemble à une pièce d'identité (carte d'identité, passeport, permis…) : Dawal ne réécrit jamais leur texte. La reconnaissance de texte simple (recherche, copie) reste possible.")]
    IdentityDocument,
    #[error("La page {page} n'existe pas (le document a {count} page(s)).")]
    PageOutOfRange { page: usize, count: usize },
    #[error("Plage de pages invalide : « {0} ».")]
    InvalidRange(String),
    #[error("Aucun fichier à traiter.")]
    NothingToDo,
    #[error("Échec du rendu de la page : {0}")]
    Render(String),
    #[error("Intégration système : {0}")]
    System(String),
    #[error("Moteur de rendu indisponible : {0}")]
    EngineUnavailable(String),
    #[error("Recherche invalide : {0}")]
    InvalidQuery(String),
    #[error("Modification impossible : {0}")]
    Edit(String),
    #[error("Erreur de structure PDF : {0}")]
    Structure(#[from] lopdf::Error),
}

pub type Result<T> = std::result::Result<T, DawalError>;

pub(crate) fn io_err(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> DawalError {
    let path = path.into();
    move |source| DawalError::Io { path, source }
}
