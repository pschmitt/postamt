import { t, lang, locale } from "./i18n.js?v=__VERSION__";
import { Scanner, cameraSupported, detector } from "./scanner.js?v=__VERSION__";

document.documentElement.lang = lang;

// ---------------------------------------------------------------- helpers

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

function esc(value) {
  return String(value ?? "").replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c],
  );
}

class HttpError extends Error {
  constructor(status, body) {
    super(body?.error || `HTTP ${status}`);
    this.status = status;
    this.body = body;
  }
}

async function api(path, { method = "GET", body } = {}) {
  let res;
  try {
    res = await fetch(path, {
      method,
      headers: body === undefined ? {} : { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      credentials: "same-origin",
    });
  } catch (err) {
    setOnline(false);
    throw err;
  }
  setOnline(true);
  if (res.status === 401 && res.headers.get("x-postamt-auth") === "login") {
    location.assign(`/auth/oidc/login?return=${encodeURIComponent(location.pathname + location.hash)}`);
    throw new HttpError(401, { error: "sign-in required" });
  }
  if (res.status === 204) return null;
  const data = await res.json().catch(() => null);
  if (!res.ok) throw new HttpError(res.status, data);
  return data;
}

const dateFmt = new Intl.DateTimeFormat(locale, { weekday: "short", day: "2-digit", month: "2-digit" });
const timeFmt = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" });
const fullFmt = new Intl.DateTimeFormat(locale, {
  weekday: "short",
  day: "2-digit",
  month: "2-digit",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});
const rel = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });

function when(ms) {
  const d = new Date(ms);
  return `${dateFmt.format(d)}, ${timeFmt.format(d)}`;
}

function ago(ms) {
  const s = (Date.now() - ms) / 1000;
  if (s < 60) return t("justNow");
  if (s < 3600) return rel.format(-Math.round(s / 60), "minute");
  if (s < 86400) return rel.format(-Math.round(s / 3600), "hour");
  return rel.format(-Math.round(s / 86400), "day");
}

// "TBA123456789012" → "TBA 1234 5678 9012"; digits in fours.
function groupTracking(n) {
  const m = /^([A-Z%]*)(\d+)([A-Z]*)$/.exec(n);
  if (!m) return n;
  const digits = m[2].replace(/(\d{4})(?=\d)/g, "$1 ");
  return [m[1], digits, m[3]].filter(Boolean).join(" ");
}

function carrierName(id) {
  return state.carriers.find((c) => c.id === id)?.name || t("carrierOther");
}

