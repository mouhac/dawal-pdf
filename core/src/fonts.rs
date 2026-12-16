//! Polices installées sur l'ordinateur, pour écrire un texte de remplacement avec la
//! **police d'origine** du PDF (comme Acrobat Pro) quand le sous-ensemble intégré au
//! fichier ne contient pas les lettres voulues.
//!
//! 1. [`FontRequest::from_pdf_font`] lit ce que le PDF dit de sa police (`/BaseFont`,
//!    `/FontDescriptor` : `/FontName`, `/FontFamily`, `/Flags`, `/FontWeight`, `/ItalicAngle`) ;
//! 2. [`find_system_font`] cherche la même police parmi les polices installées (nom
//!    PostScript d'abord, puis famille + graisse + style) et vérifie que sa licence permet
//!    l'intégration (champ `fsType` de la table OS/2) ;
//! 3. [`EmbedPlan`] regroupe les glyphes nécessaires puis construit une police
//!    Type0 / CIDFont / Identity-H avec un **sous-ensemble** (crate `subsetter`), ses
//!    largeurs `/W` et une table `/ToUnicode` pour que la recherche et le copier-coller
//!    fonctionnent.
//!
//! Mise en forme simple : un caractère → un glyphe (suffisant pour le latin, accents
//! compris après normalisation NFC). Une vraie mise en forme (ligatures, crénage,
//! écritures complexes) pourra passer plus tard par `harfrust`.
//!
//! Dossiers de polices : ceux du système (sous Windows `C:\Windows\Fonts` et le dossier
//! de polices de l'utilisateur), plus ceux de la variable d'environnement `DAWAL_FONT_DIR`
//! (liste de dossiers séparés comme `PATH`). `DAWAL_SYSTEM_FONTS=0` ignore les polices du
//! système (tests reproductibles).
//!
//! Polices intégrées (fonctionnalité `bundled-fonts`) : si la police d'origine n'est pas
//! installée, on prend une police libre **métriquement compatible** livrée avec Dawal
//! (Carlito pour Calibri, Arimo pour Arial…, voir `core/fonts/README.md`), puis celle de la
//! même catégorie (sans empattement, avec empattement, chasse fixe). Les polices standard
//! PDF (Helvetica…) ne servent plus qu'en dernier recours. `DAWAL_BUNDLED_FONTS=0` les
//! désactive.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};
use subsetter::GlyphRemapper;
use unicode_normalization::UnicodeNormalization;

/// Ce que le PDF nous apprend de la police à retrouver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontRequest {
    /// Noms PostScript candidats, normalisés (minuscules, lettres et chiffres seulement).
    ps_names: Vec<String>,
    /// Noms de famille candidats, normalisés.
    families: Vec<String>,
    /// Famille + style collés (« calibrilight »), pour les familles nommées par style.
    family_with_style: Option<String>,
    weight: u16,
    italic: bool,
    /// Drapeau « Serif » du descripteur (repris dans le descripteur de la nouvelle police).
    serif: bool,
    /// Catégorie générale, pour le dernier recours parmi les polices intégrées.
    category: Category,
}

/// Grande famille d'une police.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Category {
    Sans,
    Serif,
    Mono,
}

impl Category {
    /// Devine la catégorie d'après le nom (« Garamond » → avec empattement…).
    pub(crate) fn from_name(name: &str) -> Self {
        let n = name.to_ascii_lowercase();
        let n = n.split_once('+').map_or(n.as_str(), |(_, r)| r);
        const SERIF: [&str; 14] = [
            "times", "minion", "garamond", "georgia", "cambria", "serif", "antiqua", "palatino", "bookman", "century",
            "caslon", "baskerville", "roman", "tinos",
        ];
        const MONO: [&str; 6] = ["courier", "mono", "consolas", "menlo", "cousine", "typewriter"];
        if MONO.iter().any(|m| n.contains(m)) {
            Self::Mono
        } else if n.contains("centurygothic") || n.contains("century gothic") {
            Self::Sans
        } else if SERIF.iter().any(|m| n.contains(m)) && !n.contains("sans") {
            Self::Serif
        } else {
            Self::Sans
        }
    }
}

