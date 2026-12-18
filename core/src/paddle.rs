//! Moteur OCR PaddleOCR (PP-OCRv6 et modèles de langue PP-OCRv5) exécuté en Rust pur
//! par le runtime [rten](https://github.com/robertknight/rten) : aucune DLL, aucun Python.
//!
//! * Détection (« DB », Differentiable Binarization) : carte de probabilité « texte » sur
//!   toute la page, seuillée puis découpée en composantes connexes = lignes de texte.
//! * Reconnaissance (SVTR + CTC) : chaque ligne est redimensionnée à 48 px de haut, le
//!   modèle donne une distribution sur l'alphabet par colonne, décodée de façon gloutonne.
//!   La colonne de chaque lettre donne sa position : on en déduit le cadre de chaque mot.
//!
//! Modèles officiels de PaddlePaddle (Apache-2.0), publiés en ONNX sur Hugging Face.

use rten::Model;
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

/// Rectangle en pixels de l'image d'origine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PxRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl PxRect {
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// Ligne de texte détectée : rectangle éventuellement incliné (page scannée de travers).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextBox {
    /// Coin « haut gauche » de la ligne (avant inclinaison), en pixels.
    pub ox: f32,
    pub oy: f32,
    /// Direction de la ligne (cos, sin de l'angle).
    pub ux: f32,
    pub uy: f32,
    /// Longueur et hauteur de la ligne.
    pub w: f32,
    pub h: f32,
}

impl TextBox {
    /// Point de la ligne : `s` le long de la ligne, `t` vers le bas.
    pub fn at(&self, s: f32, t: f32) -> (f32, f32) {
        (self.ox + s * self.ux - t * self.uy, self.oy + s * self.uy + t * self.ux)
    }

    /// Rectangle droit englobant le segment `[s0, s1]` de la ligne.
    pub fn bounds(&self, s0: f32, s1: f32) -> PxRect {
        let pts = [self.at(s0, 0.0), self.at(s1, 0.0), self.at(s0, self.h), self.at(s1, self.h)];
        let x0 = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let x1 = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let y0 = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let y1 = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        PxRect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
    }

    pub fn aabb(&self) -> PxRect {
        self.bounds(0.0, self.w)
    }
}

/// Image RGBA (fond opaque) en mémoire.
pub(crate) struct Rgba<'a> {
    pub data: &'a [u8],
    pub width: u32,
    pub height: u32,
}

