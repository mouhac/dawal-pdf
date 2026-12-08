//! Remplacement de texte directement dans les flux de contenu du PDF.
//!
//! Principe (même logique qu'Acrobat Pro) :
//! 1. on parcourt les opérateurs de chaque page (`Tf`, `Tj`, `TJ`, `'`, `"`) avec lopdf ;
//! 2. chaque chaîne est décodée code par code grâce à l'encodage de la police
//!    (ToUnicode, WinAnsi, Differences…), en gardant le lien code ↔ caractère ;
//! 3. les occurrences sont cherchées avec le même [`Matcher`] que la recherche ;
//! 4. le texte de remplacement est ré-encodé dans la police d'origine si elle contient
//!    tous les glyphes nécessaires (cas des polices sous-ensemble). Sinon, le mot est
//!    écrit avec une police de substitution (Helvetica) à la même taille, au même endroit ;
//! 5. le résultat est enregistré en **mise à jour incrémentale** : le fichier d'origine
//!    est conservé octet pour octet et les modifications sont ajoutées à la fin. Un PDF
//!    signé garde ainsi sa révision signée intacte (les lecteurs indiquent « modifié après
//!    signature » au lieu d'une signature cassée).

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::content::{Content, Operation};
use lopdf::Encoding;
use lopdf::{dictionary, Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, StringFormat};

use unicode_normalization::UnicodeNormalization;

use crate::error::{DawalError, Result};
use crate::matcher::{Matcher, SearchOptions};

/// Nom de ressource de la police de substitution ajoutée aux pages.
const FALLBACK_FONT: &[u8] = b"DawalHelv";

/// Bilan d'un remplacement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    /// Occurrences remplacées.
    pub replaced: usize,
    /// Dont écrites avec la police de substitution (glyphes absents de la police d'origine).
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
    let mut changes: Vec<(ObjectId, Vec<u8>, bool)> = Vec::new();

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
        report.substituted += result.substituted;
        report.pages.push(index);
        changes.push((page_id, result.content, result.substituted > 0));
    }

    if changes.is_empty() {
        return Ok((data.to_vec(), report));
    }

    let mut inc = IncrementalDocument::create_from(data.to_vec(), doc);
    for (page_id, content, needs_font) in changes {
        apply_page_change(&mut inc, page_id, content, needs_font)?;
    }
    let mut out = Vec::with_capacity(data.len() + 4096);
    inc.save_to(&mut out).map_err(|e| DawalError::Edit(e.to_string()))?;
    Ok((out, report))
}

struct PageRewrite {
    content: Vec<u8>,
    replaced: usize,
    substituted: usize,
}

/// Police active et ce qu'on sait d'elle.
#[derive(Clone)]
struct FontState {
    name: Vec<u8>,
    size: f32,
}

