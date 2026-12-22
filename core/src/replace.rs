//! Remplacement de texte directement dans les flux de contenu du PDF.
//!
//! Principe (même logique qu'Acrobat Pro) :
//! 1. on parcourt les opérateurs de chaque page (`Tf`, `Tj`, `TJ`, `'`, `"`) avec lopdf ;
//! 2. chaque chaîne est décodée code par code grâce à l'encodage de la police
//!    (ToUnicode, WinAnsi, Differences…), en gardant le lien code ↔ caractère ;
//! 3. les occurrences sont cherchées avec le même [`Matcher`] que la recherche ;
//! 4. le texte de remplacement est ré-encodé dans la police d'origine si elle contient
//!    tous les glyphes nécessaires (cas des polices sous-ensemble). Sinon, si la même
//!    police est installée sur l'ordinateur, on en intègre un sous-ensemble avec les
//!    lettres manquantes (voir [`crate::fonts`]) : le texte garde l'aspect d'origine. En
//!    dernier recours, le mot est écrit avec une police standard (Helvetica, Times,
//!    Courier) à la même taille, au même endroit ;
//! 5. le résultat est enregistré en **mise à jour incrémentale** : le fichier d'origine
//!    est conservé octet pour octet et les modifications sont ajoutées à la fin. Un PDF
//!    signé garde ainsi sa révision signée intacte (les lecteurs indiquent « modifié après
//!    signature » au lieu d'une signature cassée).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lopdf::content::{Content, Operation};
use lopdf::Encoding;
use lopdf::{dictionary, Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, StringFormat};

use hayro::kurbo::{Affine, Point, Vec2};
use unicode_normalization::UnicodeNormalization;

use crate::error::{DawalError, Result};
use crate::fonts::{EmbedPlan, FontRequest, find_system_font};
use crate::matcher::{Matcher, SearchOptions};

/// Police standard PDF utilisée quand la police d'origine n'a pas les glyphes voulus.
/// On choisit la plus proche : famille (sans empattement, avec, à chasse fixe) et style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Fallback {
    pub(crate) family: u8, // 0 Helvetica, 1 Times, 2 Courier
    pub(crate) bold: bool,
    pub(crate) italic: bool,
}

impl Fallback {
    fn for_base_font(name: &str) -> Self {
        let n = name.to_ascii_lowercase();
        let n = n.split_once('+').map_or(n.as_str(), |(_, r)| r);
        let serif = ["times", "minion", "garamond", "georgia", "cambria", "serif", "antiqua", "palatino", "bookman", "century", "caslon", "baskerville"];
        let mono = ["courier", "mono", "consolas", "menlo"];
        let family = if mono.iter().any(|m| n.contains(m)) {
            2
        } else if serif.iter().any(|m| n.contains(m)) && !n.contains("sans") {
            1
        } else {
            0
        };
        let bold = ["bold", "black", "heavy", "semibold", "demi"].iter().any(|b| n.contains(b));
        let italic = n.contains("italic") || n.contains("oblique");
        Self { family, bold, italic }
    }

    fn base_name(&self) -> &'static str {
        match (self.family, self.bold, self.italic) {
            (1, false, false) => "Times-Roman",
            (1, true, false) => "Times-Bold",
            (1, false, true) => "Times-Italic",
            (1, true, true) => "Times-BoldItalic",
            (2, false, false) => "Courier",
            (2, true, false) => "Courier-Bold",
            (2, false, true) => "Courier-Oblique",
            (2, true, true) => "Courier-BoldOblique",
            (_, false, false) => "Helvetica",
            (_, true, false) => "Helvetica-Bold",
            (_, false, true) => "Helvetica-Oblique",
            (_, true, true) => "Helvetica-BoldOblique",
        }
    }

    fn resource_name(&self) -> Vec<u8> {
        format!("Dawal{}", self.base_name().replace('-', "")).into_bytes()
    }

    /// Largeur approchée en millièmes d'em (métriques Helvetica ajustées par famille).
    pub(crate) fn width(&self, c: char) -> f32 {
        match self.family {
            2 => 600.0,
            1 => times_width(c) * if self.bold { 1.04 } else { 1.0 },
            _ => helvetica_width(c) * if self.bold { 1.06 } else { 1.0 },
        }
    }
}

/// Bilan d'un remplacement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    /// Occurrences remplacées.
    pub replaced: usize,
    /// Dont écrites avec la police d'origine installée sur l'ordinateur (glyphes absents
    /// du sous-ensemble intégré au PDF, ajoutés depuis la police du système).
    pub system_font: usize,
    /// Dont écrites avec une police compatible livrée avec Dawal (mêmes largeurs que la
    /// police d'origine, qui n'est pas installée : Carlito pour Calibri…).
    pub compatible_font: usize,
    /// Dont écrites avec une police standard de substitution (police d'origine ni dans le
    /// PDF ni installée, ou licence interdisant l'intégration).
    pub substituted: usize,
    /// Pages modifiées (à partir de 0).
    pub pages: Vec<usize>,
}

/// Cible d'un remplacement « un par un » : la n-ième occurrence (dans l'ordre du flux)
/// de la page donnée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplaceTarget {
    pub page: usize,
    pub nth: usize,
}

/// Signatures numériques présentes dans le document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignatureInfo {
    pub signed: bool,
    pub signatures: usize,
}

/// Détecte les champs de signature remplis (`/FT /Sig` avec une valeur `/V`).
pub fn document_signature_info(data: &[u8]) -> SignatureInfo {
    let Ok(doc) = Document::load_mem(data) else { return SignatureInfo::default() };
    let mut count = 0;
    let fields = doc
        .catalog()
        .ok()
        .and_then(|c| c.get_deref(b"AcroForm", &doc).ok())
        .and_then(|a| a.as_dict().ok())
        .and_then(|a| a.get_deref(b"Fields", &doc).ok())
        .and_then(|f| f.as_array().ok())
        .cloned()
        .unwrap_or_default();
    let mut stack: Vec<Object> = fields;
    let mut seen = 0;
    while let Some(obj) = stack.pop() {
        seen += 1;
        if seen > 10_000 {
            break;
        }
        let dict = match &obj {
            Object::Reference(id) => doc.get_dictionary(*id).ok(),
            Object::Dictionary(d) => Some(d),
            _ => None,
        };
        let Some(dict) = dict else { continue };
        let is_sig = dict.get(b"FT").and_then(Object::as_name).is_ok_and(|n| n == b"Sig");
        if is_sig && dict.has(b"V") {
            count += 1;
        }
        if let Ok(kids) = dict.get_deref(b"Kids", &doc).and_then(Object::as_array) {
            stack.extend(kids.iter().cloned());
        }
    }
    SignatureInfo { signed: count > 0, signatures: count }
}

