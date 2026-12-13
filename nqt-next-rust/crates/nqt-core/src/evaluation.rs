use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use serde::Serialize;

use crate::{Location, SearchResult};

pub const EARLY_CUTOFF: usize = 3;

#[derive(Debug, Serialize)]
pub struct CaseScore {
    pub judged_bytes: usize,
    pub covered_bytes: usize,
    pub returned_bytes: usize,
    pub relevant_returned_bytes_by_rank: Vec<usize>,
    pub judged_spans: usize,
    pub hit_spans: usize,
    pub first_relevant_rank: Option<usize>,
    pub precision_at_3: f64,
    pub reciprocal_rank: f64,
    pub answer_coverage: Option<f64>,
    pub passage_precision: Option<f64>,
    pub span_recall: Option<f64>,
    pub false_positive: bool,
    pub false_abstention: bool,
}

/// Score overlaps in UTF-8 bytes against exact source IDs and revisions. Any
/// positive overlap is a rank hit; missing ranks count as misses at cutoff 3.
/// Coverage unions source ranges, while precision unions offsets within each
/// passage across all its locations. Repeated result texts earn rank and passage
/// credit only at their first matching rank. Empty judgments mean unanswerable.
pub fn score_case(judgments: &[Location], results: &[SearchResult]) -> CaseScore {
    let judgments: BTreeSet<_> = judgments
        .iter()
        .filter(|span| span.start < span.end)
        .map(|span| (source_key(span), span.start, span.end))
        .collect();
    let mut judged = BTreeMap::<_, Vec<Range<usize>>>::new();
    let mut covered = BTreeMap::<_, Vec<Range<usize>>>::new();
    let mut hit_spans = BTreeSet::new();
    let mut credited_texts = BTreeSet::new();
    let mut relevant_returned_bytes_by_rank = Vec::with_capacity(results.len());

    for &(key, start, end) in &judgments {
        judged.entry(key).or_default().push(start..end);
    }

    for result in results {
        let mut relative = Vec::new();
        for location in &result.locations {
            if location.end.checked_sub(location.start) != Some(result.text.len()) {
                continue;
            }
            let key = source_key(location);
            for span in judged.get(&key).into_iter().flatten() {
                let start = span.start.max(location.start);
                let end = span.end.min(location.end);
                if start < end {
                    covered.entry(key).or_default().push(start..end);
                    hit_spans.insert((key, span.start, span.end));
                    relative.push((start - location.start)..(end - location.start));
                }
            }
        }
        let relevant_bytes = if !relative.is_empty() && credited_texts.insert(result.text.as_str())
        {
            union_len(&mut relative)
        } else {
            0
        };
        relevant_returned_bytes_by_rank.push(relevant_bytes);
    }

    let judged_bytes = judged.values_mut().map(|ranges| union_len(ranges)).sum();
    let covered_bytes = covered.values_mut().map(|ranges| union_len(ranges)).sum();
    let returned_bytes = results.iter().map(|result| result.text.len()).sum();
    let first_relevant_rank = relevant_returned_bytes_by_rank
        .iter()
        .position(|&bytes| bytes > 0)
        .map(|index| index + 1);
    let top_hits = relevant_returned_bytes_by_rank
        .iter()
        .take(EARLY_CUTOFF)
        .filter(|&&bytes| bytes > 0)
        .count();

    CaseScore {
        judged_bytes,
        covered_bytes,
        returned_bytes,
        judged_spans: judgments.len(),
        hit_spans: hit_spans.len(),
        first_relevant_rank,
        precision_at_3: top_hits as f64 / EARLY_CUTOFF as f64,
        reciprocal_rank: first_relevant_rank.map_or(0.0, |rank| 1.0 / rank as f64),
        answer_coverage: fraction(covered_bytes, judged_bytes),
        passage_precision: fraction(relevant_returned_bytes_by_rank.iter().sum(), returned_bytes),
        span_recall: fraction(hit_spans.len(), judgments.len()),
        relevant_returned_bytes_by_rank,
        false_positive: judgments.is_empty() && !results.is_empty(),
        false_abstention: !judgments.is_empty() && results.is_empty(),
    }
}

fn source_key(location: &Location) -> (&str, &str) {
    (&location.source_id, &location.revision)
}

fn union_len(ranges: &mut [Range<usize>]) -> usize {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut end = 0;
    let mut total = 0;
    for range in ranges {
        total += range.end.saturating_sub(range.start.max(end));
        end = end.max(range.end);
    }
    total
}

fn fraction(numerator: usize, denominator: usize) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(source_id: &str, start: usize, end: usize) -> Location {
        Location {
            source_id: source_id.into(),
            revision: "r1".into(),
            start,
            end,
        }
    }

    fn result(text: &str, locations: Vec<Location>) -> SearchResult {
        SearchResult {
            text: text.into(),
            locations,
            score: 1.0,
        }
    }

    #[test]
    fn wrong_passage_in_the_right_file_does_not_match() {
        let judged = location("journal", 12, 17);
        let mut stale = judged.clone();
        stale.revision = "r0".into();
        let score = score_case(
            &[judged],
            &[
                result("distractor", vec![location("journal", 0, 10)]),
                result("stale", vec![stale]),
            ],
        );
        assert_eq!(score.first_relevant_rank, None);
        assert_eq!(score.answer_coverage, Some(0.0));
        assert_eq!(score.span_recall, Some(0.0));
        assert_eq!(score.passage_precision, Some(0.0));
        assert!(!score.false_abstention);
    }

    #[test]
    fn extra_context_hurts_precision_but_not_coverage() {
        let judgments = [location("journal", 2, 6), location("journal", 4, 6)];
        let score = score_case(
            &judgments,
            &[result("x čaj x", vec![location("journal", 0, 8)])],
        );
        assert_eq!(score.judged_bytes, 4);
        assert_eq!(score.answer_coverage, Some(1.0));
        assert_eq!(score.passage_precision, Some(0.5));
        assert_eq!(score.span_recall, Some(1.0));
    }

    #[test]
    fn duplicate_locations_count_once_per_passage_and_once_per_source_range() {
        let first = location("a", 0, 4);
        let second = location("b", 9, 13);
        let noise = location("c", 1, 5);
        let hit = result("čaj", vec![noise, first.clone(), second.clone()]);
        let score = score_case(&[first.clone(), first, second], &[hit.clone(), hit]);
        assert_eq!(score.judged_spans, 2);
        assert_eq!(score.hit_spans, 2);
        assert_eq!(score.covered_bytes, 8);
        assert_eq!(score.relevant_returned_bytes_by_rank, [4, 0]);
        assert_eq!(score.passage_precision, Some(0.5));
        assert_eq!(score.precision_at_3, 1.0 / 3.0);
    }

    #[test]
    fn unanswerable_false_positives_and_answerable_abstentions_are_separate() {
        let abstain = score_case(&[location("a", 0, 4)], &[]);
        assert!(abstain.false_abstention);
        assert_eq!(abstain.passage_precision, None);
        let false_positive = score_case(&[], &[result("čaj", vec![location("a", 0, 4)])]);
        assert!(false_positive.false_positive);
        assert_eq!(false_positive.answer_coverage, None);
        assert!(!score_case(&[], &[]).false_positive);
    }
}
