use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use serde::Serialize;

use crate::{Location, SearchResult};

pub const EARLY_CUTOFF: usize = 3;

#[derive(Clone, Debug, Serialize)]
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

/// A judged span with an optional relevance grade.
#[derive(Clone, Debug, Serialize)]
pub struct JudgedSpan {
    pub location: Location,
    /// 1..=3 when graded, higher meaning more relevant. `None` still counts
    /// as relevant: ungraded spans gain grade 1 and are never negatives.
    pub grade: Option<u8>,
}

/// Normalized discounted cumulative gain over judged spans. Each rank earns
/// the highest grade among the judged spans first overlapping it there,
/// discounted by 1/log2(r + 1), following the same rank-hit rule as
/// `score_case`. The ideal orders all judged grades descending, one per rank,
/// so bundling several spans into one result cannot score above hitting them
/// separately. Identical judged spans count once at their highest grade.
/// `None` when there are no judged spans.
pub fn normalized_discounted_gain(judged: &[JudgedSpan], results: &[SearchResult]) -> Option<f64> {
    type SpanKey<'a> = (&'a str, &'a str, usize, usize);

    let mut gains: BTreeMap<SpanKey, u8> = BTreeMap::new();
    for span in judged {
        if span.location.start >= span.location.end {
            continue;
        }
        let key = (
            span.location.source_id.as_str(),
            span.location.revision.as_str(),
            span.location.start,
            span.location.end,
        );
        let grade = gains.entry(key).or_insert(0);
        *grade = (*grade).max(span.grade.unwrap_or(1));
    }
    if gains.is_empty() {
        return None;
    }

    let mut hit = BTreeSet::new();
    let mut gain = 0.0;
    for (index, result) in results.iter().enumerate() {
        let mut first_hits = Vec::new();
        for location in &result.locations {
            if location.end.checked_sub(location.start) != Some(result.text.len()) {
                continue;
            }
            for (&key, &grade) in &gains {
                if hit.contains(&key)
                    || key.0 != location.source_id.as_str()
                    || key.1 != location.revision.as_str()
                    || key.2.max(location.start) >= key.3.min(location.end)
                {
                    continue;
                }
                first_hits.push((key, grade));
            }
        }
        let Some(&(_, grade)) = first_hits.iter().max_by_key(|&(_, grade)| grade) else {
            continue;
        };
        for &(key, _) in &first_hits {
            hit.insert(key);
        }
        gain += grade as f64 / ((index + 2) as f64).log2();
    }

    let mut ideal: Vec<f64> = gains.values().map(|&grade| grade as f64).collect();
    ideal.sort_unstable_by(|a, b| b.total_cmp(a));
    let ideal_gain: f64 = ideal
        .iter()
        .enumerate()
        .map(|(index, grade)| grade / ((index + 2) as f64).log2())
        .sum();
    Some(gain / ideal_gain)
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

    #[test]
    fn wrong_passage_in_the_right_file_earns_no_credit() {
        let judged = JudgedSpan {
            location: location("journal", 40, 52),
            grade: Some(3),
        };
        let results = [result("distractor", vec![location("journal", 0, 10)])];
        let score = score_case(std::slice::from_ref(&judged.location), &results);
        assert_eq!(score.first_relevant_rank, None);
        assert_eq!(score.answer_coverage, Some(0.0));
        assert_eq!(score.span_recall, Some(0.0));
        assert_eq!(score.passage_precision, Some(0.0));
        assert_eq!(normalized_discounted_gain(&[judged], &results), Some(0.0));
    }

    #[test]
    fn excessive_context_keeps_coverage_and_drops_precision() {
        // 25 judged bytes inside a 100-byte returned passage.
        let text = format!(
            "{}{}{}",
            "x".repeat(40),
            "the relevant passage here",
            "y".repeat(35)
        );
        let judged = JudgedSpan {
            location: location("a", 40, 65),
            grade: None,
        };
        let results = [result(&text, vec![location("a", 0, 100)])];
        let score = score_case(std::slice::from_ref(&judged.location), &results);
        assert_eq!(score.answer_coverage, Some(1.0));
        assert_eq!(score.passage_precision, Some(0.25));
        assert_eq!(score.first_relevant_rank, Some(1));
        assert_eq!(normalized_discounted_gain(&[judged], &results), Some(1.0));
    }

    #[test]
    fn duplicate_results_match_through_any_location_once() {
        let judged_a = location("a", 4, 8);
        let judged_b = location("b", 20, 24);
        // The first attributed location is noise; the match comes later.
        let hit = result(
            "čaj",
            vec![location("noise", 0, 4), judged_a.clone(), judged_b.clone()],
        );
        let score = score_case(&[judged_a, judged_b], &[hit.clone(), hit]);
        assert_eq!(score.answer_coverage, Some(1.0));
        assert_eq!(score.covered_bytes, 8);
        assert_eq!(score.relevant_returned_bytes_by_rank, [4, 0]);
        assert_eq!(score.passage_precision, Some(0.5));
        assert_eq!(score.first_relevant_rank, Some(1));
    }

    #[test]
    fn graded_labels_rank_results_and_ungraded_stay_relevant() {
        let strong = JudgedSpan {
            location: location("a", 0, 6),
            grade: Some(3),
        };
        let weak = JudgedSpan {
            location: location("b", 9, 13),
            grade: Some(1),
        };
        let judged = [strong.clone(), weak.clone()];
        let weak_first = [
            result("weak", vec![weak.location.clone()]),
            result("strong", vec![strong.location.clone()]),
        ];
        let expected = (1.0 + 3.0 / 3f64.log2()) / (3.0 + 1.0 / 3f64.log2());
        let gain = normalized_discounted_gain(&judged, &weak_first).unwrap();
        assert!((gain - expected).abs() < 1e-12);
        let strong_first = [
            result("strong", vec![strong.location.clone()]),
            result("weak", vec![weak.location.clone()]),
        ];
        assert_eq!(
            normalized_discounted_gain(&judged, &strong_first),
            Some(1.0)
        );
    }

    #[test]
    fn bundled_spans_cannot_outscore_hitting_them_separately() {
        let strong = JudgedSpan {
            location: location("a", 0, 6),
            grade: Some(3),
        };
        let weak = JudgedSpan {
            location: location("a", 100, 106),
            grade: Some(2),
        };
        let bundled = [result(
            "strong",
            vec![strong.location.clone(), weak.location.clone()],
        )];
        let gain = normalized_discounted_gain(&[strong.clone(), weak.clone()], &bundled).unwrap();
        assert!((gain - 3.0 / (3.0 + 2.0 / 3f64.log2())).abs() < 1e-12);
    }

    #[test]
    fn ungraded_spans_are_relevant_and_never_negatives() {
        let judged = [JudgedSpan {
            location: location("a", 0, 4),
            grade: None,
        }];
        let locations = judged
            .iter()
            .map(|span| span.location.clone())
            .collect::<Vec<_>>();
        assert!(score_case(&locations, &[]).false_abstention);
        assert!(
            !score_case(&locations, &[result("čaj", vec![location("a", 0, 4)])]).false_positive
        );
        assert_eq!(
            normalized_discounted_gain(&judged, &[result("čaj", vec![location("a", 0, 4)])]),
            Some(1.0)
        );
    }
}
