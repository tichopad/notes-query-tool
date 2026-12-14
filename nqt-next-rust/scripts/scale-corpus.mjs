#!/usr/bin/env node
// Synthetic Markdown corpus generator for load tests (M2 "Reproducible
// evaluation"). Load testing only, never quality claims: notes, landmarks and
// judgments are template-made. See docs/benchmarking.md.
//
// Output is a dataset-layout directory outside the repo (default
// /tmp/opencode/m2-scale/<scale>): corpus/*.md, manifest.json, cases.json and
// mutations.json (planned edits for incremental-indexing measurements).
// cases.json follows the nqt-core dataset loader schema; each span is an exact
// substring of its source file, planted exactly once.
//
// Deterministic: all randomness comes from mulberry32 seeded with SEED +
// <scale>, so regenerating with the same --scale is byte-identical.
//
// Usage:
//   node scripts/scale-corpus.mjs [--scale 1000|10000|100000] [--out dir]
//   node scripts/scale-corpus.mjs --scale 1000 --validate
//   node scripts/scale-corpus.mjs --mutate /tmp/opencode/m2-scale/1000
//
// Above 10000 files the corpus nests 100 files per directory
// (corpus/dNNN/note-XXXXX.md); paths in cases.json and mutations.json are
// always relative to corpus/.

import { existsSync } from "node:fs";
import {
	appendFile,
	mkdir,
	readdir,
	readFile,
	rename,
	rm,
	unlink,
	writeFile,
} from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const SEED = 20261213;
const SCALES = [1000, 10000, 100000];
const DEFAULT_OUT_ROOT = "/tmp/opencode/m2-scale";
const LANDMARK_EVERY = 10; // every k-th file carries a landmark sentence
const ANSWERABLE_CASES = 30;
const UNANSWERABLE_CASES = 5;
const NESTED_PER_DIR = 100; // only used above 10000 files
const MUTATION_RATES = { append: 0.01, move: 0.005, delete: 0.002 };
const JSON_INDENT = "\t";

function bail(message) {
	console.error(`error: ${message}`);
	process.exit(1);
}

function fmt(n) {
	return n.toLocaleString("en-US");
}

// ---------------------------------------------------------------------------
// Deterministic randomness: mulberry32 with a fixed seed per scale.
// ---------------------------------------------------------------------------