impl Rgba<'_> {
    #[inline]
    fn px(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }

    /// Échantillonnage bilinéaire (coordonnées en pixels, centre du pixel = +0,5).
    fn sample(&self, x: f32, y: f32) -> [f32; 3] {
        let x = (x - 0.5).clamp(0.0, self.width as f32 - 1.0);
        let y = (y - 0.5).clamp(0.0, self.height as f32 - 1.0);
        let (x0, y0) = (x.floor() as u32, y.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (a, b, c, d) = (self.px(x0, y0), self.px(x1, y0), self.px(x0, y1), self.px(x1, y1));
        let mut out = [0f32; 3];
        for k in 0..3 {
            let top = a[k] as f32 * (1.0 - fx) + b[k] as f32 * fx;
            let bot = c[k] as f32 * (1.0 - fx) + d[k] as f32 * fx;
            out[k] = top * (1.0 - fy) + bot * fy;
        }
        out
    }

    /// Échantillonnage bilinéaire, accessible au reste de l'OCR.
    pub fn sample_pub(&self, x: f32, y: f32) -> [f32; 3] {
        self.sample(x, y)
    }

    /// Moyenne d'une zone (réduction de l'image sans crénelage).
    fn area_mean(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> [f32; 3] {
        let xa = (x0.floor().max(0.0) as u32).min(self.width - 1);
        let ya = (y0.floor().max(0.0) as u32).min(self.height - 1);
        let xb = (x1.ceil() as u32).clamp(xa + 1, self.width);
        let yb = (y1.ceil() as u32).clamp(ya + 1, self.height);
        let mut sum = [0f32; 3];
        for y in ya..yb {
            for x in xa..xb {
                let p = self.px(x, y);
                for k in 0..3 {
                    sum[k] += p[k] as f32;
                }
            }
        }
        let n = ((xb - xa) * (yb - ya)) as f32;
        sum.map(|s| s / n)
    }
}

/// Paramètres de la détection.
pub(crate) struct DetParams {
    /// Plus grand côté de l'image donnée au détecteur (réduite si besoin).
    pub max_side: u32,
    /// Seuil de binarisation de la carte de probabilité.
    pub thresh: f32,
    /// Score moyen minimal d'une zone pour la garder.
    pub box_thresh: f32,
    /// Agrandissement des zones (le modèle DB prédit un noyau rétréci du texte).
    pub unclip_ratio: f32,
}

impl Default for DetParams {
    fn default() -> Self {
        Self { max_side: 2240, thresh: 0.3, box_thresh: 0.48, unclip_ratio: 1.55 }
    }
}

pub(crate) struct Detector {
    model: Model,
}

impl Detector {
    pub fn new(model: Model) -> Self {
        Self { model }
    }

    /// Lignes de texte détectées, en pixels de l'image, triées dans l'ordre de lecture.
    pub fn detect(&self, img: &Rgba, params: &DetParams) -> Result<Vec<TextBox>, String> {
        let (w, h) = (img.width as f32, img.height as f32);
        let scale = (params.max_side as f32 / w.max(h)).min(1.0);
        // Dimensions multiples de 32 (exigence du réseau).
        let rw = (((w * scale) / 32.0).round() as usize).max(1) * 32;
        let rh = (((h * scale) / 32.0).round() as usize).max(1) * 32;
        let (sx, sy) = (w / rw as f32, h / rh as f32);

        // Normalisation ImageNet, canaux dans l'ordre BGR (comme OpenCV chez PaddleOCR).
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const STD: [f32; 3] = [0.229, 0.224, 0.225];
        let mut data = vec![0f32; 3 * rw * rh];
        let plane = rw * rh;
        for y in 0..rh {
            for x in 0..rw {
                let p = if sx > 1.05 || sy > 1.05 {
                    img.area_mean(x as f32 * sx, y as f32 * sy, (x + 1) as f32 * sx, (y + 1) as f32 * sy)
                } else {
                    img.sample((x as f32 + 0.5) * sx, (y as f32 + 0.5) * sy)
                };
                let bgr = [p[2], p[1], p[0]];
                for c in 0..3 {
                    data[c * plane + y * rw + x] = (bgr[c] / 255.0 - MEAN[c]) / STD[c];
                }
            }
        }
        let input = NdTensor::from_data([1, 3, rh, rw], data);
        let out = self.model.run_one(input.into(), None).map_err(|e| e.to_string())?;
        let prob: NdTensor<f32, 4> = out.try_into().map_err(|e| format!("{e:?}"))?;
        let [_, _, ph, pw] = prob.shape();
        let prob = prob.slice((0, 0)).to_tensor();
        let map: Vec<f32> = prob.iter().copied().collect();
        let (fx, fy) = (w / pw as f32, h / ph as f32);
        let k = (fx + fy) / 2.0;
        let mut boxes: Vec<TextBox> = components(&map, pw, ph, params)
            .into_iter()
            .map(|b| TextBox { ox: b.ox * fx, oy: b.oy * fy, w: b.w * k, h: b.h * k, ..b })
            .filter(|b| b.w >= 3.0 && b.h >= 3.0)
            .collect();
        sort_reading_order(&mut boxes);
        Ok(boxes)
    }
}

/// Composantes connexes (8-voisinage) de la carte seuillée → rectangles (inclinés si la
/// ligne l'est) agrandis.
fn components(map: &[f32], w: usize, h: usize, p: &DetParams) -> Vec<TextBox> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    let mut pixels: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if seen[start] || map[start] <= p.thresh {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        pixels.clear();
        let mut sum = 0f32;
        while let Some(i) = stack.pop() {
            pixels.push(i);
            sum += map[i];
            let (x, y) = (i % w, i / w);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if !seen[j] && map[j] > p.thresh {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        let n = pixels.len();
        if n < 4 || sum / (n as f32) < p.box_thresh {
            continue;
        }
        // Axe principal (moments d'ordre 2) : direction de la ligne de texte.
        let (mut mx, mut my) = (0f64, 0f64);
        for &i in &pixels {
            mx += (i % w) as f64;
            my += (i / w) as f64;
        }
        mx /= n as f64;
        my /= n as f64;
        let (mut cxx, mut cyy, mut cxy) = (0f64, 0f64, 0f64);
        for &i in &pixels {
            let (dx, dy) = ((i % w) as f64 - mx, (i / w) as f64 - my);
            cxx += dx * dx;
            cyy += dy * dy;
            cxy += dx * dy;
        }
        let mut angle = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
        // Seules les lignes nettement allongées et peu inclinées sont redressées.
        if cxx < 4.0 * cyy || angle.abs() > 0.35 {
            angle = 0.0;
        }
        let (ux, uy) = (angle.cos() as f32, angle.sin() as f32);
        let (mut s0, mut s1, mut t0, mut t1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        for &i in &pixels {
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            let s = x * ux + y * uy;
            let t = -x * uy + y * ux;
            s0 = s0.min(s - 0.5);
            s1 = s1.max(s + 0.5);
            t0 = t0.min(t - 0.5);
            t1 = t1.max(t + 0.5);
        }
        let (bw, bh) = (s1 - s0, t1 - t0);
        if bw.min(bh) < 2.0 {
            continue;
        }
        // « Unclip » : distance = aire × ratio / périmètre.
        let d = bw * bh * p.unclip_ratio / (2.0 * (bw + bh));
        let (s0, t0) = (s0 - d, t0 - d);
        out.push(TextBox { ox: s0 * ux - t0 * uy, oy: s0 * uy + t0 * ux, ux, uy, w: bw + 2.0 * d, h: bh + 2.0 * d });
    }
    out
}

/// Tri de haut en bas puis de gauche à droite ; deux zones dont les hauteurs se recouvrent
/// largement sont sur la même ligne.
fn sort_reading_order(boxes: &mut [TextBox]) {
    boxes.sort_by(|a, b| {
        let (a, b) = (a.aabb(), b.aabb());
        (a.y + a.h / 2.0).total_cmp(&(b.y + b.h / 2.0))
    });
    // Insertion stable : à hauteur de ligne équivalente, ordre gauche → droite.
    for i in 1..boxes.len() {
        let mut j = i;
        while j > 0 && same_line(&boxes[j - 1].aabb(), &boxes[j].aabb()) && boxes[j - 1].aabb().x > boxes[j].aabb().x {
            boxes.swap(j - 1, j);
            j -= 1;
        }
    }
}

pub(crate) fn same_line(a: &PxRect, b: &PxRect) -> bool {
    let overlap = a.bottom().min(b.bottom()) - a.y.max(b.y);
    overlap > 0.5 * a.h.min(b.h)
}

/// Une lettre décodée : texte, colonne de sortie du modèle, probabilité.
#[derive(Debug, Clone)]
pub(crate) struct DecodedChar {
    pub ch: String,
    pub step: usize,
    pub prob: f32,
}

/// Résultat brut de la reconnaissance d'une ligne.
#[derive(Debug, Clone)]
pub(crate) struct LineResult {
    /// Lettres dans l'ordre **visuel** (de gauche à droite).
    pub chars: Vec<DecodedChar>,
    /// Largeur d'une colonne de sortie, en pixels de l'image d'origine.
    pub step_px: f32,
}

impl LineResult {
    pub fn confidence(&self) -> f32 {
        let letters: Vec<f32> = self.chars.iter().filter(|c| c.ch != " ").map(|c| c.prob).collect();
        if letters.is_empty() { 0.0 } else { letters.iter().sum::<f32>() / letters.len() as f32 }
    }

    pub fn text(&self) -> String {
        self.chars.iter().map(|c| c.ch.as_str()).collect()
    }
}

/// Hauteur d'entrée des modèles de reconnaissance PP-OCR.
const REC_HEIGHT: usize = 48;
/// Largeur maximale d'une ligne (au-delà, la ligne est compressée horizontalement).
const REC_MAX_WIDTH: usize = 3200;

pub(crate) struct Recognizer {
    model: Model,
    /// Alphabet : index 0 = « blanc » CTC, puis le dictionnaire, puis l'espace.
    dict: Vec<String>,
}

impl Recognizer {
    pub fn new(model: Model, dict: Vec<String>) -> Self {
        let mut full = Vec::with_capacity(dict.len() + 2);
        full.push(String::new());
        full.extend(dict);
        full.push(" ".into());
        Self { model, dict: full }
    }

    pub fn recognize(&self, img: &Rgba, r: &TextBox) -> Result<LineResult, String> {
        let ratio = r.w / r.h.max(1.0);
        let content_w = ((REC_HEIGHT as f32 * ratio).ceil() as usize).clamp(8, REC_MAX_WIDTH);
        let input_w = content_w.max(320);
        let (sx, sy) = (r.w / content_w as f32, r.h / REC_HEIGHT as f32);
        let plane = REC_HEIGHT * input_w;
        // Normalisation (x/255 − 0,5)/0,5 ; le bourrage à droite vaut 0 (gris moyen).
        let mut data = vec![0f32; 3 * plane];
        let downscale_axis_aligned = (sx > 1.15 || sy > 1.15) && r.uy.abs() < 0.02 && r.ux > 0.98;
        for y in 0..REC_HEIGHT {
            for x in 0..content_w {
                let p = if downscale_axis_aligned {
                    let x0 = r.ox + x as f32 * sx;
                    let y0 = r.oy + y as f32 * sy;
                    img.area_mean(x0, y0, x0 + sx, y0 + sy)
                } else {
                    // Interpolation bilinéaire pour les lignes inclinées ou agrandies.
                    let (px, py) = r.at((x as f32 + 0.5) * sx, (y as f32 + 0.5) * sy);
                    img.sample(px, py)
                };
                let bgr = [p[2], p[1], p[0]];
                for c in 0..3 {
                    data[c * plane + y * input_w + x] = (bgr[c] / 255.0 - 0.5) / 0.5;
                }
            }
        }
        let input = NdTensor::from_data([1, 3, REC_HEIGHT, input_w], data);
        let out = self.model.run_one(input.into(), None).map_err(|e| e.to_string())?;
        let probs: NdTensor<f32, 3> = out.try_into().map_err(|e| format!("{e:?}"))?;
        let [_, steps, classes] = probs.shape();
        let mut chars = Vec::new();
        let mut prev = 0usize;
        for t in 0..steps {
            let row = probs.slice((0, t));
            let (best, p) = row
                .iter()
                .enumerate()
                .fold((0usize, f32::NEG_INFINITY), |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc });
            if best != 0 && best != prev && best < classes {
                if let Some(ch) = self.dict.get(best) {
                    chars.push(DecodedChar { ch: ch.clone(), step: t, prob: p });
                }
            }
            prev = best;
        }
        // Une colonne de sortie couvre input_w / steps pixels d'entrée.
        let step_px = input_w as f32 / steps.max(1) as f32 * sx;
        Ok(LineResult { chars, step_px })
    }
}

/// Lit le dictionnaire (`character_dict`) d'un fichier `inference.yml` de PaddleX,
/// ou un fichier texte simple (une lettre par ligne).
pub(crate) fn parse_dict(text: &str) -> Vec<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(start) = text.find("character_dict:") else {
        return text.lines().map(|l| l.trim_end_matches('\r').to_string()).filter(|l| !l.is_empty()).collect();
    };
    let rest = &text[start + "character_dict:".len()..];
    let mut out = Vec::new();
    let mut lines = rest.lines();
    // Forme en ligne : character_dict: [a, b, …] (rare) — non gérée, forme liste attendue.
    let first = lines.next().unwrap_or("").trim();
    if !first.is_empty() {
        return out;
    }
    let mut indent: Option<usize> = None;
    for line in lines {
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        let ind = line.len() - trimmed.len();
        if !trimmed.starts_with("- ") && trimmed != "-" {
            if trimmed.is_empty() {
                continue;
            }
            break;
        }
        match indent {
            None => indent = Some(ind),
            Some(i) if i != ind => break,
            _ => {}
        }
        let value = trimmed.strip_prefix('-').unwrap_or("").strip_prefix(' ').unwrap_or("");
        out.push(yaml_scalar(value));
    }
    out
}

/// Valeur scalaire YAML simple : '…' (apostrophes doublées), "…" (échappements), ou brute.
fn yaml_scalar(v: &str) -> String {
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return v[1..v.len() - 1].replace("''", "'");
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let inner = &v[1..v.len() - 1];
        let mut s = String::new();
        let mut it = inner.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                s.push(c);
                continue;
            }
            match it.next() {
                Some('n') => s.push('\n'),
                Some('t') => s.push('\t'),
                Some('\\') => s.push('\\'),
                Some('"') => s.push('"'),
                Some('/') => s.push('/'),
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        s.push(c);
                    }
                }
                Some('U') => {
                    let hex: String = it.by_ref().take(8).collect();
                    if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        s.push(c);
                    }
                }
                Some('x') => {
                    let hex: String = it.by_ref().take(2).collect();
                    if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        s.push(c);
                    }
                }
                Some(other) => s.push(other),
                None => {}
            }
        }
        return s;
    }
    v.split(" #").next().unwrap_or(v).trim_end().to_string()
}

