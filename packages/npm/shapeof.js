const VERSION = '@VERSION@';
const TARGETS = ['openai', 'anthropic', 'plain'];
const STATUS = ['ok', 'invalid_utf8', 'invalid_argument', 'internal'];
const MAX_INPUT_UNITS = 1_000_000;
const REPORT_SIZE = 12;
const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', { fatal: true });

class ShapeOfError extends Error {
  constructor(code, at) {
    super(code);
    this.name = 'ShapeOfError';
    this.code = code;
    if (at !== undefined) this.at = at;
  }
}

function instantiate(module) {
  try {
    const { exports } = new WebAssembly.Instance(module, {});
    const memory = new Uint8Array(exports.memory.buffer);
    const start = exports.shapeof_version() >>> 0;
    const end = start + VERSION.length;
    if (
      start === 0 || end >= memory.length || memory[end] !== 0 ||
      decoder.decode(memory.subarray(start, end)) !== VERSION ||
      ['shapeof_alloc', 'shapeof_dealloc', 'shapeof_infer', 'shapeof_report_free']
        .some(name => typeof exports[name] !== 'function')
    ) {
      throw new ShapeOfError('version');
    }
    return exports;
  } catch (error) {
    if (error instanceof RangeError || error instanceof WebAssembly.RuntimeError) throw new ShapeOfError('internal');
    throw new ShapeOfError('version');
  }
}

export async function load(module) {
  if (!(module instanceof WebAssembly.Module)) throw new ShapeOfError('invalid_argument');
  return new ShapeOf(module);
}

class ShapeOf {
  #module;
  #exports;

  constructor(module) {
    this.#module = module;
    this.#exports = instantiate(module);
    this.version = VERSION;
  }

  #call(name, ...args) {
    try {
      return this.#exports[name](...args);
    } catch {
      this.#exports = null;
      throw new ShapeOfError('internal');
    }
  }

  #alloc(length) {
    if (length === 0) return 0;
    const pointer = this.#call('shapeof_alloc', length) >>> 0;
    if (pointer === 0) throw new ShapeOfError('internal');
    return pointer;
  }

  shape(text, target) {
    const index = TARGETS.indexOf(target);
    if (typeof text !== 'string' || index < 0) throw new ShapeOfError('invalid_argument');
    if (text.length > MAX_INPUT_UNITS) throw new ShapeOfError('too_large');

    this.#exports ??= instantiate(this.#module);
    let bytes;
    let input = 0;
    let out = 0;
    let filled = false;
    try {
      bytes = encoder.encode(text);
      input = this.#alloc(bytes.length);
      out = this.#alloc(REPORT_SIZE);
      new Uint8Array(this.#exports.memory.buffer).set(bytes, input);
      this.#call('shapeof_infer', input, bytes.length, index, out);
      filled = true;

      const memory = this.#exports.memory.buffer;
      const view = new DataView(memory, out, REPORT_SIZE);
      const status = view.getUint32(0, true);
      if (status !== 0) throw new ShapeOfError(STATUS[status] ?? 'internal');
      const report = new Uint8Array(memory, view.getUint32(4, true), view.getUint32(8, true));
      const result = JSON.parse(decoder.decode(report));
      if (typeof result.error === 'string') throw new ShapeOfError(result.error);
      if (result.error) throw new ShapeOfError('syntax', result.error);
      return result;
    } catch (error) {
      if (error instanceof ShapeOfError) throw error;
      throw new ShapeOfError('internal');
    } finally {
      if (this.#exports) {
        if (filled) this.#call('shapeof_report_free', out);
        if (out) this.#call('shapeof_dealloc', out, REPORT_SIZE);
        if (input) this.#call('shapeof_dealloc', input, bytes.length);
      }
    }
  }
}
