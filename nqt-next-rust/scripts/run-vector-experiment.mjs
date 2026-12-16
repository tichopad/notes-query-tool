import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	closeSync,
	existsSync,
	mkdirSync,
	openSync,
	readFileSync,
	writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { isDeepStrictEqual } from "node:util";

const [scratch, phase] = process.argv.slice(2);
const model = process.env.NQT_MODEL_DIR;
const m2 = process.env.NQT_M2_REPORTS;
if (
	!scratch ||
	!model ||
	!["reference", "judged", "scale-1000", "scale-10000"].includes(phase)
) {
	throw new Error(
		"Set NQT_MODEL_DIR and run with <scratch-dir> reference|judged|scale-1000|scale-10000",
	);
}
const root = resolve(scratch);
const ref = join(root, "reference");
const dir = join(root, phase);
const bench = resolve(process.env.NQT_BENCH ?? "target/release/nqt-bench");
const wiki = ["--dataset", "datasets/public-wiki"];
const node = process.execPath;

if (phase === "reference" ? !m2 : !existsSync(join(ref, "complete"))) {
	throw new Error(
		"Reference needs NQT_M2_REPORTS; later phases need a completed reference",
	);
}
const binaryDigest = createHash("sha256")
	.update(readFileSync(bench))
	.digest("hex");
if (
	phase !== "reference" &&
	readFileSync(join(ref, "bench.sha256"), "utf8") !== binaryDigest
) {
	throw new Error("Run every phase with the same release benchmark binary");
}
mkdirSync(root, { recursive: true });
mkdirSync(dir);

function run(command, args, output) {
	console.log([command, ...args].map((arg) => JSON.stringify(arg)).join(" "));
	const fd = output && openSync(output, "w");
	try {
		const { status, signal, error } = spawnSync(command, args, {
			stdio: ["ignore", fd || "inherit", "inherit"],
			env: { ...process.env, TMPDIR: dir },
		});
		if (error) throw error;
		if (status !== 0)
			throw new Error(`${command} failed (${signal ?? status}), see ${dir}`);
	} finally {
		if (fd) closeSync(fd);
	}
}

function evaluate(name, backend, gate, args) {
	run("/usr/bin/time", [
		"-o",
		join(dir, `${name}.time`),
		"-f",
		"%e %U %S %M",
		bench,
		model,
		"2",
		...(args.includes("--controlled-embedder") ? [] : ["--runtime", "candle"]),
		"--vector-search",
		backend,
		"--min-cosine",
		gate,
		"--diagnostics",
		...args,
		"--out",
		join(dir, `${name}.json`),
	]);
}

function compare(name, baseline, variant, identical = false) {
	run(
		node,
		[
			"scripts/compare-reports.mjs",
			baseline,
			variant,
			...(identical ? ["--require-identical"] : []),
		],
		join(dir, `${name}.diff.json`),
	);
}

function compareStoredVectors(name, baseline, variant) {
	const read = (index) => {
		const db = new DatabaseSync(join(index, "bench.sqlite"), {
			readOnly: true,
		});
		try {
			return db
				.prepare("SELECT input, vector FROM embeddings ORDER BY input")
				.all();
		} finally {
			db.close();
		}
	};
	const expected = read(baseline);
	const actual = read(variant);
	const byteIdentical = isDeepStrictEqual(expected, actual);
	writeFileSync(
		join(dir, `${name}.vectors.json`),
		`${JSON.stringify({ baseline: expected.length, variant: actual.length, byteIdentical }, null, 2)}\n`,
	);
	if (!byteIdentical) throw new Error(`${name}: the stored vectors differ`);
}

