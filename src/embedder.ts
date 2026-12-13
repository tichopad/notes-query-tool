import {
	type FeatureExtractionPipeline,
	pipeline,
} from "@huggingface/transformers";
import {
	EMBEDDING_DIMS,
	getModelConfig,
	MODEL_DTYPE,
	MODEL_ID,
} from "./config.ts";
import { logger } from "./logger.ts";

/**
 * Loads the feature-extraction pipeline on the given device.
 * @param device - Inference backend to use.
 * @returns Loaded HuggingFace feature-extraction pipeline.
 */
async function createEmbedder(device: "webgpu" | "cpu") {
	return await pipeline("feature-extraction", MODEL_ID, {
		device,
		dtype: MODEL_DTYPE,
		progress_callback: (event: {
			status: string;
			name?: string;
			file?: string;
			progress?: number;
			model?: string;
		}) => {
			const nameOrFile =
				event.file || event.model || event.name || "model files";
			if (!process.stderr.isTTY) {
				if (event.status === "init") {
					logger.info(`Starting download: ${nameOrFile}`);
				} else if (event.status === "done") {
					logger.info(`Finished download: ${nameOrFile}`);
				} else if (event.status === "ready") {
					logger.info(`Model ready: ${nameOrFile}`);
				}
				return;
			}

			if (event.status === "progress") {
				const pct = Math.round(event.progress || 0);
				process.stderr.write(`\x1b[2K\rDownloading ${nameOrFile}: ${pct}%`);
			} else if (event.status === "done") {
				process.stderr.write(`\x1b[2K\rDownloaded ${nameOrFile}\n`);
			} else if (event.status === "ready") {
				process.stderr.write(`\x1b[2K\rModel ready\n`);
			}
		},
	});
}

/**
 * Converts raw model output to a number array, returning empty array if any value is non-finite.
 * @param data - Raw float buffer from model output.
 * @returns Validated embedding vector, or `[]` if data contains NaN/Infinity.
 */
function extractVector(data: ArrayLike<number>): number[] {
	const vector = Array.from(data);
	if (vector.some((v) => !Number.isFinite(v))) {
		return [];
	}
	return vector;
}

export interface Embedder {
	embedQuery(text: string): Promise<number[]>;
	embedDocument(body: string, title?: string | null): Promise<number[]>;
	dispose(): Promise<void>;
}

/**
 * Initialises the embedding model, preferring WebGPU with automatic CPU fallback.
 * Returns an `Embedder` object with `embedQuery` and `embedDocument` methods using
 * normalised features and the pooling strategy configured for the active model.
 * If WebGPU produces NaN values at runtime, it transparently re-initialises on CPU and retries.
 * @returns Embedder object with query and document embedding functions.
 * @throws {Error} If the CPU backend also produces non-finite values.
 */
export async function initEmbedder(): Promise<Embedder> {
	const config = getModelConfig(MODEL_ID);

	let embed: FeatureExtractionPipeline;
	let device: "webgpu" | "cpu" = "webgpu";

	try {
		embed = await createEmbedder("webgpu");
		logger.debug("Embedder loaded on WebGPU");
	} catch {
		logger.warn("WebGPU unavailable, using CPU.");
		device = "cpu";
		embed = await createEmbedder("cpu");
		logger.debug("Embedder loaded on CPU");
	}

	function truncateToDims(vector: number[]): number[] {
		const slice = vector.slice(0, EMBEDDING_DIMS);
		let sumSq = 0;
		for (const v of slice) {
			sumSq += v * v;
		}
		const norm = Math.sqrt(sumSq);
		if (norm > 0) {
			return slice.map((v) => v / norm);
		}
		return slice;
	}

	async function getEmbedding(text: string): Promise<number[]> {
		const result = await embed(text, {
			pooling: config.pooling as "mean" | "last_token",
			normalize: true,
		});
		let vector = extractVector(result.data as Float32Array);
		if (vector.length > 0) {
			vector = truncateToDims(vector);
			return vector;
		}

		// WebGPU produced NaN (GPU device lost). Fall back to CPU.
		if (device === "webgpu") {
			logger.warn("WebGPU produced invalid embeddings, falling back to CPU...");
			device = "cpu";
			embed = await createEmbedder("cpu");
			logger.debug("Embedder loaded on CPU");
			return getEmbedding(text);
		}

		throw new Error("Embedding model produced non-finite values");
	}

	return {
		embedQuery(text: string): Promise<number[]> {
			return getEmbedding(config.queryPrefix + text);
		},
		embedDocument(body: string, title?: string | null): Promise<number[]> {
			const t = title?.trim() || "none";
			return getEmbedding(config.docPrefixFn(t) + body);
		},
		async dispose(): Promise<void> {
			await embed.dispose();
		},
	};
}