/// Polices intégrées métriquement compatibles : familles d'origine (clés normalisées) →
/// famille intégrée.
const COMPATIBLE: &[(&[&str], &str)] = &[
    (&["calibri"], "Carlito"),
    (&["cambria"], "Caladea"),
    (&["arial", "helvetica", "liberationsans", "nimbussans", "nimbussansl", "texgyreheros", "arimo"], "Arimo"),
    (
        &["timesnewroman", "times", "timesroman", "liberationserif", "nimbusroman", "nimbusromanno9l", "texgyretermes", "tinos"],
        "Tinos",
    ),
    (&["couriernew", "courier", "liberationmono", "nimbusmono", "nimbusmonops", "nimbusmonol", "texgyrecursor", "cousine"], "Cousine"),
    (&["arialnarrow", "helveticanarrow", "liberationsansnarrow", "nimbussansnarrow"], "TeX Gyre Heros Cn"),
    (&["palatinolinotype", "palatino", "bookantiqua", "p052", "urwpalladio", "urwpalladiol"], "TeX Gyre Pagella"),
    (&["bookmanoldstyle", "bookman", "itcbookman", "urwbookman", "urwbookmanl"], "TeX Gyre Bonum"),
    (&["centuryschoolbook", "newcenturyschoolbook", "c059", "centuryschl"], "TeX Gyre Schola"),
    (&["centurygothic", "itcavantgardegothic", "avantgarde", "avantgardegothic", "urwgothic", "urwgothicl"], "TeX Gyre Adventor"),
];

/// Famille intégrée compatible avec l'une des familles demandées.
fn compatible_family(families: &[String], family_with_style: Option<&String>) -> Option<&'static str> {
    // « arialnarrow » doit l'emporter sur « arial » : on teste d'abord la famille avec style.
    let mut keys: Vec<&str> = family_with_style.map(String::as_str).into_iter().collect();
    keys.extend(families.iter().map(String::as_str));
    keys.iter().find_map(|k| COMPATIBLE.iter().find(|(names, _)| names.contains(k)).map(|(_, f)| *f))
}

/// Normalise un nom pour la comparaison : minuscules, lettres et chiffres seulement.
fn key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Retire le préfixe de sous-ensemble « ABCDEF+ ».
pub(crate) fn strip_subset_prefix(name: &str) -> &str {
    let b = name.as_bytes();
    if b.len() > 7 && b[6] == b'+' && b[..6].iter().all(u8::is_ascii_uppercase) { &name[7..] } else { name }
}

/// Retire les suffixes de fabricant des noms PostScript (« ArialMT », « TimesNewRomanPSMT »).
fn strip_vendor_suffix(k: &str) -> &str {
    for suffix in ["psmt", "mt", "ps"] {
        if let Some(rest) = k.strip_suffix(suffix)
            && rest.len() >= 3
        {
            return rest;
        }
    }
    k
}

/// Graisse (100 à 900) déduite d'un nom de style, si on la reconnaît.
fn weight_from_style(style: &str) -> Option<u16> {
    let s = key(style);
    let table: [(&str, u16); 16] = [
        ("extralight", 200),
        ("ultralight", 200),
        ("semibold", 600),
        ("demibold", 600),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("hairline", 100),
        ("thin", 100),
        ("light", 300),
        ("medium", 500),
        ("demi", 600),
        ("bold", 700),
        ("heavy", 800),
        ("black", 900),
        ("book", 400),
        ("regular", 400),
    ];
    table.iter().find(|(w, _)| s.contains(w)).map(|(_, v)| *v)
}

fn italic_from_style(style: &str) -> bool {
    let s = key(style);
    s.contains("italic") || s.contains("oblique") || s == "it" || (s.ends_with("it") && weight_from_style(&s[..s.len() - 2]).is_some())
}

/// Sépare « Calibri-Bold », « Arial,BoldItalic », « TimesNewRomanPS-BoldMT » en (famille, style).
fn split_name(name: &str) -> (&str, &str) {
    match name.find([',', '-']) {
        Some(i) => (&name[..i], &name[i + 1..]),
        None => (name, ""),
    }
}

/// Lit une chaîne PDF de texte (UTF-16BE avec BOM ou PDFDocEncoding ≈ Latin-1).
fn pdf_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        bytes.iter().map(|&b| b as char).collect()
    }
}

impl FontRequest {
    pub(crate) fn is_bold(&self) -> bool {
        self.weight >= 600
    }

    pub(crate) fn is_italic(&self) -> bool {
        self.italic
    }

    pub(crate) fn family_code(&self) -> u8 {
        match self.category {
            Category::Sans => 0,
            Category::Serif => 1,
            Category::Mono => 2,
        }
    }

    /// Construit la demande à partir d'un nom de police seul (« ABCDEF+Calibri-Bold »).
    pub(crate) fn from_name(base: &str) -> Option<Self> {
        Self::build(base, None, None, None, None)
    }