/// Remplace `query` par `replacement` dans tout le document (ou seulement les `targets`)
/// et renvoie le nouveau PDF (mise à jour incrémentale du fichier d'origine).
pub fn replace_text(
    data: &[u8],
    query: &str,
    replacement: &str,
    options: &SearchOptions,
    targets: Option<&[ReplaceTarget]>,
) -> Result<(Vec<u8>, ReplaceReport)> {
    let matcher = Matcher::new(query, options)?;
    let doc = Document::load_mem(data)?;
    if doc.is_encrypted() {
        return Err(DawalError::Encrypted);
    }

    let mut report = ReplaceReport::default();
    let mut changes: Vec<(ObjectId, PageRewrite)> = Vec::new();

    for (index, (_, page_id)) in doc.get_pages().into_iter().enumerate() {
        let page_targets: Option<HashSet<usize>> =
            targets.map(|t| t.iter().filter(|t| t.page == index).map(|t| t.nth).collect());
        if page_targets.as_ref().is_some_and(HashSet::is_empty) {
            continue;
        }
        let Some(result) = rewrite_page(&doc, page_id, &matcher, replacement, page_targets.as_ref())? else {
            continue;
        };
        report.replaced += result.replaced;
        report.system_font += result.system_font;
        report.compatible_font += result.compatible_font;
        report.substituted += result.substituted;
        report.pages.push(index);
        changes.push((page_id, result));
    }

    if changes.is_empty() {
        return Ok((data.to_vec(), report));
    }

    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    for (page_id, result) in changes {
        apply_page_change(&mut inc, page_id, result)?;
    }
    let mut out = Vec::with_capacity(data.len() + 4096);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok((out, report))
}

pub(crate) struct PageRewrite {
    content: Vec<u8>,
    fallbacks: BTreeSet<Fallback>,
    /// Polices installées à intégrer dans la page (une par police d'origine).
    embedded: Vec<EmbedPlan>,
    replaced: usize,
    pub(crate) system_font: usize,
    pub(crate) compatible_font: usize,
    pub(crate) substituted: usize,
}

/// Police active et ce qu'on sait d'elle.
#[derive(Clone)]
pub(crate) struct FontState {
    pub(crate) name: Vec<u8>,
    size: f32,
}

pub(crate) struct FontInfo<'a> {
    encoding: Encoding<'a>,
    /// Longueur des codes en octets (2 pour les polices CID Identity-H).
    code_len: usize,
    /// Police sous-ensemble (« ABCDEF+Arial ») : seuls les glyphes déjà utilisés existent.
    subset: bool,
    first_char: i64,
    widths: Vec<f32>,
    missing_width: f32,
    /// Largeurs des polices CID (tableau /W), en millièmes d'em.
    cid_widths: HashMap<u32, f32>,
    default_cid_width: f32,
    /// Facteur de conversion des largeurs de glyphe vers l'espace texte : `1/1000` pour les
    /// polices standard/Type0, ou `FontMatrix[0]` pour les polices Type3 (ISO 32000, 9.6.5).
    glyph_scale: f64,
    pub(crate) fallback: Fallback,
    /// Description de la police pour la retrouver parmi les polices installées.
    request: Option<FontRequest>,
}

impl FontInfo<'_> {
    fn split_codes<'b>(&self, bytes: &'b [u8]) -> Vec<&'b [u8]> {
        bytes.chunks(self.code_len).collect()
    }

    fn decode(&self, code: &[u8]) -> String {
        self.encoding.bytes_to_string(code).unwrap_or_default()
    }

    fn code_value(code: &[u8]) -> u32 {
        code.iter().fold(0u32, |acc, b| (acc << 8) | *b as u32)
    }

    /// Largeur d'un code en millièmes d'em, si on la connaît.
    fn width(&self, code: &[u8]) -> Option<f32> {
        let v = Self::code_value(code);
        if self.code_len == 2 {
            return Some(self.cid_widths.get(&v).copied().unwrap_or(self.default_cid_width));
        }
        if self.widths.is_empty() {
            return None; // Police standard sans /Widths : largeur inconnue.
        }
        let i = v as i64 - self.first_char;
        Some(if i >= 0 && (i as usize) < self.widths.len() { self.widths[i as usize] } else { self.missing_width })
    }

    /// Le code a-t-il un glyphe utilisable dans cette police ?
    fn has_glyph(&self, code: &[u8], used: Option<&HashSet<u32>>) -> bool {
        let v = Self::code_value(code);
        if used.is_some_and(|u| u.contains(&v)) {
            return true;
        }
        if self.subset {
            return false;
        }
        if self.code_len == 1 && !self.widths.is_empty() {
            let i = v as i64 - self.first_char;
            return i >= 0 && (i as usize) < self.widths.len() && self.widths[i as usize] > 0.0;
        }
        true
    }

    /// Ré-encode `text` dans cette police, si tous les glyphes existent.
    fn encode(&self, text: &str, used: Option<&HashSet<u32>>) -> Option<Vec<u8>> {
        let bytes = self.encoding.string_to_bytes(text);
        if bytes.is_empty() && !text.is_empty() {
            return None;
        }
        let mut round = String::new();
        for code in self.split_codes(&bytes) {
            if code.len() != self.code_len || !self.has_glyph(code, used) {
                return None;
            }
            round.push_str(&self.decode(code));
        }
        (round == text).then_some(bytes)
    }
}