// Carrier marks from Simple Icons (CC0, simpleicons.org), 24×24.
const LOGOS = {
  dhl: "M4.22 10.303l-.767 1.043h4.18c.21 0 .208.078.105.218-.105.142-.28.39-.386.534-.054.073-.154.207.171.207h1.71l.505-.69c.314-.426.028-1.312-1.095-1.312H4.22zm7.204 0l-1.475 2.002h5.39l1.473-2.002H14.61l-.843 1.146h-.985l.846-1.146h-2.203zm6.105 0l-1.474 2.002h2.334l1.472-2.002H17.53zm-12.845 1.3l-1.54 2.094h3.754c1.24 0 1.932-.844 2.145-1.136h-2.56c-.326 0-.226-.133-.172-.207.107-.143.283-.388.388-.53.104-.14.107-.22-.105-.22h-1.91zM0 12.562v.242h3.398l.176-.242H0zm9.762 0l-.836 1.136h2.203l.836-1.136H9.762zm3.185 0l-.836 1.136h2.203l.836-1.136h-2.203zm2.918 0s-.159.22-.238.326c-.276.374-.033.81.87.81h3.538l.834-1.136h-5.004zm5.408 0l-.177.242H24v-.242h-2.727zM0 13.01v.24h3.068l.178-.24H0zm20.943 0l-.175.24H24v-.24h-3.057zM0 13.457v.24h2.74l.176-.24H0zm20.615 0l-.177.24H24v-.24h-3.385z",
  dpd: "M16.01 10.71a.364.364 0 01-.343-.006l-.558-.331a.43.43 0 01-.182-.312l-.014-.65a.363.363 0 01.165-.3l6.7-3.902L12.377.085A.799.799 0 0012 0a.798.798 0 00-.377.085l-9.4 5.124 10.53 6.13c.098.054.172.181.172.295v8.944c0 .112-.08.241-.178.294l-.567.315c-.171.062-.256.043-.361 0l-.569-.315a.362.362 0 01-.175-.294v-7.973a.223.223 0 00-.095-.156L1.702 7.048v10.579c0 .236.167.528.371.648l9.556 5.636c.102.06.237.09.371.089a.745.745 0 00.371-.09l9.557-5.635a.835.835 0 00.37-.648V7.047Z",
  hermes: "m21.818 4.516-1.05 4.148h2.175L24 4.516M19.41 14.04h2.17l1.04-4.08h-2.178m-2.41 9.523h2.154l1.056-4.147h-2.16m.193-5.377H5.55v.92l3.341 3.161h9.349m2.41-9.525H0v1.116l3.206 3.032H19.6m-8.372 7.58 3.43 3.24h2.205l1.05-4.147h-6.685",
  amazon: "M.045 18.02c.072-.116.187-.124.348-.022 3.636 2.11 7.594 3.166 11.87 3.166 2.852 0 5.668-.533 8.447-1.595l.315-.14c.138-.06.234-.1.293-.13.226-.088.39-.046.525.13.12.174.09.336-.12.48-.256.19-.6.41-1.006.654-1.244.743-2.64 1.316-4.185 1.726a17.617 17.617 0 01-10.951-.577 17.88 17.88 0 01-5.43-3.35c-.1-.074-.151-.15-.151-.22 0-.047.021-.09.051-.13zm6.565-6.218c0-1.005.247-1.863.743-2.577.495-.71 1.17-1.25 2.04-1.615.796-.335 1.756-.575 2.912-.72.39-.046 1.033-.103 1.92-.174v-.37c0-.93-.105-1.558-.3-1.875-.302-.43-.78-.65-1.44-.65h-.182c-.48.046-.896.196-1.246.46-.35.27-.575.63-.675 1.096-.06.3-.206.465-.435.51l-2.52-.315c-.248-.06-.372-.18-.372-.39 0-.046.007-.09.022-.15.247-1.29.855-2.25 1.82-2.88.976-.616 2.1-.975 3.39-1.05h.54c1.65 0 2.957.434 3.888 1.29.135.15.27.3.405.48.12.165.224.314.283.45.075.134.15.33.195.57.06.254.105.42.135.51.03.104.062.3.076.615.01.313.02.493.02.553v5.28c0 .376.06.72.165 1.036.105.313.21.54.315.674l.51.674c.09.136.136.256.136.36 0 .12-.06.226-.18.314-1.2 1.05-1.86 1.62-1.963 1.71-.165.135-.375.15-.63.045a6.062 6.062 0 01-.526-.496l-.31-.347a9.391 9.391 0 01-.317-.42l-.3-.435c-.81.886-1.603 1.44-2.4 1.665-.494.15-1.093.227-1.83.227-1.11 0-2.04-.343-2.76-1.034-.72-.69-1.08-1.665-1.08-2.94l-.05-.076zm3.753-.438c0 .566.14 1.02.425 1.364.285.34.675.512 1.155.512.045 0 .106-.007.195-.02.09-.016.134-.023.166-.023.614-.16 1.08-.553 1.424-1.178.165-.28.285-.58.36-.91.09-.32.12-.59.135-.8.015-.195.015-.54.015-1.005v-.54c-.84 0-1.484.06-1.92.18-1.275.36-1.92 1.17-1.92 2.43l-.035-.02zm9.162 7.027c.03-.06.075-.11.132-.17.362-.243.714-.41 1.05-.5a8.094 8.094 0 011.612-.24c.14-.012.28 0 .41.03.65.06 1.05.168 1.172.33.063.09.099.228.099.39v.15c0 .51-.149 1.11-.424 1.8-.278.69-.664 1.248-1.156 1.68-.073.06-.14.09-.197.09-.03 0-.06 0-.09-.012-.09-.044-.107-.12-.064-.24.54-1.26.806-2.143.806-2.64 0-.15-.03-.27-.087-.344-.145-.166-.55-.257-1.224-.257-.243 0-.533.016-.87.046-.363.045-.7.09-1 .135-.09 0-.148-.014-.18-.044-.03-.03-.036-.047-.02-.077 0-.017.006-.03.02-.063v-.06z",
  post: "M11.057 18.221 7.839 21.47H4.652l3.219-3.249zm-4.299 0L3.541 21.47H.354l3.219-3.249zm8.227 0 3.219 3.249h-3.187l-3.22-3.249zm4.3 0 3.217 3.249h-3.187l-3.218-3.249zM10.465 2.53c3.765-.003 6.88 2.74 6.865 6.676.553-1.502.937-3.789 1.016-5.39L24 5.22c-.452 6.621-5.43 12.42-12.815 12.416C2.832 17.635-.397 10.389.039 4.899l2.453-.779c-.399 3.125.57 5.378 1.238 6.41-.795-4.42 2.549-7.998 6.735-8m.011 2.301a4.519 4.519 0 0 0-4.524 4.514 4.519 4.519 0 0 0 4.524 4.514 4.518 4.518 0 0 0 4.525-4.514 4.518 4.518 0 0 0-4.525-4.514",
  ups: "M11.668 14.544l-.028-5.226c.138-.055.387-.111.608-.111.995 0 1.41.774 1.41 2.682 0 1.853-.47 2.765-1.438 2.765-.22 0-.441-.055-.552-.11zM3.124 7.438c4.203-3.843 9.29-4.866 14.018-4.866 1.3 0 2.544.083 3.76.194h-.028v11.253c0 2.184-.774 3.926-2.295 5.171-1.355 1.134-5.447 2.959-6.581 3.456-1.161-.525-5.253-2.378-6.581-3.456-1.493-1.244-2.295-3.014-2.295-5.171V7.438zm12.664 2.599c.028.912.276 1.576 1.687 2.406.747.442 1.051.747 1.051 1.272 0 .581-.387.94-1.023.94-.553 0-1.189-.304-1.631-.691v1.576c.553.304 1.217.525 1.88.525 1.687 0 2.433-1.189 2.461-2.267.028-.995-.249-1.742-1.659-2.571-.608-.387-1.134-.636-1.106-1.244 0-.581.525-.802.995-.802.581 0 1.161.332 1.521.691V8.378c-.304-.221-.94-.581-1.88-.553-1.135.028-2.296.829-2.296 2.212zm-5.834 9.484h1.714l-.028-3.594c.166.028.415.083.774.083 1.908 0 2.986-1.687 2.986-4.175 0-2.461-1.106-4.009-3.152-4.009-.94 0-1.687.221-2.295.608v11.087zm-5.945-6.166c0 1.797.829 2.71 2.516 2.71 1.051 0 1.908-.249 2.571-.691V7.991H7.41v6.387c-.194.138-.47.221-.802.221-.774 0-.885-.719-.885-1.189V7.991H4.009v5.364zM22.12 2.295v11.723c0 2.516-.94 4.645-2.765 6.111-1.549 1.3-6.332 3.429-7.355 3.871-1.023-.442-5.806-2.571-7.355-3.843-1.797-1.465-2.765-3.594-2.765-6.111V2.295C4.756.747 8.074 0 12 0s7.244.747 10.12 2.295zm-.304.221c-2.71-1.465-6-2.184-9.788-2.184s-7.079.746-9.788 2.184v11.502c0 2.433.912 4.452 2.627 5.862 1.576 1.3 6.581 3.484 7.161 3.76.581-.249 5.585-2.433 7.161-3.733 1.714-1.41 2.627-3.429 2.627-5.862V2.516zm-2.433 20.295c0 .47-.387.829-.829.829a.831.831 0 0 1-.829-.829c0-.47.387-.829.829-.829.441 0 .801.359.829.829zm-.166 0a.679.679 0 0 0-.664-.691c-.359 0-.664.332-.664.691 0 .359.304.664.664.664a.673.673 0 0 0 .664-.664zm-.553.055c.028.055.304.442.304.442h-.221s-.276-.387-.276-.415h-.028v.415h-.194v-.995l.304-.028c.249 0 .332.166.332.304s-.083.25-.221.277zm.027-.276c0-.055 0-.138-.166-.138h-.083v.304h.028c.194 0 .221-.083.221-.166z",
};

/// The carrier's mark, or nothing. DHL's is its wordmark, cut to its height.
function carrierLogo(id) {
  const d = LOGOS[id];
  if (!d) return "";
  const box = id === "dhl" ? "0 9.2 24 5.6" : "0 0 24 24";
  return `<svg class="carrier-logo" viewBox="${box}" aria-hidden="true"><path d="${d}"/></svg>`;
}

function carrierTag(id) {
  const name = esc(carrierName(id));
  // DHL's mark is the name itself: show it alone, keep the text for readers.
  const label = id === "dhl" ? `<span class="visually-hidden">${name}</span>` : `<span>${name}</span>`;
  return `<span class="carrier carrier-${esc(id)}">${carrierLogo(id)}${label}</span>`;
}

function vibrate(pattern) {
  navigator.vibrate?.(pattern);
}

let audio;
function beep() {
  try {
    audio ??= new AudioContext();
    const o = audio.createOscillator();
    const g = audio.createGain();
    o.type = "sine";
    o.frequency.value = 1320;
    g.gain.setValueAtTime(0.0001, audio.currentTime);
    g.gain.exponentialRampToValueAtTime(0.25, audio.currentTime + 0.01);
    g.gain.exponentialRampToValueAtTime(0.0001, audio.currentTime + 0.12);
    o.connect(g).connect(audio.destination);
    o.start();
    o.stop(audio.currentTime + 0.13);
  } catch {
    // No audio: the vibration and the sheet are enough.
  }
}

// ---------------------------------------------------------------- postmark

