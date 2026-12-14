use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Inclusive UTF-8 byte offset into the source.
    pub start: usize,
    /// Exclusive UTF-8 byte offset into the source.
    pub end: usize,
    /// Passage text with any heading context prepended, before the model prefix.
    pub input: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChunkVariant {
    #[default]
    Reference,
    #[serde(rename = "tokens-256")]
    Tokens256,
    #[serde(rename = "tokens-128")]
    Tokens128,
    Overlap,
    NoHeadings,
}

impl ChunkVariant {
    pub fn is_reference(&self) -> bool {
        *self == Self::Reference
    }

    pub fn passage_budget(self) -> Option<usize> {
        match self {
            Self::Tokens256 => Some(256),
            Self::Tokens128 => Some(128),
            _ => None,
        }
    }
}

/// Split a source within the model budget, keeping a short source whole.
///
/// Longer sources are split at Markdown headings and paragraph boundaries where possible.
/// `fits` measures complete passage input, including any generated context. The
/// caller accounts for the model's passage prefix and special tokens.
pub fn chunk(
    text: &str,
    fits: impl FnMut(&str) -> Result<bool, String>,
) -> Result<Vec<Chunk>, String> {
    chunk_with_variant(text, ChunkVariant::Reference, fits)
}

pub fn chunk_with_variant(
    text: &str,
    variant: ChunkVariant,
    mut fits: impl FnMut(&str) -> Result<bool, String>,
) -> Result<Vec<Chunk>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    if fits(text)? {
        return Ok(vec![Chunk {
            start: 0,
            end: text.len(),
            input: text.to_owned(),
        }]);
    }

    let (headings, paragraphs) = structure(text);
    let mut hierarchy = Vec::<(HeadingLevel, &str)>::new();
    let mut chunks = Vec::new();
    let overlap = variant == ChunkVariant::Overlap;
    let preamble_end = headings.first().map_or(text.len(), |heading| heading.start);
    if headings.is_empty() || !text[..preamble_end].trim().is_empty() {
        split_section(
            text,
            0..preamble_end,
            &[],
            &paragraphs,
            overlap,
            &mut fits,
            &mut chunks,
        )?;
    }
    for (index, heading) in headings.iter().enumerate() {
        while hierarchy
            .last()
            .is_some_and(|&(level, _)| level >= heading.level)
        {
            hierarchy.pop();
        }
        hierarchy.push((heading.level, &heading.title));
        let titles: Vec<_> = hierarchy
            .iter()
            .map(|&(_, title)| title)
            .filter(|title| variant != ChunkVariant::NoHeadings && !title.is_empty())
            .collect();
        let start = if index == 0 && chunks.is_empty() {
            0
        } else {
            heading.start
        };
        let end = headings
            .get(index + 1)
            .map_or(text.len(), |next| next.start);
        split_section(
            text,
            start..end,
            &titles,
            &paragraphs,
            overlap,
            &mut fits,
            &mut chunks,
        )?;
    }
    Ok(chunks)
}

struct Heading {
    level: HeadingLevel,
    start: usize,
    title: String,
}

fn structure(text: &str) -> (Vec<Heading>, Vec<usize>) {
    let mut headings = Vec::new();
    let mut paragraphs = Vec::new();
    let mut depth = 0;
    let mut current: Option<Heading> = None;
    for (event, range) in Parser::new(text).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0
                    && let Tag::Heading { level, .. } = tag
                {
                    current = Some(Heading {
                        level,
                        start: range.start,
                        title: String::new(),
                    });
                }
                depth += 1;
            }
            Event::End(tag) => {
                depth -= 1;
                if tag == TagEnd::Paragraph {
                    paragraphs.push(range.end);
                }
                if depth == 0
                    && let TagEnd::Heading(_) = tag
                    && let Some(mut heading) = current.take()
                {
                    heading.title = heading.title.trim().to_owned();
                    headings.push(heading);
                }
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some(heading) = current.as_mut() {
                    heading.title.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(heading) = current.as_mut() {
                    heading.title.push(' ');
                }
            }
            _ => {}
        }
    }
    (headings, paragraphs)
}

