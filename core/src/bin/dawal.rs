//! Petit outil en ligne de commande pour tester le cœur sans l'interface Flutter.
//!
//!   dawal info    fichier.pdf
//!   dawal render  fichier.pdf <page> sortie.png [echelle]
//!   dawal merge   sortie.pdf a.pdf b.pdf [...]
//!   dawal split   fichier.pdf "1-3,5,8-" dossier_sortie
//!   dawal split-every fichier.pdf <n> dossier_sortie

use dawal_core::*;
use std::process::ExitCode;

fn run(args: &[String]) -> Result<()> {
    let usage = || DawalError::InvalidRange("usage : dawal info|render|merge|split|split-every ...".into());
    match args.first().map(String::as_str) {
        Some("info") => {
            let doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            println!("{} page(s)", doc.page_count());
            for (i, s) in doc.page_sizes().iter().enumerate() {
                println!("  page {} : {:.0} x {:.0} pt", i + 1, s.width, s.height);
            }
        }
        Some("render") => {
            let doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let page: usize = args.get(2).ok_or_else(usage)?.parse().map_err(|_| usage())?;
            let out = args.get(3).ok_or_else(usage)?;
            let scale: f32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(2.0);
            let img = doc.render_page(page.saturating_sub(1), scale)?;
            std::fs::write(out, &img.png).map_err(|source| DawalError::Io { path: out.into(), source })?;
            println!("{} ({} x {} px)", out, img.width, img.height);
        }
        Some("merge") => {
            let out = args.get(1).ok_or_else(usage)?;
            let n = merge_pdfs(&args[2..], out)?;
            println!("{out} : {n} page(s)");
        }
        Some("split") => {
            let input = args.get(1).ok_or_else(usage)?;
            let count = PdfDocument::open(input)?.page_count() as u32;
            let ranges = parse_page_ranges(args.get(2).ok_or_else(usage)?, count)?;
            for p in split_pdf(input, &ranges, args.get(3).ok_or_else(usage)?)? {
                println!("{}", p.display());
            }
        }
        Some("split-every") => {
            let input = args.get(1).ok_or_else(usage)?;
            let n: u32 = args.get(2).ok_or_else(usage)?.parse().map_err(|_| usage())?;
            for p in split_every(input, n, args.get(3).ok_or_else(usage)?)? {
                println!("{}", p.display());
            }
        }
        _ => return Err(usage()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Erreur : {e}");
            ExitCode::FAILURE
        }
    }
}
