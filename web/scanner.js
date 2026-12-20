// Camera barcode scanning with the bundled ZXing WebAssembly reader in a Web
// Worker; the browser's BarcodeDetector only where workers are missing.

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

/// The ZXing WebAssembly reader in a Web Worker (see reader-worker.js): a
/// read that hangs or crashes ends the worker, never the page.
class WorkerDetector {
  constructor() {
    this.nextId = 0;
    this.pending = new Map();
    this.spawn();
  }

  spawn() {
    this.worker?.terminate();
    for (const p of this.pending.values()) p.reject(new Error("reader restarted"));
    this.pending.clear();
    this.worker = new Worker("/reader-worker.js?v=__VERSION__");
    this.worker.onmessage = (e) => {
      const p = this.pending.get(e.data.id);
      if (!p) return;
      this.pending.delete(e.data.id);
      if (e.data.error) p.reject(new Error(e.data.error));
      else p.resolve(e.data.codes);
    };
    // The worker itself failed (script missing, crashed): fail what waits.
    this.worker.onerror = () => {
      for (const p of this.pending.values()) p.reject(new Error("reader failed"));
      this.pending.clear();
    };
  }

  call(frame, ms) {
    const id = ++this.nextId;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        // Stuck on this frame: a fresh worker for the next one.
        this.spawn();
        reject(new Error("reader timed out"));
      }, ms);
      this.pending.set(id, {
        resolve: (codes) => {
          clearTimeout(timer);
          resolve(codes);
        },
        reject: (err) => {
          clearTimeout(timer);
          reject(err);
        },
      });
      this.worker.postMessage({ id, frame, formats: FORMATS }, frame ? [frame] : []);
    });
  }

  /// Loads the reader; a failed download fails here, not on every frame.
  async ready() {
    await this.call(null, 20000);
    return this;
  }

  async detect(video) {
    const frame = await createImageBitmap(video);
    return this.call(frame, 2500);
  }

  terminate() {
    this.worker?.terminate();
  }
}

async function wasmDetector() {
  return new WorkerDetector().ready();
}

/// The ZXing reader in a worker first: Chrome's own BarcodeDetector (ML Kit
/// on Android) hangs for good on some codes, such as the DataMatrix on
/// Deutsche Post letters, and a new instance is just as stuck. The worker
/// can be killed and replaced. The built-in reader only where there are no
/// workers.
async function bestDetector() {
  if (typeof Worker === "function") {
    try {
      return await wasmDetector();
    } catch {
      // The reader would not load: the built-in one, if any.
    }
  }
  const native = await nativeDetector();
  if (native) return native;
  throw new Error("no barcode reader");
}

export function detector() {
  detectorPromise ??= bestDetector().catch((err) => {
    // Not cached: the next call tries again.
    detectorPromise = undefined;
    throw err;
  });
  return detectorPromise;
}

/// Throw the reader away: after a crash (a dense DataMatrix can make ZXing
/// abort) every later read fails or hangs.
function resetDetector() {
  const old = detectorPromise;
  detectorPromise = undefined;
  old?.then((d) => d.terminate?.()).catch(() => {});
}

/// One read, or a rejection when it takes longer than `ms`.
function withTimeout(promise, ms) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error("reader timed out")), ms);
  });
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

function isFrontCamera(device) {
  const facing = device.getCapabilities?.().facingMode ?? [];
  return facing.includes("user") || /front/i.test(device.label);
}

export function cameraSupported() {
  return Boolean(navigator.mediaDevices?.getUserMedia);
}

