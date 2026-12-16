//! Organisation des pages d'un PDF : réordonner, supprimer, pivoter, dupliquer,
//! extraire, insérer des pages d'autres PDF ou des pages vierges.

use std::collections::HashSet;
use std::path::Path;

use lopdf::{Dictionary, Document, Error as LoError, Object, ObjectId};

use crate::error::{DawalError, Result, io_err};

/// Attributs de page héritables (ISO 32000-1 §7.7.3.4) à matérialiser avant détachement.
const INHERITABLE: [&[u8]; 4] = [b"MediaBox", b"CropBox", b"Resources", b"Rotate"];

/// Origine d'une page dans le document final.
#[derive(Debug, Clone, PartialEq)]
pub enum PageSource {
    /// Page existante (`page_index` 0-indexée) dans le document `sources[source_index]`.
    Existing { source_index: usize, page_index: usize },
    /// Page vierge de dimensions `width × height` en points PDF (ex. A4 = 595 × 842).
    Blank { width: f32, height: f32 },
}

/// Spécification d'une page du document réorganisé.
#[derive(Debug, Clone, PartialEq)]
pub struct PageSpec {
    pub source: PageSource,
    /// Rotation supplémentaire à appliquer, en degrés (multiple de 90 : 0, 90, 180, 270, -90…).
    pub rotate_delta: i32,
}

impl PageSpec {
    pub fn existing(source_index: usize, page_index: usize) -> Self {
        Self { source: PageSource::Existing { source_index, page_index }, rotate_delta: 0 }
    }

    pub fn existing_rotated(source_index: usize, page_index: usize, rotate_delta: i32) -> Self {
        Self { source: PageSource::Existing { source_index, page_index }, rotate_delta }
    }

    pub fn blank(width: f32, height: f32) -> Self {
        Self { source: PageSource::Blank { width, height }, rotate_delta: 0 }
    }
}

fn load_unencrypted(bytes: &[u8]) -> Result<Document> {
    let doc = Document::load_mem(bytes).map_err(|e| match e {
        LoError::Decryption(_) | LoError::InvalidPassword => DawalError::Encrypted,
        other => DawalError::Structure(other),
    })?;
    if doc.is_encrypted() || doc.encryption_state.is_some() {
        return Err(DawalError::Encrypted);
    }
    Ok(doc)
}

fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page_id;
    let mut seen = HashSet::new();
    while seen.insert(current) {
        let node = doc.get_dictionary(current).ok()?;
        if let Ok(value) = node.get(key) {
            match doc.dereference(value) {
                Ok((_, Object::Null)) | Err(_) => {}
                Ok(_) => return Some(value.clone()),
            }
        }
        current = node.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn materialize_inherited(doc: &mut Document) {
    for page_id in doc.get_pages().into_values() {
        let mut values: Vec<(&[u8], Object)> = Vec::new();
        for key in INHERITABLE {
            if let Some(v) = inherited(doc, page_id, key) {
                values.push((key, v));
            }
        }
        if let Ok(page) = doc.get_dictionary_mut(page_id) {
            for (k, v) in values {
                page.set(k, v);
            }
        }
    }
}

/// Construit un nouveau PDF en mémoire à partir des documents `sources` selon le plan `plan`.
///
/// Permet en une seule passe propre : réordonner, supprimer (en omettant), pivoter,
/// dupliquer (même page citée plusieurs fois), extraire un sous-ensemble, insérer des
/// pages d'autres PDF et insérer des pages vierges.
pub fn organize_pages_bytes(sources: &[Vec<u8>], plan: &[PageSpec]) -> Result<Vec<u8>> {
    if plan.is_empty() {
        return Err(DawalError::NothingToDo);
    }

    // Validation des paramètres avant de charger / modifier quoi que ce soit.
    let mut needed_sources: HashSet<usize> = HashSet::new();
    for spec in plan {
        if spec.rotate_delta % 90 != 0 {
            return Err(DawalError::Edit(format!(
                "rotation invalide ({}°) : utilisez un multiple de 90°",
                spec.rotate_delta
            )));
        }
        match spec.source {
            PageSource::Existing { source_index, .. } => {
                if source_index >= sources.len() {
                    return Err(DawalError::Edit(format!("document source #{source_index} introuvable")));
                }
                needed_sources.insert(source_index);
            }
            PageSource::Blank { width, height } => {
                if !width.is_finite() || !height.is_finite() || !(10.0..=14_400.0).contains(&width) || !(10.0..=14_400.0).contains(&height) {
                    return Err(DawalError::Edit("dimensions de page vierge invalides".into()));
                }
            }
        }
    }

    // Charge uniquement les documents réellement utilisés dans le plan, matérialise leurs
    // attributs hérités et renumérote leurs objets sans collision.
    let mut out = Document::with_version("1.7");
    let pages_id = out.new_object_id();
    let mut max_id = out.max_id + 1;

    // Pour chaque source chargée : liste ordonnée des (ObjectId, Dictionary) de ses pages.
    let mut source_pages: Vec<Option<Vec<(ObjectId, Dictionary)>>> = vec![None; sources.len()];

    for src_idx in 0..sources.len() {
        if !needed_sources.contains(&src_idx) {
            continue;
        }
        let mut doc = load_unencrypted(&sources[src_idx])?;
        materialize_inherited(&mut doc);
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;

        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let mut page_dicts = Vec::with_capacity(page_ids.len());
        for pid in &page_ids {
            if let Some(Object::Dictionary(dict)) = doc.objects.remove(pid) {
                page_dicts.push((*pid, dict));
            }
        }
        for (id, object) in doc.objects {
            match object.type_name().unwrap_or(b"") {
                b"Catalog" | b"Pages" | b"Outlines" | b"Outline" => {}
                _ => {
                    out.objects.insert(id, object);
                }
            }
        }
        source_pages[src_idx] = Some(page_dicts);
    }

    // Mettre à jour max_id avant d'allouer de nouveaux objets (pages dupliquées ou vierges).
    out.max_id = out.objects.keys().map(|(id, _)| *id).max().unwrap_or(pages_id.0).max(max_id);

    let mut used_page_ids: HashSet<ObjectId> = HashSet::new();
    let mut kids: Vec<Object> = Vec::with_capacity(plan.len());

    for spec in plan {
        match spec.source {
            PageSource::Existing { source_index, page_index } => {
                let pages = source_pages[source_index]
                    .as_ref()
                    .ok_or_else(|| DawalError::Edit(format!("document source #{source_index} introuvable")))?;
                let (orig_id, orig_dict) = pages
                    .get(page_index)
                    .ok_or(DawalError::PageOutOfRange { page: page_index + 1, count: pages.len() })?;

                let mut dict = orig_dict.clone();
                dict.set("Parent", Object::Reference(pages_id));
                // Retire `/StructParents` car l'arbre de structure n'est pas repris après réorganisation.
                dict.remove(b"StructParents");

                let current_rot = dict
                    .get_deref(b"Rotate", &out)
                    .and_then(Object::as_i64)
                    .unwrap_or(0);
                let new_rot = (current_rot + spec.rotate_delta as i64).rem_euclid(360);
                if new_rot == 0 {
                    dict.remove(b"Rotate");
                } else {
                    dict.set("Rotate", Object::Integer(new_rot));
                }

                // Si la même page source est dupliquée, allouer un nouvel ObjectId distinct
                // pour que chaque copie ait ses propres attributs (rotation, etc.).
                let target_id = if used_page_ids.insert(*orig_id) {
                    out.objects.insert(*orig_id, Object::Dictionary(dict));
                    *orig_id
                } else {
                    // Si la page porte des annotations (tableau direct ou référence indirecte),
                    // on les clone pour mettre à jour `/P` vers la nouvelle page (ISO 32000-1 §12.5.2).
                    if let Ok(Object::Array(annots)) = dict.get_deref(b"Annots", &out).cloned() {
                        let new_page_id = out.new_object_id();
                        let mut cloned_annots = Vec::with_capacity(annots.len());
                        for a in annots {
                            match a {
                                Object::Reference(aid) => {
                                    if let Ok(Object::Dictionary(mut adict)) = out.get_object(aid).cloned() {
                                        adict.set("P", Object::Reference(new_page_id));
                                        let new_aid = out.add_object(Object::Dictionary(adict));
                                        cloned_annots.push(Object::Reference(new_aid));
                                    } else {
                                        cloned_annots.push(Object::Reference(aid));
                                    }
                                }
                                Object::Dictionary(mut adict) => {
                                    if adict.has(b"P") {
                                        adict.set("P", Object::Reference(new_page_id));
                                    }
                                    cloned_annots.push(Object::Dictionary(adict));
                                }
                                other => cloned_annots.push(other),
                            }
                        }
                        dict.set("Annots", Object::Array(cloned_annots));
                        out.objects.insert(new_page_id, Object::Dictionary(dict));
                        new_page_id
                    } else {
                        out.add_object(Object::Dictionary(dict))
                    }
                };
                kids.push(Object::Reference(target_id));
            }
            PageSource::Blank { width, height } => {
                let rot = (spec.rotate_delta as i64).rem_euclid(360);
                let mut dict = Dictionary::from_iter(vec![
                    ("Type", Object::Name(b"Page".to_vec())),
                    ("Parent", Object::Reference(pages_id)),
                    (
                        "MediaBox",
                        Object::Array(vec![
                            Object::Integer(0),
                            Object::Integer(0),
                            Object::Real(width as f64),
                            Object::Real(height as f64),
                        ]),
                    ),
                    ("Resources", Object::Dictionary(Dictionary::new())),
                ]);
                if rot != 0 {
                    dict.set("Rotate", Object::Integer(rot));
                }
                let blank_id = out.add_object(Object::Dictionary(dict));
                kids.push(Object::Reference(blank_id));
            }
        }
    }

    let count = kids.len() as i64;
    out.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Pages".to_vec())),
            ("Kids", Object::Array(kids)),
            ("Count", Object::Integer(count)),
        ])),
    );
    out.max_id = out.objects.keys().map(|(id, _)| *id).max().unwrap_or(0);
    let catalog_id = out.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(pages_id)),
    ]));
    out.trailer.set("Root", catalog_id);

    out.prune_objects();
    out.renumber_objects();
    out.compress();

    let mut buf = Vec::new();
    out.save_to(&mut buf).map_err(|e| DawalError::Edit(format!("enregistrement impossible : {e}")))?;
    Ok(buf)
}

/// Variante fichiers de [`organize_pages_bytes`] : ne lit sur disque que les fichiers
/// réellement référencés dans `plan`, et les charge en mémoire avant d'écrire `output`
/// (sûr même si `output` écrase l'un des fichiers d'entrée). Renvoie le nombre de pages.
pub fn organize_pages<P: AsRef<Path>>(
    sources: &[P],
    plan: &[PageSpec],
    output: impl AsRef<Path>,
) -> Result<usize> {
    let needed: HashSet<usize> = plan
        .iter()
        .filter_map(|s| match s.source {
            PageSource::Existing { source_index, .. } => Some(source_index),
            PageSource::Blank { .. } => None,
        })
        .collect();
    let mut raw: Vec<Vec<u8>> = Vec::with_capacity(sources.len());
    for (idx, p) in sources.iter().enumerate() {
        if needed.contains(&idx) {
            let p = p.as_ref();
            raw.push(std::fs::read(p).map_err(io_err(p))?);
        } else {
            raw.push(Vec::new());
        }
    }
    let bytes = organize_pages_bytes(&raw, plan)?;
    let output = output.as_ref();
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    std::fs::write(output, &bytes).map_err(io_err(output))?;
    Ok(plan.len())
}