const referenceWiki = join(ref, "wiki-index");
const referenceFixture = join(ref, "fixture-index");
if (phase === "reference") {
	writeFileSync(join(dir, "bench.sha256"), binaryDigest);
	run("uname", ["-a"], join(dir, "host.txt"));
	run("lscpu", [], join(dir, "cpu.txt"));
	run("rustc", ["-Vv"], join(dir, "rustc.txt"));
	run(node, ["scripts/prepare-public-wiki.mjs", "--validate"]);

	evaluate("held-0.81", "rust", "0.81", [
		...wiki,
		"--set",
		"held-out",
		"--create-index",
		referenceWiki,
	]);
	evaluate("held-0.81-repeat", "rust", "0.81", [
		...wiki,
		"--set",
		"held-out",
		"--reuse-index",
		referenceWiki,
	]);
	compare(
		"reference-repeat",
		join(dir, "held-0.81.json"),
		join(dir, "held-0.81-repeat.json"),
		true,
	);
	compare(
		"m2-held-0.81",
		join(m2, "held-0.81.json"),
		join(dir, "held-0.81.json"),
		true,
	);
	evaluate("held-0.84", "rust", "0.84", [
		...wiki,
		"--set",
		"held-out",
		"--reuse-index",
		referenceWiki,
	]);
	compare(
		"m2-held-0.84",
		join(m2, "held-0.84.json"),
		join(dir, "held-0.84.json"),
		true,
	);

	for (const point of [
		81,
		...Array.from({ length: 12 }, (_, index) => 70 + 2 * index),
	]) {
		const gate = (point / 100).toFixed(2);
		evaluate(`cal-${gate}`, "rust", gate, [
			...wiki,
			"--set",
			"calibration",
			"--reuse-index",
			referenceWiki,
		]);
		if (point !== 81)
			compare(
				`m2-cal-${gate}`,
				join(m2, `cal-${gate}.json`),
				join(dir, `cal-${gate}.json`),
				true,
			);
	}
	evaluate("fixture-0.81", "rust", "0.81", [
		"--create-index",
		referenceFixture,
	]);
	evaluate("fixture-0.84", "rust", "0.84", ["--reuse-index", referenceFixture]);
	compare(
		"m2-fixture-0.81",
		join(m2, "m1-fixture-default.json"),
		join(dir, "fixture-0.81.json"),
		true,
	);
	compare(
		"m2-fixture-0.84",
		join(m2, "fixture-default-0.84.json"),
		join(dir, "fixture-0.84.json"),
		true,
	);
} else if (phase === "judged") {
	const index = join(dir, "wiki-index");
	evaluate("cal-0.81", "sqlite-vec", "0.81", [
		...wiki,
		"--set",
		"calibration",
		"--create-index",
		index,
	]);
	compareStoredVectors("public-wiki", referenceWiki, index);
	compare("cal-0.81", join(ref, "cal-0.81.json"), join(dir, "cal-0.81.json"));
	evaluate("held-0.81", "sqlite-vec", "0.81", [
		...wiki,
		"--set",
		"held-out",
		"--reuse-index",
		index,
	]);
	compare(
		"held-0.81",
		join(ref, "held-0.81.json"),
		join(dir, "held-0.81.json"),
	);
	const fixture = join(dir, "fixture-index");
	evaluate("fixture-0.81", "sqlite-vec", "0.81", ["--create-index", fixture]);
	compareStoredVectors("fixture", referenceFixture, fixture);
	compare(
		"fixture-0.81",
		join(ref, "fixture-0.81.json"),
		join(dir, "fixture-0.81.json"),
	);
} else {
	const scale = phase.slice("scale-".length);
	const dataset = join(dir, "dataset");
	run(node, ["scripts/scale-corpus.mjs", "--scale", scale, "--out", dataset]);
	run(node, [
		"scripts/scale-corpus.mjs",
		"--scale",
		scale,
		"--validate",
		"--out",
		dataset,
	]);
	const summarize = (samples) => {
		samples.sort((a, b) => a - b);
		return { min: samples[0], median: samples[1], max: samples[2] };
	};
	const samples = { rust: [], "sqlite-vec": [] };
	for (let repeat = 1; repeat <= 3; repeat++) {
		const order =
			repeat === 2 ? ["sqlite-vec", "rust"] : ["rust", "sqlite-vec"];
		for (const backend of order) {
			const name = `${backend}-${repeat}`;
			evaluate(name, backend, "0.81", [
				"--controlled-embedder",
				"--dataset",
				dataset,
			]);
			const report = JSON.parse(
				readFileSync(join(dir, `${name}.json`), "utf8"),
			);
			const [wall, user, system, rss] = readFileSync(
				join(dir, `${name}.time`),
				"utf8",
			)
				.trim()
				.split(/\s+/)
				.map(Number);
			samples[backend].push({
				wall_s: wall,
				user_s: user,
				system_s: system,
				cpu_s: user + system,
				peak_rss_kib: rss,
				full_sync_ms: report.full_sync.elapsed_ms,
				full_sync_files_per_s:
					(report.corpus.sources * 1000) / report.full_sync.elapsed_ms,
				unchanged_sync_ms: report.unchanged_sync.elapsed_ms,
				mutation_ms: report.scale_stages.mutation_sync.elapsed_ms,
				rebuild_ms: report.scale_stages.explicit_rebuild.elapsed_ms,
				fresh_index_bytes: report.corpus.index_bytes_after_full_sync,
				rebuilt_index_bytes: report.corpus.index_bytes,
				warm_query_median_ms: report.warm_query_ms.median_nearest_rank,
				warm_query_p95_ms: report.warm_query_ms.p95_nearest_rank,
				warm_semantic_median_ms: report.warm_semantic_ms.median_nearest_rank,
				warm_semantic_p95_ms: report.warm_semantic_ms.p95_nearest_rank,
				warm_samples: report.warm_query_ms.samples,
			});
		}
		compare(
			`repeat-${repeat}`,
			join(dir, `rust-${repeat}.json`),
			join(dir, `sqlite-vec-${repeat}.json`),
		);
	}
	const resourceSummary = Object.fromEntries(
		Object.entries(samples).map(([backend, runs]) => [
			backend,
			Object.fromEntries(
				Object.keys(runs[0]).map((key) => [
					key,
					summarize(runs.map((run) => run[key])),
				]),
			),
		]),
	);
	writeFileSync(
		join(dir, "resources.json"),
		`${JSON.stringify(resourceSummary, null, 2)}\n`,
	);
}
writeFileSync(join(dir, "complete"), "");
