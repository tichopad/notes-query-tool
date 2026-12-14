#!/usr/bin/env node
// Run from nqt-next-rust/ with the release CLI and bench built with --features onnx.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	copyFileSync,
	existsSync,
	mkdirSync,
	readFileSync,
	realpathSync,
	writeFileSync,
} from "node:fs";
import { join } from "node:path";

const [step, out, ...selected] = process.argv.slice(2);
const defaults = "/tmp/opencode";
const arms = {
	candle: [
		process.env.NQT_MODEL_DIR ?? `${defaults}/m2-model`,
		process.env.WS3_CANDLE_INDEX ?? `${defaults}/m3-runs/reference/wiki-index`,
	],
	"onnx-cpu": [
		process.env.NQT_ONNX_MODEL_DIR ?? `${defaults}/m3-inference/assets`,
		process.env.WS3_ONNX_INDEX ??
			`${defaults}/m3-inference/runs131/public-onnx-index`,
	],
	"onnx-small-int8": [
		process.env.WS3_SMALL_ASSETS ?? `${defaults}/m3-models/small`,
	],
	"onnx-base": [process.env.WS3_BASE_ASSETS ?? `${defaults}/m3-models/base`],
	"onnx-base-int8": [
		process.env.WS3_BASE_ASSETS ?? `${defaults}/m3-models/base`,
	],
	"onnx-gemma": [process.env.WS3_GEMMA_ASSETS ?? `${defaults}/m3-models/gemma`],
	"onnx-gemma-q4": [
		process.env.WS3_GEMMA_ASSETS ?? `${defaults}/m3-models/gemma`,
	],
};
const stages = ["screen", "confirm", "resources", "scale"];
const runtimes = selected.length ? selected : Object.keys(arms);
if (
	!out ||
	!stages.includes(step) ||
	runtimes.some((name) => !Object.hasOwn(arms, name))
) {
	throw new Error(
		"usage: node scripts/run-model-experiment.mjs screen|confirm|resources|scale OUT [RUNTIME ...]",
	);
}
mkdirSync(out, { recursive: true });

const benchBin = "target/release/nqt-bench";
const cliBin = "target/release/nqt";
const wiki = "datasets/public-wiki";
function gates(runtime) {
	const [start, count, step] = runtime.startsWith("onnx-gemma")
		? [30, 11, 5]
		: [70, 12, 2];
	return [
		"0.81",
		...Array.from({ length: count }, (_, i) =>
			((start + i * step) / 100).toFixed(2),
		),
	];
}
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
const file = (name) => join(out, name);
const fixtureIndex = (runtime) => file(`fixture-${runtime}-index`);
const publicIndex = (runtime) =>
	arms[runtime][1] ?? file(`wiki-${runtime}-index`);

function timed(name, bin, args, gate) {
	const command = [
		"-f",
		"%e %U %S %M",
		"-o",
		file(`${name}.time`),
		bin,
		...args,
	];
	console.log(JSON.stringify(["/usr/bin/time", ...command]));
	const result = spawnSync("/usr/bin/time", command, {
		encoding: "utf8",
		env: { ...process.env, NQT_MIN_COSINE: gate },
	});
	writeFileSync(file(`${name}.stdout`), result.stdout ?? "");
	writeFileSync(file(`${name}.stderr`), result.stderr ?? "");
	if (result.status !== 0)
		throw new Error(
			`${name}: ${result.stderr} (${result.error ?? result.signal ?? result.status})`,
		);
}

function bench(name, runtime, gate, ...flags) {
	const report = file(`${name}.json`);
	timed(
		name,
		benchBin,
		[
			arms[runtime][0],
			"2",
			"--runtime",
			runtime,
			"--min-cosine",
			gate,
			"--diagnostics",
			"--out",
			report,
			...flags,
		],
		gate,
	);
	return read(report);
}

function rotated(offset) {
	offset %= runtimes.length;
	return [...runtimes.slice(offset), ...runtimes.slice(0, offset)];
}

function calibrationScore(report) {
	return [
		report.quality.byte_weighted_passage_precision_answerable ?? -1,
		report.quality.mean_precision_at_3,
		report.rank1,
	];
}

function compareScores(left, right) {
	for (const [i, value] of left.entries()) {
		if (value !== right[i]) return right[i] - value;
	}
	return 0;
}