fn load_fonts<'a>(doc: &'a Document, page_id: ObjectId) -> Result<BTreeMap<Vec<u8>, FontInfo<'a>>> {
    let mut out = BTreeMap::new();
    for (name, font) in doc.get_page_fonts(page_id)? {
        let Ok(encoding) = font.get_font_encoding(doc) else { continue };
        let subtype = font.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
        let code_len = if subtype == b"Type0" {
            let enc = font.get(b"Encoding").and_then(Object::as_name).unwrap_or(b"");
            if enc != b"Identity-H" && enc != b"Identity-V" {
                continue; // CMap à longueur variable : non pris en charge pour l'instant.
            }
            2
        } else {
            1
        };
        let base = font.get(b"BaseFont").and_then(Object::as_name).unwrap_or(b"");
        let is_type3 = subtype == b"Type3";
        let subset = is_type3 || (base.len() > 7 && base[6] == b'+' && base[..6].iter().all(u8::is_ascii_uppercase));
        let first_char = font.get(b"FirstChar").and_then(Object::as_i64).unwrap_or(0);
        let to_f32 = |o: &Object| o.as_float().ok().or_else(|| o.as_i64().ok().map(|i| i as f32));
        let widths = font
            .get_deref(b"Widths", doc)
            .and_then(Object::as_array)
            .map(|a| a.iter().map(|w| to_f32(w).unwrap_or(0.0)).collect())
            .unwrap_or_default();
        let missing_width = font
            .get_deref(b"FontDescriptor", doc)
            .and_then(Object::as_dict)
            .ok()
            .and_then(|d| d.get(b"MissingWidth").ok())
            .and_then(to_f32)
            .unwrap_or(0.0);
        let glyph_scale = if is_type3 {
            font.get_deref(b"FontMatrix", doc)
                .and_then(Object::as_array)
                .ok()
                .and_then(|m| Some(m.first().and_then(num)?.hypot(m.get(1).and_then(num).unwrap_or(0.0))))
                .filter(|&s| s > 0.0)
                .unwrap_or(0.001)
        } else {
            0.001
        };
        let (cid_widths, default_cid_width) = if code_len == 2 { cid_widths(doc, font) } else { (HashMap::new(), 1000.0) };
        let base_fb = Fallback::for_base_font(&String::from_utf8_lossy(base));
        let request = FontRequest::from_pdf_font(doc, font);
        let fallback = match &request {
            Some(req) => Fallback {
                family: req.family_code(),
                bold: req.is_bold() || base_fb.bold,
                italic: req.is_italic() || base_fb.italic,
            },
            None => base_fb,
        };
        out.insert(
            name,
            FontInfo {
                encoding,
                code_len,
                subset,
                first_char,
                widths,
                missing_width,
                cid_widths,
                default_cid_width,
                glyph_scale,
                fallback,
                request,
            },
        );
    }
    Ok(out)
}

/// Lit /DW et /W de la police descendante d'une police Type0.
fn cid_widths(doc: &Document, font: &Dictionary) -> (HashMap<u32, f32>, f32) {
    let mut map = HashMap::new();
    let Some(desc) = font
        .get_deref(b"DescendantFonts", doc)
        .and_then(Object::as_array)
        .ok()
        .and_then(|a| a.first())
        .and_then(|d| match d {
            Object::Reference(id) => doc.get_dictionary(*id).ok(),
            Object::Dictionary(d) => Some(d),
            _ => None,
        })
    else {
        return (map, 1000.0);
    };
    let num_f32 = |o: &Object| o.as_float().ok().or_else(|| o.as_i64().ok().map(|i| i as f32));
    let dw = desc.get(b"DW").ok().and_then(num_f32).unwrap_or(1000.0);
    if let Ok(w) = desc.get_deref(b"W", doc).and_then(Object::as_array) {
        let num = num_f32;
        let mut i = 0;
        while i < w.len() {
            let Some(first) = w[i].as_i64().ok() else { break };
            match w.get(i + 1) {
                Some(Object::Array(list)) => {
                    for (k, v) in list.iter().enumerate() {
                        if let Some(v) = num(v) {
                            map.insert(first as u32 + k as u32, v);
                        }
                    }
                    i += 2;
                }
                Some(last) => {
                    let (Some(last), Some(v)) = (last.as_i64().ok(), w.get(i + 2).and_then(num)) else { break };
                    for c in first..=last.min(first + 65_535) {
                        map.insert(c as u32, v);
                    }
                    i += 3;
                }
                None => break,
            }
        }
    }
    (map, dw)
}

/// Largeurs d'Helvetica (police de substitution), en millièmes d'em.
fn helvetica_width(c: char) -> f32 {
    let base = std::iter::once(c).nfd().next().unwrap_or(c);
    let w = match base {
        ' ' | '!' | ',' | '.' | '/' | ':' | ';' | 'I' | '[' | '\\' | ']' | 'f' | 't' => 278,
        '"' => 355,
        '\'' => 191,
        '(' | ')' | '-' | '`' | 'r' => 333,
        '*' => 389,
        '+' | '<' | '=' | '>' | '~' => 584,
        '%' => 889,
        '&' | 'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' => 667,
        '@' => 1015,
        'C' | 'D' | 'H' | 'N' | 'R' | 'U' | 'w' => 722,
        'F' | 'T' | 'Z' => 611,
        'G' | 'O' | 'Q' => 778,
        'J' | 'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' => 500,
        'L' => 556,
        'M' | 'm' => 833,
        'W' => 944,
        '^' => 469,
        'i' | 'j' | 'l' => 222,
        '{' | '}' => 334,
        '|' => 260,
        _ => 556,
    };
    w as f32
}

/// Largeurs de Times-Roman (métriques AFM standard), en millièmes d'em.
fn times_width(c: char) -> f32 {
    let base = std::iter::once(c).nfd().next().unwrap_or(c);
    let w = match base {
        ' ' | ',' | '.' => 250,
        '!' | '(' | ')' | '-' | 'I' | '[' | ']' | '`' | 'f' | 'r' => 333,
        '"' => 408,
        '\'' => 180,
        '%' => 833,
        '&' | 'A' | 'D' | 'G' | 'H' | 'K' | 'N' | 'O' | 'Q' | 'U' | 'V' | 'X' | 'Y' | 'w' => 722,
        '+' | '<' | '=' | '>' => 564,
        '/' | ':' | ';' | '\\' | 'i' | 'j' | 'l' | 't' => 278,
        '?' | 'a' | 'c' | 'e' | 'z' => 444,
        '@' => 921,
        'B' | 'C' | 'R' => 667,
        'E' | 'L' | 'T' | 'Z' => 611,
        'F' | 'P' | 'S' => 556,
        'J' => 389,
        'M' => 889,
        'W' => 944,
        '^' => 469,
        'm' => 778,
        's' => 389,
        '{' | '}' => 480,
        '|' => 200,
        '~' => 541,
        _ => 500,
    };
    w as f32
}

/// Élément d'un opérateur de texte après découpage.
#[derive(Clone, Debug)]
pub(crate) enum Unit {
    /// Un code de glyphe et le texte qu'il représente.
    Code { bytes: Vec<u8>, text: String },
    /// Ajustement d'espacement d'un tableau TJ (en millièmes d'em).
    Kern(f32),
    /// Texte de remplacement déjà encodé dans la police courante.
    Encoded(Vec<u8>),
    /// Texte de remplacement à écrire avec la police de substitution.
    Foreign(String, Fallback),
    /// Texte de remplacement écrit avec la police d'origine installée, intégrée dans la
    /// page sous le nom `resource` (codes sur 2 octets, largeurs en millièmes d'em).
    Embedded { codes: Vec<u8>, widths: Vec<f32>, resource: Vec<u8> },
}

