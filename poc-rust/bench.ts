import { execFile } from "node:child_process";
import { mkdtemp } from "node:fs/promises";
import path from "node:path";
import { parseArgs, promisify } from "node:util";
import { fixtures } from "../bench/fixtures.ts";

const execFileAsync = promisify(execFile);

type Timings = {
	total_ms: number;
	embedding_ms: number;
	embedding_identity: string;
};

type IndexOutput = Timings & {
	indexed_files: number;
	skipped_files: number;
	indexed_chunks: number;
};

type SearchOutput = Timings & {
	search_ms: number;
	results: { path: string }[];
};

async function main() {
	if (Number(process.versions.node.split(".")[0]) < 24) {
		throw new Error("Node >=24 is required");
	}
	const args = process.argv.slice(2);
	const { values } = parseArgs({
		args,
		options: {
			provider: { type: "string" },
			model: { type: "string" },
			endpoint: { type: "string" },
		},
		strict: true,
		allowPositionals: false,
	});
	const provider = values.provider ?? "lexical";
	if (!["lexical", "local", "remote"].includes(provider)) {
		throw new Error("--provider must be lexical, local, or remote");
	}
	// Only provider options are accepted; callers cannot override the scratch DB.
	const forwarded = values.provider ? args : ["--provider", provider, ...args];
	const binary =
		process.env.NQT_POC_BIN ?? path.resolve("poc-rust/target/release/nqt-poc");
	const scratch = await mkdtemp("/tmp/opencode/nqt-poc-bench-");
	const db = path.join(scratch, "index.sqlite");
	const start = performance.now();

	async function run<T extends Timings>(command: string[]) {
		const commandStart = performance.now();
		let stdout: string;
		try {
			({ stdout } = await execFileAsync(
				binary,
				[...command, "--db", db, ...forwarded],
				{
					encoding: "utf8",
					maxBuffer: 8 * 1024 * 1024,
					timeout: 30 * 60 * 1000,
				},
			));
		} catch (error) {
			const code = (error as NodeJS.ErrnoException).code ?? "unknown";
			// execFile errors can contain stdout, including note contents.
			throw new Error(
				`${command[0]} failed (${code}); binary: ${binary}; scratch: ${scratch}`,
			);
		}
		const wall_ms = performance.now() - commandStart;
		let output: T;
		try {
			output = JSON.parse(stdout) as T;
		} catch {
			throw new Error(`${command[0]} returned invalid JSON`);
		}
		for (const key of ["total_ms", "embedding_ms"] as const) {
			if (!Number.isFinite(output[key]) || output[key] < 0) {
				throw new Error(`${command[0]} returned invalid ${key}`);
			}
		}
		return { output, wall_ms };
	}

	async function index() {
		const { output, wall_ms } = await run<IndexOutput>(["index", "benchdata"]);
		return {
			indexed_files: output.indexed_files,
			skipped_files: output.skipped_files,
			indexed_chunks: output.indexed_chunks,
			embedding_identity: output.embedding_identity,
			wall_ms,
			total_ms: output.total_ms,
			embedding_ms: output.embedding_ms,
		};
	}

	const initialIndex = await index();
	const unchangedIndex = await index();
	const reports = [];
	for (const fx of fixtures) {
		// One semantic query, not the Node benchmark's separate FTS query.
		const { output, wall_ms } = await run<SearchOutput>([
			"search",
			fx.vectorQuery,
			"--limit",
			"10",
		]);
		if (
			!Array.isArray(output.results) ||
			output.results.some((hit) => typeof hit.path !== "string") ||
			!Number.isFinite(output.search_ms) ||
			output.search_ms < 0
		) {
			throw new Error(`Invalid search output for ${fx.name}`);
		}
		const paths = output.results
			.slice(0, 10)
			.map((hit) => path.relative(process.cwd(), hit.path));
		const expected = [...new Set(fx.expectedFiles)];
		const ranks = expected.map((file) => {
			const index = paths.indexOf(file);
			return { path: file, rank: index === -1 ? null : index + 1 };
		});
		const found = ranks.flatMap(({ rank }) => (rank === null ? [] : [rank]));
		const firstRank = found.length ? Math.min(...found) : null;
		reports.push({
			name: fx.name,
			query: fx.vectorQuery,
			result_paths: paths,
			expected_ranks: ranks,
			first_relevant_rank: firstRank,
			mrr_at_10: firstRank === null ? 0 : 1 / firstRank,
			recall_at_10: expected.length ? found.length / expected.length : 0,
			wall_ms,
			total_ms: output.total_ms,
			search_ms: output.search_ms,
			embedding_ms: output.embedding_ms,
		});
	}

	console.log(
		JSON.stringify(
			{
				provider,
				binary,
				db,
				query_source: "vectorQuery only; ftsQuery is not used",
				timing_note:
					"Each command is a new process; embedding_ms may include local model initialization. Cached artifacts do not imply warm inference.",
				initial_index: initialIndex,
				unchanged_index: unchangedIndex,
				fixtures: reports,
				summary: {
					fixture_count: reports.length,
					mean_mrr_at_10:
						reports.reduce((sum, r) => sum + r.mrr_at_10, 0) / reports.length,
					macro_recall_at_10:
						reports.reduce((sum, r) => sum + r.recall_at_10, 0) /
						reports.length,
					total_wall_ms: performance.now() - start,
					query_wall_ms: reports.reduce((sum, r) => sum + r.wall_ms, 0),
					query_total_ms: reports.reduce((sum, r) => sum + r.total_ms, 0),
					search_ms: reports.reduce((sum, r) => sum + r.search_ms, 0),
					embedding_ms:
						initialIndex.embedding_ms +
						unchangedIndex.embedding_ms +
						reports.reduce((sum, r) => sum + r.embedding_ms, 0),
				},
			},
			null,
			2,
		),
	);
}

main().catch((error: unknown) => {
	console.error(error instanceof Error ? error.message : "Benchmark failed");
	process.exitCode = 1;
});
