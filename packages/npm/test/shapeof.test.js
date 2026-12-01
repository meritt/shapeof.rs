import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';

const consumer = process.env.SHAPEOF_PACKAGE;
const require = consumer && createRequire(resolve(consumer, 'package.json'));
const entry = require ? pathToFileURL(require.resolve('@meritt/shapeof-wasm')) : new URL('../dist/shapeof.js', import.meta.url);
const wasm = require ? pathToFileURL(require.resolve('@meritt/shapeof-wasm/shapeof.wasm')) : new URL('./shapeof.wasm', entry);
const { load } = await import(entry);
const module = await WebAssembly.compile(await readFile(wasm));
const engine = await load(module);
const { version } = JSON.parse(await readFile(new URL('../package.json', import.meta.url), 'utf8'));
const corpusPath = process.env.SHAPEOF_CORPUS ?? new URL('../../../testdata/cases.json', import.meta.url);
const corpus = JSON.parse(await readFile(corpusPath, 'utf8'));

test('replays the shared corpus', () => {
  assert.equal(corpus.format, 2);
  assert.ok(corpus.cases.length > 0);
  for (const c of corpus.cases) {
    if (c.want.code) {
      assert.throws(
        () => engine.shape(c.input, c.target),
        error => {
          assert.ok(error instanceof Error, c.name);
          assert.equal(error.code, c.want.code, c.name);
          assert.deepEqual(error.at, c.want.at, c.name);
          return true;
        },
        c.name
      );
    } else {
      assert.deepEqual(engine.shape(c.input, c.target), c.want, c.name);
    }
  }
});

test('requires a compiled module and valid arguments', async () => {
  assert.equal(engine.version, version);
  assert.deepEqual(Object.getOwnPropertyNames(Object.getPrototypeOf(engine)).sort(), ['constructor', 'shape']);
  await assert.rejects(load(), { code: 'invalid_argument' });
  await assert.rejects(load(new Uint8Array()), { code: 'invalid_argument' });
  const empty = await WebAssembly.compile(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));
  await assert.rejects(load(empty), { code: 'version' });
  assert.throws(() => engine.shape(1, 'plain'), { code: 'invalid_argument' });
  assert.throws(() => engine.shape('{}', 'unknown'), { code: 'invalid_argument' });
});

function observe(t, invoke) {
  const Instance = WebAssembly.Instance;
  const instances = [];
  t.mock.method(WebAssembly, 'Instance', function (source, imports) {
    const { exports } = new Instance(source, imports);
    const calls = [];
    const copy = { ...exports };
    for (const [name, value] of Object.entries(exports)) {
      if (typeof value === 'function') {
        copy[name] = (...args) => {
          calls.push(name);
          return invoke ? invoke(name, value, args) : value(...args);
        };
      }
    }
    instances.push({ source, calls });
    return { exports: copy };
  });
  return instances;
}

test('checks UTF-16 units before allocation', async t => {
  const instances = observe(t);
  const checked = await load(module);
  for (const char of ['a', 'я', '😀']) {
    const input = '"' + char.repeat((1_000_000 - 2) / char.length) + '"';
    assert.equal(input.length, 1_000_000);
    assert.equal(typeof checked.shape(input, 'plain').schema, 'string');
    const count = instances[0].calls.length;
    assert.throws(() => checked.shape(input + ' ', 'plain'), { code: 'too_large' });
    assert.equal(instances[0].calls.length, count);
  }
});

test('bounds the number of nodes and UTF-8 report bytes', () => {
  const fields = Array.from({ length: 16_383 }, (_, i) => '"p' + i + '":1').join(',');
  assert.equal(engine.shape('{' + fields + '}', 'plain').notes.properties, 16_383);
  assert.throws(() => engine.shape('{' + fields + ',"last":1}', 'plain'), { code: 'too_complex' });

  const key = '三'.repeat(698_945);
  const records = name => '{"' + name + '":1}\n{}';
  assert.equal(Buffer.byteLength(JSON.stringify(engine.shape(records(key), 'plain'))), 2 * 1024 * 1024);
  assert.throws(() => engine.shape(records(key + 'x'), 'plain'), { code: 'too_complex' });
  assert.equal(engine.shape('{}', 'plain').notes.properties, 0);
});

test('replaces a trapped instance only on the next explicit call', async t => {
  let interrupted = false;
  const instances = observe(t, (name, call, args) => {
    if (!interrupted && name === 'shapeof_infer') {
      interrupted = true;
      throw new WebAssembly.RuntimeError('controlled test fault');
    }
    return call(...args);
  });
  const checked = await load(module);
  assert.throws(() => checked.shape('{}', 'plain'), { code: 'internal' });
  assert.equal(instances.length, 1);
  assert.equal(instances[0].calls.at(-1), 'shapeof_infer');
  assert.equal(typeof checked.shape('[]', 'plain').schema, 'string');
  assert.equal(instances[1].source, module);
  assert.throws(() => checked.shape('{', 'plain'), { code: 'syntax' });
  assert.equal(typeof checked.shape('true', 'plain').schema, 'string');
  assert.equal(instances.length, 2);
});

test('releases a valid report on decoder failure', async t => {
  const instances = observe(t);
  const checked = await load(module);
  const fail = t.mock.method(TextDecoder.prototype, 'decode', () => { throw new TypeError('test decoder'); });
  assert.throws(() => checked.shape('{}', 'plain'), { code: 'internal' });
  fail.mock.restore();
  assert.deepEqual(instances[0].calls.slice(-3), ['shapeof_report_free', 'shapeof_dealloc', 'shapeof_dealloc']);
  assert.equal(typeof checked.shape('{}', 'plain').schema, 'string');
  assert.equal(instances.length, 1);
});

test('reports allocation failure as internal', async t => {
  observe(t, (name, call, args) => name === 'shapeof_alloc' ? 0 : call(...args));
  const checked = await load(module);
  assert.throws(() => checked.shape('{}', 'plain'), { code: 'internal' });
});

test('reports encoder failure as internal', async t => {
  const instances = observe(t);
  const checked = await load(module);
  const fail = t.mock.method(TextEncoder.prototype, 'encode', () => { throw new RangeError('test encoder'); });
  assert.throws(() => checked.shape('{}', 'plain'), { code: 'internal' });
  fail.mock.restore();
  assert.deepEqual(instances[0].calls, ['shapeof_version']);
  assert.equal(typeof checked.shape('{}', 'plain').schema, 'string');
});

test('rejects a version address outside memory', async t => {
  observe(t, (name, call, args) => name === 'shapeof_version' ? -1 : call(...args));
  await assert.rejects(load(module), { code: 'version' });
});
