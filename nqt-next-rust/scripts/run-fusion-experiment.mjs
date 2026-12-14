import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

const [step, out, ...extra] = process.argv.slice(2);
if (!out || extra.length || !["screen", "confirm"].includes(step)) {
	throw new Error(
		"usage: node scripts/run-fusion-experiment.mjs screen|confirm OUT",
	);
}
const bench = "target/release/nqt-bench";
const assets = process.env.NQT_MODEL_DIR ?? "/tmp/opencode/m2-model";
const referenceIndex =
	process.env.WS5_REFERENCE_INDEX ??
	"/tmp/opencode/m3-runs/reference/wiki-index";
const referenceReport =
	process.env.WS5_REFERENCE_REPORT ??
	"/tmp/opencode/m3-chunk/cal-reference.json";
const heldReference =
	process.env.WS5_HELD_REFERENCE ??
	"/tmp/opencode/m3-chunk/held-reference.json";
const fixtureReference =
	process.env.WS5_FIXTURE_REFERENCE ??
	"/tmp/opencode/m3-chunk/fixture-reference-r1.json";
const gates = [
	0.7, 0.72, 0.74, 0.76, 0.78, 0.8, 0.82, 0.84, 0.86, 0.88, 0.9, 0.92,
];
// WS5 frozen arms (docs/m3-retrieval.md): query-time only, all reuse the
// reference index. "reference" is the rrf-equal + evidence baseline.
const arms = [
	{ name: "reference", fusion: "rrf-equal", admission: "evidence" },
	{ name: "rrf-semantic-2x", fusion: "rrf-semantic-2x", admission: "evidence" },
	{ name: "semantic-first", fusion: "semantic-first", admission: "evidence" },
	{ name: "idf-7", fusion: "rrf-equal", admission: "idf", idfMin: "7" },
	{ name: "idf-10", fusion: "rrf-equal", admission: "idf", idfMin: "10" },
	{ name: "idf-13", fusion: "rrf-equal", admission: "idf", idfMin: "13" },
];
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

function run(name, arm, gate, ...flags) {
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
		String(gate),
		"--fusion",
		arm.fusion,
		"--lexical-admission",
		arm.admission,
		...(arm.idfMin ? ["--lexical-idf-min", arm.idfMin] : []),
		"--diagnostics",
		"--out",
		report,
		...flags,
	];
	console.log(JSON.stringify(["/usr/bin/time", ...args]));
	execFileSync("/usr/bin/time", args, { stdio: "inherit" });
}

function wiki(name, arm, gate, set) {
	run(
		name,
		arm,
		gate,
		"--dataset",
		"datasets/public-wiki",
		"--set",
		set,
		"--reuse-index",
		referenceIndex,
	);
}

async function compare(baseline, name) {
	const result = execFileSync(process.execPath, [
		"scripts/compare-reports.mjs",
		baseline,
		path(`${name}.json`),
	]);
	const diff = JSON.parse(result);
	await write(`${name}.diff.json`, diff);
	return diff.aggregate;
}

// Frozen WS5 screen gates (vs reference, calibration).
function shortlists(scores) {
	const improves =
		scores.rank_1_hits.delta > 0 ||
		scores.precision_at_3.delta > 0 ||
		scores.byte_weighted_precision.delta > 0 ||
		scores.false_positives.delta < 0;
	return (
		improves &&
		scores.false_abstentions.delta <= 0 &&
		scores.false_positives.delta <= 0 &&
		scores.rank_1_hits.delta >= 0 &&
		scores.answer_coverage.delta >= -0.05
	);
}

// M2 rule: false abstentions <= 2/29, then max byte-weighted precision,
// tie-break precision@3, then rank-1 hits, then the lower gate.
function pickGate(sweep) {
	const admissible = sweep.filter(
		(entry) => entry.quality.false_abstention_count <= 2,
	);
	const score = (entry) => [
		entry.quality.byte_weighted_passage_precision_answerable ?? 0,
		entry.quality.mean_precision_at_3 ?? 0,
		entry.rank1,
		-entry.gate,
	];
	return admissible
		.map((entry) => ({ entry, key: score(entry) }))
		.sort((a, b) => {
			for (let i = 0; i < a.key.length; i++) {
				if (a.key[i] !== b.key[i]) return b.key[i] - a.key[i];
			}
			return 0;
		})[0]?.entry.gate;
}

if (step === "screen") {
	for (const arm of arms) {
		wiki(`cal-${arm.name}`, arm, 0.81, "calibration");
		if (arm.name === "reference") {
			const diff = execFileSync(process.execPath, [
				"scripts/compare-reports.mjs",
				referenceReport,
				path("cal-reference.json"),
				"--require-identical",
			]);
			await writeFile(path("reference-check.json"), diff);
		}
		// Threshold transfer: the sweep inherits the arm's fusion/admission.
		run(
			`cal-${arm.name}-sweep`,
			arm,
			0.81,
			"--dataset",
			"datasets/public-wiki",
			"--set",
			"calibration",
			"--reuse-index",
			referenceIndex,
			"--sweep-cosine",
			gates.join(","),
		);
	}
	const finalists = [];
	const screen = {};
	for (const arm of arms) {
		if (arm.name === "reference") {
			screen[arm.name] = {
				pick: pickGate(
					(await read("cal-reference-sweep.json")).calibration_sweep,
				),
			};
			continue;
		}
		const aggregate = await compare(
			path("cal-reference.json"),
			`cal-${arm.name}`,
		);
		const sweep = (await read(`cal-${arm.name}-sweep.json`)).calibration_sweep;
		screen[arm.name] = { aggregate, pick: pickGate(sweep) };
		if (shortlists(aggregate)) {
			finalists.push({ arm: arm.name, gate: screen[arm.name].pick });
		}
	}
	await write("screen.json", screen);
	await write("finalists.json", finalists);
} else {
	const finalists = await read("finalists.json");
	for (const finalist of finalists) {
		const arm = arms.find((entry) => entry.name === finalist.arm);
		if (!arm) throw new Error(`unknown finalist arm ${finalist.arm}`);
		wiki(`held-${arm.name}`, arm, finalist.gate, "held-out");
		run(`fixture-${arm.name}`, arm, finalist.gate);
		const held = await compare(heldReference, `held-${arm.name}`);
		const fixture = await compare(fixtureReference, `fixture-${arm.name}`);
		await write(`decision-${arm.name}.json`, {
			frozen: finalist,
			held_out_passed:
				held.false_abstentions.delta <= 0 &&
				held.false_positives.delta <= 0 &&
				(held.rank_1_hits.delta > 0 ||
					held.precision_at_3.delta > 0 ||
					held.byte_weighted_precision.delta > 0),
			fixture_passed: fixture.false_abstentions.delta <= 0,
		});
	}
}
