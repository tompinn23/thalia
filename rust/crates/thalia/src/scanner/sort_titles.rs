//! Port of lib/thalia/scanner/sort_titles.ex. `of` and `number` are `media::sort_titles`' (search
//! folds queries the same way); `key_of` is the scanner's own, for item keys.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

pub use crate::media::sort_titles::{number, of};

static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Mn}").unwrap());
static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());

/// The identity part of an item key: like `of` but keeps the article and drops all
/// non-letters, so `"The Office"` (`"theoffice"`) differs from `"Office"`.
pub fn key_of(title: &str) -> String {
    let decomposed: String = title.nfd().collect();
    let folded = MARK.replace_all(&decomposed, "").to_lowercase();
    NON_WORD.replace_all(&folded, "").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_keep_the_article_and_drop_everything_else() {
        assert_eq!(key_of("The Office"), "theoffice");
        assert_eq!(key_of("Office"), "office");
        assert_eq!(key_of("The Amélie Show (US)"), "theamelieshowus");
    }
}