fn operands_to_units(operands: &[Object], font: &FontInfo<'_>) -> Vec<Unit> {
    let mut units = Vec::new();
    let push_string = |bytes: &[u8], units: &mut Vec<Unit>| {
        for code in font.split_codes(bytes) {
            units.push(Unit::Code { bytes: code.to_vec(), text: font.decode(code) });
        }
    };
    for op in operands {
        match op {
            Object::String(bytes, _) => push_string(bytes, &mut units),
            Object::Array(arr) => {
                for item in arr {
                    match item {
                        Object::String(bytes, _) => push_string(bytes, &mut units),
                        Object::Integer(i) => units.push(Unit::Kern(*i as f32)),
                        Object::Real(r) => units.push(Unit::Kern(*r as f32)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    units
}

/// État du texte suivi pendant l'interprétation (ISO 32000, 9.3).
#[derive(Clone)]
struct TextParams {
    font: Option<FontState>,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
    /// Mode de rendu du texte (`Tr` : 3 = invisible, typique d'une couche OCR consultable).
    tr: i64,
}

impl Default for TextParams {
    fn default() -> Self {
        Self { font: None, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0, tr: 0 }
    }
}

/// Un opérateur d'affichage de texte, avec la géométrie de chacun de ses glyphes.
pub(crate) struct Segment {
    pub(crate) op_index: usize,
    pub(crate) font: FontState,
    pub(crate) tc: f64,
    tw: f64,
    pub(crate) th: f64,
    pub(crate) units: Vec<Unit>,
    /// Matrice texte complète (espace utilisateur) au début de l'opérateur.
    pub(crate) matrix: Affine,
    /// Origine et fin (espace appareil) de chaque unité `Code`.
    pub(crate) geo: Vec<Option<(Point, Point)>>,
    start: Point,
    end: Point,
    /// Direction de la ligne de base et taille de police (espace appareil).
    pub(crate) dir: Vec2,
    pub(crate) size_dev: f64,
    /// Longueur appareil d'une unité d'espace texte le long de la ligne.
    scale: f64,
    /// Positionné par Td/Tm/BT… (sinon il continue le texte précédent).
    repositioned: bool,
    /// Vrai si le texte est invisible (`3 Tr`, ex. couche OCR uniquement consultable).
    pub(crate) invisible: bool,
}

fn num(o: &Object) -> Option<f64> {
    o.as_float().ok().map(f64::from).or_else(|| o.as_i64().ok().map(|i| i as f64))
}

/// Largeur en espace texte d'une unité, avec Tc / Tw / Tz.
fn unit_advance(u: &Unit, info: &FontInfo<'_>, size: f64, tc: f64, tw: f64, th: f64) -> f64 {
    match u {
        Unit::Code { bytes, .. } | Unit::Encoded(bytes) => info
            .split_codes(bytes)
            .into_iter()
            .map(|c| {
                let w_em = info.width(c).map(|w| w as f64 * info.glyph_scale).unwrap_or(0.5);
                let word = if info.code_len == 1 && c == [32] { tw } else { 0.0 };
                (w_em * size + tc + word) * th
            })
            .sum(),
        Unit::Kern(k) => -(*k as f64) / 1000.0 * size * th,
        Unit::Foreign(text, fb) => {
            text.chars().map(|c| (fb.width(c) as f64 / 1000.0 * size + tc + if c == ' ' { tw } else { 0.0 }) * th).sum()
        }
        // Codes sur 2 octets : l'espacement des mots (Tw) ne s'applique pas (ISO 32000, 9.3.3).
        Unit::Embedded { widths, .. } => widths.iter().map(|w| (*w as f64 / 1000.0 * size + tc) * th).sum(),
    }
}

/// 1er passage : interprète le flux pour connaître la position de chaque glyphe.
fn interpret_segments(ops: &[Operation], fonts: &BTreeMap<Vec<u8>, FontInfo<'_>>) -> Vec<Segment> {
    let mut segs = Vec::new();
    let mut ctm = Affine::IDENTITY;
    let mut params = TextParams::default();
    let mut stack: Vec<(Affine, TextParams)> = Vec::new();
    let (mut tm, mut tlm) = (Affine::IDENTITY, Affine::IDENTITY);
    let mut repositioned = true;

    for (i, op) in ops.iter().enumerate() {
        let f = |k: usize| op.operands.get(k).and_then(num);
        match op.operator.as_str() {
            "q" => stack.push((ctm, params.clone())),
            "Q" => {
                if let Some((c, p)) = stack.pop() {
                    ctm = c;
                    params = p;
                }
                repositioned = true;
            }
            "cm" => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(g)) = (f(0), f(1), f(2), f(3), f(4), f(5)) {
                    ctm *= Affine::new([a, b, c, d, e, g]);
                }
                repositioned = true;
            }
            "BT" => {
                tm = Affine::IDENTITY;
                tlm = Affine::IDENTITY;
                repositioned = true;
            }
            "Tf" => {
                params.font = match (op.operands.first(), f(1)) {
                    (Some(Object::Name(n)), Some(size)) => Some(FontState { name: n.clone(), size: size as f32 }),
                    _ => None,
                }
            }
            "Tc" => params.tc = f(0).unwrap_or(0.0),
            "Tw" => params.tw = f(0).unwrap_or(0.0),
            "Tz" => params.th = f(0).unwrap_or(100.0) / 100.0,
            "TL" => params.tl = f(0).unwrap_or(0.0),
            "Ts" => params.rise = f(0).unwrap_or(0.0),
            "Tr" => params.tr = f(0).map(|v| v.round() as i64).unwrap_or(0),
            "Td" | "TD" => {
                let (tx, ty) = (f(0).unwrap_or(0.0), f(1).unwrap_or(0.0));
                if op.operator == "TD" {
                    params.tl = -ty;
                }
                tlm *= Affine::translate((tx, ty));
                tm = tlm;
                repositioned = true;
            }
            "Tm" => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(g)) = (f(0), f(1), f(2), f(3), f(4), f(5)) {
                    tlm = Affine::new([a, b, c, d, e, g]);
                    tm = tlm;
                }
                repositioned = true;
            }
            "T*" => {
                tlm *= Affine::translate((0.0, -params.tl));
                tm = tlm;
                repositioned = true;
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if op.operator == "\"" {
                    params.tw = f(0).unwrap_or(params.tw);
                    params.tc = f(1).unwrap_or(params.tc);
                }
                if op.operator != "Tj" && op.operator != "TJ" {
                    tlm *= Affine::translate((0.0, -params.tl));
                    tm = tlm;
                    repositioned = true;
                }
                let Some(state) = params.font.clone() else { continue };
                let Some(info) = fonts.get(&state.name) else {
                    repositioned = true; // Police non gérée : position suivante inconnue.
                    continue;
                };
                let operands: &[Object] = if op.operator == "\"" { &op.operands[2.min(op.operands.len())..] } else { &op.operands };
                let units = operands_to_units(operands, info);
                let size = state.size as f64;
                let full = ctm * tm;
                let dir_raw = full * Point::new(1.0, 0.0) - full * Point::ORIGIN;
                let scale = dir_raw.hypot().max(1e-9);
                let up = full * Point::new(0.0, 1.0) - full * Point::ORIGIN;
                let start = full * Point::new(0.0, params.rise);
                let mut geo = Vec::with_capacity(units.len());
                for u in &units {
                    let adv = unit_advance(u, info, size, params.tc, params.tw, params.th);
                    let m = ctm * tm;
                    let o = m * Point::new(0.0, params.rise);
                    tm *= Affine::translate((adv, 0.0));
                    let e = (ctm * tm) * Point::new(0.0, params.rise);
                    geo.push(matches!(u, Unit::Code { .. }).then_some((o, e)));
                }
                let end = (ctm * tm) * Point::new(0.0, params.rise);
                segs.push(Segment {
                    matrix: full,
                    op_index: i,
                    font: state,
                    tc: params.tc,
                    tw: params.tw,
                    th: params.th,
                    units,
                    geo,
                    start,
                    end,
                    dir: dir_raw / scale,
                    size_dev: (up.hypot() * size).max(0.1),
                    scale,
                    repositioned,
                    invisible: params.tr == 3 || params.tr == 7,
                });
                repositioned = false;
            }
            "ET" => repositioned = true,
            _ => {}
        }
    }
    segs
}

/// Texte de la page reconstitué à partir des segments, avec pour chaque caractère
/// le (segment, unité) d'origine ; `None` pour les espaces et sauts de ligne déduits.
fn page_text(segs: &[Segment]) -> (Vec<char>, Vec<Option<(usize, usize)>>) {
    let mut chars = Vec::new();
    let mut map = Vec::new();
    let mut prev: Option<(Point, Vec2, f64)> = None;
    for (si, s) in segs.iter().enumerate() {
        // Ne jamais remplacer du texte invisible (3 Tr / 7 Tr, ex. couche OCR consultable).
        if s.invisible {
            prev = None;
            continue;
        }
        for (ui, u) in s.units.iter().enumerate() {
            let Unit::Code { text, .. } = u else { continue };
            let Some((o, e)) = s.geo[ui] else { continue };
            if let Some((pend, pdir, psize)) = prev {
                let delta = o - pend;
                let along = delta.dot(pdir);
                let across = delta.cross(pdir).abs();
                let size = psize.max(s.size_dev);
                let last_space = chars.last().is_some_and(|c: &char| c.is_whitespace());
                if across > size * 0.6 || along < -size * 2.0 {
                    chars.push('\n');
                    map.push(None);
                } else if along > size * 0.18 && !last_space && !text.starts_with(char::is_whitespace) {
                    chars.push(' ');
                    map.push(None);
                }
            }
            for c in text.chars() {
                chars.push(c);
                map.push(Some((si, ui)));
            }
            if !text.is_empty() {
                prev = Some((e, s.dir, s.size_dev));
            }
        }
    }
    (chars, map)
}

/// Une occurrence à remplacer : du glyphe `from` au glyphe `to` (inclus).
pub(crate) struct Edit {
    pub(crate) from: (usize, usize),
    pub(crate) to: (usize, usize),
    pub(crate) text: String,
}

/// Page décodée et interprétée, prête à être modifiée.
pub(crate) struct PagePrep<'a> {
    pub(crate) fonts: BTreeMap<Vec<u8>, FontInfo<'a>>,
    font_names: HashSet<Vec<u8>>,
    pub(crate) operations: Vec<Operation>,
    pub(crate) segs: Vec<Segment>,
    /// Codes déjà utilisés par police (= glyphes présents dans les sous-ensembles).
    used: HashMap<Vec<u8>, HashSet<u32>>,
}

pub(crate) fn prepare_page(doc: &Document, page_id: ObjectId) -> Result<Option<PagePrep<'_>>> {
    let fonts = load_fonts(doc, page_id)?;
    let font_names: HashSet<Vec<u8>> = doc.get_page_fonts(page_id)?.into_keys().collect();
    let content_data = doc.get_page_content(page_id);
    let Ok(content) = Content::decode(&content_data) else { return Ok(None) };
    let segs = interpret_segments(&content.operations, &fonts);
    let mut used: HashMap<Vec<u8>, HashSet<u32>> = HashMap::new();
    for s in &segs {
        let set = used.entry(s.font.name.clone()).or_default();
        for u in &s.units {
            if let Unit::Code { bytes, .. } = u {
                set.insert(FontInfo::code_value(bytes));
            }
        }
    }
    Ok(Some(PagePrep { fonts, font_names, operations: content.operations, segs, used }))
}

