//! Petit outil en ligne de commande pour tester le cœur sans l'interface Flutter.
//!
//!   dawal info    fichier.pdf
//!   dawal render  fichier.pdf <page> sortie.png [echelle]
//!   dawal merge   sortie.pdf a.pdf b.pdf [...]
//!   dawal split   fichier.pdf "1-3,5,8-" dossier_sortie
//!   dawal split-every fichier.pdf <n> dossier_sortie
//!   dawal text    fichier.pdf [page]
//!   dawal search  fichier.pdf "requête" [--case] [--word] [--accents] [--regex]
//!   dawal replace fichier.pdf "requête" "remplacement" sortie.pdf [options]
//!   dawal ocr-models [dossier] [--arabe]       (télécharge les modèles OCR, ~31 Mo, +8 Mo arabe)
//!   dawal ocr     fichier.pdf sortie.pdf [pages] [--modifiable]
//!                 (pages : "1-4,6" ; défaut : pages sans texte ; --modifiable : texte réécrit, éditable)
//!   dawal protect fichier.pdf sortie.pdf [--ouverture MDP] [--droits MDP] [--no-print] [--low-print]
//!                 [--no-copy] [--no-modify] [--no-annotate] [--no-assemble]   (AES-256)
//!   dawal unprotect fichier.pdf sortie.pdf MDP
//!   dawal security fichier.pdf [MDP]
//!   dawal compress fichier.pdf sortie.pdf [--sans-perte|--equilibre|--maximum] [--sans-metadonnees]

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
        Some("text") => {
            let doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let index = doc.text_index()?;
            let only: Option<usize> = args.get(2).and_then(|p| p.parse().ok());
            for (i, p) in index.pages.iter().enumerate() {
                if only.is_some_and(|o| o != i + 1) {
                    continue;
                }
                println!("--- page {} ---\n{}", i + 1, p.text());
            }
        }
        Some("search") => {
            let doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let hits = doc.search(args.get(2).ok_or_else(usage)?, &options(args), 10_000)?;
            println!("trouvé {} fois", hits.len());
            for h in hits {
                let r = h.rects.first();
                println!(
                    "  p.{} « …{}[{}]{}… » {:?}",
                    h.page + 1,
                    h.before,
                    h.matched,
                    h.after,
                    r.map(|r| (r.x.round(), r.y.round(), r.width.round(), r.height.round()))
                );
            }
        }
        Some("replace") => {
            let mut doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let query = args.get(2).ok_or_else(usage)?;
            let opts = options(args);
            let found = doc.search(query, &opts, 100_000)?.len();
            let sig = doc.signature_info();
            if sig.signed {
                println!("Attention : document signé ({} signature(s)).", sig.signatures);
            }
            let report = doc.replace(query, args.get(3).ok_or_else(usage)?, &opts, None)?;
            println!(
                "trouvé {found} fois, remplacé {} fois (dont {} avec la police d'origine installée, {} avec une police compatible intégrée, {} en police standard de substitution), pages {:?}",
                report.replaced,
                report.system_font,
                report.compatible_font,
                report.substituted,
                report.pages.iter().map(|p| p + 1).collect::<Vec<_>>()
            );
            doc.save_as(args.get(4).ok_or_else(usage)?)?;
        }
        Some("images") => {
            let doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let text = doc.text_index()?;
            for im in doc.images()? {
                println!(
                    "p.{} {} obj {} : {}x{} px {} — zone ({:.0}, {:.0}) {:.0}x{:.0} pt, {:.0} % de la page",
                    im.page + 1, im.name, im.object.0, im.pixel_width, im.pixel_height, im.filter,
                    im.rect.x, im.rect.y, im.rect.width, im.rect.height, im.coverage * 100.0
                );
            }
            for (i, p) in text.pages.iter().enumerate() {
                if p.chars.iter().all(|c| c.ch.is_whitespace()) {
                    println!("p.{} : aucun texte (page scannée ou image seule → OCR nécessaire)", i + 1);
                }
            }
        }
        Some("replace-image") => {
            let mut doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let obj: u32 = args.get(2).ok_or_else(usage)?.parse().map_err(|_| usage())?;
            let img_path = args.get(3).ok_or_else(usage)?;
            let img = std::fs::read(img_path).map_err(|source| DawalError::Io { path: img_path.into(), source })?;
            doc.replace_image((obj, 0), &img)?;
            doc.save_as(args.get(4).ok_or_else(usage)?)?;
            println!("image remplacée");
        }
        #[cfg(feature = "ocr")]
        Some("ocr-models") => {
            let dir = args.get(1).map(std::path::PathBuf::from);
            // « dawal ocr-models [dossier] [--arabe] »
            let arabic = args.iter().any(|a| a == "--arabe" || a == "--arabic");
            let dir = dir.filter(|d| !d.as_os_str().to_string_lossy().starts_with("--"));
            let packs: &[OcrPack] = if arabic { &[OcrPack::Base, OcrPack::Arabic] } else { &[OcrPack::Base] };
            println!("Modèles OCR (PaddleOCR) :");
            for m in OCR_MODELS.iter().filter(|m| packs.contains(&m.pack)) {
                println!("  {} ({:.1} Mo) ← {}", m.name, m.size as f64 / 1e6, m.url);
            }
            let mut last = String::new();
            let dir = download_ocr_packs(dir.as_deref(), packs, &mut |name, got, total| {
                let line = format!("  {name} : {:.1} / {:.1} Mo", got as f64 / 1e6, total as f64 / 1e6);
                if line != last {
                    eprint!("\r{line}   ");
                    last = line;
                }
            })?;
            eprintln!();
            println!("Modèles prêts dans {}", dir.display());
        }
        #[cfg(feature = "ocr")]
        Some("ocr") => {
            let mut doc = PdfDocument::open(args.get(1).ok_or_else(usage)?)?;
            let out = args.get(2).ok_or_else(usage)?;
            let mode = if args.iter().any(|a| a == "--modifiable") { OcrMode::Editable } else { OcrMode::Searchable };
            let pages: Option<Vec<usize>> = match args.get(3).filter(|a| !a.starts_with("--")) {
                Some(spec) => Some(
                    parse_page_ranges(spec, doc.page_count() as u32)?
                        .iter()
                        .flat_map(|r| (r.start..=r.end).map(|p| p as usize - 1))
                        .collect(),
                ),
                None => None,
            };
            let start = std::time::Instant::now();
            let mut progress = |done: usize, total: usize| eprintln!("  OCR : page {done}/{total}");
            let report = doc.ocr_pages_with(pages.as_deref(), mode, Some(&mut progress))?;
            for p in &report.pages {
                println!("--- page {} : {} mot(s), {} ms ---\n{}", p.page + 1, p.words.len(), p.millis, p.text());
            }
            println!(
                "{} page(s), {} mot(s), confiance moyenne {:.0} %, {:.1} s",
                report.pages_done.len(),
                report.words,
                report.mean_confidence * 100.0,
                start.elapsed().as_secs_f32()
            );
            doc.save_as(out)?;
            println!("→ {out}");
        }
        Some("protect") => {
            let input = args.get(1).ok_or_else(usage)?;
            let out = args.get(2).ok_or_else(usage)?;
            let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
            let has = |f: &str| args.iter().any(|a| a == f);
            let permissions = PdfPermissions {
                print: !has("--no-print"),
                print_high_quality: !has("--no-print") && !has("--low-print"),
                modify: !has("--no-modify"),
                copy: !has("--no-copy"),
                annotate: !has("--no-annotate"),
                fill_forms: !has("--no-annotate"),
                assemble: !has("--no-assemble"),
            };
            let data = std::fs::read(input).map_err(|source| DawalError::Io { path: input.into(), source })?;
            let options = ProtectOptions {
                open_password: value("--ouverture"),
                owner_password: value("--droits"),
                permissions: Some(permissions),
            };
            let bytes = protect_pdf(&data, &options)?;
            std::fs::write(out, bytes).map_err(|source| DawalError::Io { path: out.into(), source })?;
            println!("protégé (AES 256 bits) → {out}");
        }
        Some("unprotect") => {
            let input = args.get(1).ok_or_else(usage)?;
            let out = args.get(2).ok_or_else(usage)?;
            let data = std::fs::read(input).map_err(|source| DawalError::Io { path: input.into(), source })?;
            let bytes = remove_protection(&data, args.get(3).map(String::as_str).unwrap_or(""))?;
            std::fs::write(out, bytes).map_err(|source| DawalError::Io { path: out.into(), source })?;
            println!("protection retirée → {out}");
        }
        Some("security") => {
            let doc = PdfDocument::open_with_password(
                args.get(1).ok_or_else(usage)?,
                args.get(2).map(String::as_str),
                EnginePreference::Auto,
            )?;
            let s = doc.security();
            if !s.encrypted {
                println!("non protégé");
            } else {
                let p = s.permissions;
                println!("chiffrement : {}", s.method);
                println!("mot de passe d'ouverture : {}", if s.open_password { "oui" } else { "non" });
                println!("droits du propriétaire : {}", if s.owner { "oui" } else { "non" });
                println!(
                    "impression {} (haute qualité {}), copie {}, modification {}, commentaires {}, formulaires {}, pages {}",
                    p.print, p.print_high_quality, p.copy, p.modify, p.annotate, p.fill_forms, p.assemble
                );
                println!("{} page(s)", doc.page_count());
            }
        }
        Some("compress") => {
            let input = args.get(1).ok_or_else(usage)?;
            let out = args.get(2).ok_or_else(usage)?;
            let level = if args.iter().any(|a| a == "--sans-perte") {
                CompressLevel::Lossless
            } else if args.iter().any(|a| a == "--maximum") {
                CompressLevel::Strong
            } else {
                CompressLevel::Balanced
            };
            let strip_metadata = args.iter().any(|a| a == "--sans-metadonnees");
            let report = compress_pdf(input, out, &CompressOptions { level, strip_metadata })?;
            println!(
                "{} → {} (-{:.1} %, {} image(s) optimisée(s), {} doublon(s), {} flux)",
                report.original_bytes,
                report.compressed_bytes,
                report.saved_percent(),
                report.images_optimized,
                report.duplicates_removed,
                report.streams_recompressed
            );
        }
        _ => return Err(usage()),
    }
    Ok(())
}

fn options(args: &[String]) -> SearchOptions {
    let has = |f: &str| args.iter().any(|a| a == f);
    SearchOptions { case_sensitive: has("--case"), whole_word: has("--word"), match_accents: has("--accents"), regex: has("--regex"), preserve_case: !has("--keep") }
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