// A bridge postmark (Brückenstempel) with wavy cancellation lines: the mark of
// the house, in the masthead and when a parcel is stored.
function postmarkSVG({ top = "POSTAMT", middle, bottom, waves = true, className = "" } = {}) {
  const now = new Date();
  middle ??= `${String(now.getDate()).padStart(2, "0")}.${String(now.getMonth() + 1).padStart(2, "0")}.`;
  bottom ??= String(now.getFullYear());
  const w = waves ? 200 : 100;
  let wave = "";
  if (waves) {
    for (let i = 0; i < 5; i++) {
      const y = 28 + i * 11;
      let d = `M104 ${y}`;
      for (let x = 104, up = true; x < 196; x += 8, up = !up) d += ` Q${x + 4} ${up ? y - 3.2 : y + 3.2} ${x + 8} ${y}`;
      wave += `<path d="${d}"/>`;
    }
  }
  return `<svg class="postmark ${className}" viewBox="0 0 ${w} 100" role="img" aria-hidden="true">
    <g fill="none" stroke="currentColor">
      <circle cx="50" cy="50" r="46" stroke-width="3.2"/>
      <circle cx="50" cy="50" r="39.5" stroke-width="1.6"/>
      <path d="M10.5 37h79M10.5 63h79" stroke-width="1.6"/>
    </g>
    <g fill="currentColor" text-anchor="middle" font-family="Barlow Condensed, sans-serif">
      <text x="50" y="31" font-size="11.5" font-weight="600" letter-spacing=".6">${esc(top)}</text>
      <text x="50" y="57.5" font-size="19" font-weight="700">${esc(middle)}</text>
      <text x="50" y="78" font-size="10.5" font-weight="600">${esc(bottom)}</text>
    </g>
    <g fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round">${wave}</g>
  </svg>`;
}

// ---------------------------------------------------------------- state

const state = {
  revision: 0,
  neighbours: [],
  parcels: [],
  carriers: [],
  display: { width: 1072, height: 1448, protected: false },
  ledger: null,
  ledgerQuery: "",
  loaded: false,
};

async function refresh() {
  const o = await api("/api/overview");
  Object.assign(state, {
    revision: o.revision,
    neighbours: o.neighbours,
    parcels: o.parcels,
    carriers: o.carriers,
    display: o.display,
    loaded: true,
  });
  if (route().name === "ledger") await loadLedger();
  render();
}

async function loadLedger() {
  state.ledger = await api(`/api/ledger?q=${encodeURIComponent(state.ledgerQuery)}`);
}

function setOnline(online) {
  const el = $("#connection");
  el.hidden = online;
  el.textContent = online ? "" : t("offline");
}

function listen() {
  const source = new EventSource("/api/events");
  source.addEventListener("revision", (e) => {
    setOnline(true);
    if (Number(e.data) !== state.revision) refresh().catch(() => {});
  });
  source.onerror = () => setOnline(false);
}

// ---------------------------------------------------------------- routing

const ROUTES = {
  "": "stock",
  buch: "ledger",
  scan: "scan",
  nachbarn: "neighbours",
  tuer: "door",
};

