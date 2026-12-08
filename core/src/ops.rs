//! Opérations de structure : fusion et division.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Document, Error as LoError, Object, ObjectId};

use crate::error::{DawalError, Result, io_err};
use crate::ranges::PageRange;

/// Attributs de page héritables (PDF 32000-1 §7.7.3.4) qu'il faut recopier sur chaque page
/// avant de la détacher de son arbre d'origine.
const INHERITABLE: [&[u8]; 4] = [b"MediaBox", b"CropBox", b"Resources", b"Rotate"];

fn load(path: &Path) -> Result<Document> {
    let bytes = std::fs::read(path).map_err(io_err(path))?;
    load_bytes(&bytes)
}

fn load_bytes(bytes: &[u8]) -> Result<Document> {
    let doc = Document::load_mem(bytes).map_err(|e| match e {
        LoError::Decryption(_) | LoError::InvalidPassword => DawalError::Encrypted,
        other => DawalError::Structure(other),
    })?;
    if doc.is_encrypted() {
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

/// Recopie sur chaque page les attributs hérités de ses ancêtres.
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

/// Fusionne les documents dans l'ordre donné. Les pages gardent leur ordre d'origine.
///
/// Limites connues (squelette) : les signets, formulaires (AcroForm) et la structure
/// balisée des documents sources ne sont pas encore fusionnés.
fn merge_documents(docs: Vec<Document>) -> Result<Document> {
    if docs.is_empty() {
        return Err(DawalError::NothingToDo);
    }
    let mut out = Document::with_version("1.7");
    let pages_id = out.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    let mut max_id = out.max_id + 1;

    for mut doc in docs {
        materialize_inherited(&mut doc);
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;

        // `get_pages` renvoie une BTreeMap indexée par numéro de page : l'ordre est préservé.
        let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();

        // On retire d'abord les pages (dans l'ordre) puis on recopie le reste des objets.
        let mut page_dicts: Vec<(ObjectId, Dictionary)> = Vec::with_capacity(page_ids.len());
        for page_id in &page_ids {
            if let Some(Object::Dictionary(dict)) = doc.objects.remove(page_id) {
                page_dicts.push((*page_id, dict));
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
        for (page_id, mut dict) in page_dicts {
            dict.set("Parent", pages_id);
            out.objects.insert(page_id, Object::Dictionary(dict));
            kids.push(Object::Reference(page_id));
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
    // Important : mettre à jour max_id AVANT add_object, sinon le catalogue écrase un objet existant.
    out.max_id = out.objects.keys().map(|(id, _)| *id).max().unwrap_or(0);
    let catalog_id = out.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Catalog".to_vec())),
        ("Pages", Object::Reference(pages_id)),
    ]));
    out.trailer.set("Root", catalog_id);
    out.renumber_objects();
    Ok(out)
}

/// Fusionne des fichiers PDF (dans l'ordre de la liste) et écrit le résultat dans `output`.
/// Renvoie le nombre de pages du document produit.
pub fn merge_pdfs<P: AsRef<Path>>(inputs: &[P], output: impl AsRef<Path>) -> Result<usize> {
    let docs = inputs.iter().map(|p| load(p.as_ref())).collect::<Result<Vec<_>>>()?;
    let mut merged = merge_documents(docs)?;
    let pages = merged.get_pages().len();
    save(&mut merged, output.as_ref())?;
    Ok(pages)
}

/// Variante en mémoire de [`merge_pdfs`].
pub fn merge_pdfs_bytes(inputs: &[Vec<u8>]) -> Result<Vec<u8>> {
    let docs = inputs.iter().map(|b| load_bytes(b)).collect::<Result<Vec<_>>>()?;
    let mut merged = merge_documents(docs)?;
    let mut buf = Vec::new();
    merged.compress();
    merged.save_to(&mut buf).map_err(io_err("<mémoire>"))?;
    Ok(buf)
}

fn save(doc: &mut Document, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    doc.compress();
    doc.save(path).map_err(io_err(path))?;
    Ok(())
}

/// Extrait les pages d'une plage dans un nouveau document.
fn extract(source: &Document, keep: &BTreeSet<u32>) -> Document {
    let mut doc = source.clone();
    materialize_inherited(&mut doc);
    let total = doc.get_pages().len() as u32;
    let to_delete: Vec<u32> = (1..=total).filter(|n| !keep.contains(n)).collect();
    doc.delete_pages(&to_delete);
    // Les signets peuvent pointer vers des pages supprimées : on les retire pour un fichier propre.
    if let Ok(catalog) = doc.catalog_mut() {
        catalog.remove(b"Outlines");
    }
    doc.prune_objects();
    doc.renumber_objects();
    doc
}

fn stem_of(input: &Path) -> String {
    input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into())
}

/// Divise `input` : un fichier par plage, écrit dans `out_dir`.
/// Les fichiers sont nommés `<nom>_p<début>-<fin>.pdf`. Renvoie les chemins créés.
pub fn split_pdf(
    input: impl AsRef<Path>,
    ranges: &[PageRange],
    out_dir: impl AsRef<Path>,
) -> Result<Vec<PathBuf>> {
    let input = input.as_ref();
    if ranges.is_empty() {
        return Err(DawalError::NothingToDo);
    }
    let source = load(input)?;
    let total = source.get_pages().len() as u32;
    let stem = stem_of(input);
    let mut outputs = Vec::with_capacity(ranges.len());
    for range in ranges {
        if range.end > total {
            return Err(DawalError::PageOutOfRange { page: range.end as usize, count: total as usize });
        }
        let keep: BTreeSet<u32> = range.pages().collect();
        let mut part = extract(&source, &keep);
        let name = if range.start == range.end {
            format!("{stem}_p{}.pdf", range.start)
        } else {
            format!("{stem}_p{}-{}.pdf", range.start, range.end)
        };
        let path = out_dir.as_ref().join(name);
        save(&mut part, &path)?;
        outputs.push(path);
    }
    Ok(outputs)
}

/// Divise `input` en paquets de `every` pages (le dernier peut être plus court).
pub fn split_every(input: impl AsRef<Path>, every: u32, out_dir: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    let input = input.as_ref();
    if every == 0 {
        return Err(DawalError::InvalidRange("0".into()));
    }
    let total = load(input)?.get_pages().len() as u32;
    let ranges = (1..=total)
        .step_by(every as usize)
        .map(|start| PageRange::new(start, (start + every - 1).min(total)))
        .collect::<Result<Vec<_>>>()?;
    split_pdf(input, &ranges, out_dir)
}
