// Runs the Rust side of the AST memory model experiment as WebAssembly.
// The module is built for "wasm32-unknown-unknown", so there is no WASI:
// this passes the source text in and provides the clock.
//
// Usage: node tools/bench/ast_models/run_wasm.mjs <ast_models.wasm> <file.js>
import fs from 'node:fs'

const [wasmPath, sourcePath] = process.argv.slice(2)
const source = fs.readFileSync(sourcePath)
const { instance } = await WebAssembly.instantiate(fs.readFileSync(wasmPath), {
  env: { host_now: () => performance.now() },
})
const { memory, wasm_alloc, wasm_run } = instance.exports

const input = wasm_alloc(source.length)
new Uint8Array(memory.buffer, input, source.length).set(source)

const result = wasm_run(input, source.length)
const length = new DataView(memory.buffer).getUint32(result, true)
process.stdout.write(Buffer.from(memory.buffer, result + 4, length).toString())
console.log(`${''.padEnd(28)} linear memory at exit: ${(memory.buffer.byteLength / (1024 * 1024)).toFixed(0)}MB`)