function route() {
  const key = location.hash.replace(/^#\/?/, "").split("/")[0];
  return { name: ROUTES[key] ?? "stock" };
}

let current = null;

function render() {
  const { name } = route();
  if (current !== name) {
    stopScanner();
    current = name;
    window.scrollTo(0, 0);
  }
  document.body.dataset.view = name;
  $$(".tabbar a").forEach((a) => a.toggleAttribute("aria-current", a.dataset.tab === name));
  if (a11yTitle[name]) document.title = `${t(a11yTitle[name])} – Postamt`;
  const view = $("#view");
  if (!state.loaded && name !== "scan") {
    view.innerHTML = `<div class="loading" aria-busy="true"></div>`;
    return;
  }
  VIEWS[name](view);
}

const a11yTitle = {
  stock: "stockTitle",
  ledger: "ledgerTitle",
  scan: "tabScan",
  neighbours: "neighboursTitle",
  door: "doorTitle",
};

// ---------------------------------------------------------------- stock

function groupsOfStock() {
  const byId = new Map();
  for (const p of state.parcels) {
    const key = p.neighbourId ?? "none";
    if (!byId.has(key)) {
      const n = state.neighbours.find((x) => x.id === p.neighbourId);
      byId.set(key, { neighbour: n, name: p.neighbourName || t("noRecipient"), parcels: [] });
    }
    byId.get(key).parcels.push(p);
  }
  // Longest-waiting household first: they should be next at the door.
  return [...byId.values()].sort(
    (a, b) => Math.min(...a.parcels.map((p) => p.receivedAt)) - Math.min(...b.parcels.map((p) => p.receivedAt)),
  );
}

const trackIcon = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 7h11v9H3zM14 10h4l3 3v3h-7M7 19.5a1.5 1.5 0 1 0 0-.01M17 19.5a1.5 1.5 0 1 0 0-.01"/></svg>`;

function trackButton(p, { compact = false } = {}) {
  if (!p.trackingUrl) return "";
  return compact
    ? `<a class="icon-btn icon-btn-track" href="${esc(p.trackingUrl)}" target="_blank" rel="noopener noreferrer" aria-label="${esc(t("track"))}" title="${esc(t("track"))}">${trackIcon}</a>`
    : `<a class="btn btn-quiet" href="${esc(p.trackingUrl)}" target="_blank" rel="noopener noreferrer">${trackIcon}${esc(t("track"))}</a>`;
}

function parcelRow(p) {
  return `<li class="parcel" data-id="${p.id}">
    <button class="parcel-open" data-action="open-parcel" data-id="${p.id}">
      <span class="parcel-no">${esc(t("receiptNo", p.id))}</span>
      <span class="parcel-meta">${carrierTag(p.carrier)}<span class="tracking">${esc(groupTracking(p.tracking))}</span></span>
      <span class="parcel-when">${esc(t("received"))} ${esc(when(p.receivedAt))} <span class="muted">(${esc(ago(p.receivedAt))})</span></span>
      ${p.note ? `<span class="parcel-note">${esc(p.note)}</span>` : ""}
    </button>
    <span class="parcel-actions">
      ${trackButton(p, { compact: true })}
      <button class="btn btn-quiet" data-action="hand-out" data-id="${p.id}">${esc(t("handOut"))}</button>
    </span>
  </li>`;
}

function viewStock(view) {
  const groups = groupsOfStock();
  if (!groups.length) {
    view.innerHTML = `<section class="page">
      <h1>${esc(t("stockTitle"))}</h1>
      <div class="empty">
        ${postmarkSVG({ waves: false, className: "empty-mark" })}
        <p class="empty-title">${esc(t("stockEmptyTitle"))}</p>
        <p>${esc(t("stockEmptyText"))}</p>
        <a class="btn btn-primary" href="#/scan">${esc(t("scanParcel"))}</a>
      </div>
    </section>`;
    return;
  }
  view.innerHTML = `<section class="page">
    <header class="page-head">
      <h1>${esc(t("stockTitle"))}</h1>
      <p class="lede">${esc(t("stockSummary", { parcels: state.parcels.length, people: groups.length }))}</p>
    </header>
    ${groups
      .map(
        (g) => `<section class="household">
          <header class="household-head">
            <div>
              <h2>${esc(g.name)}</h2>
              ${g.neighbour?.unit ? `<p class="muted">${esc(g.neighbour.unit)}</p>` : ""}
            </div>
            ${
              g.parcels.length > 1
                ? `<button class="btn btn-quiet" data-action="hand-out-all" data-ids="${g.parcels.map((p) => p.id).join(",")}">${esc(t("handOutAll", g.parcels.length))}</button>`
                : ""
            }
          </header>
          <ul class="parcels">${g.parcels.map(parcelRow).join("")}</ul>
        </section>`,
      )
      .join("")}
  </section>`;
}

async function handOut(ids) {
  try {
    for (const id of ids) await api(`/api/parcels/${id}/hand-out`, { method: "POST" });
  } catch (err) {
    toast(t("errorGeneric"));
    throw err;
  }
  vibrate(30);
  toast(ids.length === 1 ? t("handedOut", ids[0]) : t("handedOutMany", ids.length), {
    action: t("undo"),
    onAction: async () => {
      for (const id of ids) await api(`/api/parcels/${id}/take-back`, { method: "POST" }).catch(() => {});
      toast(t("takenBack"));
      refresh();
    },
  });
  await refresh();
}

// ---------------------------------------------------------------- scanning

let scanner = null;

const CAMERA_KEY = "postamt.camera";

/// With more than one camera, the lens button steps through them.
async function showLenses(view, mine) {
  // A front camera remembered from before: back to the default.
  if (mine.isFront && localStorage.getItem(CAMERA_KEY)) {
    localStorage.removeItem(CAMERA_KEY);
    return restartScanner();
  }
  const cameras = await Scanner.cameras();
  if (scanner !== mine || cameras.length < 2) return;
  const at = Math.max(0, cameras.findIndex((c) => c.deviceId === mine.currentDevice));
  const button = $("[data-action=lens]", view);
  button.hidden = false;
  $(".lens-number", button).textContent = String(at + 1);
  button.title = cameras[at].label || t("switchCamera");
  button.dataset.next = cameras[(at + 1) % cameras.length].deviceId;
}

function restartScanner() {
  stopScanner();
  if (route().name === "scan" && document.visibilityState === "visible") render();
}

function stopScanner() {
  scanner?.stop();
  scanner = null;
  document.body.classList.remove("scanning");
}

/// The carriers under the viewfinder; filled again once the overview loaded.
function fillScanCarriers(view) {
  const list = $(".scanner-carriers", view);
  if (!list || list.childElementCount || !state.carriers?.length) return;
  list.innerHTML = state.carriers
    .filter((c) => c.id !== "other")
    .map((c) => `<li>${carrierTag(c.id)}</li>`)
    .join("");
}

function viewScan(view) {
  if (scanner) return fillScanCarriers(view);
  document.body.classList.add("scanning");
  view.innerHTML = `<section class="scanner">
    <video class="scanner-video" muted playsinline></video>
    <div class="scanner-frame" aria-hidden="true"><span></span></div>
    <header class="scanner-top">
      <a class="icon-btn" href="#/" aria-label="${esc(t("close"))}"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6 6 18"/></svg></a>
      <span class="scanner-tools">
        <button class="icon-btn icon-btn-lens" data-action="lens" hidden aria-label="${esc(t("switchCamera"))}"><svg viewBox="0 0 24 24"><path d="M4 8h3l2-3h6l2 3h3v11H4z"/><circle cx="12" cy="13" r="3.5"/></svg><span class="lens-number"></span></button>
        <button class="icon-btn" data-action="torch" hidden aria-pressed="false" aria-label="${esc(t("torch"))}"><svg viewBox="0 0 24 24"><path d="M8 3h8l-1 6H9zM9 9h6v12H9zM12 13v3"/></svg></button>
      </span>
    </header>
    <footer class="scanner-bottom">
      <p class="scanner-hint" id="scan-hint">${esc(cameraSupported() ? t("scanStarting") : t("scanUnsupported"))}</p>
      <ul class="scanner-carriers" aria-label="${esc(t("carriersRecognised"))}"></ul>
      <button class="btn btn-light" data-action="manual">${esc(t("typeNumber"))}</button>
    </footer>
  </section>`;
  fillScanCarriers(view);
  if (!cameraSupported()) return;
  const video = $(".scanner-video", view);
  const readerFailed = () => {
    if (scanner === mine) $("#scan-hint").textContent = t("scanReaderFailed");
  };
  // The camera stream died (another app took the camera, the system
  // stopped it): start over with a fresh one.
  const lost = () => {
    if (scanner === mine) restartScanner();
  };
  const deviceId = localStorage.getItem(CAMERA_KEY) || undefined;
  scanner = new Scanner(video, onCodes, { onReaderError: readerFailed, onLost: lost, deviceId });
  const mine = scanner;
  mine
    .start()
    .then(() => {
      if (scanner !== mine) return mine.stop();
      // Started again behind an open sheet: wait until it closes.
      if ($("#sheet").open) mine.pause();
      $("#scan-hint").textContent = t("scanHint");
      if (mine.torchAvailable) $("[data-action=torch]", view).hidden = false;
      return showLenses(view, mine);
    })
    .catch((err) => {
      if (scanner !== mine) return;
      // The remembered lens is gone (another phone, a new browser profile).
      if (deviceId && (err?.name === "OverconstrainedError" || err?.name === "NotFoundError")) {
        localStorage.removeItem(CAMERA_KEY);
        return restartScanner();
      }
      if (err?.name === "NotAllowedError" || err?.name === "NotFoundError" || err?.name === "NotReadableError") {
        $("#scan-hint").textContent = t("scanNoCamera");
      } else {
        readerFailed();
      }
    });
}

async function onCodes(codes) {
  beep();
  vibrate(40);
  // The label is still in front of the camera: photograph it and send it
  // off right away, while the codes are classified, not after.
  const reading = scanner ? readPhoto(scanner.snapshot().catch(() => null)) : null;
  // Not awaited when the parcel is known or nothing was recognised.
  reading?.catch(() => {});
  try {
    const res = await api("/api/classify", { method: "POST", body: { codes } });
    if (!res.candidates.length) return scanner?.resume();
    openReceive(res);
    if (!res.existing && reading) recogniseRecipient($("#receive-form"), reading);
  } catch {
    toast(t("errorGeneric"));
    scanner?.resume();
  }
}

// Read the recipient from the label's photo on the server and preselect
// them, unless someone already picked one.
/// Sends a photo to be read; resolves to `{name, neighbourId}`, or null when
/// there is no photo. Rejects when the server cannot read it.
async function readPhoto(photoPromise, { nameOnly = false } = {}) {
  const photo = await photoPromise;
  if (!photo) return null;
  const res = await fetch(nameOnly ? "/api/recognise?name=1" : "/api/recognise", {
    method: "POST",
    headers: { "content-type": photo.type || "image/jpeg" },
    body: photo,
    credentials: "same-origin",
  });
  if (!res.ok) throw new Error(`recognise: ${res.status}`);
  return res.json();
}

/// Shows the recipient read from a photo (`readPhoto`): the label photo
/// taken while scanning, or (`nameOnly`) a photo the user took of the name
/// itself, which also replaces a name already chosen.
async function recogniseRecipient(form, reading, { nameOnly = false } = {}) {
  const hint = form && $(".recipient-hint", form);
  if (!hint) return;
  const run = (form.dataset.reading = String(Number(form.dataset.reading ?? 0) + 1));
  const current = () => form.isConnected && form.dataset.reading === run;
  let picked = false;
  const onPick = (e) => {
    if (e.target.name === "recipient" || e.target.closest?.("[data-action=pick-recipient]")) picked = true;
  };
  form.addEventListener("input", onPick);
  form.addEventListener("click", onPick);
  hint.hidden = false;
  hint.classList.remove("found");
  // A label with a scan line running over its address: the server is reading.
  hint.classList.add("reading");
  hint.innerHTML = `<svg class="ocr-anim" viewBox="0 0 32 24" aria-hidden="true">
      <rect class="ocr-label" x="1.5" y="1.5" width="29" height="21" rx="2.5"/>
      <path class="ocr-lines" d="M6 8h14M6 12h18M6 16h11"/>
      <rect class="ocr-sweep" x="3" y="4" width="26" height="2.2" rx="1.1"/>
    </svg><span>${esc(t("readingLabel"))}</span>`;
  const done = () => {
    hint.classList.remove("reading");
    form.removeEventListener("input", onPick);
    form.removeEventListener("click", onPick);
  };
  try {
    const data = await reading;
    if (!current()) return;
    done();
    // No photo at all (the camera would not take one): nothing to say.
    if (data === null && !nameOnly) {
      hint.hidden = true;
      return;
    }
    if (!data?.name) {
      hint.textContent = t(nameOnly ? "nameUnreadable" : "labelUnreadable");
      return;
    }
    hint.textContent = t(data.neighbourId ? "fromLabelKnown" : "fromLabel");
    hint.classList.add("found");
    if (nameOnly || !picked || !form.recipient.value.trim()) setRecipient(form, data.name);
  } catch {
    if (!current()) return;
    done();
    hint.hidden = !nameOnly;
    if (nameOnly) hint.textContent = t("nameUnreadable");
  }
}

/// The recipient: a name, typed, picked from recent ones or read off the
/// label. The server finds the neighbour for it or creates one.
function recipientField(name = "") {
  const recent = [...state.neighbours]
    .sort((a, b) => (b.lastParcelAt ?? 0) - (a.lastParcelAt ?? 0) || a.name.localeCompare(b.name, locale))
    .slice(0, 6);
  return `<div class="field recipient-field">
    <label class="field-label" for="recipient">${esc(t("recipient"))}</label>
    <div class="recipient-row">
      <input class="input" id="recipient" name="recipient" value="${esc(name)}" list="recipient-names" placeholder="${esc(t("recipientPlaceholder"))}" autocomplete="off" autocapitalize="words" spellcheck="false">
      <label class="icon-btn recipient-photo" title="${esc(t("photoName"))}">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 8h3l2-3h6l2 3h3v11H4z"/><path d="M9 12.5h6M9 15h4"/></svg>
        <span class="visually-hidden">${esc(t("photoName"))}</span>
        <input type="file" accept="image/*" capture="environment" data-action="photo-name" hidden>
      </label>
    </div>
    <p class="recipient-hint" role="status" hidden></p>
    <datalist id="recipient-names">${state.neighbours.map((n) => `<option value="${esc(n.name)}">`).join("")}</datalist>
    ${
      recent.length
        ? `<div class="chips">${recent
            .map((n) => `<button type="button" class="chip-button" data-action="pick-recipient" data-name="${esc(n.name)}">${esc(n.name)}</button>`)
            .join("")}</div>`
        : ""
    }
  </div>`;
}

function setRecipient(form, name) {
  form.recipient.value = name;
  for (const b of form.querySelectorAll("[data-action=pick-recipient]")) {
    b.setAttribute("aria-pressed", String(b.dataset.name === name));
  }
}

/// A photo from the camera app as a JPEG of at most `maxSide` pixels: the
/// name only needs to be legible, and a phone photo is 10 MB and more.
async function shrinkPhoto(file, maxSide = 3000) {
  const image = await createImageBitmap(file);
  const scale = Math.min(1, maxSide / Math.max(image.width, image.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(image.width * scale);
  canvas.height = Math.round(image.height * scale);
  canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
  image.close();
  return new Promise((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.9));
}

function wireRecipient(form) {
  form.addEventListener("change", (e) => {
    if (e.target.dataset?.action !== "photo-name") return;
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    const reading = readPhoto(
      shrinkPhoto(file).catch(() => file),
      { nameOnly: true },
    );
    recogniseRecipient(form, reading, { nameOnly: true });
  });
  form.addEventListener("click", (e) => {
    const chip = e.target.closest("[data-action=pick-recipient]");
    if (!chip) return;
    const same = form.recipient.value === chip.dataset.name;
    setRecipient(form, same ? "" : chip.dataset.name);
  });
  form.addEventListener("input", (e) => {
    if (e.target.name === "recipient") setRecipient(form, e.target.value);
  });
  setRecipient(form, form.recipient.value);
}

function carrierChoices(selected) {
  return state.carriers
    .map(
      (c) => `<label class="chip chip-carrier carrier-${c.id}"><input type="radio" name="carrier" value="${c.id}" ${c.id === selected ? "checked" : ""}><span>${carrierLogo(c.id)}${c.id === "dhl" ? `<span class="visually-hidden">${esc(c.name)}</span>` : esc(c.name || t("carrierOther"))}</span></label>`,
    )
    .join("");
}

function openReceive(result) {
  const best = result?.candidates?.[0] ?? { tracking: "", carrier: "dhl", raw: "" };
  const others = (result?.candidates ?? []).slice(1).filter((c) => c.score >= 10);
  const existing = result?.existing;
  const manual = !result;

  openSheet(
    `<form class="sheet-body" id="receive-form" novalidate>
      <header class="sheet-head">
        <h2>${esc(t("receiveTitle"))}</h2>
        <button type="button" class="icon-btn" data-close aria-label="${esc(t("close"))}"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
      </header>
      ${
        existing
          ? `<p class="notice">${esc(t("duplicate", { nr: existing.id, name: existing.neighbourName }))}</p>`
          : ""
      }
      <label class="field">
        <span class="field-label">${esc(t("trackingNumber"))}</span>
        <input class="input input-tracking" name="tracking" value="${esc(best.tracking)}" autocomplete="off" autocapitalize="characters" spellcheck="false" ${manual ? "autofocus" : ""} required>
      </label>
      ${
        others.length
          ? `<div class="field"><span class="field-label">${esc(t("otherCodes"))}</span><div class="alt-codes">${others
              .map(
                (c) => `<button type="button" class="alt-code" data-action="use-code" data-tracking="${esc(c.tracking)}" data-carrier="${esc(c.carrier)}">${carrierTag(c.carrier)}<span class="tracking">${esc(groupTracking(c.tracking))}</span></button>`,
              )
              .join("")}</div></div>`
          : ""
      }
      <fieldset class="field">
        <legend class="field-label">${esc(t("carrier"))}</legend>
        <div class="chips">${carrierChoices(best.carrier)}</div>
      </fieldset>
      ${recipientField(existing?.neighbourName ?? "")}
      <label class="field">
        <span class="field-label">${esc(t("note"))}</span>
        <input class="input" name="note" placeholder="${esc(t("notePlaceholder"))}" autocomplete="off">
      </label>
      <p class="form-error" role="alert" hidden></p>
      <div class="sheet-actions">
        <button type="button" class="btn btn-quiet" data-close>${esc(existing ? t("done") : t("cancel"))}</button>
        ${existing ? "" : `<button class="btn btn-primary" type="submit">${esc(t("store"))}</button>`}
      </div>
    </form>`,
    { onClose: () => scanner?.resume() },
  );

  const form = $("#receive-form");
  wireRecipient(form);
  form.addEventListener("click", (e) => {
    const alt = e.target.closest("[data-action=use-code]");
    if (!alt) return;
    form.tracking.value = alt.dataset.tracking;
    const radio = form.querySelector(`input[name=carrier][value="${alt.dataset.carrier}"]`);
    if (radio) radio.checked = true;
  });
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const error = $(".form-error", form);
    const tracking = form.tracking.value.trim();
    if (!tracking) {
      error.hidden = false;
      error.textContent = t("trackingRequired");
      return form.tracking.focus();
    }
    const submit = $("button[type=submit]", form);
    submit.disabled = true;
    try {
      const parcel = await api("/api/parcels", {
        method: "POST",
        body: {
          tracking,
          carrier: form.carrier.value || "other",
          rawCode: best.raw || null,
          recipient: form.recipient.value.trim() || null,
          note: form.note.value,
        },
      });
      vibrate([20, 60, 20]);
      showStored(parcel);
      refresh();
    } catch (err) {
      submit.disabled = false;
      error.hidden = false;
      error.textContent =
        err.body?.error === "duplicate"
          ? t("duplicate", { nr: err.body.parcel.id, name: err.body.parcel.neighbourName })
          : t("errorGeneric");
    }
  });
}

function showStored(parcel) {
  const body = $("#sheet .sheet-body");
  const fromScanner = Boolean(scanner);
  body.outerHTML = `<div class="sheet-body stored">
    <div class="stamp-wrap">${postmarkSVG({ top: t("appName").toUpperCase(), middle: `Nr. ${parcel.id}`, waves: false, className: "stamp" })}</div>
    <h2>${esc(t("storedTitle", parcel.id))}</h2>
    <p class="stored-for">${carrierTag(parcel.carrier)} <span class="tracking">${esc(groupTracking(parcel.tracking))}</span>${parcel.neighbourName ? ` · ${esc(parcel.neighbourName)}` : ""}</p>
    <p class="muted">${esc(t("storedText"))}</p>
    <div class="sheet-actions">
      ${fromScanner ? `<button class="btn btn-quiet" data-action="finish">${esc(t("done"))}</button><button class="btn btn-primary" data-close autofocus>${esc(t("nextParcel"))}</button>` : `<button class="btn btn-primary" data-close autofocus>${esc(t("done"))}</button>`}
    </div>
  </div>`;
}

// ---------------------------------------------------------------- parcel detail

function openParcel(id, from = state.parcels) {
  const p = from.find((x) => x.id === id);
  if (!p) return;
  const inStock = !p.handedOutAt;
  openSheet(`<form class="sheet-body" id="parcel-form" novalidate>
    <header class="sheet-head">
      <h2>${esc(t("parcelTitle", p.id))}</h2>
      <button type="button" class="icon-btn" data-close aria-label="${esc(t("close"))}"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
    </header>
    <p class="muted">${esc(t("received"))} ${esc(fullFmt.format(new Date(p.receivedAt)))}${
      p.handedOutAt ? `<br>${esc(t("handedOutAt"))} ${esc(fullFmt.format(new Date(p.handedOutAt)))}${p.handedOutTo ? ` (${esc(p.handedOutTo)})` : ""}` : ""
    }</p>
    <label class="field">
      <span class="field-label">${esc(t("trackingNumber"))}</span>
      <input class="input input-tracking" name="tracking" value="${esc(p.tracking)}" autocomplete="off" spellcheck="false" required>
    </label>
    ${p.trackingUrl ? `<p class="track-line">${trackButton(p)}</p>` : ""}
    <fieldset class="field">
      <legend class="field-label">${esc(t("carrier"))}</legend>
      <div class="chips">${carrierChoices(p.carrier)}</div>
    </fieldset>
    ${recipientField(p.neighbourName ?? "")}
    <label class="field">
      <span class="field-label">${esc(t("note"))}</span>
      <input class="input" name="note" value="${esc(p.note ?? "")}" placeholder="${esc(t("notePlaceholder"))}" autocomplete="off">
    </label>
    ${
      inStock
        ? `<label class="field"><span class="field-label">${esc(t("handedOutTo"))}</span><input class="input" name="to" placeholder="${esc(t("handedOutToPlaceholder"))}" autocomplete="off"></label>`
        : ""
    }
    <p class="form-error" role="alert" hidden></p>
    <div class="sheet-actions sheet-actions-split">
      <button type="button" class="btn btn-danger-quiet" data-action="delete-parcel" data-id="${p.id}">${esc(t("deleteParcel"))}</button>
      <span class="spacer"></span>
      <button class="btn btn-quiet" type="submit">${esc(t("save"))}</button>
      ${
        inStock
          ? `<button type="button" class="btn btn-primary" data-action="hand-out-detail" data-id="${p.id}">${esc(t("handOut"))}</button>`
          : `<button type="button" class="btn btn-primary" data-action="take-back" data-id="${p.id}">${esc(t("takeBack"))}</button>`
      }
    </div>
  </form>`);

  const form = $("#parcel-form");
  wireRecipient(form);
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    try {
      const name = form.recipient.value.trim();
      await api(`/api/parcels/${p.id}`, {
        method: "PUT",
        body: {
          tracking: form.tracking.value,
          carrier: form.carrier.value || "other",
          // Unchanged name: keep the neighbour, even if renamed meanwhile.
          ...(name && name === p.neighbourName ? { neighbourId: p.neighbourId } : { recipient: name || null }),
          note: form.note.value,
        },
      });
      closeSheet();
      toast(t("saved"));
      await refresh();
      if (route().name === "ledger") render();
    } catch (err) {
      const error = $(".form-error", form);
      error.hidden = false;
      error.textContent =
        err.body?.error === "duplicate"
          ? t("duplicate", { nr: err.body.parcel.id, name: err.body.parcel.neighbourName })
          : t("errorGeneric");
    }
  });
}

