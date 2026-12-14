import { readFile } from "node:fs/promises";
import { isDeepStrictEqual as equal } from "node:util";

const args = process.argv.slice(2);
const requireIdentical = args.includes("--require-identical");
const paths = args.filter((arg) => arg !== "--require-identical");
if (paths.length !== 2) {
	throw new Error(
		"Usage: node scripts/compare-reports.mjs BASELINE VARIANT [--require-identical]",
	);
}

const [baseline, variant] = await Promise.all(
	paths.map(async (path) => JSON.parse(await readFile(path, "utf8"))),
);
const mean = (values) =>
	values.length
		? values.reduce((sum, value) => sum + value, 0) / values.length
		: null;
const sum = (values) => values.reduce((total, value) => total + value, 0);

function quality(cases) {
	const answerable = cases.filter(({ judgments }) => judgments.length);
	const scores = answerable.map(({ score }) => score);
	const returnedBytes = sum(scores.map((score) => score.returned_bytes));
	return {
		answerable: answerable.length,
		unanswerable: cases.length - answerable.length,
		rank_1_hits: scores.filter((score) => score.first_relevant_rank === 1)
			.length,
		missed_answerable: scores.filter(
			(score) => score.first_relevant_rank === null,
		).length,
		false_abstentions: scores.filter((score) => score.false_abstention).length,
		false_positives: cases.filter(({ score }) => score.false_positive).length,
		precision_at_3: mean(scores.map((score) => score.precision_at_3)),
		byte_weighted_precision: returnedBytes
			? sum(scores.flatMap((score) => score.relevant_returned_bytes_by_rank)) /
				returnedBytes
			: null,
		answer_coverage: mean(scores.map((score) => score.answer_coverage)),
		span_recall: mean(scores.map((score) => score.span_recall)),
		ndcg: mean(cases.flatMap(({ ndcg }) => (ndcg == null ? [] : [ndcg]))),
	};
}

function differences(left, right) {
	return Object.fromEntries(
		Object.keys(left).map((key) => [
			key,
			{
				baseline: left[key],
				variant: right[key],
				delta:
					typeof left[key] === "number" && typeof right[key] === "number"
						? right[key] - left[key]
						: null,
			},
		]),
	);
}

function queryTiming(entry) {
	return {
		elapsed_ms: entry.elapsed_ms,
		semantic_ms: entry.stages.semantic_precise_ms ?? entry.stages.semantic_ms,
		model_initialization_ms: entry.stages.model_initialization_ms,
	};
}

function orderDiff(left, right) {
	const ordered = (entries) =>
		entries.map(({ locations }) => JSON.stringify(locations));
	const a = ordered(left);
	const b = ordered(right);
	const sameSet = a.length === b.length && equal([...a].sort(), [...b].sort());
	return {
		same_order: equal(a, b),
		same_members: sameSet,
		common: a.filter((id) => b.includes(id)).length,
		baseline_count: a.length,
		variant_count: b.length,
		differing_ranks: Array.from(
			{ length: Math.max(a.length, b.length) },
			(_, index) => index,
		)
			.filter((index) => a[index] !== b[index])
			.map((index) => index + 1),
	};
}

function candidateDiff(a, b) {
	const left = a.semantic_before_gate;
	const right = b.semantic_before_gate;
	const scores = new Map(
		left.map((entry) => [JSON.stringify(entry.locations), entry.similarity]),
	);
	const shared = right.filter((entry) =>
		scores.has(JSON.stringify(entry.locations)),
	);
	const drift = shared.map((entry) =>
		Math.abs(entry.similarity - scores.get(JSON.stringify(entry.locations))),
	);
	return {
		semantic_before_gate: orderDiff(left, right),
		semantic_admitted: orderDiff(
			left.slice(0, a.semantic_admitted),
			right.slice(0, b.semantic_admitted),
		),
		lexical_before_admission: orderDiff(
			a.lexical_before_admission,
			b.lexical_before_admission,
		),
		lexical_admitted: orderDiff(a.lexical_admitted, b.lexical_admitted),
		max_shared_similarity_delta: drift.length ? Math.max(...drift) : null,
	};
}