struct FontInfo<'a> {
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

    fn bytes_width(&self, bytes: &[u8]) -> Option<f32> {
        self.split_codes(bytes).into_iter().map(|c| self.width(c)).sum()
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
        let subset = base.len() > 7 && base[6] == b'+' && base[..6].iter().all(u8::is_ascii_uppercase);
        let first_char = font.get(b"FirstChar").and_then(Object::as_i64).unwrap_or(0);
        let widths = font
            .get_deref(b"Widths", doc)
            .and_then(Object::as_array)
            .map(|a| a.iter().map(|w| w.as_float().unwrap_or(0.0)).collect())
            .unwrap_or_default();
        let missing_width = font
            .get_deref(b"FontDescriptor", doc)
            .and_then(Object::as_dict)
            .and_then(|d| d.get(b"MissingWidth"))
            .and_then(Object::as_float)
            .unwrap_or(0.0);
        let (cid_widths, default_cid_width) = if code_len == 2 { cid_widths(doc, font) } else { (HashMap::new(), 1000.0) };
        out.insert(
            name,
            FontInfo { encoding, code_len, subset, first_char, widths, missing_width, cid_widths, default_cid_width },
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
    let dw = desc.get(b"DW").and_then(Object::as_float).unwrap_or(1000.0);
    if let Ok(w) = desc.get_deref(b"W", doc).and_then(Object::as_array) {
        let num = |o: &Object| o.as_float().ok().or_else(|| o.as_i64().ok().map(|i| i as f32));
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

/// Élément d'un opérateur de texte après découpage.
#[derive(Clone, Debug)]
enum Unit {
    /// Un code de glyphe et le texte qu'il représente.
    Code { bytes: Vec<u8>, text: String },
    /// Ajustement d'espacement d'un tableau TJ (en millièmes d'em).
    Kern(f32),
    /// Texte de remplacement déjà encodé dans la police courante.
    Encoded(Vec<u8>),
    /// Texte de remplacement à écrire avec la police de substitution.
    Foreign(String),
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

/// Texte visible d'une suite d'unités, avec pour chaque caractère l'indice de son unité.
fn units_text(units: &[Unit]) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut map = Vec::new();
    for (i, u) in units.iter().enumerate() {
        match u {
            Unit::Code { text: t, .. } => {
                for c in t.chars() {
                    text.push(c);
                    map.push(i);
                }
            }
            // Un grand recul dans un TJ sert d'espace entre les mots.
            Unit::Kern(k) if *k < -180.0 => {
                text.push(' ');
                map.push(i);
            }
            _ => {}
        }
    }
    (text, map)
}

fn rewrite_page(
    doc: &Document,
    page_id: ObjectId,
    matcher: &Matcher,
    replacement: &str,
    targets: Option<&HashSet<usize>>,
) -> Result<Option<PageRewrite>> {
    let options = matcher.options();
    let fonts = load_fonts(doc, page_id)?;
    let content_data = doc.get_page_content(page_id);
    let content = match Content::decode(&content_data) {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };

    // 1er passage : codes déjà utilisés par police (= glyphes présents dans les sous-ensembles).
    let mut used: HashMap<Vec<u8>, HashSet<u32>> = HashMap::new();
    {
        let mut current: Option<Vec<u8>> = None;
        for op in &content.operations {
            match op.operator.as_str() {
                "Tf" => current = op.operands.first().and_then(|o| o.as_name().ok()).map(<[u8]>::to_vec),
                "Tj" | "TJ" | "'" | "\"" => {
                    if let Some(name) = &current
                        && let Some(font) = fonts.get(name)
                    {
                        let set = used.entry(name.clone()).or_default();
                        for u in operands_to_units(&op.operands, font) {
                            if let Unit::Code { bytes, .. } = u {
                                set.insert(FontInfo::code_value(&bytes));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut out_ops: Vec<Operation> = Vec::with_capacity(content.operations.len() + 8);
    let mut font: Option<FontState> = None;
    let mut stack: Vec<Option<FontState>> = Vec::new();
    let mut nth = 0usize;
    let (mut replaced, mut substituted) = (0usize, 0usize);
    // Décalage (en unités d'espace texte) à reporter sur la suite de la ligne : quand un mot
    // remplacé est plus court ou plus long, le texte qui suit sur la même ligne est
    // repositionné pour ne laisser ni trou ni chevauchement.
    let mut shift: f32 = 0.0;
    let mut line_y: Option<f32> = None;

    for mut op in content.operations {
        match op.operator.as_str() {
            "q" => stack.push(font.clone()),
            "Q" => font = stack.pop().unwrap_or(None),
            "Tf" => {
                font = match (op.operands.first(), op.operands.get(1)) {
                    (Some(Object::Name(n)), Some(size)) => {
                        Some(FontState { name: n.clone(), size: size.as_float().unwrap_or(12.0) })
                    }
                    _ => None,
                };
            }
            "Td" => {
                let ty = op.operands.get(1).and_then(|o| o.as_float().ok()).unwrap_or(0.0);
                if ty.abs() > 1e-3 {
                    shift = 0.0;
                    line_y = None;
                } else if shift.abs() > 1e-3
                    && let Some(tx) = op.operands.first().and_then(|o| o.as_float().ok())
                {
                    op.operands[0] = Object::Real((tx - shift) as f64);
                    shift = 0.0;
                }
            }
            "Tm" => {
                let m: Vec<f32> = op.operands.iter().filter_map(|o| o.as_float().ok()).collect();
                if m.len() == 6 {
                    let same_line = line_y.is_some_and(|y| (y - m[5]).abs() < 1e-2);
                    if same_line && shift.abs() > 1e-3 && m[1].abs() < 1e-6 {
                        op.operands[4] = Object::Real((m[4] - shift * m[0]) as f64);
                    }
                    shift = 0.0;
                    line_y = Some(m[5]);
                }
            }
            // Un nouveau bloc de texte est positionné indépendamment (cellule de tableau,
            // colonne…) : on ne le déplace pas.
            "TD" | "T*" | "'" | "\"" | "BT" | "ET" => {
                shift = 0.0;
                line_y = None;
            }
            _ => {}
        }
        if matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\"")
            && let Some(state) = &font
            && let Some(info) = fonts.get(&state.name)
        {
            let mut units = operands_to_units(&op.operands, info);
            let (text, map) = units_text(&units);
            let ranges = matcher.find_all(&text);
            let mut todo = Vec::new();
            for r in ranges {
                let this = nth;
                nth += 1;
                if targets.is_some_and(|t| !t.contains(&this)) {
                    continue;
                }
                let (us, ue) = (map[r.start], map[r.end - 1]);
                // Une ligature coupée en deux par la recherche ne peut pas être remplacée.
                let aligned =
                    (r.start == 0 || map[r.start - 1] != us) && (r.end == map.len() || map[r.end] != ue);
                if aligned {
                    let found: String = text.chars().skip(r.start).take(r.end - r.start).collect();
                    todo.push((us, ue, found));
                }
            }
            if !todo.is_empty() {
                let used_codes = used.get(&state.name);
                let mut delta = Some(0.0f32);
                for (us, ue, found) in todo.into_iter().rev() {
                    let wanted = if options.preserve_case { match_case(&found, replacement) } else { replacement.to_string() };
                    let (new_unit, new_w) = match info.encode(&wanted, used_codes) {
                        Some(bytes) => {
                            let w = info.bytes_width(&bytes);
                            (Unit::Encoded(bytes), w)
                        }
                        None => {
                            substituted += 1;
                            let w = wanted.chars().map(helvetica_width).sum::<f32>();
                            (Unit::Foreign(wanted), Some(w))
                        }
                    };
                    let mut old_w = Some(0.0f32);
                    for u in &units[us..=ue] {
                        let w = match u {
                            Unit::Code { bytes, .. } => info.bytes_width(bytes),
                            Unit::Kern(k) => Some(-k),
                            _ => Some(0.0),
                        };
                        old_w = old_w.zip(w).map(|(a, b)| a + b);
                    }
                    delta = delta.zip(old_w.zip(new_w)).map(|(d, (o, n))| d + o - n);
                    units.splice(us..=ue, std::iter::once(new_unit));
                    replaced += 1;
                }
                if let Some(d) = delta {
                    shift += d / 1000.0 * state.size;
                }
                emit_text_op(&mut out_ops, &op, units, state, info);
                continue;
            }
        }
        out_ops.push(op);
    }

    if replaced == 0 {
        return Ok(None);
    }
    let content = Content { operations: out_ops }.encode()?;
    Ok(Some(PageRewrite { content, replaced, substituted }))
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
            Unit::Foreign(text) => {
                flush_bytes(&mut pending, &mut array);
                flush_array(&mut array, out);
                let encoded = Encoding::SimpleEncoding(b"WinAnsiEncoding").string_to_bytes(&text);
                out.push(Operation::new("Tf", vec![Object::Name(FALLBACK_FONT.to_vec()), state.size.into()]));
                out.push(Operation::new("Tj", vec![Object::String(encoded, StringFormat::Literal)]));
                out.push(Operation::new("Tf", vec![Object::Name(state.name.clone()), state.size.into()]));
            }
        }
    }
    flush_bytes(&mut pending, &mut array);
    flush_array(&mut array, out);
}

/// Écrit le nouveau contenu d'une page dans la mise à jour incrémentale.
fn apply_page_change(inc: &mut IncrementalDocument, page_id: ObjectId, content: Vec<u8>, needs_font: bool) -> Result<()> {
    let mut stream = Stream::new(Dictionary::new(), content);
    let _ = stream.compress();
    let stream_id = inc.new_document.add_object(stream);

    inc.opt_clone_object_to_new_document(page_id)?;
    if needs_font {
        add_fallback_font(inc, page_id)?;
    }
    let page = inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?;
    page.set("Contents", Object::Reference(stream_id));
    Ok(())
}

fn add_fallback_font(inc: &mut IncrementalDocument, page_id: ObjectId) -> Result<()> {
    let helv = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    };
    let font_id = inc.new_document.add_object(helv);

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
            fonts.set(FALLBACK_FONT.to_vec(), Object::Reference(font_id));
        }
        None => {
            let resources = match resources_id {
                Some(id) => inc.new_document.get_object_mut(id)?,
                None => inc.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut)?.get_mut(b"Resources")?,
            };
            let fonts = resources.as_dict_mut()?.get_mut(b"Font")?.as_dict_mut()?;
            fonts.set(FALLBACK_FONT.to_vec(), Object::Reference(font_id));
        }
    }
    Ok(())
}
