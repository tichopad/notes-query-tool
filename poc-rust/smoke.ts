import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import path from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
const scratch = await mkdtemp("/tmp/opencode/nqt-remote-smoke-");
const db = path.join(scratch, "index.sqlite");
const coffee = path.join(scratch, "coffee.md");
const computing = path.join(scratch, "computing.md");
// Two chunks exercise response ordering within one embedding request.
const coffeeText = `${"coffee brewing\n".padEnd(1600, " ")}coffee beans\n`;
await writeFile(coffee, coffeeText);
await writeFile(computing, "computing processors and algorithms\n");

let mode: "valid" | "duplicate" | "zero" = "valid";
let requests = 0;
let reversedBatch = false;
const server = createServer(async (req, res) => {
	try {
		assert.equal(req.method, "POST");
		assert.equal(req.url, "/embeddings");
		let body = "";
		for await (const chunk of req) body += chunk;
		const { model, input } = JSON.parse(body);
		assert.equal(model, "smoke-test");
		assert.ok(Array.isArray(input) && input.length > 0);
		requests++;
		const data = input.map((text: string, index: number) => ({
			index,
			embedding:
				mode === "zero" ? [0, 0] : text.includes("coffee") ? [1, 0] : [0, 1],
		}));
		if (mode === "duplicate") {
			const [first, second] = data;
			assert.ok(first && second);
			second.index = first.index;
		}
		if (data.length > 1) reversedBatch = true;
		res.writeHead(200, { "content-type": "application/json" });
		res.end(JSON.stringify({ data: data.reverse() }));
	} catch {
		res.writeHead(500);
		res.end('{"error":"mock request validation failed"}');
	}
});

try {
	server.listen(0, "127.0.0.1");
	await once(server, "listening");
	const address = server.address();
	assert.ok(address && typeof address !== "string");
	const remote = [
		"--provider",
		"remote",
		"--model",
		"smoke-test",
		"--endpoint",
		`http://127.0.0.1:${address.port}/embeddings`,
	];
	const binary = path.resolve("poc-rust/target/release/nqt-poc");
	async function run(args: string[], options = remote) {
		const { stdout } = await execFileAsync(
			binary,
			[...args, "--db", db, ...options],
			{
				encoding: "utf8",
				maxBuffer: 1024 * 1024,
				timeout: 30_000,
				env: { ...process.env, NQT_EMBEDDING_API_KEY: "" },
			},
		);
		return JSON.parse(stdout);
	}
	const first = await run(["index", scratch]);
	assert.equal(first.indexed_files, 2);
	assert.equal(first.indexed_chunks, 3);
	assert.equal(first.skipped_files, 0);
	assert.ok(reversedBatch);
	const afterIndex = requests;
	const unchanged = await run(["index", scratch]);
	assert.equal(unchanged.indexed_files, 0);
	assert.equal(unchanged.indexed_chunks, 0);
	assert.equal(unchanged.skipped_files, 2);
	assert.equal(requests, afterIndex);
	for (const [query, expected] of [
		["coffee", coffee],
		["computing", computing],
	] as const) {
		const result = await run(["search", query, "--limit", "10"]);
		assert.equal(result.results[0]?.path, expected);
	}
	const beforeLexical = requests;
	const lexical = await run(["search", "coffee"], ["--provider", "lexical"]);
	assert.equal(lexical.results[0]?.path, coffee);
	assert.equal(requests, beforeLexical);
	for (const invalid of ["duplicate", "zero"] as const) {
		await writeFile(coffee, `${coffeeText}changed\n`);
		mode = invalid;
		await assert.rejects(run(["index", scratch]), (error: unknown) => {
			const failure = error as { code?: unknown; stderr?: string };
			assert.equal(typeof failure.code, "number");
			assert.match(
				failure.stderr ?? "",
				invalid === "duplicate" ? /duplicate indices/ : /zero embedding/,
			);
			return true;
		});
		mode = "valid";
		const preserved = await run(["search", "coffee"]);
		assert.equal(preserved.results[0]?.path, coffee);
		assert.ok(!preserved.results[0].content.includes("changed"));
	}
	console.log(JSON.stringify({ smoke: "passed", requests, scratch }));
} catch (error) {
	const location =
		error instanceof Error
			? error.stack?.split("\n").find((line) => line.includes("smoke.ts:"))
			: undefined;
	console.error(
		"Remote CLI smoke failed (note contents omitted)",
		location ?? "",
	);
	process.exitCode = 1;
} finally {
	server.closeAllConnections();
	await new Promise<void>((resolve) => server.close(() => resolve()));
}