    /// Construit une demande explicite à partir d'une famille choisie par l'utilisateur
    /// et des styles gras / italique.
    pub(crate) fn from_family_style(family: &str, bold: bool, italic: bool) -> Self {
        let fam = family.trim();
        let fam = if fam.is_empty() { "Arial" } else { fam };
        let style = match (bold, italic) {
            (true, true) => "-BoldItalic",
            (true, false) => "-Bold",
            (false, true) => "-Italic",
            (false, false) => "",
        };
        let composed = format!("{fam}{style}");
        let weight = if bold { Some(700.0) } else { Some(400.0) };
        let angle = if italic { Some(-12.0) } else { Some(0.0) };
        Self::build(&composed, Some(fam), None, weight, angle).unwrap_or_else(|| Self {
            ps_names: vec![key(&composed)],
            families: vec![key(fam)],
            family_with_style: None,
            weight: if bold { 700 } else { 400 },
            italic,
            serif: Category::from_name(fam) == Category::Serif,
            category: Category::from_name(fam),
        })
    }

    /// Construit la demande à partir du dictionnaire de police du PDF.
    pub(crate) fn from_pdf_font(doc: &Document, font: &Dictionary) -> Option<Self> {
        let deref_dict = |o: &Object| -> Option<Dictionary> {
            match o {
                Object::Reference(id) => doc.get_dictionary(*id).ok().cloned(),
                Object::Dictionary(d) => Some(d.clone()),
                _ => None,
            }
        };
        // Police Type0 : le descripteur est dans la police descendante.
        let descendant = font
            .get_deref(b"DescendantFonts", doc)
            .and_then(Object::as_array)
            .ok()
            .and_then(|a| a.first())
            .and_then(deref_dict);
        let holder = descendant.as_ref().unwrap_or(font);
        let descriptor = holder.get(b"FontDescriptor").ok().and_then(deref_dict);
        let base = font.get(b"BaseFont").and_then(Object::as_name).ok().map(|n| String::from_utf8_lossy(n).into_owned());
        let d = descriptor.as_ref();
        let font_name =
            d.and_then(|d| d.get(b"FontName").and_then(Object::as_name).ok()).map(|n| String::from_utf8_lossy(n).into_owned());
        let family = d.and_then(|d| match d.get(b"FontFamily") {
            Ok(Object::String(s, _)) => Some(pdf_text(s)),
            Ok(Object::Name(n)) => Some(String::from_utf8_lossy(n).into_owned()),
            _ => None,
        });
        let number = |k: &[u8]| -> Option<f64> {
            d.and_then(|d| d.get(k).ok()).and_then(|o| o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64)))
        };
        let flags = number(b"Flags").map(|f| f as i64);
        let weight = number(b"FontWeight");
        let angle = number(b"ItalicAngle");
        // Le nom du descripteur est le plus fiable (le /BaseFont d'une Type0 porte parfois
        // le nom de l'encodage en suffixe).
        let name = font_name.or(base)?;
        Self::build(&name, family.as_deref(), flags, weight, angle)
    }

    fn build(
        name: &str,
        family: Option<&str>,
        flags: Option<i64>,
        weight: Option<f64>,
        angle: Option<f64>,
    ) -> Option<Self> {
        let name = strip_subset_prefix(name.trim());
        if name.is_empty() {
            return None;
        }
        let (fam, style) = split_name(name);
        let fam_key = key(fam);
        let style_key = strip_vendor_suffix(&key(style)).to_string();

        // « Arial,Bold » et « Arial-Bold » donnent la même clé (ponctuation ignorée).
        let ps_names = vec![key(name)];
        let mut families = Vec::new();
        if let Some(f) = family.map(key).filter(|f| !f.is_empty()) {
            families.push(f);
        }
        for f in [fam_key.clone(), strip_vendor_suffix(&fam_key).to_string()] {
            if !f.is_empty() && !families.contains(&f) {
                families.push(f);
            }
        }
        let family_with_style =
            (!style_key.is_empty() && weight_from_style(&style_key) != Some(400)).then(|| format!("{}{}", families[0], style_key));

        let flags = flags.unwrap_or(0);
        let weight = weight
            .filter(|w| (100.0..=1000.0).contains(w))
            .map(|w| w.round() as u16)
            .or_else(|| weight_from_style(style))
            .unwrap_or(if flags & 0x40000 != 0 { 700 } else { 400 });
        let italic = italic_from_style(style) || angle.is_some_and(|a| a.abs() > 0.1) || flags & 64 != 0;
        let category = if flags & 1 != 0 {
            Category::Mono
        } else {
            match Category::from_name(name) {
                Category::Sans if flags & 2 != 0 => Category::Serif,
                c => c,
            }
        };
        Some(Self { ps_names, families, family_with_style, weight, italic, serif: flags & 2 != 0, category })
    }
}

