use crate::error::{DawalError, Result};

/// Plage de pages **1-indexée et inclusive**, comme l'affiche l'interface (« pages 3 à 7 »).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRange {
    pub start: u32,
    pub end: u32,
}

impl PageRange {
    pub fn new(start: u32, end: u32) -> Result<Self> {
        if start == 0 || end < start {
            return Err(DawalError::InvalidRange(format!("{start}-{end}")));
        }
        Ok(Self { start, end })
    }

    pub fn single(page: u32) -> Result<Self> {
        Self::new(page, page)
    }

    pub fn pages(&self) -> impl Iterator<Item = u32> {
        self.start..=self.end
    }

    pub fn len(&self) -> u32 {
        self.end - self.start + 1
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

/// Lit une saisie du type `"1-3, 5, 8-10"` (espaces et `;` acceptés).
/// `"7-"` signifie « de 7 jusqu'à la fin » et nécessite `page_count`.
pub fn parse_page_ranges(input: &str, page_count: u32) -> Result<Vec<PageRange>> {
    let mut out = Vec::new();
    for raw in input.split([',', ';']) {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        let bad = || DawalError::InvalidRange(part.to_string());
        let range = match part.split_once('-') {
            Some((a, b)) => {
                let a = a.trim();
                let b = b.trim();
                let start: u32 = if a.is_empty() { 1 } else { a.parse().map_err(|_| bad())? };
                let end: u32 = if b.is_empty() { page_count } else { b.parse().map_err(|_| bad())? };
                PageRange::new(start, end).map_err(|_| bad())?
            }
            None => PageRange::single(part.parse().map_err(|_| bad())?).map_err(|_| bad())?,
        };
        if range.end > page_count {
            return Err(DawalError::PageOutOfRange {
                page: range.end as usize,
                count: page_count as usize,
            });
        }
        out.push(range);
    }
    if out.is_empty() {
        return Err(DawalError::InvalidRange(input.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mixed() {
        let r = parse_page_ranges("1-3, 5 ; 8-", 10).unwrap();
        assert_eq!(
            r,
            vec![
                PageRange { start: 1, end: 3 },
                PageRange { start: 5, end: 5 },
                PageRange { start: 8, end: 10 }
            ]
        );
    }

    #[test]
    fn reject_bad() {
        assert!(parse_page_ranges("0", 5).is_err());
        assert!(parse_page_ranges("4-2", 5).is_err());
        assert!(parse_page_ranges("abc", 5).is_err());
        assert!(parse_page_ranges("6", 5).is_err());
        assert!(parse_page_ranges(" , ", 5).is_err());
    }
}