// ---------------------------------------------------------------- neighbours

function viewNeighbours(view) {
  const list = state.neighbours;
  view.innerHTML = `<section class="page">
    <header class="page-head page-head-row">
      <h1>${esc(t("neighboursTitle"))}</h1>
      <button class="btn btn-primary" data-action="new-neighbour">${esc(t("addNeighbour"))}</button>
    </header>
    ${
      list.length
        ? `<ul class="neighbours">${list
            .map(
              (n) => `<li><button class="neighbour" data-action="edit-neighbour" data-id="${n.id}">
                <span class="neighbour-name">${esc(n.name)}</span>
                <span class="neighbour-meta">${[n.unit, n.doorLabel && n.doorLabel !== n.name ? `„${n.doorLabel}“` : ""]
                  .filter(Boolean)
                  .map(esc)
                  .join(" · ")}</span>
                <span class="neighbour-count ${n.inStock ? "has-stock" : ""}">${esc(n.inStock ? t("waiting", n.inStock) : t("nothingWaiting"))}</span>
              </button></li>`,
            )
            .join("")}</ul>`
        : `<div class="empty"><p>${esc(t("neighboursEmpty"))}</p></div>`
    }
  </section>`;
}

function openNeighbour(id) {
  const n = state.neighbours.find((x) => x.id === id);
  openSheet(`<form class="sheet-body" id="neighbour-form" novalidate>
    <header class="sheet-head">
      <h2>${esc(n ? t("editNeighbour") : t("addNeighbour"))}</h2>
      <button type="button" class="icon-btn" data-close aria-label="${esc(t("close"))}"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6 6 18"/></svg></button>
    </header>
    <label class="field">
      <span class="field-label">${esc(t("name"))}</span>
      <input class="input" name="name" value="${esc(n?.name ?? "")}" placeholder="${esc(t("namePlaceholder"))}" required autocomplete="off" ${n ? "" : "autofocus"}>
    </label>
    <label class="field">
      <span class="field-label">${esc(t("doorLabel"))}</span>
      <input class="input" name="doorLabel" value="${esc(n?.doorLabel ?? "")}" maxlength="40" autocomplete="off">
      <span class="field-hint">${esc(t("doorLabelHint"))}</span>
    </label>
    <label class="field">
      <span class="field-label">${esc(t("unit"))}</span>
      <input class="input" name="unit" value="${esc(n?.unit ?? "")}" placeholder="${esc(t("unitPlaceholder"))}" autocomplete="off">
    </label>
    <label class="field">
      <span class="field-label">${esc(t("note"))}</span>
      <input class="input" name="note" value="${esc(n?.note ?? "")}" autocomplete="off">
    </label>
    <p class="form-error" role="alert" hidden></p>
    <div class="sheet-actions sheet-actions-split">
      ${n ? `<button type="button" class="btn btn-danger-quiet" data-action="archive-neighbour" data-id="${n.id}">${esc(t("archive"))}</button>` : ""}
      <span class="spacer"></span>
      <button class="btn btn-primary" type="submit">${esc(t("save"))}</button>
    </div>
  </form>`);

  const form = $("#neighbour-form");
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const nameInput = form.elements.namedItem("name");
    const body = {
      name: nameInput.value,
      doorLabel: form.doorLabel.value,
      unit: form.unit.value,
      note: form.note.value,
    };
    if (!body.name.trim()) return nameInput.focus();
    try {
      await api(n ? `/api/neighbours/${n.id}` : "/api/neighbours", { method: n ? "PUT" : "POST", body });
      closeSheet();
      toast(t("saved"));
      refresh();
    } catch (err) {
      const error = $(".form-error", form);
      error.hidden = false;
      error.textContent = err.body?.error ?? t("errorGeneric");
    }
  });
}