fn rewrite_page(
    doc: &Document,
    page_id: ObjectId,
    matcher: &Matcher,
    replacement: &str,
    targets: Option<&HashSet<usize>>,
) -> Result<Option<PageRewrite>> {
    let options = matcher.options();
    let Some(prep) = prepare_page(doc, page_id)? else { return Ok(None) };

    // Recherche sur le texte de la page entière : une expression peut traverser
    // plusieurs opérateurs, blocs BT…ET et polices (Word écrit souvent mot par mot).
    let (chars, map) = page_text(&prep.segs);
    let text: String = chars.iter().collect();
    let mut edits: Vec<Edit> = Vec::new();
    for (nth, r) in matcher.find_all(&text).into_iter().enumerate() {
        if targets.is_some_and(|t| !t.contains(&nth)) {
            continue;
        }
        let first = (r.start..r.end).find_map(|i| map[i]);
        let last = (r.start..r.end).rev().find_map(|i| map[i]);
        let (Some(from), Some(to)) = (first, last) else { continue };
        // Une ligature coupée par la recherche ne peut pas être remplacée.
        let cut_before = r.start > 0 && map[r.start - 1] == Some(from);
        let cut_after = r.end < map.len() && map[r.end] == Some(to);
        if cut_before || cut_after {
            continue;
        }
        let found: String = chars[r.start..r.end].iter().collect();
        let text = if options.preserve_case { match_case(&found, replacement) } else { replacement.to_string() };
        edits.push(Edit { from, to, text });
    }
    if edits.is_empty() {
        return Ok(None);
    }
    apply_edits(prep, &edits, None, &[]).map(Some)
}

