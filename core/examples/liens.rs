//! Affiche les liens et signets d'un PDF : `cargo run --example liens -- fichier.pdf`
fn main() {
    let path = std::env::args().nth(1).expect("chemin du PDF");
    let doc = dawal_core::PdfDocument::open(&path).unwrap();
    for l in doc.links().unwrap() {
        println!("p{} [{:.0},{:.0} {:.0}×{:.0}] {:?}{}", l.page + 1, l.rect.x, l.rect.y, l.rect.width, l.rect.height, l.target, if l.detected { " (détecté)" } else { "" });
    }
    for o in doc.outline().unwrap() {
        println!("{}{} → {:?}", "  ".repeat(o.level), o.title, o.target);
    }
}