// ---------------------------------------------------------------- ledger

function viewLedger(view) {
  if (!state.ledger) {
    view.innerHTML = `<div class="loading" aria-busy="true"></div>`;
    loadLedger().then(render, () => toast(t("errorGeneric")));
    return;
  }
  const rows = state.ledger;
  const existing = $("#ledger-search", view);
  if (!existing) {
    view.innerHTML = `<section class="page">
      <header class="page-head"><h1>${esc(t("ledgerTitle"))}</h1></header>
      <input class="input search" id="ledger-search" type="search" placeholder="${esc(t("ledgerSearch"))}" value="${esc(state.ledgerQuery)}" autocomplete="off">
      <div id="ledger-rows"></div>
    </section>`;
    let timer;
    $("#ledger-search", view).addEventListener("input", (e) => {
      clearTimeout(timer);
      timer = setTimeout(async () => {
        state.ledgerQuery = e.target.value;
        await loadLedger();
        render();
      }, 200);
    });
  }
  $("#ledger-rows", view).innerHTML = rows.length
    ? `<ol class="ledger">${rows
        .map(
          (p) => `<li><button class="ledger-row" data-action="open-ledger" data-id="${p.id}">
            <span class="ledger-no">${esc(p.id)}</span>
            <span class="ledger-main">
              <span class="ledger-name">${esc(p.neighbourName || t("noRecipient"))}</span>
              <span class="ledger-meta">${carrierTag(p.carrier)}<span class="tracking">${esc(groupTracking(p.tracking))}</span></span>
            </span>
            <span class="ledger-dates">
              <span><abbr title="${esc(t("received"))}">${esc(t("ledgerReceived"))}</abbr> ${esc(dateFmt.format(new Date(p.receivedAt)))}</span>
              <span><abbr title="${esc(t("handedOutAt"))}">${esc(t("ledgerHandedOut"))}</abbr> ${esc(when(p.handedOutAt))}</span>
            </span>
          </button></li>`,
        )
        .join("")}</ol>`
    : `<div class="empty"><p>${esc(state.ledgerQuery ? t("ledgerNoMatch") : t("ledgerEmpty"))}</p></div>`;
}