function firstJudgedRanks(entry) {
	const candidates = entry.candidates;
	if (!candidates) return null;
	const firstHit = (ranked) =>
		ranked.find(({ locations }) =>
			locations.some((location) =>
				entry.judgments.some(
					(judged) =>
						location.source_id === judged.source_id &&
						location.revision === judged.revision &&
						location.start < judged.end &&
						judged.start < location.end,
				),
			),
		)?.rank ?? null;
	const semantic = candidates.semantic_before_gate;
	return {
		semantic_before_gate: firstHit(semantic),
		semantic_admitted: firstHit(
			semantic.slice(0, candidates.semantic_admitted),
		),
		lexical_before_admission: firstHit(candidates.lexical_before_admission),
		lexical_admitted: firstHit(candidates.lexical_admitted),
		returned: entry.score.first_relevant_rank,
	};
}

if (
	baseline.dataset !== variant.dataset ||
	Boolean(baseline.redacted) !== Boolean(variant.redacted) ||
	!equal(baseline.scoring, variant.scoring)
) {
	throw new Error(
		"Reports must use the same dataset label, redaction mode and scoring rules",
	);
}

const rightCases = new Map(variant.cases.map((entry) => [entry.id, entry]));
if (
	new Set(baseline.cases.map(({ id }) => id)).size !== baseline.cases.length ||
	rightCases.size !== variant.cases.length ||
	baseline.cases.length !== rightCases.size
) {
	throw new Error("Reports must have matching, unique case IDs");
}

let identical = true;
const byCase = baseline.cases.map((left) => {
	const right = rightCases.get(left.id);
	if (
		!right ||
		["slice", "set", "query", "judgments"].some(
			(key) => !equal(left[key], right[key]),
		)
	) {
		throw new Error(`Reports use different inputs for case ${left.id}`);
	}
	const sameResults = equal(left.results, right.results);
	const sameScore =
		equal(left.score, right.score) &&
		(left.ndcg === undefined ||
			right.ndcg === undefined ||
			left.ndcg === right.ndcg);
	const candidates =
		left.candidates && right.candidates
			? candidateDiff(left.candidates, right.candidates)
			: null;
	identical &&=
		sameResults &&
		sameScore &&
		(!candidates || equal(left.candidates, right.candidates));
	return {
		id: left.id,
		slice: left.slice,
		score_changes: Object.fromEntries(
			Object.keys(left.score)
				.filter((key) => !equal(left.score[key], right.score[key]))
				.map((key) => [
					key,
					{ baseline: left.score[key], variant: right.score[key] },
				]),
		),
		same_results: sameResults,
		same_score: sameScore,
		results: orderDiff(left.results, right.results),
		timing: differences(queryTiming(left), queryTiming(right)),
		candidates,
		first_judged_ranks: {
			baseline: firstJudgedRanks(left),
			variant: firstJudgedRanks(right),
		},
	};
});

const slices = [...new Set(baseline.cases.map(({ slice }) => slice))].sort();
const aggregate = (report) => ({
	...quality(report.cases),
	ndcg: report.quality.mean_ndcg,
});
const performance = (report) => ({
	fresh_sync_ms: report.full_sync?.elapsed_ms ?? null,
	unchanged_sync_ms: report.unchanged_sync?.elapsed_ms ?? null,
	mutation_sync_ms: report.scale_stages?.mutation_sync.elapsed_ms ?? null,
	rebuild_ms: report.scale_stages?.explicit_rebuild.elapsed_ms ?? null,
	index_bytes: report.corpus.index_bytes,
	warm_query_samples: report.warm_query_ms.samples,
	warm_query_median_ms: report.warm_query_ms.median_nearest_rank,
	warm_query_p95_ms: report.warm_query_ms.p95_nearest_rank,
	warm_semantic_median_ms: report.warm_semantic_ms?.median_nearest_rank ?? null,
	warm_semantic_p95_ms: report.warm_semantic_ms?.p95_nearest_rank ?? null,
});
console.log(
	JSON.stringify(
		{
			configuration: {
				baseline: baseline.configuration ?? null,
				variant: variant.configuration ?? null,
			},
			identical,
			aggregate: differences(aggregate(baseline), aggregate(variant)),
			performance: differences(performance(baseline), performance(variant)),
			by_slice: Object.fromEntries(
				slices.map((slice) => [
					slice,
					differences(
						quality(baseline.cases.filter((entry) => entry.slice === slice)),
						quality(variant.cases.filter((entry) => entry.slice === slice)),
					),
				]),
			),
			changed_result_cases: byCase
				.filter((entry) => !entry.same_results)
				.map(({ id }) => id),
			changed_score_cases: byCase
				.filter((entry) => !entry.same_score)
				.map(({ id }) => id),
			by_case: byCase,
		},
		null,
		2,
	),
);
if (requireIdentical && !identical) process.exitCode = 1;
