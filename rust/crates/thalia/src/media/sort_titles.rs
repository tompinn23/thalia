//! Sort strings for titles (the part of Thalia.Scanner.SortTitles search needs). Accents are
//! dropped ("Amélie" -> "amelie"); letters and digits of any script are kept, so non-Latin
//! titles don't collapse to "".
//!
//! The scanner owns the full module; this is the same rule, kept here so search folds a query
//! exactly as titles were folded.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

static ARTICLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:the|a|an)\s+").unwrap());
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Mn}").unwrap());
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());

/// The sort title: lower case, no leading article, punctuation as single spaces.
/// `"The Office (US)"` -> `"office us"`. A title with no letters or digits stays as it is.
pub fn of(title: &str) -> String {
    let folded = fold(title).trim().to_string();
    let sorted = ARTICLE.replacen(&folded, 1, "");
    let sorted = NON_WORD.replace_all(&sorted, " ");
    let sorted = sorted.trim();
    if sorted.is_empty() {
        folded
    } else {
        sorted.to_string()
    }
}

/// A number padded for sorting as text, so season 2 sorts before 10: `2` -> `"00002"`.
pub fn number(n: i64) -> String {
    format!("{n:05}")
}

/// Lower case without accents: NFD splits "é" into "e" plus a mark, then marks are dropped.
fn fold(title: &str) -> String {
    let decomposed: String = title.nfd().collect();
    MARK.replace_all(&decomposed, "").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_like_the_scanner() {
        assert_eq!(of("The Office (US)"), "office us");
        assert_eq!(of("Amélie"), "amelie");
        assert_eq!(of("!!!"), "!!!");
        assert_eq!(number(2), "00002");
    }
}