/// Une police installée, chargée en mémoire et autorisée à l'intégration.
pub(crate) struct SystemFont {
    data: Vec<u8>,
    index: u32,
    post_script_name: String,
    family: String,
    serif: bool,
    cff: bool,
    /// Police compatible livrée avec Dawal (et non la police d'origine installée).
    bundled: bool,
}

impl std::fmt::Debug for SystemFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemFont").field("post_script_name", &self.post_script_name).field("family", &self.family).finish()
    }
}

impl SystemFont {
    fn face(&self) -> Option<ttf_parser::Face<'_>> {
        ttf_parser::Face::parse(&self.data, self.index).ok()
    }

    /// Vrai pour une police compatible livrée avec Dawal, faux pour la police d'origine.
    pub(crate) fn is_bundled(&self) -> bool {
        self.bundled
    }

    /// Nom PostScript de la police installée.
    pub(crate) fn post_script_name(&self) -> &str {
        &self.post_script_name
    }

    /// Glyphe et largeur (millièmes d'em, arrondie) de chaque caractère, ou `None` s'il en
    /// manque un.
    pub(crate) fn glyphs(&self, text: &str) -> Option<Vec<(char, u16, f32)>> {
        let face = self.face()?;
        let upem = face.units_per_em() as f32;
        text.chars()
            .map(|c| {
                let gid = face.glyph_index(c)?;
                if gid.0 == 0 {
                    return None;
                }
                let adv = face.glyph_hor_advance(gid).unwrap_or(0) as f32;
                Some((c, gid.0, (adv * 1000.0 / upem).round()))
            })
            .collect()
    }
}

/// Base des polices installées, chargée une seule fois.
fn database() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        if std::env::var_os("DAWAL_SYSTEM_FONTS").is_none_or(|v| v != "0") {
            db.load_system_fonts();
        }
        if let Some(dirs) = std::env::var_os("DAWAL_FONT_DIR") {
            for dir in std::env::split_paths(&dirs) {
                db.load_fonts_dir(dir);
            }
        }
        if std::env::var_os("DAWAL_BUNDLED_FONTS").is_none_or(|v| v != "0") {
            let ids: Vec<fontdb::ID> = bundled::FILES
                .iter()
                .flat_map(|data| db.load_font_source(fontdb::Source::Binary(Arc::new(*data))))
                .collect();
            let _ = BUNDLED_IDS.set(ids);
        }
        db
    })
}

/// Identifiants des polices intégrées dans la base.
static BUNDLED_IDS: OnceLock<Vec<fontdb::ID>> = OnceLock::new();

fn is_bundled(id: fontdb::ID) -> bool {
    BUNDLED_IDS.get().is_some_and(|ids| ids.contains(&id))
}

