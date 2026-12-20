// Camera barcode scanning. Uses the browser's BarcodeDetector where it exists
// (Chrome on Android) and the bundled ZXing WebAssembly reader elsewhere.

const FORMATS = [
  "code_128",
  "code_39",
  "code_93",
  "codabar",
  "ean_13",
  "ean_8",
  "itf",
  "upc_a",
  "data_matrix",
  "qr_code",
  "pdf417",
  "aztec",
];

let detectorPromise;

function loadScript(src) {
  return new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = src;
    s.onload = resolve;
    s.onerror = () => reject(new Error(`could not load ${src}`));
    document.head.append(s);
  });
}

async function nativeDetector() {
  if (!("BarcodeDetector" in window)) return null;
  try {
    const supported = await window.BarcodeDetector.getSupportedFormats();
    const formats = FORMATS.filter((f) => supported.includes(f));
    // Parcel labels are mostly Code 128; without it the native reader is no use.
    if (!formats.includes("code_128")) return null;
    return new window.BarcodeDetector({ formats });
  } catch {
    return null;
  }
}

async function wasmDetector() {
  if (!window.BarcodeDetectionAPI) await loadScript("/vendor/barcode-detector/ponyfill.js?v=__VERSION__");
  const api = window.BarcodeDetectionAPI;
  // Load and compile the reader now: a failed download then fails here,
  // instead of every frame failing in silence. A fresh overrides object
  // makes the ponyfill load it again after an earlier failure.
  const overrides = {
    locateFile: (path, prefix) =>
      path.endsWith(".wasm") ? "/vendor/barcode-detector/zxing_reader.wasm?v=__VERSION__" : prefix + path,
  };
  if (api.prepareZXingModule) await api.prepareZXingModule({ overrides, fireImmediately: true });
  else api.setZXingModuleOverrides(overrides);
  return new api.BarcodeDetector({ formats: FORMATS });
}

export function detector() {
  detectorPromise ??= (async () => (await nativeDetector()) ?? (await wasmDetector()))().catch((err) => {
    // Not cached: the next call tries again.
    detectorPromise = undefined;
    throw err;
  });
  return detectorPromise;
}

function resetDetector() {
  detectorPromise = undefined;
}

export function cameraSupported() {
  return Boolean(navigator.mediaDevices?.getUserMedia);
}

// Watches a <video>, collects every code seen for a moment after the first
// one, then hands the whole set over: a label has several codes, and the
// server picks the tracking number among them.
export class Scanner {
  constructor(video, onCodes, { settleMs = 700, onReaderError } = {}) {
    this.video = video;
    this.onCodes = onCodes;
    this.onReaderError = onReaderError;
    this.failures = 0;
    this.settleMs = settleMs;
    this.stream = null;
    this.running = false;
    this.paused = false;
    this.seen = new Map();
    this.firstSeenAt = 0;
  }

  async start() {
    this.detector = await detector();
    this.stream = await navigator.mediaDevices.getUserMedia({
      audio: false,
      video: {
        facingMode: { ideal: "environment" },
        width: { ideal: 1920 },
        height: { ideal: 1080 },
        // Labels are read up close.
        focusMode: { ideal: "continuous" },
      },
    });
    this.video.srcObject = this.stream;
    this.video.setAttribute("playsinline", "");
    this.video.muted = true;
    await this.video.play();
    this.running = true;
    this.loop();
  }

  get track() {
    return this.stream?.getVideoTracks()[0];
  }

  get torchAvailable() {
    return Boolean(this.track?.getCapabilities?.().torch);
  }

  async setTorch(on) {
    if (!this.torchAvailable) return false;
    await this.track.applyConstraints({ advanced: [{ torch: on }] });
    return true;
  }

  // The current camera frame as a JPEG, at most `maxSide` pixels on its
  // long side: for reading the label's text.
  async snapshot(maxSide = 1600) {
    const v = this.video;
    if (!v.videoWidth) return null;
    const scale = Math.min(1, maxSide / Math.max(v.videoWidth, v.videoHeight));
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(v.videoWidth * scale);
    canvas.height = Math.round(v.videoHeight * scale);
    canvas.getContext("2d").drawImage(v, 0, 0, canvas.width, canvas.height);
    return new Promise((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.85));
  }

  pause() {
    this.paused = true;
    this.seen.clear();
  }

  resume() {
    this.seen.clear();
    this.firstSeenAt = 0;
    this.paused = false;
  }

  stop() {
    this.running = false;
    this.stream?.getTracks().forEach((t) => t.stop());
    this.stream = null;
    this.video.srcObject = null;
  }

  async loop() {
    while (this.running) {
      const started = performance.now();
      if (!this.paused && this.video.readyState >= 2) {
        try {
          const codes = await this.detector.detect(this.video);
          this.failures = 0;
          for (const c of codes) {
            const text = (c.rawValue || "").trim();
            if (!text) continue;
            const entry = this.seen.get(text) ?? { text, format: c.format, count: 0 };
            entry.count += 1;
            this.seen.set(text, entry);
            if (!this.firstSeenAt) this.firstSeenAt = performance.now();
          }
        } catch {
          // A frame the reader could not handle; try the next one. When
          // every frame fails for a while, the reader itself is broken:
          // load it again.
          this.failures += 1;
          if (this.failures >= 20) {
            this.failures = 0;
            resetDetector();
            try {
              this.detector = await detector();
            } catch {
              this.onReaderError?.();
            }
          }
        }
        if (this.firstSeenAt && performance.now() - this.firstSeenAt > this.settleMs) {
          const codes = [...this.seen.values()];
          this.pause();
          this.firstSeenAt = 0;
          this.onCodes(codes);
        }
      }
      const spent = performance.now() - started;
      await new Promise((r) => setTimeout(r, Math.max(60, 140 - spent)));
    }
  }
}