/// Ligne de texte à ajouter à la page (paragraphe allongé) : même police que `font`,
/// écrite avec la matrice texte `matrix` (espace utilisateur, taille `size` comprise
/// dans la police) et la couleur 0xRRGGBB.
pub(crate) struct NewText {
    pub(crate) font: FontState,
    pub(crate) matrix: Affine,
    pub(crate) th: f64,
    pub(crate) tc: f64,
    pub(crate) color: u32,
    pub(crate) text: String,
}

/// Applique des modifications (triées dans l'ordre du flux, sans chevauchement) au
/// contenu de la page et renvoie le nouveau flux.
///
/// `shift_scope` : segments que le recalage du reste de la ligne peut décaler (`None` :
/// tous ceux qui suivent le texte modifié sur la même ligne). L'édition d'une ligne le
/// limite à la ligne elle-même : la cellule voisine d'un tableau ne bouge pas.
pub(crate) fn apply_edits(
    prep: PagePrep<'_>,
    edits: &[Edit],
    shift_scope: Option<&HashSet<usize>>,
    extra: &[NewText],
) -> Result<PageRewrite> {
    let PagePrep { fonts, font_names, operations, mut segs, used } = prep;
    // Décalage (espace appareil) que chaque occurrence impose au reste de la ligne.
    let mut substituted = 0;
    let mut system_font = 0;
    let mut compatible_font = 0;
    let mut fallbacks = BTreeSet::new();
    // Police installée intégrée, par police d'origine (`None` : introuvable ou interdite).
    let mut plans: BTreeMap<Vec<u8>, Option<EmbedPlan>> = BTreeMap::new();
    let mut match_shift: HashMap<usize, Vec<(usize, f64)>> = HashMap::new(); // seg -> (unité, décalage)
    let mut new_units: HashMap<usize, Vec<Unit>> = HashMap::new();
    for s in segs.iter().enumerate().map(|(i, _)| i) {
        new_units.insert(s, segs[s].units.clone());
    }
    // Texte neuf → unité écrite avec la police d'origine, la police installée intégrée,
    // une police compatible ou, en dernier recours, une police standard.
    let mut make_unit = |name: &Vec<u8>, text: &str| -> Unit {
        let info = &fonts[name];
        match info.encode(text, used.get(name)) {
            Some(bytes) => Unit::Encoded(bytes),
            None => {
                let taken = plans.len();
                let plan = plans.entry(name.clone()).or_insert_with(|| {
                    let font = info.request.as_ref().and_then(find_system_font)?;
                    Some(EmbedPlan::new(font, free_resource_name(&font_names, taken)))
                });
                match plan.as_mut().and_then(|p| p.encode(text).map(|t| (t, p.resource.clone(), p.font().is_bundled()))) {
                    Some((t, resource, bundled)) => {
                        if bundled {
                            compatible_font += 1;
                        } else {
                            system_font += 1;
                        }
                        Unit::Embedded { codes: t.codes, widths: t.widths, resource }
                    }
                    None => {
                        substituted += 1;
                        fallbacks.insert(info.fallback);
                        Unit::Foreign(text.to_string(), info.fallback)
                    }
                }
            }
        }
    };
    let extra_units: Vec<Unit> = extra.iter().map(|n| make_unit(&n.font.name, &n.text)).collect();
    let is_whitespace_seg = |seg: &Segment| -> bool {
        let mut has_code = false;
        for u in &seg.units {
            if let Unit::Code { text, .. } = u {
                has_code = true;
                if !text.chars().all(char::is_whitespace) {
                    return false;
                }
            }
        }
        has_code
    };
    // Si un remplacement démarre sur un segment d'espace étiré (ex. 250 Tz dans un ancien OCR ou
    // un PDF justifié) ou un segment entier à Tz aberrant, on rétablit un Tz normal pour ce
    // segment afin que le nouveau texte ne soit jamais déformé horizontalement.
    let mut tz_overrides: HashMap<usize, (f64, f64)> = HashMap::new();
    // On applique de la fin vers le début pour garder les indices valides.
    for edit in edits.iter().rev() {
        let (s0, u0) = edit.from;
        let (s1, u1) = edit.to;
        let seg0 = &segs[s0];
        let info = &fonts[&seg0.font.name];
        let size = seg0.font.size as f64;
        let new_unit = make_unit(&seg0.font.name, &edit.text);

        let whole_seg = u0 == 0 && (s1 > s0 || u1 + 1 >= seg0.units.len());
        let ws_seg = is_whitespace_seg(seg0);
        let abnormal_th = seg0.th < 0.70 || seg0.th > 1.30;
        if !edit.text.trim().is_empty() && (ws_seg || (whole_seg && abnormal_th)) {
            let sane_th = (s0..=s1)
                .filter_map(|si| {
                    let s = &segs[si];
                    (!is_whitespace_seg(s) && (0.70..=1.30).contains(&s.th)).then_some(s.th)
                })
                .next()
                .or_else(|| {
                    shift_scope.and_then(|scope| {
                        scope
                            .iter()
                            .copied()
                            .filter(|&si| {
                                let s = &segs[si];
                                s.font.name == seg0.font.name
                                    && !is_whitespace_seg(s)
                                    && (0.70..=1.30).contains(&s.th)
                            })
                            .min_by_key(|&si| si.abs_diff(s0))
                            .map(|si| segs[si].th)
                    })
                })
                .unwrap_or(1.0);
            if (sane_th - seg0.th).abs() > 0.05 {
                tz_overrides.insert(s0, (sane_th, seg0.th));
            }
        }

        let eff_th = tz_overrides.get(&s0).map(|&(t, _)| t).unwrap_or(seg0.th);
        let new_w = unit_advance(&new_unit, info, size, seg0.tc, seg0.tw, eff_th) * seg0.scale;
        let x_start = seg0.geo[u0].map(|g| g.0).unwrap_or(seg0.start);
        let x_end = segs[s1].geo[u1].map(|g| g.1).unwrap_or(segs[s1].end);
        let old_w = (x_end - x_start).dot(seg0.dir);
        match_shift.entry(s0).or_default().push((u0, new_w - old_w));

        // Segments suivants de l'occurrence : glyphes effacés, remplacés par un espacement
        // équivalent pour que ce qui reste garde sa place.
        for s in (s0 + 1..=s1).rev() {
            let seg = &segs[s];
            let sinfo = &fonts[&seg.font.name];
            let ssize = seg.font.size as f64;
            let end = if s == s1 { u1 } else { seg.units.len().saturating_sub(1) };
            let units = new_units.get_mut(&s).expect("segment");
            if units.is_empty() {
                continue;
            }
            let adv: f64 = units[..=end].iter().map(|u| unit_advance(u, sinfo, ssize, seg.tc, seg.tw, seg.th)).sum();
            let k = -(adv / (ssize * seg.th).max(1e-9)) * 1000.0;
            units.splice(..=end, std::iter::once(Unit::Kern(k as f32)));
        }
        let units = new_units.get_mut(&s0).expect("segment");
        let end = if s1 == s0 { u1 } else { units.len() - 1 };
        units.splice(u0..=end, std::iter::once(new_unit));
    }

    // Recalage du reste de la ligne : un segment repositionné qui suit le texte modifié de
    // près (même ligne, petit écart) est décalé ; un grand écart (cellule de tableau,
    // colonne) arrête le recalage.
    let mut kerns: HashMap<usize, f64> = HashMap::new();
    let mut current = 0.0f64;
    let mut prev: Option<usize> = None;
    for i in 0..segs.len() {
        let s = &segs[i];
        if s.repositioned {
            let flowing = prev.is_some_and(|p| {
                let ps = &segs[p];
                let d = s.start - ps.end;
                let size = ps.size_dev.max(s.size_dev);
                d.cross(ps.dir).abs() < size * 0.3 && d.dot(ps.dir) > -size * 0.5 && d.dot(ps.dir) < size * 0.9
            });
            let in_scope = shift_scope.is_none_or(|scope| scope.contains(&i));
            if !flowing || !in_scope {
                current = 0.0;
            } else if current.abs() > 1e-3 {
                kerns.insert(i, current);
            }
        }
        if let Some(shifts) = match_shift.get(&i) {
            current += shifts.iter().map(|(_, d)| d).sum::<f64>();
        }
        if !s.units.is_empty() {
            prev = Some(i);
        }
    }
    for (i, shift) in &kerns {
        let s = &segs[*i];
        let eff_th = tz_overrides.get(i).map(|&(t, _)| t).unwrap_or(s.th);
        let k = -(shift / s.scale / (s.font.size as f64 * eff_th).max(1e-9)) * 1000.0;
        new_units.get_mut(i).expect("segment").insert(0, Unit::Kern(k as f32));
    }

    // 2e passage : réécriture.
    let changed: HashSet<usize> =
        edits.iter().flat_map(|e| e.from.0..=e.to.0).chain(kerns.keys().copied()).collect();
    let by_op: HashMap<usize, usize> = segs.iter().enumerate().map(|(i, s)| (s.op_index, i)).collect();
    let mut out_ops: Vec<Operation> = Vec::with_capacity(operations.len() + 8);
    for (oi, op) in operations.into_iter().enumerate() {
        if let Some(&si) = by_op.get(&oi)
            && changed.contains(&si)
        {
            let seg = &mut segs[si];
            let info = &fonts[&seg.font.name];
            let units = new_units.remove(&si).unwrap_or_default();
            if let Some(&(target_th, orig_th)) = tz_overrides.get(&si) {
                out_ops.push(Operation::new("Tz", vec![Object::Real((target_th * 100.0).clamp(25.0, 400.0))]));
                emit_text_op(&mut out_ops, &op, units, &seg.font, info);
                out_ops.push(Operation::new("Tz", vec![Object::Real((orig_th * 100.0).clamp(25.0, 400.0))]));
            } else {
                emit_text_op(&mut out_ops, &op, units, &seg.font, info);
            }
            continue;
        }
        out_ops.push(op);
    }

    if !extra.is_empty() {
        // N'enveloppe le flux d'origine dans q … Q que s'il laisse une matrice/état graphique
        // ou un découpage (W/W*) ouvert au niveau 0 : évite d'empiler des paires q/Q sur chaque déplacement.
        let (needs_wrap, unclosed) = crate::annotate::ops_q_stats(&out_ops);
        let mut wrapped = Vec::with_capacity(out_ops.len() + extra.len() * 10 + 4);
        if needs_wrap {
            wrapped.push(Operation::new("q", vec![]));
            wrapped.append(&mut out_ops);
            for _ in 0..=unclosed {
                wrapped.push(Operation::new("Q", vec![]));
            }
        } else {
            wrapped.append(&mut out_ops);
        }
        for (n, unit) in extra.iter().zip(extra_units) {
            let info = &fonts[&n.font.name];
            let c = |shift: u32| Object::Real(((n.color >> shift) & 0xFF) as f64 / 255.0);
            let m = n.matrix.as_coeffs();
            wrapped.push(Operation::new("q", vec![]));
            wrapped.push(Operation::new("BT", vec![]));
            wrapped.push(Operation::new("rg", vec![c(16), c(8), c(0)]));
            wrapped.push(Operation::new("Tf", vec![Object::Name(n.font.name.clone()), n.font.size.into()]));
            if (n.th - 1.0).abs() > 1e-3 {
                wrapped.push(Operation::new("Tz", vec![Object::Real((n.th * 100.0).clamp(25.0, 400.0))]));
            }
            if n.tc.abs() > 1e-4 {
                wrapped.push(Operation::new("Tc", vec![Object::Real(n.tc)]));
            }
            wrapped.push(Operation::new("Tm", m.iter().map(|v| Object::Real(*v)).collect()));
            emit_text_op(&mut wrapped, &Operation::new("Tj", vec![]), vec![unit], &n.font, info);
            wrapped.push(Operation::new("ET", vec![]));
            wrapped.push(Operation::new("Q", vec![]));
        }
        out_ops = wrapped;
    }
    let content = Content { operations: out_ops }.encode()?;
    let replaced = edits.len() + extra.len();
    let embedded = plans.into_values().flatten().filter(|p| !p.is_empty()).collect();
    Ok(PageRewrite { content, fallbacks, embedded, replaced, system_font, compatible_font, substituted })
}