fn split_section(
    text: &str,
    range: Range<usize>,
    mut titles: &[&str],
    paragraphs: &[usize],
    overlap: bool,
    fits: &mut impl FnMut(&str) -> Result<bool, String>,
    chunks: &mut Vec<Chunk>,
) -> Result<(), String> {
    if range.is_empty() {
        return Ok(());
    }
    let start = range.start;
    let first = paragraphs.partition_point(|&boundary| boundary <= start);
    let last = paragraphs.partition_point(|&boundary| boundary < range.end);
    let section = &text[range];
    let mut prefix = heading_prefix(titles);
    while !titles.is_empty() && !fits(&prefix)? {
        titles = &titles[1..];
        prefix = heading_prefix(titles);
    }
    let paragraphs = paragraphs[first..last]
        .iter()
        .map(|&boundary| boundary - start);
    let boundaries = Boundaries::new(section, paragraphs);
    let mut offset = 0;
    let mut covered = 0;
    while offset < section.len() {
        let remainder = &section[offset..];
        let mut fits_prefix = |length| fits(&passage(&prefix, &remainder[..length]));
        let length = fitting_prefix(remainder, &mut fits_prefix)?;
        if offset < covered && offset + length <= covered {
            offset = covered;
            continue;
        }
        if length == 0 {
            if titles.is_empty() {
                return Err(format!(
                    "model budget cannot fit passage at byte {}",
                    start + offset
                ));
            }
            // Drop the oldest ancestor first if the context prevents progress.
            titles = &titles[1..];
            prefix = heading_prefix(titles);
            continue;
        }

        let maximum = offset + length;
        let mut next = maximum;
        if maximum < section.len() {
            let grapheme = remainder
                .grapheme_indices(true)
                .map(|(index, _)| offset + index)
                .take_while(|&boundary| boundary <= maximum)
                .last();
            for boundary in boundaries.before(maximum).chain(grapheme) {
                if boundary > covered && (boundary == maximum || fits_prefix(boundary - offset)?) {
                    next = boundary;
                    break;
                }
            }
        }
        chunks.push(Chunk {
            start: start + offset,
            end: start + next,
            input: passage(&prefix, &section[offset..next]),
        });
        covered = next;
        let overlap_start = next.saturating_sub(128).max(offset + (next - offset) / 2);
        offset = if overlap && next < section.len() {
            let first = boundaries
                .words
                .partition_point(|&word| word < overlap_start);
            boundaries.words[first..]
                .first()
                .copied()
                .filter(|&word| word > offset && word < next)
                .unwrap_or(next)
        } else {
            next
        };
    }
    Ok(())
}

fn heading_prefix(titles: &[&str]) -> String {
    if titles.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", titles.join(" > "))
    }
}

fn passage(prefix: &str, body: &str) -> String {
    let mut input = String::with_capacity(prefix.len() + body.len());
    input.push_str(prefix);
    input.push_str(body);
    input
}

struct Boundaries {
    paragraphs: Vec<usize>,
    sentences: Vec<usize>,
    words: Vec<usize>,
}

impl Boundaries {
    fn new(text: &str, paragraphs: impl Iterator<Item = usize>) -> Self {
        let mut paragraphs: Vec<_> = paragraphs.collect();
        let mut offset = 0;
        let mut previous_blank = true;
        for line in text.split_inclusive('\n') {
            let blank = line.trim().is_empty();
            if blank && !previous_blank {
                paragraphs.push(offset);
            }
            previous_blank = blank;
            offset += line.len();
        }
        paragraphs.sort_unstable();
        paragraphs.dedup();
        Self {
            paragraphs,
            sentences: text
                .split_sentence_bound_indices()
                .map(|(start, _)| start)
                .collect(),
            words: text
                .split_word_bound_indices()
                .map(|(start, _)| start)
                .collect(),
        }
    }

