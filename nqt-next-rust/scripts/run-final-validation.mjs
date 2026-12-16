import { execFileSync } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

const [scratch, reference] = process.argv.slice(2);
const { NQT_MODEL_DIR: model, NQT_M2_REPORTS: archive } = process.env;
if (!scratch || !reference || !model || !archive)
	throw new Error(
		"Set NQT_MODEL_DIR and NQT_M2_REPORTS; pass a new scratch directory and WS0 reference directory",
	);
const root = resolve(scratch);
await mkdir(root);
const cli = "target/release/nqt";
const bench = "target/release/nqt-bench";
const env = { ...process.env, TMPDIR: root, NQT_MIN_COSINE: "0.81" };
const run = (cmd, ...args) =>
	execFileSync(cmd, args, {
		env,
		stdio: ["ignore", "pipe", "inherit"],
		maxBuffer: 16 << 20,
	});
const save = (name, data) => writeFile(join(root, name), data);
const json = async (path) => JSON.parse(await readFile(path, "utf8"));
await save("binaries.sha256", run("sha256sum", cli, bench));

async function time(name, cmd, ...args) {
	console.log(new Date().toISOString(), name);
	const path = join(root, `${name}.json`);
	const output = run(
		"/usr/bin/time",
		"-o",
		join(root, `${name}.time`),
		"-f",
		"%e %U %S %M",
		cmd,
		...args,
		...(cmd === bench ? ["--out", path] : []),
	);
	if (cmd === cli) await writeFile(path, output);
	return json(path);
}

const pairs = [
	["candle", "candle-streaming"],
	["candle-streaming", "candle"],
	["candle", "candle-streaming"],
];
for (const [i, arms] of pairs.entries()) {
	for (const set of ["held", "fixture"]) {
		for (const runtime of arms) {
			const name = `${set}-${i}-${runtime}`;
			const dataset =
				set === "held"
					? [
							"--dataset",
							"datasets/public-wiki",
							"--set",
							"held-out",
							"--reuse-index",
							join(reference, "wiki-index"),
						]
					: [];
			await time(
				name,
				bench,
				model,
				"2",
				"--runtime",
				runtime,
				"--diagnostics",
				...dataset,
			);
			const archived =
				set === "held" ? "held-0.81.json" : "m1-fixture-default.json";
			for (const [label, baseline] of [
				["m2", join(archive, archived)],
				["ws0", join(reference, `${set}-0.81.json`)],
			]) {
				await save(
					`${name}.${label}.diff.json`,
					run(
						process.execPath,
						"scripts/compare-reports.mjs",
						baseline,
						join(root, `${name}.json`),
						"--require-identical",
					),
				);
			}
		}
	}
}

function generate(name, scale) {
	const dir = join(root, name);
	run(
		process.execPath,
		"scripts/scale-corpus.mjs",
		"--scale",
		scale,
		"--out",
		dir,
	);
	return dir;
}
const controlled = generate("controlled", "10000");
for (const i of pairs.keys())
	await time(
		`controlled-${i}`,
		bench,
		model,
		"2",
		"--controlled-embedder",
		"--dataset",
		controlled,
	);

for (const [i, arms] of pairs.entries()) {
	const dir = generate(`real-${i}`, "1000");
	const queries = (await json(join(dir, "cases.json"))).slice(0, 5);
	const invoke = (runtime, stage, command, ...args) =>
		time(
			`${stage}-${i}-${runtime}`,
			cli,
			command,
			"--root",
			join(dir, "corpus"),
			"--index-dir",
			`${dir}-${runtime}`,
			"--model-dir",
			model,
			"--offline",
			"--workers",
			"2",
			"--runtime",
			runtime,
			...args,
		);
	for (const runtime of arms) {
		await invoke(runtime, "full", "index");
		await invoke(runtime, "unchanged", "index");
		for (const { id, query } of queries)
			await invoke(runtime, id, "query", "--json", "--timings", query.text);
	}
	run(process.execPath, "scripts/scale-corpus.mjs", "--mutate", dir);
	for (const runtime of arms) {
		await invoke(runtime, "incremental", "index");
		await invoke(runtime, "rebuild", "index", "--rebuild");
	}
}
await save(
	"complete",
	run("sha256sum", "--check", join(root, "binaries.sha256")),
);
