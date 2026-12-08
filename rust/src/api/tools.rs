//! Outils « Acrobat » : fusion et division.

/// Fusionne `inputs` (dans l'ordre) vers `output`. Renvoie le nombre de pages produites.
pub fn merge_pdfs(inputs: Vec<String>, output: String) -> anyhow::Result<u32> {
    Ok(dawal_core::merge_pdfs(&inputs, &output)? as u32)
}

/// Divise selon une saisie du type "1-3, 5, 8-". Renvoie les chemins créés.
pub fn split_pdf_by_ranges(input: String, ranges: String, out_dir: String) -> anyhow::Result<Vec<String>> {
    let count = dawal_core::PdfDocument::open(&input)?.page_count() as u32;
    let ranges = dawal_core::parse_page_ranges(&ranges, count)?;
    Ok(paths(dawal_core::split_pdf(&input, &ranges, &out_dir)?))
}

/// Divise en paquets de `every` pages.
pub fn split_pdf_every(input: String, every: u32, out_dir: String) -> anyhow::Result<Vec<String>> {
    Ok(paths(dawal_core::split_every(&input, every, &out_dir)?))
}

/// Vérifie une saisie de plages sans rien écrire (pour la validation en direct dans l'UI).
#[flutter_rust_bridge::frb(sync)]
pub fn validate_ranges(ranges: String, page_count: u32) -> Option<String> {
    dawal_core::parse_page_ranges(&ranges, page_count).err().map(|e| e.to_string())
}

fn paths(v: Vec<std::path::PathBuf>) -> Vec<String> {
    v.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}