// ---------------------------------------------------------------- door

function doorPanel({ name, width, height, depth, refresh }) {
  const origin = location.origin;
  const token = state.display.protected ? "?token=…" : "";
  const base = name ? `${origin}/display/${name}` : `${origin}/display`;
  const links = [
    [t("doorPng"), `${base}.png${token}`],
    [t("doorJson"), `${base}.json${token}`],
    [t("doorPage"), `${base}${token}`],
  ];
  const preview = new URLSearchParams({ r: state.revision });
  if (name) preview.set("panel", name);
  return `<section class="door-panel">
    ${name ? `<h2>${esc(name)} <span class="muted">${width} × ${height}${depth ? `, ${depth} bit` : ""}</span></h2>` : ""}
    <figure class="reader ${width > height ? "reader-wide" : ""}" style="--ratio: ${width} / ${height}">
      <img src="/api/display.png?${preview}" width="${width}" height="${height}" alt="${esc(t("doorTitle"))}">
    </figure>
    ${
      refresh
        ? `<p class="door-refresh"><button class="btn btn-primary" data-action="refresh-display" data-panel="${esc(name)}">${esc(t("doorRefresh"))}</button></p>`
        : ""
    }
    <dl class="door-links">${links
      .map(
        ([label, url]) => `<div><dt>${esc(label)}</dt><dd><code>${esc(url)}</code><button class="btn btn-quiet btn-small" data-action="copy" data-text="${esc(url)}">${esc(t("copy"))}</button></dd></div>`,
      )
      .join("")}</dl>
  </section>`;
}

function viewDoor(view) {
  const { width, height, panels = [] } = state.display;
  view.innerHTML = `<section class="page">
    <header class="page-head">
      <h1>${esc(t("doorTitle"))}</h1>
      <p class="lede">${esc(t("doorText"))}</p>
    </header>
    ${doorPanel({ name: null, width, height })}
    ${panels.map(doorPanel).join("")}
    ${state.display.protected ? `<p class="muted">${esc(t("doorTokenNote"))}</p>` : ""}
    ${
      state.me?.user
        ? `<p class="account muted">${esc(t("signedInAs", state.me.user))} <a class="link" href="${esc(state.me.logout)}">${esc(t("signOut"))}</a></p>`
        : ""
    }
  </section>`;
}

const VIEWS = {
  stock: viewStock,
  ledger: viewLedger,
  scan: viewScan,
  neighbours: viewNeighbours,
  door: viewDoor,
};

