#!/usr/bin/env node
// Aggregate nqt-bench reports for gate threshold calibration (M2).
//
// Usage:
//   node scripts/calibrate-thresholds.mjs <report.json | directory>...
//   node scripts/calibrate-thresholds.mjs <report.json>... --variance
//
// Default mode prints one global row per report plus one row per report
// slice; thresholds are parsed from `cal-<t>.json` file names. Variance mode
// asserts identical per-case scores and the whole quality block (including
// mean_ndcg) across repeated runs and prints the per-case elapsed_ms spread.
// Node >= 22, no dependencies.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, basename } from "node:path";

const files = [];
for (const arg of process.argv.slice(2)) {
  if (arg === "--variance") continue;
  if (statSync(arg).isDirectory()) {
    for (const entry of readdirSync(arg).filter((name) => /^cal-.*\.json$/.test(name)).sort()) {
      files.push(join(arg, entry));
    }
  } else {
    files.push(arg);
  }
}
if (files.length === 0) {
  console.error("no report files given");
  process.exit(1);
}
const variance = process.argv.includes("--variance");
const reports = files.map((file) => ({ file, report: JSON.parse(readFileSync(file, "utf8")) }));

const pct = (share) => `${(100 * share).toFixed(1)}%`;
const mean = (values) =>
  values.length === 0 ? null : values.reduce((sum, value) => sum + value, 0) / values.length;
const frac = (value) => (value === null ? "n/a" : value.toFixed(3));

// Same formulas as nqt-bench quality_summary, per group of cases.
function metrics(cases) {
  const answerable = cases.filter((run) => run.judgments.length > 0);
  const unanswerable = cases.length - answerable.length;
  const relevant = answerable
    .flatMap((run) => run.score.relevant_returned_bytes_by_rank)
    .reduce((sum, value) => sum + value, 0);
  const returned = answerable.reduce((sum, run) => sum + run.score.returned_bytes, 0);
  return {
    cases: cases.length,
    answerable: answerable.length,
    rank1:
      answerable.length === 0
        ? 0
        : answerable.filter((run) => run.score.first_relevant_rank === 1).length /
          answerable.length,
    precision_at_3: mean(answerable.map((run) => run.score.precision_at_3)),
    passage_precision: returned > 0 ? relevant / returned : null,
    coverage: mean(answerable.map((run) => run.score.answer_coverage ?? 0)),
    span_recall: mean(answerable.map((run) => run.score.span_recall ?? 0)),
    reciprocal_rank: mean(answerable.map((run) => run.score.reciprocal_rank)),
    false_abstentions: answerable.filter((run) => run.score.false_abstention).length,
    false_positives: cases.filter((run) => run.score.false_positive).length,
  };
}

function thresholdOf(file) {
  const match = basename(file).match(/^cal-([0-9.]+)\.json$/);
  return match ? Number(match[1]) : null;
}

if (!variance) {
  const header = [
    "threshold", "cases", "answerable", "rank1", "p@3", "bw-precision",
    "coverage", "span-recall", "mrr", "ndcg", "false-abstain", "false-positives",
  ];
  const rows = [];
  for (const { file, report } of reports) {
    const cases = report.cases;
    const threshold = thresholdOf(file);
    for (const group of [null, ...new Set(cases.map((run) => run.slice))]) {
      const subset = group === null ? cases : cases.filter((run) => run.slice === group);
      const m = metrics(subset);
      const slice = group !== null;
      rows.push([
        slice ? `  ${group}` : (threshold === null ? basename(file) : threshold.toFixed(2)),
        m.cases, m.answerable, pct(m.rank1), frac(m.precision_at_3),
        frac(m.passage_precision), frac(m.coverage), frac(m.span_recall), frac(m.reciprocal_rank),
        // Mean NDCG comes from the report's own quality block (computed by
        // nqt-bench over fully graded answerable cases). It is only reported
        // globally; slices show n/a, as do ungraded sets (null).
        frac(slice ? null : (report.quality?.mean_ndcg ?? null)),
        m.false_abstentions, m.false_positives,
      ]);
    }
    rows.push([]);
  }
  console.log([header, ...rows].map((row) => row.join("\t")).join("\n"));
  process.exit(0);
}

// Variance mode: quality must be identical across repeats; latency may differ.
const [first, ...rest] = reports.map(({ report }) => report);
const ids = first.cases.map((run) => run.id).join("\u0000");
const mismatches = [];
for (const { file, report } of reports.slice(1)) {
  const other = report.cases.map((run) => run.id).join("\u0000");
  if (other !== ids) mismatches.push(`${basename(file)}: case ids differ from the first report`);
  // The whole quality block includes mean_ndcg and every count; any drift
  // between repeats is a determinism failure.
  if (JSON.stringify(report.quality) !== JSON.stringify(first.quality)) {
    mismatches.push(`${basename(file)}: quality block (including mean_ndcg) differs from the first report`);
  }
}
const spread = [];
for (const base of first.cases) {
  const runs = [first, ...reports.slice(1).map(({ report }) => report)].map((report) =>
    report.cases.find((run) => run.id === base.id),
  );
  for (const [index, run] of runs.entries()) {
    if (run === undefined || typeof run.elapsed_ms !== "number") {
      mismatches.push(`${base.id}: missing case or elapsed_ms in report ${index + 1}`);
      continue;
    }
    const fingerprint = JSON.stringify([run.score, run.results]);
    if (fingerprint !== JSON.stringify([base.score, base.results])) {
      mismatches.push(`${base.id}: score/results differ in report ${index + 1}`);
    }
  }
  const times = runs
    .filter((run) => run !== undefined && typeof run.elapsed_ms === "number")
    .map((run) => run.elapsed_ms)
    .sort((a, b) => a - b);
  if (times.length !== runs.length) continue;
  const median = times.length % 2 === 1
    ? times[(times.length - 1) / 2]
    : (times[times.length / 2 - 1] + times[times.length / 2]) / 2;
  spread.push([base.id, times[0].toFixed(1), median.toFixed(1), times.at(-1).toFixed(1)]);
}
console.log("case\tmin_ms\tmedian_ms\tmax_ms");
for (const row of spread) console.log(row.join("\t"));
console.log(`\nquality identical across repeats: ${mismatches.length === 0 ? "YES" : "NO"}`);
for (const mismatch of mismatches) console.error(mismatch);
process.exit(mismatches.length === 0 ? 0 : 1);