if (step === "screen") {
	const selection = file("finalists.json");
	const finalists = existsSync(selection) ? read(selection) : {};
	for (const runtime of runtimes) {
		const [fixed, ...sweep] = gates(runtime);
		const report = bench(
			`cal-${runtime}-${fixed}`,
			runtime,
			fixed,
			"--dataset",
			wiki,
			"--set",
			"calibration",
			arms[runtime][1] ? "--reuse-index" : "--create-index",
			publicIndex(runtime),
		);
		const swept = bench(
			`sweep-${runtime}`,
			runtime,
			fixed,
			"--dataset",
			wiki,
			"--set",
			"calibration",
			"--reuse-index",
			publicIndex(runtime),
			"--sweep-cosine",
			sweep.join(","),
		);
		const trials = [
			{
				gate: Number(fixed),
				quality: report.quality,
				rank1: report.cases.filter(
					({ score }) => score.first_relevant_rank === 1,
				).length,
			},
			...swept.calibration_sweep,
		];
		const admissible = trials.filter(
			(report) => report.quality.false_abstention_count <= 2,
		);
		admissible.sort(
			(left, right) =>
				compareScores(calibrationScore(left), calibrationScore(right)) ||
				left.gate - right.gate,
		);
		finalists[runtime] = admissible[0]?.gate.toFixed(2) ?? null;
		console.log(JSON.stringify(finalists));
		writeFileSync(selection, `${JSON.stringify(finalists, null, 2)}\n`);
	}
}

if (step === "confirm") {
	const finalists = read(file("finalists.json"));
	for (const runtime of runtimes) {
		if (!Object.hasOwn(finalists, runtime))
			throw new Error(`Missing frozen calibration for ${runtime}`);
		for (const gate of new Set(["0.81", finalists[runtime]].filter(Boolean))) {
			if (gate !== "0.81") {
				bench(
					`cal-${runtime}-${gate}`,
					runtime,
					gate,
					"--dataset",
					wiki,
					"--set",
					"calibration",
					"--reuse-index",
					publicIndex(runtime),
				);
			}
			bench(
				`held-${runtime}-${gate}`,
				runtime,
				gate,
				"--dataset",
				wiki,
				"--set",
				"held-out",
				"--reuse-index",
				publicIndex(runtime),
			);
			bench(
				`fixture-${runtime}-${gate}`,
				runtime,
				gate,
				...(gate === "0.81"
					? ["--create-index", fixtureIndex(runtime)]
					: ["--reuse-index", fixtureIndex(runtime)]),
			);
		}
	}
}

if (step === "resources") {
	for (const repeat of [1, 2, 3]) {
		for (const runtime of rotated(repeat - 1)) {
			bench(`resource-${runtime}-${repeat}`, runtime, "0.81");
		}
	}

	const root = realpathSync("crates/nqt-bench/fixtures/corpus");
	const hash = createHash("sha256").update(root).digest("hex");
	for (const runtime of runtimes) {
		const dir = file(`cli-${runtime}`);
		mkdirSync(dir, { recursive: true });
		copyFileSync(
			join(fixtureIndex(runtime), "bench.sqlite"),
			join(dir, `${hash}.sqlite3`),
		);
	}
	const cases = read("crates/nqt-bench/fixtures/cases.json");
	for (const [i, { query }] of cases.slice(0, 6).entries()) {
		for (const runtime of rotated(i)) {
			timed(
				`cold-${runtime}-${i + 1}`,
				cliBin,
				[
					"query",
					"--root",
					root,
					"--index-dir",
					file(`cli-${runtime}`),
					"--runtime",
					runtime,
					"--model-dir",
					arms[runtime][0],
					"--workers",
					"2",
					"--offline",
					"--json",
					"--timings",
					query.text,
				],
				"0.81",
			);
		}
	}
}

if (step === "scale") {
	const corpus = file("scale-1000");
	execFileSync(
		process.execPath,
		["scripts/scale-corpus.mjs", "--scale", "1000", "--out", corpus],
		{ stdio: "inherit" },
	);
	for (const repeat of [1, 2, 3]) {
		for (const runtime of rotated(repeat - 1)) {
			timed(
				`scale-${runtime}-${repeat}`,
				cliBin,
				[
					"index",
					"--root",
					join(corpus, "corpus"),
					"--index-dir",
					file(`scale-${runtime}-${repeat}-index`),
					"--runtime",
					runtime,
					"--model-dir",
					arms[runtime][0],
					"--workers",
					"2",
					"--offline",
				],
				"0.81",
			);
		}
	}
}