/// Remet dans l'ordre logique (de lecture) un mot arabe reconnu dans l'ordre visuel :
/// les lettres arabes sont inversées, les suites latines/chiffres gardent leur sens
/// (même règle que `pred_reverse` de PaddleOCR).
pub(crate) fn visual_to_logical(word: &str) -> String {
    let is_ltr = |c: char| c.is_ascii_alphanumeric() || ":*./%+-,".contains(c) || ('\u{00C0}'..='\u{024F}').contains(&c);
    let mut runs: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in word.chars() {
        if is_ltr(c) {
            current.push(c);
        } else {
            if !current.is_empty() {
                runs.push(std::mem::take(&mut current));
            }
            runs.push(c.to_string());
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs.reverse();
    runs.concat()
}

pub(crate) fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c) || ('\u{FB50}'..='\u{FEFF}').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionnaire_yaml() {
        let yml = "Global:\n  model_name: x\nPostProcess:\n  name: CTCLabelDecode\n  character_dict:\n  - a\n  - 'é'\n  - ''''\n  - \"\\u00AB\"\n  - '#'\n  - ':'\nOther: 1\n";
        assert_eq!(parse_dict(yml), vec!["a", "é", "'", "«", "#", ":"]);
        assert_eq!(parse_dict("a\nb\r\nc\n"), vec!["a", "b", "c"]);
    }

    #[test]
    fn ordre_logique_arabe() {
        // « سلام » reconnu dans l'ordre visuel (gauche → droite) = lettres inversées.
        assert_eq!(visual_to_logical("مالس"), "سلام");
        // Les nombres gardent leur sens.
        assert_eq!(visual_to_logical("2026 ماع"), "عام 2026");
    }

    #[test]
    fn composantes_et_tri() {
        // Deux taches sur une carte 20×10.
        let (w, h) = (20, 10);
        let mut map = vec![0f32; w * h];
        for y in 2..5 {
            for x in 12..18 {
                map[y * w + x] = 0.9;
            }
            for x in 2..8 {
                map[y * w + x] = 0.9;
            }
        }
        let mut boxes = components(&map, w, h, &DetParams::default());
        sort_reading_order(&mut boxes);
        assert_eq!(boxes.len(), 2);
        assert!(boxes[0].ox < boxes[1].ox);
        assert_eq!((boxes[0].ux, boxes[0].uy), (1.0, 0.0));
    }
}