// ---------------------------------------------------------------- sheet & toast

let sheetOnClose = null;

function openSheet(html, { onClose } = {}) {
  const sheet = $("#sheet");
  sheet.innerHTML = html;
  sheetOnClose = onClose ?? null;
  if (!sheet.open) sheet.showModal();
  $("[autofocus]", sheet)?.focus();
}

function closeSheet() {
  const sheet = $("#sheet");
  if (sheet.open) sheet.close();
}

$("#sheet").addEventListener("close", () => {
  const cb = sheetOnClose;
  sheetOnClose = null;
  $("#sheet").innerHTML = "";
  cb?.();
});

// Tap on the backdrop closes.
$("#sheet").addEventListener("click", (e) => {
  if (e.target === e.currentTarget) closeSheet();
});

// A question before something that cannot be undone, above the sheet.
// Resolves to true only for the confirm button; Escape, the backdrop and
// Cancel resolve to false.
function ask({ title, text, confirm }) {
  const dialog = $("#ask");
  dialog.innerHTML = `
    <form method="dialog" class="ask-body">
      <h2 id="ask-title">${esc(title)}</h2>
      ${text ? `<p>${esc(text)}</p>` : ""}
      <div class="ask-actions">
        <button class="btn btn-quiet" value="cancel" autofocus>${esc(t("cancel"))}</button>
        <button class="btn btn-danger" value="ok">${esc(confirm)}</button>
      </div>
    </form>`;
  dialog.returnValue = "";
  dialog.showModal();
  $("[autofocus]", dialog)?.focus();
  return new Promise((resolve) => {
    dialog.addEventListener(
      "close",
      () => {
        const ok = dialog.returnValue === "ok";
        dialog.innerHTML = "";
        resolve(ok);
      },
      { once: true },
    );
  });
}

$("#ask").addEventListener("click", (e) => {
  if (e.target === e.currentTarget) e.currentTarget.close();
});

let toastTimer;
function toast(message, { action, onAction } = {}) {
  const el = $("#toast");
  el.innerHTML = `<span>${esc(message)}</span>${action ? `<button class="toast-action">${esc(action)}</button>` : ""}`;
  el.hidden = false;
  el.classList.remove("show");
  void el.offsetWidth;
  el.classList.add("show");
  if (action) {
    $(".toast-action", el).addEventListener(
      "click",
      () => {
        el.hidden = true;
        onAction?.();
      },
      { once: true },
    );
  }
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.hidden = true), action ? 7000 : 2600);
}

// ---------------------------------------------------------------- actions

document.addEventListener("click", async (e) => {
  const close = e.target.closest("[data-close]");
  if (close) {
    e.preventDefault();
    return closeSheet();
  }
  const el = e.target.closest("[data-action]");
  if (!el) return;
  const id = Number(el.dataset.id);
  switch (el.dataset.action) {
    case "hand-out":
      el.disabled = true;
      return handOut([id]).catch(() => (el.disabled = false));
    case "hand-out-all":
      el.disabled = true;
      return handOut(el.dataset.ids.split(",").map(Number)).catch(() => (el.disabled = false));
    case "hand-out-detail": {
      const to = $("#parcel-form")?.to?.value?.trim();
      closeSheet();
      try {
        await api(`/api/parcels/${id}/hand-out`, { method: "POST", body: { to: to || null } });
        toast(t("handedOut", id), {
          action: t("undo"),
          onAction: async () => {
            await api(`/api/parcels/${id}/take-back`, { method: "POST" }).catch(() => {});
            refresh();
          },
        });
        refresh();
      } catch {
        toast(t("errorGeneric"));
      }
      return;
    }
    case "take-back":
      closeSheet();
      try {
        await api(`/api/parcels/${id}/take-back`, { method: "POST" });
        toast(t("takenBack"));
        state.ledger = null;
        refresh();
      } catch (err) {
        toast(err.body?.error === "duplicate" ? t("duplicate", { nr: err.body.parcel.id }) : t("errorGeneric"));
      }
      return;
    case "delete-parcel":
      if (!(await ask({ title: t("deleteParcelTitle"), text: t("deleteParcelText"), confirm: t("delete") }))) return;
      closeSheet();
      await api(`/api/parcels/${id}`, { method: "DELETE" }).catch(() => toast(t("errorGeneric")));
      toast(t("deleted"));
      state.ledger = null;
      return refresh();
    case "open-parcel":
      return openParcel(id);
    case "open-ledger":
      return openParcel(id, state.ledger ?? []);
    case "new-neighbour":
      return openNeighbour(null);
    case "edit-neighbour":
      return openNeighbour(id);
    case "archive-neighbour":
      if (!(await ask({ title: t("archiveTitle"), text: t("archiveText"), confirm: t("archive") }))) return;
      try {
        await api(`/api/neighbours/${id}`, { method: "DELETE" });
        closeSheet();
        toast(t("removed"));
        refresh();
      } catch (err) {
        const error = $("#neighbour-form .form-error");
        if (error) {
          error.hidden = false;
          error.textContent = err.body?.error ?? t("errorGeneric");
        }
      }
      return;
    case "manual":
      scanner?.pause();
      return openReceive(null);
    case "use-code":
      return;
    case "finish":
      closeSheet();
      location.hash = "#/";
      return;
    case "lens":
      localStorage.setItem(CAMERA_KEY, el.dataset.next);
      restartScanner();
      return;
    case "torch": {
      const on = el.getAttribute("aria-pressed") !== "true";
      if (await scanner?.setTorch(on)) el.setAttribute("aria-pressed", String(on));
      return;
    }
    case "refresh-display":
      el.disabled = true;
      try {
        await api(`/api/display/${encodeURIComponent(el.dataset.panel)}/refresh`, { method: "POST" });
        toast(t("doorRefreshed"));
        // An e-paper upload takes a while: no second one right behind it.
        setTimeout(() => (el.disabled = false), 15000);
      } catch {
        toast(t("doorRefreshFailed"));
        el.disabled = false;
      }
      return;
    case "copy":
      await navigator.clipboard?.writeText(el.dataset.text).catch(() => {});
      toast(t("copied"));
      return;
  }
});

// ---------------------------------------------------------------- start

$$("[data-t]").forEach((el) => (el.textContent = t(el.dataset.t)));
$("#brand-mark").innerHTML = postmarkSVG();
window.addEventListener("hashchange", () => {
  closeSheet();
  if (route().name === "ledger") state.ledger = null;
  render();
});
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") {
    // Android stops the camera in the background anyway; release it and
    // start a fresh stream on return instead of keeping a dead one.
    if (scanner) stopScanner();
    return;
  }
  if (route().name === "scan" && !scanner) render();
  refresh().catch(() => {});
});

render();
// Who is signed in; 404 when the server runs without sign-in.
fetch("/auth/me", { credentials: "same-origin" })
  .then((r) => (r.ok ? r.json() : null))
  .then((me) => {
    state.me = me;
    if (route().name === "door") render();
  })
  .catch(() => {});
refresh().catch(() => {
  setOnline(false);
  render();
});
listen();
// Warm the barcode reader up so the first scan is quick.
if (cameraSupported()) setTimeout(() => detector().catch(() => {}), 1500);

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/sw.js").catch(() => {});
}