// Watches a <video>, collects every code seen for a moment after the first
// one, then hands the whole set over: a label has several codes, and the
// server picks the tracking number among them.
export class Scanner {
  constructor(video, onCodes, { settleMs = 700, onReaderError, onLost, deviceId } = {}) {
    this.video = video;
    this.deviceId = deviceId;
    this.onCodes = onCodes;
    this.onReaderError = onReaderError;
    this.onLost = onLost;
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
        // A lens picked by hand, else the back camera.
        ...(this.deviceId
          ? { deviceId: { exact: this.deviceId } }
          : { facingMode: { ideal: "environment" } }),
        width: { ideal: 1920 },
        height: { ideal: 1080 },
        // Labels are read up close.
        focusMode: { ideal: "continuous" },
      },
    });
    // The system ended the stream (camera taken by another app, screen
    // off): the owner starts a new one.
    this.track?.addEventListener("ended", () => this.lose());
    this.video.srcObject = this.stream;
    this.video.setAttribute("playsinline", "");
    this.video.muted = true;
    await this.video.play();
    this.running = true;
    this.loop();
  }

  /// The back cameras, once access was granted (before that they have no
  /// ids). Phones often show one logical back camera that switches lenses
  /// by zoom; the front camera is no use for labels.
  static async cameras() {
    const devices = await navigator.mediaDevices.enumerateDevices?.().catch(() => []);
    return (devices ?? []).filter(
      (d) => d.kind === "videoinput" && d.deviceId && !isFrontCamera(d),
    );
  }

  /// The zoom steps this camera offers: 1×, 2×, 3× within its range.
  get zoomSteps() {
    const range = this.track?.getCapabilities?.().zoom;
    if (!range || range.max < 2) return [];
    return [1, 2, 3].filter((z) => z >= range.min && z <= range.max);
  }

  async setZoom(zoom) {
    if (!this.zoomSteps.length) return false;
    await this.track.applyConstraints({ advanced: [{ zoom }] });
    return true;
  }

  get isFront() {
    const facing = this.track?.getSettings?.().facingMode;
    return facing === "user" || /front/i.test(this.track?.label ?? "");
  }

  /// The camera in use.
  get currentDevice() {
    return this.track?.getSettings?.().deviceId ?? this.deviceId;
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
    this.torchOn = on;
    return true;
  }

  // A still photo at the camera's full resolution, for reading the label's
  // text: a video frame is too coarse for the address block. Null when the
  // browser cannot take one.
  async photo() {
    if (!("ImageCapture" in window) || !this.track) return null;
    try {
      const capture = new ImageCapture(this.track);
      const caps = await capture.getPhotoCapabilities().catch(() => null);
      // No flash: it blinds the label's glossy foil. The torch, if on, stays.
      const settings = !this.torchOn && caps?.fillLightMode?.includes("off") ? { fillLightMode: "off" } : {};
      const blob = await withTimeout(capture.takePhoto(settings), 4000);
      return await createImageBitmap(blob);
    } catch {
      return null;
    }
  }

  // The label as a JPEG, at most `maxSide` pixels on its long side: a still
  // photo where possible, else the current video frame.
  async snapshot(maxSide = 2400) {
    const v = this.video;
    const still = await this.photo();
    const width = still?.width ?? v.videoWidth;
    const height = still?.height ?? v.videoHeight;
    if (!width) return null;
    const scale = Math.min(1, maxSide / Math.max(width, height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    canvas.getContext("2d").drawImage(still ?? v, 0, 0, canvas.width, canvas.height);
    still?.close();
    return new Promise((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.9));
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

  lose() {
    if (!this.running) return;
    this.stop();
    this.onLost?.();
  }

  stop() {
    this.running = false;
    this.stream?.getTracks().forEach((t) => t.stop());
    this.stream = null;
    this.video.srcObject = null;
  }

  async loop() {
    let lastTime = -1;
    let frozenSince = 0;
    while (this.running) {
      const started = performance.now();
      // A live stream's time always moves on; standing still for a few
      // seconds means the camera stopped delivering frames.
      const time = this.video.currentTime;
      if (time !== lastTime) {
        lastTime = time;
        frozenSince = started;
      } else if (started - frozenSince > 4000) {
        this.lose();
        return;
      }
      if (!this.paused && this.video.readyState >= 2) {
        try {
          const codes = await withTimeout(this.detector.detect(this.video), 3000);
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
          // several fail in a row, the reader itself is broken (crashed
          // or stuck on a code): load it again.
          this.failures += 1;
          if (this.failures >= 3) {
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
