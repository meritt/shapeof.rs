import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import Ajv2020 from 'ajv/dist/2020.js';
import addFormats from 'ajv-formats';
import Decimal from 'decimal.js';
import { load } from '../../packages/npm/dist/shapeof.js';

const ajv = new Ajv2020({ allowUnionTypes: true });
addFormats(ajv, { mode: 'full' });
const wasm = await readFile(new URL('../../packages/npm/dist/shapeof.wasm', import.meta.url));
const engine = await load(await WebAssembly.compile(wasm));
const corpusPath = process.env.SHAPEOF_CORPUS ?? new URL('../cases.json', import.meta.url);
const corpus = JSON.parse(await readFile(corpusPath, 'utf8'));

function exactNumericType(_key, value, context) {
  if (typeof value !== 'number') return value;
  const decimal = new Decimal(context.source);
  const nonzeroMantissa = /[1-9]/.test(context.source.split(/[eE]/, 1)[0]);
  const integer = !decimal.isFinite() || (decimal.isInteger() && !(decimal.isZero() && nonzeroMantissa));
  if (Number.isFinite(value) && integer === Number.isInteger(value)) return value;
  return integer ? 1 : 0.5;
}

function strictInputs(text) {
  try {
    JSON.parse(text);
    return [text];
  } catch (error) {
    if (!(error instanceof SyntaxError)) throw error;
  }
  const lines = text.split('\n').filter(line => line.trim() !== '');
  try {
    for (const line of lines) JSON.parse(line);
    return lines;
  } catch (error) {
    if (!(error instanceof SyntaxError)) throw error;
    return [];
  }
}

test('format and exact decimal checks reject incorrect schemas', () => {
  assert.equal(ajv.compile({ type: 'string', format: 'uri' })('https://example.org/a#b#c'), false);
  assert.equal(ajv.compile({ type: 'integer' })(JSON.parse('1.0000000000000001', exactNumericType)), false);
});

for (const { name, input, want } of corpus.cases) {
  if (!Object.hasOwn(want, 'schema')) continue;
  const documents = strictInputs(input);
  if (!documents.length) continue;
  test(`plain schema accepts its examples: ${name}`, () => {
    const schema = JSON.parse(engine.shape(input, 'plain').schema);
    assert.equal(schema.$schema, 'https://json-schema.org/draft/2020-12/schema');
    const validate = ajv.compile(schema);
    for (const document of documents) {
      const valid = validate(JSON.parse(document, exactNumericType));
      assert.ok(valid, ajv.errorsText(validate.errors));
    }
  });
}