/// Premier nom `DawalF<n>` libre dans les ressources de la page (un PDF déjà modifié par
/// Dawal peut en contenir).
fn free_resource_name(taken: &HashSet<Vec<u8>>, already: usize) -> Vec<u8> {
    (1..)
        .map(|n| format!("DawalF{n}").into_bytes())
        .filter(|n| !taken.contains(n))
        .nth(already)
        .expect("nom libre")
}

/// Applique la casse du texte trouvé au remplacement : « CISSE » → « DIOP »,
/// « Cisse » → « Diop », « cisse » → « diop ».
fn match_case(found: &str, replacement: &str) -> String {
    let letters: Vec<char> = found.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return replacement.to_uppercase();
    }
    if !letters.is_empty() && letters.iter().all(|c| c.is_lowercase()) {
        return replacement.to_lowercase();
    }
    replacement.to_string()
}

fn pdf_string(bytes: Vec<u8>, info: &FontInfo<'_>) -> Object {
    let format = if info.code_len > 1 { StringFormat::Hexadecimal } else { StringFormat::Literal };
    Object::String(bytes, format)
}

/// Réécrit un opérateur de texte modifié. Sans police de substitution, on produit un seul
/// `TJ` (les espacements d'origine sont conservés) ; sinon on alterne `TJ` et `Tj` en
/// changeant de police, l'avance du texte faisant suivre la position naturellement.
fn emit_text_op(out: &mut Vec<Operation>, op: &Operation, units: Vec<Unit>, state: &FontState, info: &FontInfo<'_>) {
    match op.operator.as_str() {
        "'" => out.push(Operation::new("T*", vec![])),
        "\"" => {
            if let (Some(aw), Some(ac)) = (op.operands.first(), op.operands.get(1)) {
                out.push(Operation::new("Tw", vec![aw.clone()]));
                out.push(Operation::new("Tc", vec![ac.clone()]));
            }
            out.push(Operation::new("T*", vec![]));
        }
        _ => {}
    }

    let mut array: Vec<Object> = Vec::new();
    let mut pending: Vec<u8> = Vec::new();
    let flush_bytes = |pending: &mut Vec<u8>, array: &mut Vec<Object>| {
        if !pending.is_empty() {
            array.push(pdf_string(std::mem::take(pending), info));
        }
    };
    let flush_array = |array: &mut Vec<Object>, out: &mut Vec<Operation>| {
        if !array.is_empty() {
            out.push(Operation::new("TJ", vec![Object::Array(std::mem::take(array))]));
        }
    };

    for unit in units {
        match unit {
            Unit::Code { bytes, .. } | Unit::Encoded(bytes) => pending.extend(bytes),
            Unit::Kern(k) => {
                flush_bytes(&mut pending, &mut array);
                array.push(Object::Real(k as f64));
            }
            Unit::Foreign(text, fb) => {
                flush_bytes(&mut pending, &mut array);
                flush_array(&mut array, out);
                let encoded = Encoding::SimpleEncoding(b"WinAnsiEncoding").string_to_bytes(&text);
                out.push(Operation::new("Tf", vec![Object::Name(fb.resource_name()), state.size.into()]));
                out.push(Operation::new("Tj", vec![Object::String(encoded, StringFormat::Literal)]));
                out.push(Operation::new("Tf", vec![Object::Name(state.name.clone()), state.size.into()]));
            }
            Unit::Embedded { codes, resource, .. } => {
                flush_bytes(&mut pending, &mut array);
                flush_array(&mut array, out);
                out.push(Operation::new("Tf", vec![Object::Name(resource), state.size.into()]));
                out.push(Operation::new("Tj", vec![Object::String(codes, StringFormat::Hexadecimal)]));
                out.push(Operation::new("Tf", vec![Object::Name(state.name.clone()), state.size.into()]));
            }
        }
    }
    flush_bytes(&mut pending, &mut array);
    flush_array(&mut array, out);
}

