// The ZXing barcode reader, off the page's main thread. Some codes (dense
// DataMatrix on letters) can make it spin or abort; in a worker that only
// costs the worker, which the page then replaces, instead of freezing the
// whole app until the browser reloads it.

importScripts("/vendor/barcode-detector/ponyfill.js?v=__VERSION__");

let detector;

async function load(formats) {
  const api = self.BarcodeDetectionAPI;
  const overrides = {
    locateFile: (path, prefix) =>
      path.endsWith(".wasm") ? "/vendor/barcode-detector/zxing_reader.wasm?v=__VERSION__" : prefix + path,
  };
  if (api.prepareZXingModule) await api.prepareZXingModule({ overrides, fireImmediately: true });
  else api.setZXingModuleOverrides(overrides);
  return new api.BarcodeDetector({ formats });
}

self.onmessage = async (e) => {
  const { id, frame, formats } = e.data;
  try {
    detector ??= await load(formats);
    if (!frame) {
      self.postMessage({ id, codes: [] });
      return;
    }
    const codes = await detector.detect(frame);
    self.postMessage({
      id,
      codes: codes.map((c) => ({ rawValue: c.rawValue, format: c.format })),
    });
  } catch (err) {
    self.postMessage({ id, error: String(err?.message ?? err) });
  } finally {
    frame?.close?.();
  }
};
