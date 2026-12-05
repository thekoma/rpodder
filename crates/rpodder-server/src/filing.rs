//! The letters and the order of provider catalogues
//! (docs/specs/providers-tessere.md, "Catalogue order").
//!
//! The steps follow the web's `fileLetter` (`web/src/lib/format.ts`) closely
//! enough: the providers page reads only the server's letters, so the two
//! sides never have to agree.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The trimmed title without one leading "the", "an" or "a" (any case) that
/// whitespace follows, nor the whitespace after it: "  a Ok" is "Ok",
/// "Another" stays.
fn without_article(title: &str) -> &str {
    let t = title.trim();
    for article in ["the", "an", "a"] {
        if let Some(head) = t.get(..article.len())
            && head.eq_ignore_ascii_case(article)
        {
            let rest = &t[article.len()..];
            if rest.starts_with(char::is_whitespace) {
                return rest.trim_start();
            }
        }
    }
    t
}

/// The letter a title is filed under: its first letter without accents,
/// uppercased ("ß" gives "S"), or "#" for anything outside A-Z ("Ø", "9",
/// "(", an empty title).
pub fn file_letter(title: &str) -> String {
    let first = without_article(title)
        .nfd()
        .next()
        .and_then(|c| c.to_uppercase().next());
    match first {
        Some(c) if c.is_ascii_uppercase() => c.to_string(),
        _ => "#".to_owned(),
    }
}

/// The title as it sorts: no leading article, lowercase.
pub fn file_key(title: &str) -> String {
    without_article(title).to_lowercase()
}

/// The catalogue sort key: "#" first, then by letter, then by the title's
/// [`file_key`] without accents, compared by code point. Callers break ties
/// with the podcast's canonical url.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CatalogKey(bool, String, String);

pub fn catalog_key(title: &str) -> CatalogKey {
    let letter = file_letter(title);
    let base = file_key(title)
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    CatalogKey(letter != "#", letter, base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters() {
        for (title, letter) in [
            ("The Daily", "D"),
            ("Élite", "E"),
            ("  a Ok", "O"),
            ("ß", "S"),
            ("99% Invisible", "#"),
            ("Øresund", "#"),
            ("Łódź", "#"),
            ("(Untitled)", "#"),
            ("", "#"),
            ("Another Round", "A"),
            ("An Hour", "H"),
            ("the", "T"),
        ] {
            assert_eq!(file_letter(title), letter, "{title:?}");
        }
    }

    #[test]
    fn keys_drop_the_article_and_the_case() {
        assert_eq!(file_key("  The Daily "), "daily");
        assert_eq!(file_key("Another Round"), "another round");
    }

    #[test]
    fn catalogue_order() {
        let mut titles = vec![
            "zeta",
            "Beta",
            "Élan",
            "(Untitled)",
            "'Til Dawn",
            "The Alpha",
            "2 Dope Queens",
            "ezio",
            "#1 show",
            "Ørsted",
        ];
        titles.sort_by_cached_key(|t| catalog_key(t));
        assert_eq!(
            titles,
            [
                "#1 show",
                "'Til Dawn",
                "(Untitled)",
                "2 Dope Queens",
                "Ørsted",
                "The Alpha",
                "Beta",
                "Élan",
                "ezio",
                "zeta",
            ]
        );
    }
}