/// Écrit le nouveau contenu d'une page dans la mise à jour incrémentale.
pub(crate) fn apply_page_change(inc: &mut IncrementalDocument, page_id: ObjectId, change: PageRewrite) -> Result<()> {
    let mut stream = Stream::new(Dictionary::new(), change.content);
    let _ = stream.compress();
    let stream_id = inc.new_document.add_object(stream);

    inc.opt_clone_object_to_new_document(page_id)?;
    for fb in &change.fallbacks {
        add_fallback_font(inc, page_id, *fb)?;
    }
    for plan in &change.embedded {
        let font_id = plan.build(&mut inc.new_document).map_err(|e| {
            DawalError::Edit(format!("intégration de la police {} impossible : {e}", plan.font().post_script_name()))
        })?;
        add_font_resource(inc, page_id, &plan.resource, font_id)?;
    }
    let page = inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?;
    page.set("Contents", Object::Reference(stream_id));
    Ok(())
}

fn add_fallback_font(inc: &mut IncrementalDocument, page_id: ObjectId, fb: Fallback) -> Result<()> {
    // Largeurs explicites : le lecteur place alors le texte exactement comme on l'a calculé
    // pour recaler la ligne.
    let win = Encoding::SimpleEncoding(b"WinAnsiEncoding");
    let widths: Vec<Object> = (32u8..=255)
        .map(|b| {
            let c = win.bytes_to_string(&[b]).ok().and_then(|s| s.chars().next()).unwrap_or(' ');
            Object::Real(fb.width(c).round() as f64)
        })
        .collect();
    let helv = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => fb.base_name(),
        "Encoding" => "WinAnsiEncoding",
        "FirstChar" => 32,
        "LastChar" => 255,
        "Widths" => widths,
    };
    let font_id = inc.new_document.add_object(helv);
    add_font_resource(inc, page_id, &fb.resource_name(), font_id)
}

/// Ajoute la police `font_id` aux ressources de la page sous le nom `name`.
fn add_font_resource(inc: &mut IncrementalDocument, page_id: ObjectId, name: &[u8], font_id: ObjectId) -> Result<()> {
    // Le dictionnaire /Font peut être partagé (référence) : on le copie dans la révision.
    let font_ref = {
        let resources = inc.get_or_create_resources(page_id)?;
        let resources = match resources {
            Object::Dictionary(d) => d,
            _ => return Err(DawalError::Edit("ressources de page illisibles".into())),
        };
        match resources.get(b"Font") {
            Ok(Object::Reference(id)) => Some(*id),
            Ok(Object::Dictionary(_)) => None,
            _ => {
                resources.set("Font", Dictionary::new());
                None
            }
        }
    };

    let resources_id = {
        let page = inc.new_document.get_dictionary(page_id)?;
        match page.get(b"Resources") {
            Ok(Object::Reference(id)) => Some(*id),
            _ => None,
        }
    };

    match font_ref {
        Some(id) => {
            inc.opt_clone_object_to_new_document(id)?;
            let fonts = inc.new_document.get_object_mut(id).and_then(Object::as_dict_mut)?;
            fonts.set(name.to_vec(), Object::Reference(font_id));
        }
        None => {
            let resources = match resources_id {
                Some(id) => inc.new_document.get_object_mut(id)?,
                None => inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?.get_mut(b"Resources")?,
            };
            let fonts = resources.as_dict_mut()?.get_mut(b"Font")?.as_dict_mut()?;
            fonts.set(name.to_vec(), Object::Reference(font_id));
        }
    }
    Ok(())
}
