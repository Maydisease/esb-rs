// Persistent zero-copy Web Worker for esbuild-2-rust `pkg/wasm` (supports modular JS + lazy CSS kernels).
let jsEx = null;
let cssEx = null;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

self.onmessage = (ev) => {
  const msg = ev.data;
  if (msg.type === "init") {
    try {
      const inst = new WebAssembly.Instance(msg.module, {});
      jsEx = inst.exports;
      self.postMessage({ type: "ready" });
    } catch (err) {
      self.postMessage({ type: "init-error", error: String(err) });
    }
    return;
  }

  if (msg.type === "init-css") {
    try {
      const inst = new WebAssembly.Instance(msg.module, {});
      cssEx = inst.exports;
      self.postMessage({ type: "css-ready", id: msg.id });
    } catch (err) {
      self.postMessage({ type: "error", id: msg.id, error: String(err) });
    }
    return;
  }

  if (msg.type === "transform") {
    const { id, inputBytes, sourcefile, config, flags, rawBytes } = msg;
    try {
      const isCss = (flags & 0b111) === 4;
      const ex = isCss && cssEx ? cssEx : jsEx;
      const bytes = inputBytes instanceof Uint8Array ? inputBytes : encoder.encode(inputBytes);
      const sfBytes = sourcefile ? encoder.encode(sourcefile) : new Uint8Array(0);
      const cfgBytes = config ? encoder.encode(config) : new Uint8Array(0);

      const inPtr = ex.prepare_input(bytes.length);
      new Uint8Array(ex.memory.buffer, inPtr, bytes.length).set(bytes);

      if (sfBytes.length > 0) {
        const sfPtr = ex.prepare_sourcefile(sfBytes.length);
        new Uint8Array(ex.memory.buffer, sfPtr, sfBytes.length).set(sfBytes);
      }

      if (cfgBytes.length > 0) {
        const cfgPtr = ex.prepare_config(cfgBytes.length);
        new Uint8Array(ex.memory.buffer, cfgPtr, cfgBytes.length).set(cfgBytes);
      }

      const rc = ex.transform_ex(bytes.length, sfBytes.length, cfgBytes.length, flags);
      if (rc !== 0) {
        const errSlice = new Uint8Array(ex.memory.buffer, ex.error_ptr(), ex.error_len());
        throw new Error(decoder.decode(errSlice));
      }

      const codeView = new Uint8Array(ex.memory.buffer, ex.result_ptr(), ex.result_len());
      const mapLen = ex.map_len();
      const mapView = mapLen > 0 ? new Uint8Array(ex.memory.buffer, ex.map_ptr(), mapLen) : null;

      if (rawBytes) {
        const codeCopy = codeView.slice();
        const mapCopy = mapView ? mapView.slice() : new Uint8Array(0);
        const transfers = [codeCopy.buffer];
        if (mapCopy.byteLength > 0) transfers.push(mapCopy.buffer);
        self.postMessage({ type: "result", id, codeBytes: codeCopy, mapBytes: mapCopy }, transfers);
      } else {
        const code = decoder.decode(codeView);
        const map = mapView ? decoder.decode(mapView) : "";
        self.postMessage({ type: "result", id, code, map });
      }
    } catch (err) {
      self.postMessage({ type: "error", id, error: String(err && err.message ? err.message : err) });
    }
  }
};
