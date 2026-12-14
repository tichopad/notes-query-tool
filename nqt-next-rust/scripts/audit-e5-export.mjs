#!/usr/bin/env node
// Compare the FP32 and INT8 single-file ONNX exports without loading a runtime.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

function fields(bytes) {
	const result = [];
	let offset = 0;
	function varint() {
		let value = 0;
		for (let shift = 0; offset < bytes.length && shift < 70; shift += 7) {
			const byte = bytes[offset++];
			value += (byte & 127) * 2 ** shift;
			if (byte < 128) return value;
		}
		throw new Error("invalid protobuf varint");
	}
	while (offset < bytes.length) {
		const tag = varint();
		const wire = tag & 7;
		let value;
		if (wire === 0) {
			value = varint();
		} else {
			assert([1, 2, 5].includes(wire), `unsupported wire type ${wire}`);
			const length = wire === 2 ? varint() : wire === 5 ? 4 : 8;
			assert(offset + length <= bytes.length, "truncated protobuf field");
			value = bytes.subarray(offset, offset + length);
			offset += length;
		}
		result.push([tag >> 3, value]);
	}
	return result;
}

const all = (record, tag) =>
	record.filter(([field]) => field === tag).map(([, value]) => value);
const first = (record, tag) => all(record, tag)[0];
const text = (record, tag) => String(first(record, tag) ?? "");

function graph(file) {
	const model = fields(readFileSync(file));
	const record = fields(first(model, 7));
	return {
		producer: [text(model, 2), text(model, 3)].join(" "),
		inputs: all(record, 11),
		outputs: all(record, 12),
		tensors: new Map(
			all(record, 5).map((bytes) => {
				const tensor = fields(bytes);
				assert.notEqual(first(tensor, 14), 1, "external tensor data");
				return [
					text(tensor, 8),
					{
						dimensions: all(tensor, 1),
						type: first(tensor, 2),
						raw: first(tensor, 9),
						floatData: all(tensor, 4),
						intData: all(tensor, 5),
					},
				];
			}),
		),
		operators: all(record, 1).map((bytes) => text(fields(bytes), 4)),
	};
}

const [floatPath, int8Path] = process.argv.slice(2);
assert(floatPath && int8Path, "usage: audit-e5-export.mjs FP32.onnx INT8.onnx");
const float = graph(floatPath);
const int8 = graph(int8Path);
assert.deepEqual(int8.inputs, float.inputs);
assert.deepEqual(int8.outputs, float.outputs);
const counts = { unchanged: 0, quantized: 0 };
let maxErrorInSteps = 0;
function bytesOfInt32(packedFields) {
	const values = [];
	for (const field of packedFields) {
		assert(Buffer.isBuffer(field), "expected packed int32 data");
		let low = 0;
		let shift = 0;
		for (const byte of field) {
			if (shift < 8) low |= (byte & 127) << shift;
			shift += 7;
			if (byte < 128) {
				values.push(low & 255);
				low = 0;
				shift = 0;
			}
		}
		assert.equal(shift, 0, "truncated packed int32 data");
	}
	return Buffer.from(values);
}
for (const [name, tensor] of float.tensors) {
	const unchanged = int8.tensors.get(name);
	if (unchanged) {
		assert.equal(unchanged.type, tensor.type, name);
		assert(
			unchanged.raw?.equals(tensor.raw),
			`changed unquantized bytes: ${name}`,
		);
		counts.unchanged++;
		continue;
	}
	const quantized = int8.tensors.get(`${name}_quantized`);
	assert(
		quantized && [2, 3].includes(quantized.type),
		`missing INT8 tensor for ${name}`,
	);
	assert.equal(quantized.raw.length * 4, tensor.raw.length, name);
	assert.deepEqual(quantized.dimensions, tensor.dimensions, name);
	const scaleTensor = int8.tensors.get(`${name}_scale`);
	const zeroTensor = int8.tensors.get(`${name}_zero_point`);
	const scales = scaleTensor.raw ?? Buffer.concat(scaleTensor.floatData);
	const zeroPoints = zeroTensor.raw ?? bytesOfInt32(zeroTensor.intData);
	const channels = scales.length / 4;
	assert(
		channels === 1 || channels === tensor.dimensions.at(-1),
		`unexpected scales for ${name}`,
	);
	assert.equal(zeroPoints.length, channels, name);
	const signed = quantized.type === 3;
	for (let i = 0; i < quantized.raw.length; i++) {
		const channel = i % channels;
		const scale = scales.readFloatLE(channel * 4);
		const zero = signed ? zeroPoints.readInt8(channel) : zeroPoints[channel];
		const value = signed ? quantized.raw.readInt8(i) : quantized.raw[i];
		const source = tensor.raw.readFloatLE(i * 4);
		const error = Math.abs(source / scale - (value - zero));
		maxErrorInSteps = Math.max(maxErrorInSteps, error);
	}
	counts.quantized++;
}
assert(
	maxErrorInSteps <= 0.501,
	`weights differ by up to ${maxErrorInSteps} INT8 steps`,
);
const histogram = (operators) => Object.groupBy(operators, (op) => op);
const describe = (model) =>
	Object.fromEntries(
		Object.entries(histogram(model.operators)).map(([op, nodes]) => [
			op,
			nodes.length,
		]),
	);
console.log(
	JSON.stringify(
		{
			...counts,
			maxErrorInSteps,
			inputs: float.inputs.map((input) => text(fields(input), 1)),
			outputs: float.outputs.map((output) => text(fields(output), 1)),
			floatProducer: float.producer,
			int8Producer: int8.producer,
			floatOperators: describe(float),
			int8Operators: describe(int8),
		},
		null,
		2,
	),
);
