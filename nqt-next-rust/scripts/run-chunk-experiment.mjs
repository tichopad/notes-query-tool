import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

const [step, out, ...extra] = process.argv.slice(2);
if (
	!out ||
	extra.length ||
	!["screen", "confirm", "resources"].includes(step)
) {
	throw new Error(
		"usage: node scripts/run-chunk-experiment.mjs screen|confirm|resources OUT",
	);
}
const bench = "target/release/nqt-bench";
const assets = process.env.NQT_MODEL_DIR ?? "/tmp/opencode/m2-model";
const referenceIndex =
	process.env.WS4_REFERENCE_INDEX ??
	"/tmp/opencode/m3-runs/reference/wiki-index";
const arms = [
	"reference",
	"tokens-256",
	"tokens-128",
	"overlap",
	"no-headings",
	"sentences",
];
const index = (arm) =>
	["reference", "sentences"].includes(arm)
		? referenceIndex
		: join(out, `index-${arm}`);
const path = (name) => join(out, name);
const read = async (name) => JSON.parse(await readFile(path(name), "utf8"));
const write = (name, value) =>
	writeFile(path(name), `${JSON.stringify(value, null, 2)}\n`);

await mkdir(out, { recursive: true });
const pin = path("bench.sha256");
const sha = `${createHash("sha256")
	.update(await readFile(bench))
	.digest("hex")}\n`;
if (existsSync(pin) && (await readFile(pin, "utf8")) !== sha) {
	throw new Error(
		"Release binary changed; use the original binary or a new output directory",
	);
}
await writeFile(pin, sha);

function run(name, arm, ...flags) {
	const report = path(`${name}.json`);
	if (existsSync(report)) return;
	const args = [
		"-f",
		"%e %U %S %M",
		"-o",
		path(`${name}.time`),
		bench,
		assets,
		"2",
		"--runtime",
		"candle",
		"--vector-search",
		"rust",
		"--min-cosine",
		"0.81",
		"--passages",
		arm,
		"--diagnostics",
		"--out",
		report,
		...flags,
	];
	console.log(JSON.stringify(["/usr/bin/time", ...args]));
	execFileSync("/usr/bin/time", args, { stdio: "inherit" });
}

function wiki(name, arm, set, create = false) {
	run(
		name,
		arm,
		"--dataset",
		"datasets/public-wiki",
		"--set",
		set,
		create ? "--create-index" : "--reuse-index",
		index(arm),
	);
}

async function compare(set, arm, suffix = "") {
	const result = execFileSync(process.execPath, [
		"scripts/compare-reports.mjs",
		path(`${set}-reference${suffix}.json`),
		path(`${set}-${arm}${suffix}.json`),
	]);
	const diff = JSON.parse(result);
	await write(`${set}-${arm}.diff.json`, diff);
	return diff.aggregate;
}

function passes(scores) {
	return (
		scores.byte_weighted_precision.delta > 0 &&
		scores.rank_1_hits.delta >= 0 &&
		scores.false_abstentions.delta <= 0 &&
		scores.false_positives.delta <= 0 &&
		scores.answer_coverage.delta >= -0.05
	);
}

function distribution(values) {
	const sorted = [...values].sort((a, b) => a - b);
	const percentile = (fraction) =>
		sorted[Math.ceil(sorted.length * fraction) - 1];
	return {
		samples: sorted.length,
		min: sorted[0],
		median: percentile(0.5),
		p95: percentile(0.95),
		max: sorted.at(-1),
	};
}

async function fixtureResources(arm) {
	const metrics = [];
	const warm = [];
	for (const repeat of [1, 2, 3]) {
		const name = `fixture-${arm}-r${repeat}`;
		const report = await read(`${name}.json`);
		const elapsed = await readFile(path(`${name}.time`), "utf8");
		const [wall, user, system, rss] = elapsed.trim().split(/\s+/).map(Number);
		const sync = report.full_sync;
		metrics.push({
			process_wall_s: wall,
			process_cpu_s: user + system,
			peak_rss_kib: rss,
			full_sync_ms: sync.elapsed_ms,
			files_per_s: (1000 * report.corpus.sources) / sync.elapsed_ms,
			embedding_ms: sync.stages_and_counts.embedding_ms,
			vectors_per_s: (1000 * sync.stages_and_counts.embedded) / sync.elapsed_ms,
			model_initializations: sync.stages_and_counts.model_initializations,
			model_initialization_ms: sync.stages_and_counts.model_initialization_ms,
			asset_bytes: report.configuration.model_asset_bytes,
			index_bytes: report.corpus.index_bytes,
			chunks: report.corpus.chunks_including_duplicates,
			vectors: report.corpus.unique_vectors,
		});
		for (const entry of report.cases) {
			if (!entry.stages.model_initialization_ms) warm.push(entry.elapsed_ms);
		}
	}
	return {
		...Object.fromEntries(
			Object.keys(metrics[0]).map((key) => [
				key,
				distribution(metrics.map((sample) => sample[key])),
			]),
		),
		warm_query_ms: distribution(warm),
	};
}

if (step === "screen") {
	const finalists = [];
	for (const arm of arms) {
		wiki(`cal-${arm}`, arm, "calibration", index(arm) !== referenceIndex);
		if (arm === "reference" && process.env.WS4_REFERENCE_REPORT) {
			const diff = execFileSync(process.execPath, [
				"scripts/compare-reports.mjs",
				process.env.WS4_REFERENCE_REPORT,
				path("cal-reference.json"),
				"--require-identical",
			]);
			await writeFile(path("reference-check.json"), diff);
		}
		if (arm !== "reference" && passes(await compare("cal", arm)))
			finalists.push(arm);
	}
	await write("finalists.json", finalists);
} else {
	const finalists = await read("finalists.json");
	if (step === "confirm") {
		for (const arm of arms) {
			run(`fixture-${arm}-r1`, arm);
			if (arm !== "reference") await compare("fixture", arm, "-r1");
		}
		if (finalists.length) wiki("held-reference", "reference", "held-out");
		for (const arm of finalists) {
			wiki(`held-${arm}`, arm, "held-out");
			await write(`decision-${arm}.json`, {
				held_out_passed: passes(await compare("held", arm)),
				fixture_passed:
					(await read(`fixture-${arm}.diff.json`)).aggregate.false_abstentions
						.delta <= 0,
			});
		}
	}
	if (step === "resources") {
		for (let repeat = 0; repeat < 3; repeat++) {
			for (let i = 0; i < arms.length; i++) {
				const arm = arms[(repeat + i) % arms.length];
				run(`fixture-${arm}-r${repeat + 1}`, arm);
			}
		}
		const summaries = await Promise.all(
			arms.map(async (arm) => [arm, await fixtureResources(arm)]),
		);
		await write("fixture-resources.json", Object.fromEntries(summaries));
	}
}