    fn before(&self, end: usize) -> impl Iterator<Item = usize> + '_ {
        [&self.paragraphs, &self.sentences, &self.words]
            .into_iter()
            .filter_map(move |boundaries| {
                let count = boundaries.partition_point(|&boundary| boundary <= end);
                boundaries[..count].last().copied()
            })
    }
}

fn fitting_prefix(
    text: &str,
    fits: &mut impl FnMut(usize) -> Result<bool, String>,
) -> Result<usize, String> {
    // Exponential probes avoid repeatedly tokenizing the tail of a long passage.
    let mut lower = 0;
    let mut upper = text.ceil_char_boundary(text.len().min(256));
    while fits(upper)? {
        if upper == text.len() {
            return Ok(upper);
        }
        lower = upper;
        upper = text.ceil_char_boundary(text.len().min(upper.saturating_mul(2)));
    }
    let first_failure = upper;
    loop {
        let middle = text.floor_char_boundary(lower + (upper - lower) / 2);
        if middle == lower {
            break;
        }
        if fits(middle)? {
            lower = middle;
        } else {
            upper = middle;
        }
    }
    if lower == 0 {
        // A longer prefix can use fewer tokens than an isolated character.
        for (end, _) in text
            .char_indices()
            .skip(1)
            .take_while(|&(end, _)| end < first_failure)
        {
            if fits(end)? {
                return Ok(end);
            }
        }
    }
    Ok(lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify_spans(text: &str, chunks: &[Chunk], budget: usize) {
        let mut offset = 0;
        for chunk in chunks {
            assert_eq!(chunk.start, offset);
            assert!(chunk.end > chunk.start);
            assert!(chunk.input.ends_with(&text[chunk.start..chunk.end]));
            assert!(chunk.input.len() <= budget);
            offset = chunk.end;
        }
        assert_eq!(offset, text.len());
    }

    #[test]
    fn short_documents_are_kept_whole_without_duplicating_headings() {
        let text = "# Přehled\n\nA mixed-language note.\r\n";
        assert_eq!(
            chunk(text, |input| Ok(input.len() <= text.len())).unwrap(),
            [Chunk {
                start: 0,
                end: text.len(),
                input: text.into()
            }]
        );
        assert!(
            chunk(" \n\t", |_| panic!("empty source does not need a model"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn respects_sections_and_heading_hierarchy_and_ignores_fenced_headings() {
        let text = "Preamble.\n\n# Parent *section*\n\n## Child\n\nČeský text.\n\n~~~\n# code\n~~~\n\n# Sibling\n\nMore text.\n";
        let budget = 72;
        let chunks = chunk(text, |input| Ok(input.len() <= budget)).unwrap();
        verify_spans(text, &chunks, budget);
        let child = text.find("## Child").unwrap();
        let sibling = text.find("# Sibling").unwrap();
        let child_chunks: Vec<_> = chunks
            .iter()
            .filter(|part| (child..sibling).contains(&part.start))
            .collect();
        assert_eq!(child_chunks[0].start, child);
        assert!(
            child_chunks
                .iter()
                .all(|part| part.input.starts_with("Parent section > Child\n\n"))
        );
        assert!(
            chunks
                .iter()
                .any(|part| part.start == sibling && part.input.starts_with("Sibling\n\n"))
        );
    }

    #[test]
    fn splits_at_paragraphs_before_sentences_then_uses_utf8_fallback() {
        let text = "First paragraph.\r\n\r\nA sentence. Another sentence. Yet another.";
        let chunks = chunk(text, |input| Ok(input.len() <= 33)).unwrap();
        verify_spans(text, &chunks, 33);
        assert_eq!(chunks[0].end, "First paragraph.\r\n".len());
        assert_eq!(
            &text[chunks[1].start..chunks[1].end],
            "\r\nA sentence. Another sentence. "
        );

        let text = "žluťoučký🐈🐈";
        let chunks = chunk(text, |input| Ok(input.len() <= 5)).unwrap();
        verify_spans(text, &chunks, 5);
        assert!(chunks.len() > 2);
    }

    #[test]
    fn overlap_adds_boundary_context_without_gaps_or_crossing_sections() {
        let text = format!(
            "# První\n{}\n# Druhá\n{}",
            "žluťoučký kůň běží dále. ".repeat(9),
            "🐈".repeat(90)
        );
        let chunks =
            chunk_with_variant(&text, ChunkVariant::Overlap, |input| Ok(input.len() <= 86))
                .unwrap();
        let second_section = text.find("# Druhá").unwrap();
        let mut covered = 0;
        let mut overlapped = false;
        for chunk in chunks {
            assert!(chunk.start <= covered && chunk.end > covered);
            assert!(covered - chunk.start <= 128);
            assert!(chunk.end <= second_section || chunk.start >= second_section);
            assert!(chunk.input.ends_with(&text[chunk.start..chunk.end]));
            assert!(chunk.input.len() <= 86);
            overlapped |= chunk.start < covered;
            covered = chunk.end;
        }
        assert!(overlapped);
        assert_eq!(covered, text.len());
    }

    #[test]
    fn overlap_recovers_text_split_at_a_word_boundary() {
        let text = "one two three four five six seven eight";
        let fits = |input: &str| Ok(input.len() <= 19);
        let contains_answer = |part: &Chunk| text[part.start..part.end].contains("four five");
        assert!(!chunk(text, fits).unwrap().iter().any(contains_answer));
        assert!(
            chunk_with_variant(text, ChunkVariant::Overlap, fits)
                .unwrap()
                .iter()
                .any(contains_answer)
        );
    }

    #[test]
    fn disabling_enrichment_retains_source_headings_and_short_sources() {
        let text = "# Přehled\n\nFirst sentence. Another sentence.\n\n## Child\n\nČeský text.";
        let chunks =
            chunk_with_variant(
                text,
                ChunkVariant::NoHeadings,
                |input| Ok(input.len() <= 38),
            )
            .unwrap();
        verify_spans(text, &chunks, 38);
        assert!(
            chunks
                .iter()
                .all(|part| part.input == text[part.start..part.end])
        );
        assert!(
            chunks
                .iter()
                .any(|part| part.start == text.find("## Child").unwrap())
        );
        for variant in [ChunkVariant::NoHeadings, ChunkVariant::Overlap] {
            let whole = chunk_with_variant(text, variant, |_| Ok(true)).unwrap();
            assert_eq!(
                whole,
                [Chunk {
                    start: 0,
                    end: text.len(),
                    input: text.into()
                }]
            );
        }
    }

    #[test]
    fn handles_setext_and_broken_markdown_and_drops_unusable_context() {
        let text = "An oversized heading\n====================\n\nUnclosed **markup and `code.\n";
        let chunks = chunk(text, |input| Ok(input.len() <= 12)).unwrap();
        verify_spans(text, &chunks, 12);
        assert!(
            chunks
                .iter()
                .all(|part| part.input == text[part.start..part.end])
        );
        let chunks = chunk(text, |input| Ok(input.len() <= 48)).unwrap();
        assert!(chunks[0].input.starts_with("An oversized heading\n\n"));
    }

    #[test]
    fn journal_append_preserves_completed_chunks_and_their_model_inputs() {
        let journal = "# Journal\n\nFirst entry with details.\n\nSecond entry with details.\n\nThird entry with details.\n";
        let appended = format!("{journal}\nA newly appended entry with details.\n");
        let budget = 55;
        let before = chunk(journal, |input| Ok(input.len() <= budget)).unwrap();
        let after = chunk(&appended, |input| Ok(input.len() <= budget)).unwrap();
        verify_spans(&appended, &after, budget);
        assert!(before.len() >= 3);
        assert_eq!(&after[..before.len() - 1], &before[..before.len() - 1]);
    }

    #[test]
    fn propagates_fit_errors_and_reports_impossible_budget() {
        assert_eq!(
            chunk("Note.", |_| Err("tokenizer failed".into())).unwrap_err(),
            "tokenizer failed"
        );
        assert!(
            chunk("🙂", |input| Ok(input.len() <= 3))
                .unwrap_err()
                .contains("byte 0")
        );
    }
}