/// Polices libres compilées dans le cœur (voir `core/fonts/README.md`).
mod bundled {
    #[cfg(feature = "bundled-fonts")]
    macro_rules! fonts {
        ($($f:literal),* $(,)?) => { &[$(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts/", $f))),*] };
    }

    #[cfg(feature = "bundled-fonts")]
    pub(super) const FILES: &[&[u8]] = fonts![
        "Arimo-Regular.ttf", "Arimo-Bold.ttf", "Arimo-Italic.ttf", "Arimo-BoldItalic.ttf",
        "Tinos-Regular.ttf", "Tinos-Bold.ttf", "Tinos-Italic.ttf", "Tinos-BoldItalic.ttf",
        "Cousine-Regular.ttf", "Cousine-Bold.ttf", "Cousine-Italic.ttf", "Cousine-BoldItalic.ttf",
        "Carlito-Regular.ttf", "Carlito-Bold.ttf", "Carlito-Italic.ttf", "Carlito-BoldItalic.ttf",
        "Caladea-Regular.ttf", "Caladea-Bold.ttf", "Caladea-Italic.ttf", "Caladea-BoldItalic.ttf",
        "texgyreheroscn-regular.otf", "texgyreheroscn-bold.otf", "texgyreheroscn-italic.otf", "texgyreheroscn-bolditalic.otf",
        "texgyrepagella-regular.otf", "texgyrepagella-bold.otf", "texgyrepagella-italic.otf", "texgyrepagella-bolditalic.otf",
        "texgyrebonum-regular.otf", "texgyrebonum-bold.otf", "texgyrebonum-italic.otf", "texgyrebonum-bolditalic.otf",
        "texgyreschola-regular.otf", "texgyreschola-bold.otf", "texgyreschola-italic.otf", "texgyreschola-bolditalic.otf",
        "texgyreadventor-regular.otf", "texgyreadventor-bold.otf", "texgyreadventor-italic.otf", "texgyreadventor-bolditalic.otf",
    ];

    #[cfg(not(feature = "bundled-fonts"))]
    pub(super) const FILES: &[&[u8]] = &[];
}

/// Charge une police de la base et vérifie sa licence d'intégration (OS/2 `fsType`).
fn load_face(id: fontdb::ID, serif: bool) -> Option<Arc<SystemFont>> {
    static LOADED: OnceLock<Mutex<HashMap<fontdb::ID, Option<Arc<SystemFont>>>>> = OnceLock::new();
    let cache = LOADED.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok()?.get(&id) {
        return hit.clone();
    }
    let db = database();
    let info = db.face(id)?;
    let loaded = db
        .with_face_data(id, |data, index| {
            let face = ttf_parser::Face::parse(data, index).ok()?;
            if let Some(os2) = face.tables().os2 {
                // 0x0002 : licence restreinte, intégration interdite. On ne sait intégrer
                // qu'un sous-ensemble de contours : 0x0100 (pas de sous-ensemble) et 0x0200
                // (images seulement) sont donc refusés aussi.
                if os2.permissions() == Some(ttf_parser::Permissions::Restricted)
                    || !os2.is_subsetting_allowed()
                    || !os2.is_outline_embedding_allowed()
                {
                    return None;
                }
            }
            let cff = face.tables().cff.is_some();
            if face.tables().glyf.is_none() && !cff {
                return None; // CFF2 ou police bitmap : non prise en charge.
            }
            Some(SystemFont {
                data: data.to_vec(),
                index,
                post_script_name: info.post_script_name.clone(),
                family: info.families.first().map(|f| f.0.clone()).unwrap_or_default(),
                serif,
                cff,
                bundled: is_bundled(id),
            })
        })
        .flatten()
        .map(Arc::new);
    cache.lock().ok()?.insert(id, loaded.clone());
    loaded
}

fn weight_distance(info: &fontdb::FaceInfo, req: &FontRequest) -> u16 {
    info.weight.0.abs_diff(req.weight)
}

fn is_italic(info: &fontdb::FaceInfo) -> bool {
    info.style != fontdb::Style::Normal
}

/// Liste des familles de polices utilisables dans l'éditeur (polices compatibles intégrées
/// d'abord, puis polices installées sur le système, triées et sans doublons).
pub fn available_font_families() -> Vec<String> {
    const CURATED: &[&str] = &[
        "Arial",
        "Calibri",
        "Times New Roman",
        "Cambria",
        "Courier New",
        "Georgia",
        "Verdana",
        "Palatino",
        "Century Gothic",
        "Century Schoolbook",
        "Bookman",
        "Arial Narrow",
    ];
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &name in CURATED {
        if seen.insert(key(name)) {
            out.push(name.to_string());
        }
    }
    let db = database();
    let mut extra: Vec<String> = Vec::new();
    for info in db.faces() {
        if let Some((fam, _)) = info.families.first() {
            let trimmed = fam.trim();
            if trimmed.is_empty() || trimmed.starts_with('.') {
                continue;
            }
            let k = key(trimmed);
            if !k.is_empty() && seen.insert(k) {
                extra.push(trimmed.to_string());
            }
        }
    }
    extra.sort_by_key(|s| s.to_ascii_lowercase());
    out.extend(extra.into_iter().take(120));
    out
}

/// Cherche parmi les polices installées celle qui correspond à la police du PDF.
/// `None` si elle n'est pas installée ou si sa licence interdit l'intégration.
pub(crate) fn find_system_font(req: &FontRequest) -> Option<Arc<SystemFont>> {
    static FOUND: OnceLock<Mutex<HashMap<String, Option<Arc<SystemFont>>>>> = OnceLock::new();
    let cache_key = format!("{req:?}");
    let cache = FOUND.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok()?.get(&cache_key) {
        return hit.clone();
    }
    let found = lookup(req);
    cache.lock().ok()?.insert(cache_key, found.clone());
    found
}

fn lookup(req: &FontRequest) -> Option<Arc<SystemFont>> {
    let db = database();
    // 1. Nom PostScript identique.
    for info in db.faces() {
        let ps = key(&info.post_script_name);
        if !ps.is_empty() && req.ps_names.contains(&ps) && let Some(font) = load_face(info.id, req.serif) {
            return Some(font);
        }
    }
    // 2. Même famille, puis graisse et style les plus proches.
    let family_match = |info: &fontdb::FaceInfo| {
        info.families.iter().any(|(f, _)| {
            let f = key(f);
            req.families.contains(&f) || req.family_with_style.as_ref() == Some(&f)
        })
    };
    let mut candidates: Vec<&fontdb::FaceInfo> = db
        .faces()
        .filter(|i| family_match(i) && is_italic(i) == req.italic && weight_distance(i, req) <= 150)
        .collect();
    candidates.sort_by_key(|i| {
        let stretch = (i.stretch.to_number() as i32 - fontdb::Stretch::Normal.to_number() as i32).unsigned_abs();
        (weight_distance(i, req), stretch)
    });
    if let Some(font) = candidates.into_iter().find_map(|i| load_face(i.id, req.serif)) {
        return Some(font);
    }
    // 3. Police intégrée métriquement compatible (Carlito pour Calibri…).
    if let Some(family) = compatible_family(&req.families, req.family_with_style.as_ref())
        && let Some(font) = bundled_face(family, req)
    {
        return Some(font);
    }
    // 4. Police intégrée de la même catégorie.
    let family = match req.category {
        Category::Sans => "Arimo",
        Category::Serif => "Tinos",
        Category::Mono => "Cousine",
    };
    bundled_face(family, req)
}

/// Style le plus proche dans une famille intégrée.
fn bundled_face(family: &str, req: &FontRequest) -> Option<Arc<SystemFont>> {
    let db = database();
    let mut faces: Vec<&fontdb::FaceInfo> =
        db.faces().filter(|i| is_bundled(i.id) && i.families.iter().any(|(f, _)| f == family)).collect();
    // Un gras « Semibold » (600) prend le gras, un « Light » (300) le normal.
    faces.sort_by_key(|i| (is_italic(i) != req.italic, weight_distance(i, req)));
    faces.into_iter().find_map(|i| load_face(i.id, req.serif))
}

/// Police intégrée en préparation pour une page : on y ajoute les glyphes au fil des
/// remplacements, puis [`EmbedPlan::build`] écrit le sous-ensemble dans le PDF.
pub(crate) struct EmbedPlan {
    /// Nom de la ressource dans la page (`DawalF1`…).
    pub(crate) resource: Vec<u8>,
    font: Arc<SystemFont>,
    remapper: GlyphRemapper,
    /// Nouveau glyphe → (texte Unicode, largeur en millièmes d'em).
    glyphs: BTreeMap<u16, (char, f32)>,
}

/// Texte encodé pour la police intégrée.
pub(crate) struct EmbeddedText {
    /// Codes sur 2 octets (CID = nouveau numéro de glyphe).
    pub(crate) codes: Vec<u8>,
    /// Largeur de chaque glyphe, en millièmes d'em.
    pub(crate) widths: Vec<f32>,
}

impl EmbedPlan {
    pub(crate) fn new(font: Arc<SystemFont>, resource: Vec<u8>) -> Self {
        Self { resource, font, remapper: GlyphRemapper::new(), glyphs: BTreeMap::new() }
    }

    pub(crate) fn font(&self) -> &SystemFont {
        &self.font
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// Encode `text` ; `None` (sans rien modifier) si un caractère manque dans la police.
    pub(crate) fn encode(&mut self, text: &str) -> Option<EmbeddedText> {
        let text: String = text.nfc().collect();
        let glyphs = self.font.glyphs(&text)?;
        let mut codes = Vec::with_capacity(glyphs.len() * 2);
        let mut widths = Vec::with_capacity(glyphs.len());
        for (c, old, w) in glyphs {
            let new = self.remapper.remap(old);
            self.glyphs.entry(new).or_insert((c, w));
            codes.extend(new.to_be_bytes());
            widths.push(w);
        }
        Some(EmbeddedText { codes, widths })
    }

    /// Étiquette de sous-ensemble (6 majuscules) stable pour un même contenu.
    fn tag(&self) -> String {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.font.post_script_name.hash(&mut h);
        for (g, (c, _)) in &self.glyphs {
            (g, c).hash(&mut h);
        }
        let mut v = h.finish();
        (0..6)
            .map(|_| {
                let c = (b'A' + (v % 26) as u8) as char;
                v /= 26;
                c
            })
            .collect()
    }

    /// Écrit la police (Type0 + CIDFont + descripteur + programme + ToUnicode) dans `doc`
    /// et renvoie l'identifiant du dictionnaire Type0.
    pub(crate) fn build(&self, doc: &mut Document) -> Result<ObjectId, String> {
        let font = &self.font;
        let program = subsetter::subset(&font.data, font.index, &self.remapper).map_err(|e| format!("sous-ensemble : {e}"))?;
        let face = font.face().ok_or("police illisible")?;
        let upem = face.units_per_em() as f64;
        let s = |v: f64| (v * 1000.0 / upem).round();

        let ps: String = {
            let base = if font.post_script_name.is_empty() { font.family.as_str() } else { font.post_script_name.as_str() };
            base.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
        };
        let base_font = format!("{}+{}", self.tag(), ps);

        let mut file_dict = Dictionary::new();
        if font.cff {
            file_dict.set("Subtype", "OpenType");
        } else {
            file_dict.set("Length1", program.len() as i64);
        }
        let mut file = Stream::new(file_dict, program);
        let _ = file.compress();
        let file_id = doc.add_object(file);

        let bbox = face.global_bounding_box();
        let ascent = s(face.ascender() as f64);
        let descent = s(face.descender() as f64);
        let cap = face.capital_height().map(|c| s(c as f64)).unwrap_or((ascent * 0.7).round());
        let weight = face.weight().to_number() as f64;
        let italic_angle = face.italic_angle() as f64;
        let mut flags = 4; // Symbolique : les glyphes sont adressés par CID, pas par un encodage latin.
        if face.is_monospaced() {
            flags |= 1;
        }
        if font.serif {
            flags |= 2;
        }
        if face.is_italic() || italic_angle.abs() > 0.1 {
            flags |= 64;
        }
        let mut descriptor = dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => Object::Name(base_font.clone().into_bytes()),
            "Flags" => flags,
            "FontBBox" => vec![
                Object::Real(s(bbox.x_min as f64)),
                Object::Real(s(bbox.y_min as f64)),
                Object::Real(s(bbox.x_max as f64)),
                Object::Real(s(bbox.y_max as f64)),
            ],
            "ItalicAngle" => Object::Real(italic_angle),
            "Ascent" => Object::Real(ascent),
            "Descent" => Object::Real(descent),
            "CapHeight" => Object::Real(cap),
            "StemV" => Object::Real((10.0 + 220.0 * (weight - 50.0) / 900.0).round()),
        };
        if !font.family.is_empty() {
            descriptor.set("FontFamily", Object::String(font.family.clone().into_bytes(), StringFormat::Literal));
        }
        descriptor.set(if font.cff { "FontFile3" } else { "FontFile2" }, file_id);
        let descriptor_id = doc.add_object(descriptor);

        // Largeurs : séries de glyphes consécutifs « premier [w1 w2 …] ».
        let mut w: Vec<Object> = Vec::new();
        let mut run: Vec<Object> = Vec::new();
        let mut run_start: Option<u16> = None;
        let mut prev: Option<u16> = None;
        for (&g, &(_, width)) in &self.glyphs {
            if prev.is_none_or(|p| p + 1 != g) {
                if let Some(start) = run_start {
                    w.push((start as i64).into());
                    w.push(Object::Array(std::mem::take(&mut run)));
                }
                run_start = Some(g);
            }
            run.push(Object::Real(width as f64));
            prev = Some(g);
        }
        if let Some(start) = run_start {
            w.push((start as i64).into());
            w.push(Object::Array(run));
        }

        let mut cid_font = dictionary! {
            "Type" => "Font",
            "Subtype" => if font.cff { "CIDFontType0" } else { "CIDFontType2" },
            "BaseFont" => Object::Name(base_font.clone().into_bytes()),
            "CIDSystemInfo" => dictionary! {
                "Registry" => Object::string_literal("Adobe"),
                "Ordering" => Object::string_literal("Identity"),
                "Supplement" => 0,
            },
            "FontDescriptor" => descriptor_id,
            "DW" => 0,
            "W" => w,
        };
        if !font.cff {
            cid_font.set("CIDToGIDMap", "Identity");
        }
        let cid_id = doc.add_object(cid_font);

        let mut to_unicode = Stream::new(Dictionary::new(), self.to_unicode().into_bytes());
        let _ = to_unicode.compress();
        let to_unicode_id = doc.add_object(to_unicode);

        Ok(doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "BaseFont" => Object::Name(base_font.into_bytes()),
            "Encoding" => "Identity-H",
            "DescendantFonts" => vec![Object::Reference(cid_id)],
            "ToUnicode" => to_unicode_id,
        }))
    }

    /// CMap ToUnicode : code (= nouveau glyphe) → caractère.
    fn to_unicode(&self) -> String {
        let mut out = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let entries: Vec<_> = self.glyphs.iter().collect();
        for chunk in entries.chunks(100) {
            let _ = writeln!(out, "{} beginbfchar", chunk.len());
            for (g, (c, _)) in chunk {
                let mut buf = [0u16; 2];
                let hex: String = c.encode_utf16(&mut buf).iter().map(|u| format!("{u:04X}")).collect();
                let _ = writeln!(out, "<{g:04X}> <{hex}>");
            }
            out.push_str("endbfchar\n");
        }
        out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_de_polices() {
        let r = FontRequest::from_name("ABCDEF+Calibri-Bold").unwrap();
        assert_eq!(r.families, ["calibri"]);
        assert_eq!(r.weight, 700);
        assert!(!r.italic);

        let r = FontRequest::from_name("ArialMT").unwrap();
        assert_eq!(r.ps_names, ["arialmt"]);
        assert_eq!(r.families, ["arialmt", "arial"]);
        assert_eq!(r.weight, 400);

        let r = FontRequest::from_name("TimesNewRomanPSMT").unwrap();
        assert!(r.families.contains(&"timesnewroman".to_string()));

        let r = FontRequest::from_name("TimesNewRomanPS-BoldItalicMT").unwrap();
        assert!(r.families.contains(&"timesnewroman".to_string()));
        assert_eq!(r.weight, 700);
        assert!(r.italic);

        let r = FontRequest::from_name("Arial,Bold").unwrap();
        assert_eq!(r.ps_names, ["arialbold"]);
        assert_eq!(r.families, ["arial"]);
        assert_eq!(r.weight, 700);

        let r = FontRequest::from_name("XYZABC+MinionPro-Regular").unwrap();
        assert_eq!(r.families, ["minionpro"]);
        assert_eq!(r.weight, 400);
        assert!(!r.italic);
        assert!(FontRequest::from_name("MinionPro-It").unwrap().italic);
        assert!(FontRequest::from_name("MinionPro-BoldIt").unwrap().italic);

        let r = FontRequest::from_name("Calibri-Light").unwrap();
        assert_eq!(r.weight, 300);
        assert_eq!(r.family_with_style.as_deref(), Some("calibrilight"));
    }

    #[test]
    fn polices_compatibles() {
        let fam = |name: &str| {
            let r = FontRequest::from_name(name).unwrap();
            compatible_family(&r.families, r.family_with_style.as_ref())
        };
        assert_eq!(fam("ABCDEF+Calibri-Bold"), Some("Carlito"));
        assert_eq!(fam("Cambria"), Some("Caladea"));
        assert_eq!(fam("ArialMT"), Some("Arimo"));
        assert_eq!(fam("Arial-BoldMT"), Some("Arimo"));
        assert_eq!(fam("TimesNewRomanPS-BoldItalicMT"), Some("Tinos"));
        assert_eq!(fam("CourierNewPSMT"), Some("Cousine"));
        assert_eq!(fam("ArialNarrow-Bold"), Some("TeX Gyre Heros Cn"));
        assert_eq!(fam("PalatinoLinotype-Roman"), Some("TeX Gyre Pagella"));
        assert_eq!(fam("BookmanOldStyle"), Some("TeX Gyre Bonum"));
        assert_eq!(fam("CenturyGothic"), Some("TeX Gyre Adventor"));
        assert_eq!(fam("MinionPro-Regular"), None);

        assert_eq!(FontRequest::from_name("MinionPro-Regular").unwrap().category, Category::Serif);
        assert_eq!(FontRequest::from_name("Consolas").unwrap().category, Category::Mono);
        assert_eq!(FontRequest::from_name("SegoeUI").unwrap().category, Category::Sans);
        assert_eq!(FontRequest::from_name("CenturyGothic").unwrap().category, Category::Sans);
    }

    #[cfg(feature = "bundled-fonts")]
    #[test]
    fn polices_integrees_chargees() {
        // Toutes les polices intégrées doivent être lisibles et autoriser l'intégration.
        for data in bundled::FILES {
            let face = ttf_parser::Face::parse(data, 0).expect("police intégrée lisible");
            let os2 = face.tables().os2.expect("table OS/2");
            assert!(os2.is_subsetting_allowed() && os2.is_outline_embedding_allowed());
            assert!(face.glyph_index('é').is_some() && face.glyph_index('€').is_some());
        }
        assert_eq!(bundled::FILES.len(), 40);
    }
}
