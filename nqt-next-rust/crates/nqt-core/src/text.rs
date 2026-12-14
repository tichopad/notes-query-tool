use std::{collections::BTreeSet, ops::Range};

use crate::Query;
use caseless::Caseless;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_segmentation::UnicodeSegmentation;

/// Fold case and diacritics without changing punctuation or whitespace.
pub fn fold(text: &str) -> String {
    text.nfd()
        .default_case_fold()
        .nfd()
        .filter(|&ch| !is_combining_mark(ch))
        .collect()
}

/// Test literal constraints against the exact text of a passage.
pub fn eligible(text: &str, options: &Query) -> bool {
    if options.require.is_empty() && options.exclude.is_empty() {
        return true;
    }

    let text = fold(text);
    options
        .require
        .iter()
        .all(|term| text.contains(&fold(term)))
        && options
            .exclude
            .iter()
            .all(|term| !text.contains(&fold(term)))
}

/// Pick an eligible sentence with positive lexical evidence, or keep an eligible parent.
pub fn sentence_excerpt(
    text: &str,
    query: &Query,
    terms: &BTreeSet<String>,
) -> Option<Range<usize>> {
    let mut best = None;
    let mut best_hits = 0;
    for (offset, raw) in text.split_sentence_bound_indices() {
        let sentence = raw.trim();
        let hits = lexical_terms(sentence)
            .into_iter()
            .filter(|term| terms.contains(term))
            .collect::<BTreeSet<_>>()
            .len();
        if hits > best_hits && eligible(sentence, query) {
            let start = offset + raw.len() - raw.trim_start().len();
            best = Some(start..start + sentence.len());
            best_hits = hits;
        }
    }
    best.or_else(|| eligible(text, query).then_some(0..text.len()))
}

/// Return folded words and identifier components, preserving term frequency.
pub fn lexical_terms(text: &str) -> Vec<String> {
    let normalized: String = text.nfc().collect();
    let mut terms = Vec::new();
    let mut add = |word: &str| {
        let term = fold(word);
        if !term.is_empty() && STOP_WORDS.binary_search(&term.as_str()).is_err() {
            terms.push(term);
        }
    };

    for word in normalized
        .split(|ch: char| !ch.is_alphanumeric() && !is_combining_mark(ch))
        .filter(|word| !word.is_empty())
    {
        add(word);

        let mut chars = word
            .char_indices()
            .filter(|&(_, ch)| !is_combining_mark(ch))
            .peekable();
        let mut previous = None::<char>;
        let mut start = 0;
        while let Some((index, ch)) = chars.next() {
            if ch.is_uppercase()
                && let Some(previous) = previous
                && (previous.is_lowercase()
                    || (previous.is_uppercase()
                        && chars.peek().is_some_and(|&(_, next)| next.is_lowercase())))
            {
                add(&word[start..index]);
                start = index;
            }
            previous = Some(ch);
        }
        if start > 0 {
            add(&word[start..]);
        }
    }
    terms
}

const STOP_WORDS: &[&str] = &[
    "a", "aby", "ale", "an", "and", "are", "as", "at", "az", "be", "been", "bez", "but", "by",
    "byl", "byla", "byli", "bylo", "byt", "can", "co", "could", "did", "do", "does", "for", "from",
    "had", "has", "have", "ho", "how", "i", "in", "is", "it", "ja", "jak", "jako", "je", "jeho",
    "jej", "jeste", "ji", "jich", "jsem", "jsme", "jsou", "jste", "k", "kam", "kde", "kdo", "kdy",
    "kdyz", "ktera", "ktere", "ktery", "ma", "me", "mi", "mne", "mu", "na", "nad", "ne", "nebo",
    "nez", "o", "od", "of", "on", "or", "our", "po", "pod", "pred", "pri", "pro", "proc", "proto",
    "protoze", "s", "se", "should", "si", "t", "tak", "take", "ten", "that", "the", "their",
    "them", "there", "these", "they", "this", "those", "to", "u", "uz", "v", "ve", "was", "we",
    "were", "what", "when", "where", "which", "who", "why", "will", "with", "would", "you", "your",
    "z", "za", "ze", "zeho",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_unicode_case_and_canonical_accents_but_preserves_wording() {
        assert_eq!(fold("PŘÍLIŠ  Drahy\u{301}!\n"), "prilis  drahy!\n");
        assert_eq!(fold("Straße / STRASSE / Σς"), "strasse / strasse / σσ");
    }

    #[test]
    fn literal_filters_use_normalized_passage_only() {
        let mut query = Query {
            require: vec!["PRILIS DRAHY".into(), "aws".into()],
            exclude: vec!["Azure".into()],
            ..Default::default()
        };
        assert!(eligible("AWS byl příliš drahý.", &query));
        assert!(!eligible("AWS byla příliš drahá.", &query));
        assert!(!eligible("AWS byl příliš  drahý.", &query));
        assert!(!eligible("Příliš drahý.", &query));
        assert!(!eligible("AWS byl příliš drahý. AZURE.", &query));
        query.require.clear();
        assert!(eligible("Příliš drahý.", &query));
    }

    #[test]
    fn lexical_tokens_cover_czech_and_technical_identifiers() {
        assert_eq!(
            lexical_terms("Proč jsme změnili hosting for HTTPServer ERR_CONN-42? Hosting."),
            [
                "zmenili",
                "hosting",
                "httpserver",
                "http",
                "server",
                "err",
                "conn",
                "42",
                "hosting"
            ]
        );
        assert_eq!(
            lexical_terms("retryLimit2 Příliš"),
            ["retrylimit2", "retry", "limit2", "prilis"]
        );
    }
}