function mulberry32(seed) {
	let a = seed >>> 0;
	return () => {
		a = (a + 0x6d2b79f5) | 0;
		let t = Math.imul(a ^ (a >>> 15), 1 | a);
		t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}

function makeRng(seed) {
	const next = mulberry32(seed);
	return {
		next,
		int: (limit) => Math.floor(next() * limit),
		pick: (list) => list[Math.floor(next() * list.length)],
		shuffle(list) {
			for (let i = list.length - 1; i > 0; i--) {
				const j = Math.floor(next() * (i + 1));
				[list[i], list[j]] = [list[j], list[i]];
			}
			return list;
		},
	};
}

// ---------------------------------------------------------------------------
// Phrase bank. Filler sentences may repeat freely; landmark details are made
// unique by a per-landmark ordinal ("úsek/section <k>").
// ---------------------------------------------------------------------------

const SENTENCES_CS = [
	"Ranní mlha se držela nad polem až do poledne.",
	"Schůzka se přesouvá na středu odpoledne.",
	"Káva v termohrnku vydrží horká skoro dvě hodiny.",
	"Na zahradě kvete světlík a později i šalvěj.",
	"Zapsal jsem si pár myšlenek k plánu na příští měsíc.",
	"Cesta podél potoka je po dešti rozmáčená.",
	"Nákupní seznam: chléb, máslo, trochu tvarohu.",
	"Lampu do pracovny opravím až o víkendu.",
	"Knihu o ptácích jsem dočetl v noci.",
	"Vlak do Kralup jede každou půlhodinu.",
	"Deštník zůstal včera v kavárně.",
	"Přes víkend vymalujeme chodbu světle šedou barvou.",
	"Recept od tety funguje i s polohrubou moukou.",
	"Kolo stojí v kůlně pod schodištěm.",
	"Účtenky z října jsem nakonec našel v bundě.",
	"K přístavišti se dostaneme pěšky za dvacet minut.",
	"Na formulář si připravte rodné číslo a adresu.",
	"Slunce vyšlo až v osm, mlha vydržela dlouho.",
	"Nový router se přihlásil sám, zálohování běží.",
	"Květiny v kanceláři potřebují zalít dvakrát týdně.",
	"Zápis ze středy je stručný, rozhodli jsme se pro variantu B.",
	"Sudý týden sbíráme papír, lichý týden plasty.",
	"Výlet k rozcestí zkrátíme o poslední kilometr.",
	"V antikvariátu vyšel nový katalog grafiky.",
	"Hořčici doma nedělám, stačí kupovaná.",
	"Záložku s recepty přehazuji na konec sešitu.",
	"Klíče od spíže visí na háčku v kuchyni.",
	"Pan učitel slíbil opravené testy do pátku.",
	"Baterku do čelovky vyměním před nočním přechodem.",
	"Tramvaj dvanáct večer nejede, musíme jít přes most.",
	"Do deníku si píšu počasí na první řádek.",
	"Okurky nakládáme v pátek, sklenice už máme připravené.",
	"V knihovně si půjčím atlas Středních Čech.",
	"Ostatky ze zahrady odvezeme na kompost.",
	"Pracovní schůzky v srpnu jdou pomalu, lidé jsou na dovolených.",
	"Nádrž na dešťovou vodu dorazila rozebraná ve dvou bednách.",
	"Houby ze soboty jsme usušili na niti nad sporákem.",
	"Autobus z letiště jede každou hodinu.",
	"Nahrávku koncertu si pustím až večer.",
	"Včely u sadu přežily zimu překvapivě dobře.",
];

const SENTENCES_EN = [
	"The morning fog stayed over the field until noon.",
	"The meeting moves to Wednesday afternoon.",
	"Coffee in a thermos stays hot for almost two hours.",
	"The garden bed is finally free of bindweed.",
	"I jotted a few thoughts on next month's plan.",
	"The path along the brook is muddy after rain.",
	"Shopping list: bread, butter, a little quark.",
	"The desk lamp gets fixed this weekend.",
	"I finished the bird book late at night.",
	"The train to Kralupy runs every half hour.",
	"The umbrella was left at the café yesterday.",
	"We will paint the hallway light grey this weekend.",
	"The aunt's recipe works with wholemeal flour too.",
	"The bicycle stands in the shed under the stairs.",
	"The October receipts turned up in my coat.",
	"The ferry slip is a twenty minute walk from here.",
	"Bring your ID and address for the form.",
	"The sun rose at eight and the haze lingered.",
	"The new router set itself up and the backup is running.",
	"Office plants need watering twice a week.",
	"Wednesday's minutes are short; we picked option B.",
	"Paper is collected on even weeks, plastics on odd weeks.",
	"We cut the last kilometre off the crossroads hike.",
	"The antiquarian shop printed a new print catalogue.",
	"I no longer make mustard at home; store bought is fine.",
	"The recipe bookmark moves to the back of the notebook.",
	"The pantry keys hang on a hook in the kitchen.",
	"The teacher promised corrected tests by Friday.",
	"I will swap the headlamp battery before the night crossing.",
	"Tram twelve does not run late; we cross the bridge on foot.",
	"I write the weather on the first line of my diary.",
	"We pickle cucumbers on Friday; the jars are ready.",
	"The library holds a good atlas of central Bohemia.",
	"Garden waste goes to the compost at the fence.",
	"August meetings move slowly; half the team is away.",
	"The rainwater tank arrived in two boxes, unassembled.",
	"Saturday's mushrooms dried on a thread above the stove.",
	"The airport bus runs once an hour.",
	"The recorded concert is best saved for the evening.",
	"The bees by the orchard wintered surprisingly well.",
];

const SENTENCES = [...SENTENCES_CS, ...SENTENCES_EN];

const TITLES = [
	"Poznámky", "Týdenní přehled", "Úkoly", "Nápady", "Zápis ze schůzky",
	"Plán výletu", "Zahrada", "Kuchyně", "Práce", "Cestování",
	"Notes", "Weekly digest", "Tasks", "Ideas", "Meeting minutes",
	"Trip plan", "Reading", "Garden", "Kitchen", "Travel",
];

const SECTIONS = [
	"Poznámky k postupu", "Kontext", "Další kroky", "Zápisky z terénu",
	"Přílohy", "Rozpočet",
	"Background", "Next steps", "Field notes", "Attachments", "Budget",
	"Timetable",
];

// Landmark details are infinitive tasks, so no case inflection is needed.
const FEATURES_CS = [
	"opravit jez", "zrekonstruovat lávku", "vybudovat vodárnu", "opravit kovárnu",
	"zrekonstruovat sýpku", "opravit mlýn", "rozšířit školu", "opravit hasičárnu",
	"zrekonstruovat viadukt", "vybudovat čerpací stanici", "opravit člunovou rampu",
	"zrekonstruovat poštovní úřad",
];
const PLACES_CS = [
	"v Nových Dvorech", "u Zeleného brodu", "na Dlouhém vrchu", "v Újezdě",
	"u Starého dvora", "nad Vlčím potokem", "v Dolní Lhotě", "v Horní Bělé",
	"u Malonic", "přes Kamenici", "u velkého rybníka", "v Prostřední Vsi",
];
const FEATURES_EN = [
	"to rebuild the weir", "to restore the footbridge", "to overhaul the waterworks",
	"to repair the smithy", "to restore the granary", "to renovate the mill",
	"to extend the school", "to repair the fire station", "to restore the viaduct",
	"to build the pump house", "to repair the boat ramp", "to refurbish the post office",
];
const PLACES_EN = [
	"at Nové Dvory", "by Green Ford", "on Long Hill", "in Újezd", "at Old Court",
	"above Wolf Creek", "in Dolní Lhota", "in Horní Bělá", "near Malonice",
	"across Kamenice", "by the big pond", "in Middle Village",
];

const LANDMARK_TEMPLATES_CS = [
	"Záznam etapy {T} popisuje plán: {d}.",
	"Poznámky k etapě {T} zaznamenávají úkol: {d}.",
	"V podkladu etapy {T} se řeší úkol: {d}.",
];
const LANDMARK_TEMPLATES_EN = [
	"Record {T} describes the plan: {d}.",
	"Notes for phase {T} log the task: {d}.",
	"The phase file {T} tracks the job: {d}.",
];

const QUERY_TOKEN_CS = [
	"Co vyšlo v etapě {T}?",
	"Shrň záznam etapy {T}.",
	"Jak dopadla etapa {T}?",
];
const QUERY_TOKEN_EN = [
	"What came out of phase {T}?",
	"Summarize record {T}.",
	"How did phase {T} turn out?",
];
const QUERY_DETAIL_CS = [
	"Najdi poznámku k tématu „{d}“.",
	"Která poznámka pokrývá úkol „{d}“?",
];
const QUERY_DETAIL_EN = [
	"Find the note about the task \"{d}\".",
	"Which note covers the job \"{d}\"?",
];

// Queries about topics that never occur in the corpus. Each carries one
// invented marker token that --validate proves is absent.
const UNANSWERABLE_BANK = [
	{ query: "Kolik stojí vstup do soutěsky Mžourkova dolu?", marker: "Mžourkov" },
	{ query: "Kdy napadl první sníh na vrcholu Sklřínu?", marker: "Sklřín" },
	{ query: "Kolik stojí vstup na rozhlednu Ostřil?", marker: "Ostřil" },
	{ query: "Kde koupím mapu jezera Vlčibřezí?", marker: "Vlčibřezí" },
	{ query: "Kde se pořídí vstupenky na hrad Břivotín?", marker: "Břivotín" },
	{ query: "When did the glacier retreat from Lake Quenvale?", marker: "Quenvale" },
	{ query: "How much are the annual dues for the glassblowers' guild of Tarnholt?", marker: "Tarnholt" },
	{ query: "Who maintains the lighthouse on Skerrycolm?", marker: "Skerrycolm" },
];

// Byte size targets per file, roughly log-uniform between ~250 B and ~8 KB.
const SIZE_BUCKETS = [
	[250, 0.2],
	[900, 0.35],
	[1800, 0.25],
	[3600, 0.15],
	[7200, 0.05],
];

// ---------------------------------------------------------------------------
// Corpus generation.
// ---------------------------------------------------------------------------

function relPathFor(k, scale) {
	const name = `note-${String(k).padStart(5, "0")}.md`;
	if (scale <= 10000) return name;
	const dir = `d${String(Math.floor(k / NESTED_PER_DIR)).padStart(3, "0")}`;
	return `${dir}/${name}`;
}

function pickSizeTarget(rng) {
	const r = rng.next();
	let acc = 0;
	for (const [target, weight] of SIZE_BUCKETS) {
		acc += weight;
		if (r < acc) return target;
	}
	return 1800;
}

function paragraph(rng) {
	const count = 3 + rng.int(4);
	const parts = [];
	for (let i = 0; i < count; i++) parts.push(rng.pick(SENTENCES));
	return parts.join(" ");
}

function buildLandmark(k, rng) {
	const token = `NQ-${String(k).padStart(5, "0")}`;
	if (rng.next() < 0.5) {
		const detail = `${rng.pick(FEATURES_CS)} ${rng.pick(PLACES_CS)}, úsek ${k}`;
		const sentence = rng.pick(LANDMARK_TEMPLATES_CS)
			.replaceAll("{T}", token)
			.replaceAll("{d}", detail);
		return { token, detail, sentence, cs: true };
	}
	const detail = `${rng.pick(FEATURES_EN)} ${rng.pick(PLACES_EN)}, section ${k}`;
	const sentence = rng.pick(LANDMARK_TEMPLATES_EN)
		.replaceAll("{T}", token)
		.replaceAll("{d}", detail);
	return { token, detail, sentence, cs: false };
}

function buildNote(k, scale, rng) {
	const landmark = k % LANDMARK_EVERY === 0 ? buildLandmark(k, rng) : null;
	const target = pickSizeTarget(rng);
	let text = `# ${rng.pick(TITLES)} ${String(k).padStart(5, "0")}\n\n`;
	let bytes = Buffer.byteLength(text, "utf8");
	for (let section = 0; bytes < target; section++) {
		let block = "";
		if (section % 2 === 0) block += `## ${rng.pick(SECTIONS)}\n\n`;
		block += `${paragraph(rng)}\n\n`;
		text += block;
		bytes += Buffer.byteLength(block, "utf8");
	}
	if (landmark) text += `## ${landmark.token}\n\n${landmark.sentence}\n\n`;
	return { landmark, text: text.replace(/\n+$/, "\n") };
}

function buildQuery(landmark, rng) {
	const useToken = rng.next() < 0.5;
	if (useToken) {
		const bank = landmark.cs ? QUERY_TOKEN_CS : QUERY_TOKEN_EN;
		return rng.pick(bank).replaceAll("{T}", landmark.token);
	}
	const bank = landmark.cs ? QUERY_DETAIL_CS : QUERY_DETAIL_EN;
	return rng.pick(bank).replaceAll("{d}", landmark.detail);
}

function buildCases(scale, landmarks, rng) {
	const chosen = rng.shuffle(landmarks.map((_, i) => i)).slice(0, ANSWERABLE_CASES);
	const cases = chosen.map((landmarkIndex, k) => {
		const landmark = landmarks[landmarkIndex];
		return {
			id: `scale-${scale}-${String(k).padStart(2, "0")}`,
			slice: "scale",
			set: "calibration",
			query: { text: buildQuery(landmark, rng) },
			relevant: [{ source: landmark.path, text: landmark.sentence }],
		};
	});
	const silent = rng.shuffle([...UNANSWERABLE_BANK])
		.slice(0, UNANSWERABLE_CASES)
		.map((entry, k) => ({
			id: `scale-${scale}-${String(ANSWERABLE_CASES + k).padStart(2, "0")}`,
			slice: "scale",
			set: "calibration",
			query: { text: entry.query },
			relevant: [],
		}));
	return [...cases, ...silent];
}

// Planned corpus edits for incremental-indexing measurements. Targets exclude
// landmark files so the judgment set stays valid after mutation.
function buildMutations(scale, rng) {
	const pool = [];
	for (let k = 0; k < scale; k++) {
		if (k % LANDMARK_EVERY !== 0) pool.push(k);
	}
	rng.shuffle(pool);
	const take = (count) => pool.splice(0, count);
	const operations = [];
	for (const k of take(Math.floor(scale * MUTATION_RATES.append))) {
		const text = `\n## Dodatek\n\n${paragraph(rng)}\n`;
		operations.push({ op: "append", path: relPathFor(k, scale), text });
	}
	for (const [i, k] of take(Math.floor(scale * MUTATION_RATES.move)).entries()) {
		// Path change only; content stays byte-identical for embedding reuse.
		operations.push({
			op: "move",
			from: relPathFor(k, scale),
			to: `moved-${String(i + 1).padStart(3, "0")}/note-${String(k).padStart(5, "0")}-presunuto.md`,
		});
	}
	for (const k of take(Math.floor(scale * MUTATION_RATES.delete))) {
		operations.push({ op: "delete", path: relPathFor(k, scale) });
	}
	const addCount = Math.max(3, Math.floor(scale / 1000));
	for (let i = 0; i < addCount; i++) {
		let text = `# Doplněk ${String(i + 1).padStart(3, "0")}\n\n`;
		text += `${paragraph(rng)}\n\n${paragraph(rng)}\n`;
		operations.push({ op: "add", path: `added-${String(i + 1).padStart(3, "0")}.md`, text });
	}
	return operations;
}

// ---------------------------------------------------------------------------
// Repo guard: generated corpora live outside the repository.
// ---------------------------------------------------------------------------

function findRepoRoot() {
	let dir = path.dirname(fileURLToPath(import.meta.url));
	while (dir !== path.dirname(dir)) {
		if (existsSync(path.join(dir, ".git"))) return path.resolve(dir);
		dir = path.dirname(dir);
	}
	return null;
}

function guardNotInRepo(target) {
	const root = findRepoRoot();
	if (!root) return;
	const resolved = path.resolve(target);
	if (resolved === root || resolved.startsWith(root + path.sep)) {
		bail(`refusing to write inside the repo: ${resolved}`);
	}
}

// ---------------------------------------------------------------------------
// Modes: generate, validate, mutate.
// ---------------------------------------------------------------------------

async function generate(scale, outDir) {
	guardNotInRepo(outDir);
	if (existsSync(outDir)) {
		if (!existsSync(path.join(outDir, "generation.json"))) {
			bail(`${outDir} exists but was not generated by this script; use a fresh --out`);
		}
		await rm(outDir, { recursive: true });
	}
	await mkdir(path.join(outDir, "corpus"), { recursive: true });

	const rng = makeRng(SEED + scale);
	const corpusDir = path.join(outDir, "corpus");
	const landmarks = [];
	let corpusBytes = 0;
	for (let k = 0; k < scale; k++) {
		const { landmark, text } = buildNote(k, scale, rng);
		corpusBytes += Buffer.byteLength(text, "utf8");
		const rel = relPathFor(k, scale);
		// relPathFor nests 100 files per directory above 10000 files.
		await mkdir(path.dirname(path.join(corpusDir, rel)), { recursive: true });
		await writeFile(path.join(corpusDir, rel), text, "utf8");
		if (landmark) landmarks.push({ path: rel, ...landmark });
	}
	const cases = buildCases(scale, landmarks, rng);
	const operations = buildMutations(scale, rng);

	const manifest = { name: `scale-${scale}-synthetic`, provenance: [] };
	await writeFile(
		path.join(outDir, "manifest.json"),
		JSON.stringify(manifest, null, JSON_INDENT) + "\n",
		"utf8",
	);
	await writeFile(
		path.join(outDir, "cases.json"),
		JSON.stringify(cases, null, JSON_INDENT) + "\n",
		"utf8",
	);
	await writeFile(
		path.join(outDir, "mutations.json"),
		JSON.stringify(
			{
				scale,
				seed: SEED + scale,
				counts: operations.reduce((acc, op) => ({ ...acc, [op.op]: (acc[op.op] ?? 0) + 1 }), {}),
				operations,
			},
			null,
			JSON_INDENT,
		) + "\n",
		"utf8",
	);
	await writeFile(
		path.join(outDir, "generation.json"),
		JSON.stringify(
			{
				script: "scripts/scale-corpus.mjs",
				scale,
				seed: SEED + scale,
				layout: scale <= 10000 ? "flat" : `nested-${NESTED_PER_DIR}-per-dir`,
				files: scale,
				corpusBytes,
				landmarks: landmarks.length,
				purpose: "load testing only; not for quality claims",
			},
			null,
			JSON_INDENT,
		) + "\n",
		"utf8",
	);

	console.log(`scale-corpus: scale=${scale} out=${outDir}`);
	console.log(`files=${fmt(scale)} corpusBytes=${fmt(corpusBytes)} landmarks=${landmarks.length}`);
	console.log(`cases=${cases.length} (${ANSWERABLE_CASES} answerable, ${UNANSWERABLE_CASES} unanswerable)`);
	console.log(`mutations=${operations.length} ${JSON.stringify(countOperations(operations))}`);
}

function countOperations(operations) {
	return operations.reduce((acc, op) => ({ ...acc, [op.op]: (acc[op.op] ?? 0) + 1 }), {});
}

async function listCorpusFiles(corpusDir) {
	const entries = await readdir(corpusDir, { recursive: true, withFileTypes: true });
	const files = [];
	for (const entry of entries) {
		if (!entry.isFile() || !entry.name.endsWith(".md")) continue;
		const full = path.join(entry.parentPath, entry.name);
		files.push({ rel: path.relative(corpusDir, full), full });
	}
	files.sort((a, b) => (a.rel < b.rel ? -1 : a.rel > b.rel ? 1 : 0));
	return files;
}

async function validate(outDir) {
	const manifestPath = path.join(outDir, "manifest.json");
	const casesPath = path.join(outDir, "cases.json");
	for (const p of [manifestPath, casesPath]) {
		if (!existsSync(p)) bail(`missing ${p}; generate the corpus first`);
	}
	const manifest = JSON.parse(await readFile(manifestPath, "utf8"));
	const cases = JSON.parse(await readFile(casesPath, "utf8"));
	const files = await listCorpusFiles(path.join(outDir, "corpus"));

	const texts = new Map();
	let corpusBytes = 0;
	let minBytes = Number.POSITIVE_INFINITY;
	let maxBytes = 0;
	for (const file of files) {
		const text = await readFile(file.full, "utf8");
		const bytes = Buffer.byteLength(text, "utf8");
		texts.set(file.rel, text);
		corpusBytes += bytes;
		minBytes = Math.min(minBytes, bytes);
		maxBytes = Math.max(maxBytes, bytes);
	}

	const allText = [...texts.values()].join("\n");
	const answerable = cases.filter((c) => c.relevant.length > 0);
	const unanswerable = cases.filter((c) => c.relevant.length === 0);
	let failures = 0;
	for (const c of answerable) {
		for (const span of c.relevant) {
			const text = texts.get(span.source);
			if (text === undefined) {
				console.error(`FAIL ${c.id}: unknown source ${span.source}`);
				failures++;
				continue;
			}
			const occurrences = text.split(span.text).length - 1;
			if (occurrences !== 1) {
				console.error(`FAIL ${c.id}: span occurs ${occurrences}x in ${span.source} (expected 1)`);
				failures++;
			}
		}
	}
	for (const c of unanswerable) {
		const markers = UNANSWERABLE_BANK
			.map((entry) => entry.marker)
			.filter((marker) => c.query.text.includes(marker));
		if (markers.length === 0) {
			console.error(`FAIL ${c.id}: unanswerable query has no absent-topic marker`);
			failures++;
			continue;
		}
		for (const marker of markers) {
			if (allText.includes(marker)) {
				console.error(`FAIL ${c.id}: absent-topic marker ${marker} occurs in the corpus`);
				failures++;
			}
		}
	}

	const slices = countBy(cases, (c) => c.slice);
	const sets = countBy(cases, (c) => c.set);
	console.log(`manifest: ${manifest.name} (provenance: ${manifest.provenance.length} entries)`);
	console.log(`corpus: ${fmt(files.length)} files, ${fmt(corpusBytes)} bytes (min ${fmt(minBytes)}, avg ${fmt(Math.round(corpusBytes / files.length))}, max ${fmt(maxBytes)})`);
	console.log(`cases: ${cases.length} (${answerable.length} answerable, ${unanswerable.length} unanswerable)`);
	console.log(`slices: ${JSON.stringify(slices)} sets: ${JSON.stringify(sets)}`);
	const mutationsPath = path.join(outDir, "mutations.json");
	if (existsSync(mutationsPath)) {
		const plan = JSON.parse(await readFile(mutationsPath, "utf8"));
		console.log(`mutations: ${plan.operations.length} planned ${JSON.stringify(countOperations(plan.operations))}`);
	} else {
		console.log("mutations: none planned (mutations.json missing)");
	}
	if (failures > 0) bail(`${failures} validation failure(s)`);
	console.log("validate: OK (spans resolve exactly once; absent topics are absent)");
}

function countBy(items, key) {
	return items.reduce((acc, item) => {
		const k = key(item);
		return { ...acc, [k]: (acc[k] ?? 0) + 1 };
	}, {});
}

async function applyMutations(dir) {
	guardNotInRepo(dir);
	const planPath = path.join(dir, "mutations.json");
	const appliedPath = path.join(dir, "mutations.applied.json");
	if (!existsSync(planPath)) bail(`missing ${planPath}`);
	if (existsSync(appliedPath)) bail(`mutations already applied (${appliedPath})`);
	const plan = JSON.parse(await readFile(planPath, "utf8"));
	const corpusDir = path.join(dir, "corpus");
	for (const [i, op] of plan.operations.entries()) {
		const label = `${i + 1}/${plan.operations.length}`;
		if (op.op === "append") {
			await appendFile(path.join(corpusDir, op.path), op.text, "utf8");
		} else if (op.op === "move") {
			const dest = path.join(corpusDir, op.to);
			await mkdir(path.dirname(dest), { recursive: true });
			await rename(path.join(corpusDir, op.from), dest);
		} else if (op.op === "delete") {
			await unlink(path.join(corpusDir, op.path));
		} else if (op.op === "add") {
			await writeFile(path.join(corpusDir, op.path), op.text, "utf8");
		} else {
			bail(`unknown operation ${op.op}`);
		}
		console.log(`apply ${label}: ${op.op} ${op.path ?? op.from}`);
	}
	await rename(planPath, appliedPath);
	console.log(`applied ${plan.operations.length} operations; recorded in mutations.applied.json`);
}

// ---------------------------------------------------------------------------

function parseArgs(argv) {
	const opts = { mode: "generate" };
	for (let i = 0; i < argv.length; i++) {
		const arg = argv[i];
		if (arg === "--scale") opts.scale = Number(argv[++i]);
		else if (arg === "--out") opts.out = argv[++i];
		else if (arg === "--validate") opts.mode = "validate";
		else if (arg === "--mutate") {
			opts.mode = "mutate";
			opts.mutateDir = argv[++i];
		} else bail(`unknown argument ${arg}`);
	}
	if (opts.mode === "mutate") {
		if (!opts.mutateDir) bail("--mutate requires a corpus directory");
		return opts;
	}
	if (opts.scale === undefined) opts.scale = 1000;
	if (!SCALES.includes(opts.scale)) {
		bail(`--scale must be one of ${SCALES.join(", ")}`);
	}
	opts.outDir = opts.out ?? path.join(DEFAULT_OUT_ROOT, String(opts.scale));
	return opts;
}

const opts = parseArgs(process.argv.slice(2));
if (opts.mode === "mutate") await applyMutations(opts.mutateDir);
else if (opts.mode === "validate") await validate(opts.outDir);
else await generate(opts.scale, opts.outDir);
