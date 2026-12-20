// Offline shell: the app opens without a connection and shows what it last
// knew is unavailable; the API itself is never cached.
const CACHE = "postamt-__VERSION__";
const SHELL = [
  "/",
  "/app.css?v=__VERSION__",
  "/app.js?v=__VERSION__",
  "/i18n.js?v=__VERSION__",
  "/scanner.js?v=__VERSION__",
  "/reader-worker.js?v=__VERSION__",
  "/manifest.webmanifest",
  "/icons/icon.svg?v=__VERSION__",
  "/fonts/Barlow-Regular.ttf",
  "/fonts/Barlow-Medium.ttf",
  "/fonts/Barlow-SemiBold.ttf",
  "/fonts/BarlowCondensed-SemiBold.ttf",
  "/fonts/BarlowCondensed-Bold.ttf",
  "/vendor/barcode-detector/ponyfill.js?v=__VERSION__",
  "/vendor/barcode-detector/zxing_reader.wasm?v=__VERSION__",
];

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((cache) => cache.addAll(SHELL))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (event.request.method !== "GET" || url.origin !== location.origin) return;
  if (url.pathname.startsWith("/api/") || url.pathname.startsWith("/display")) return;
  // Network first for the page, so a new version shows up at once.
  if (event.request.mode === "navigate") {
    event.respondWith(fetch(event.request).catch(() => caches.match("/")));
    return;
  }
  event.respondWith(caches.match(event.request).then((hit) => hit ?? fetch(event.request)));
});
