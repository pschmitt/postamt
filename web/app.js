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

function carrierTag(id) {
  return `<span class="carrier carrier-${esc(id)}">${esc(carrierName(id))}</span>`;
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

function stopScanner() {
  scanner?.stop();
  scanner = null;
  document.body.classList.remove("scanning");
}

function viewScan(view) {
  if (scanner) return;
  document.body.classList.add("scanning");
  view.innerHTML = `<section class="scanner">
    <video class="scanner-video" muted playsinline></video>
    <div class="scanner-frame" aria-hidden="true"><span></span></div>
    <header class="scanner-top">
      <a class="icon-btn" href="#/" aria-label="${esc(t("close"))}"><svg viewBox="0 0 24 24"><path d="M6 6l12 12M18 6 6 18"/></svg></a>
      <button class="icon-btn" data-action="torch" hidden aria-pressed="false" aria-label="${esc(t("torch"))}"><svg viewBox="0 0 24 24"><path d="M8 3h8l-1 6H9zM9 9h6v12H9zM12 13v3"/></svg></button>
    </header>
    <footer class="scanner-bottom">
      <p class="scanner-hint" id="scan-hint">${esc(cameraSupported() ? t("scanStarting") : t("scanUnsupported"))}</p>
      <button class="btn btn-light" data-action="manual">${esc(t("typeNumber"))}</button>
    </footer>
  </section>`;
  if (!cameraSupported()) return;
  const video = $(".scanner-video", view);
  const readerFailed = () => {
    if (scanner === mine) $("#scan-hint").textContent = t("scanReaderFailed");
  };
  scanner = new Scanner(video, onCodes, { onReaderError: readerFailed });
  const mine = scanner;
  mine
    .start()
    .then(() => {
      if (scanner !== mine) return mine.stop();
      $("#scan-hint").textContent = t("scanHint");
      if (mine.torchAvailable) $("[data-action=torch]", view).hidden = false;
    })
    .catch((err) => {
      if (scanner !== mine) return;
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
  // The label is still in front of the camera: keep a frame for its text.
  const photo = state.neighbours.length ? scanner?.snapshot().catch(() => null) : null;
  try {
    const res = await api("/api/classify", { method: "POST", body: { codes } });
    if (!res.candidates.length) return scanner?.resume();
    openReceive(res);
    if (!res.existing && photo) recogniseRecipient(photo);
  } catch {
    toast(t("errorGeneric"));
    scanner?.resume();
  }
}

// Read the recipient from the label's photo on the server and preselect
// them, unless someone already picked one.
async function recogniseRecipient(photoPromise) {
  const form = $("#receive-form");
  const hint = form && $(".recipient-hint", form);
  if (!hint) return;
  let picked = false;
  form.addEventListener("input", (e) => {
    if (e.target.name === "recipient") picked = true;
  });
  form.addEventListener("click", (e) => {
    if (e.target.closest("[data-action=pick-recipient]")) picked = true;
  });
  hint.hidden = false;
  hint.textContent = t("readingLabel");
  try {
    const photo = await photoPromise;
    if (!photo) throw new Error("no photo");
    const res = await fetch("/api/recognise", {
      method: "POST",
      headers: { "content-type": photo.type || "image/jpeg" },
      body: photo,
      credentials: "same-origin",
    });
    const data = res.ok ? await res.json() : null;
    if (!form.isConnected) return;
    if (!data?.name) {
      hint.textContent = t("labelUnreadable");
      return;
    }
    hint.textContent = t(data.neighbourId ? "fromLabelKnown" : "fromLabel");
    hint.classList.add("found");
    if (!picked || !form.recipient.value.trim()) setRecipient(form, data.name);
  } catch {
    if (form.isConnected) hint.hidden = true;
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
    <input class="input" id="recipient" name="recipient" value="${esc(name)}" list="recipient-names" placeholder="${esc(t("recipientPlaceholder"))}" autocomplete="off" autocapitalize="words" spellcheck="false">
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

function wireRecipient(form) {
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
      (c) => `<label class="chip chip-carrier carrier-${c.id}"><input type="radio" name="carrier" value="${c.id}" ${c.id === selected ? "checked" : ""}><span>${esc(c.name || t("carrierOther"))}</span></label>`,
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

function doorPanel({ name, width, height, depth }) {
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
    case "torch": {
      const on = el.getAttribute("aria-pressed") !== "true";
      if (await scanner?.setTorch(on)) el.setAttribute("aria-pressed", String(on));
      return;
    }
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
  if (document.visibilityState === "visible") refresh().catch(() => {});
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
