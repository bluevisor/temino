// Temino Remote, the web client: signs in, finds your machines through
// the relay, and drives one end to end encrypted. The relay sees only
// sealed frames; the desktop shows six digits to compare the first time.
//
// Zoom levels, innermost first: one pane (the default), its tab, the
// window, the machine, and you (every machine on your account).

import { Session, hex, b64, fromB64 } from "/noise.js";
import { MAG_DEFAULT, MAG_HISTORY, aroundCursor, clampLines, lastOutput, magRows, tailStart } from "/mag.js";
import { esc, tabRows, rowsInOrder, num, cardHtml, groupHtml, stripHtml } from "/rows.js";
import { colored, rowHtml, screenHtml } from "/screen.js";
import { store, loadKeys } from "/device.js";
import { notifyLabel, notifyNote, toggleNotify } from "/push.js";

const LEVELS = ["pane", "tab", "window", "machine", "user"];
const query = new URLSearchParams(location.search);
let level = LEVELS.includes(query.get("level")) ? query.get("level") : "pane";
let at = null;              // {window, tab, pane} on the machine
let machine = null;         // the desktop device id being driven
let devices = [];
let me = null;
let windows = [];
let relay = null;
let session = null;         // Noise session with `machine`
let pending = null;         // the code while the desktop waits for approval
let denied = false;         // the desktop said no, or disconnected this device
let mismatch = false;       // the desktop's code wasn't this page's: someone may be in between
let keys = null;

const $ = (id) => document.getElementById(id);
// ---- signing in
// The account the Mac whose QR code opened this page is signed in with,
// "you@example.com (Google)", from the code's `#for=`. Kept so every
// sign-in screen can say which account to use; none when opened by hand.
// The code also names that Mac (`#mac=`, its device id): it's the one to
// ask in, though the phone last used another machine on the account.
function takeHint() {
  const hash = new URLSearchParams(location.hash.slice(1));
  if (!hash.has("for") && !hash.has("mac")) return;
  if (hash.has("for")) store.set("temino-for", hash.get("for").slice(0, 160) || null);
  if (hash.get("mac")) store.set("temino-machine", hash.get("mac").slice(0, 160));
  hash.delete("for");
  hash.delete("mac");
  const rest = hash.toString();
  history.replaceState(null, "", location.pathname + location.search + (rest ? `#${rest}` : ""));
}
const macAccount = () => store.get("temino-for");
const macEmail = () => (/^(.*?)(?: \((?:Apple|Google)\))?$/.exec(macAccount() || "")[1] || "").toLowerCase();

function signIn() {
  const state = hex(crypto.getRandomValues(new Uint8Array(12)));
  store.set("temino-state", state);
  const name = /iPad/.test(navigator.userAgent) ? "iPad" : /iPhone/.test(navigator.userAgent) ? "iPhone" : "Browser";
  const q = new URLSearchParams({ return: `${location.origin}/app`, state, pub: hex(keys.public), name, kind: "phone" });
  if (macAccount()) q.set("for", macAccount());
  location.href = `/login?${q}`;
}

function takeToken() {
  const back = new URLSearchParams(location.hash.slice(1));
  if (!back.get("token")) return;
  if (back.get("state") === store.get("temino-state")) {
    store.set("temino-token", back.get("token"));
  }
  store.set("temino-state", null);
  history.replaceState(null, "", location.pathname + location.search);
}

function center(html) {
  $("main").innerHTML = `<div class="center">${html}</div>`;
  $("footer").hidden = true;
  document.body.classList.add("wide-off");
}

// ---- the relay
function connect() {
  const token = store.get("temino-token");
  if (!token) {
    const which = macAccount()
      ? `Your Mac is signed in as <b>${esc(macAccount())}</b>. Sign in here with that same account.`
      : "Sign in with the account you use in Temino on your Mac.";
    center(`<h1>Temino Remote</h1><p>${which}</p><button id="signin">Sign In</button>`);
    $("signin").onclick = signIn;
    return;
  }
  relay = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/connect?token=${encodeURIComponent(token)}`);
  relay.onmessage = (event) => onRelay(JSON.parse(event.data));
  relay.onopen = visible;
  relay.onclose = (event) => {
    session = null;
    if (event.code === 4001 || event.code === 1008) { store.set("temino-token", null); return connect(); }
    // Another tab or window took over this device: don't fight it back.
    if (event.code === 4000) {
      center(`<h1>Open in another tab</h1><p>Temino Remote is running in another tab or window.</p><button id="here">Use Here</button>`);
      $("crumbs").textContent = "Paused";
      $("here").onclick = connect;
      return;
    }
    $("crumbs").textContent = "Reconnecting…";
    setTimeout(connect, 1500);
  };
}

const toRelay = (to, kind, bytes) => relay && relay.readyState === 1 && relay.send(JSON.stringify({ type: "send", to, kind, data: b64(bytes) }));

async function onRelay(message) {
  if (message.type === "devices") {
    me = message.you;
    devices = message.devices;
    // The account knows this device by another key (storage was cleared, or
    // another tab made a key first): no Mac would let it in, so sign in again.
    const self = devices.find((d) => d.id === me);
    if (self && self.pub !== hex(keys.public)) {
      relay.onclose = null;
      relay.send(JSON.stringify({ type: "forget", id: me }));
      relay.close();
      store.set("temino-token", null);
      return connect();
    }
    const desktops = devices.filter((d) => d.kind === "desktop");
    // A Mac showing its QR code calls the phones over, once per showing:
    // the Home Screen app can't read a code scanned in Safari.
    const call = message.beckon;
    const called = call && String(call.at) !== store.get("temino-beckon")
      && desktops.find((d) => d.id === call.id && d.online);
    if (called) {
      store.set("temino-beckon", String(call.at));
      store.set("temino-machine", called.id);
      // Turned away by it before: showing the code again asks again.
      if (denied && called.id === machine) { denied = false; session = null; }
    }
    const wanted = store.get("temino-machine");
    const pick = called || desktops.find((d) => d.id === machine && d.online) || desktops.find((d) => d.id === wanted && d.online)
      || desktops.find((d) => d.online);
    // Turned away by this desktop, or its code didn't match: wait for
    // the person to ask again.
    const away = (denied || mismatch) && pick && pick.id === machine;
    if (pick && !away && (pick.id !== machine || !session)) await start(pick.id);
    if (!pick) { machine = null; session = null; }
    render();
  } else if (message.type === "recv" && message.from === machine) {
    const data = fromB64(message.data);
    try {
      if (message.kind === "hs") {
        if (!session) return; // dropped after a mismatch: no new session unasked
        const reply = await session.handshake(data);
        if (reply) toRelay(machine, "hs", reply);
        $("lock").hidden = !session.open;
      } else if (session && session.open) {
        const plain = await session.openFrame(data);
        if (plain) onMachine(JSON.parse(new TextDecoder().decode(plain)));
      }
    } catch (error) {
      console.warn("session failed, starting over", error);
      await start(machine);
    }
  }
}

// A session with desktop `id`: the handshake starts at once. The desktop
// key the relay lists must be the one the handshake proves.
async function start(id) {
  machine = id;
  store.set("temino-machine", id);
  windows = [];
  at = null;
  pending = null;
  denied = false;
  mismatch = false;
  $("lock").hidden = true;
  const [fresh, first] = await Session.initiate(keys);
  session = fresh;
  toRelay(id, "hs", first);
}

async function send(message) {
  if (message.type === "key" || message.type === "text") magHome();
  if (!session || !session.open) return;
  const desktop = devices.find((d) => d.id === machine);
  if (desktop && hex(session.peer) !== desktop.pub) return;
  for (const frame of await session.seal(JSON.stringify(message))) toRelay(machine, "msg", frame);
}

function onMachine(message) {
  if (message.type === "pending") {
    // Show the code this page worked out itself, never the one sent: a
    // relay in the middle runs a session with each end and could forward
    // the Mac's code, so both screens would match. The Mac sends the code
    // its own session drew; when it isn't this one, the sessions differ.
    if (message.code !== session.code) {
      mismatch = true;
      pending = null;
      session = null;
    } else pending = session.code;
    render();
  }
  else if (message.type === "denied") { pending = null; denied = true; at = null; windows = []; render(); }
  else if (message.type === "hello") { pending = null; watch(); render(); }
  else if (message.type === "state") {
    pending = null; unsure = false; windows = resolve(message.windows); paint(windows[0] && windows[0].theme); settle(); notice();
    const sc = starting && currentPane() && currentPane().screen;
    if (sc && (sc.editor || sc.mode === "grid")) flushHeld();
    render();
  }
}

// Screen lines come whole once, then as just their key while unchanged.
// The cache keeps exactly the lines the last state used, as the Mac does.
let lineCache = new Map();
function resolve(windows) {
  const next = new Map();
  const line = (ref) => {
    if (Array.isArray(ref)) return ref; // an older Mac sends lines whole
    const v = "v" in ref ? ref.v : lineCache.get(ref.k) || [];
    next.set(ref.k, v);
    return v;
  };
  for (const w of windows) for (const t of w.tabs) for (const p of t.panes) {
    const sc = p.screen;
    if (!sc) continue;
    if (sc.mode === "grid") sc.lines = sc.lines.map(line);
    else for (const b of sc.blocks) b.lines = b.lines.map(line);
  }
  lineCache = next;
  return windows;
}

// ---- what's on screen
const win = (no) => windows.find((w) => w.no === no);
const tabOf = (w, index) => w && w.tabs.find((t) => t.index === index);
const paneOf = (t, id) => t && t.panes.find((p) => p.id === id);

// A tab opened from here: go to it once the Mac has it, and send what was
// typed meanwhile once its shell is at the prompt (a starting shell drops it).
let follow = 0, starting = false;
function flushHeld() {
  starting = false;
  setTimeout(() => held.splice(0).forEach((f) => f()));
}
function settle() {
  const w = (at && win(at.window)) || windows[0];
  if (!w) { at = null; return; }
  let jumped = false;
  if (follow && w.tabs.length > follow) {
    follow = 0;
    const u = tabOf(w, w.active);
    if (u && u.panes.length) { at = { window: w.no, tab: u.index, pane: u.focus }; jumped = true; }
    starting = true;
  }
  let t = at && at.window === w.no ? tabOf(w, at.tab) : null;
  if (!t) t = tabOf(w, w.active) || w.tabs[0];
  // A tab with no terminal (Settings) can't take input: use the first that has one.
  if (t && !t.panes.length) t = w.tabs.find((x) => x.panes.length) || t;
  let p = at && at.window === w.no ? paneOf(t, at.pane) : null;
  if (!p) p = paneOf(t, t.focus) || t.panes[0];
  const next = { window: w.no, tab: t.index, pane: p ? p.id : null };
  const moved = jumped || !at || next.window !== at.window || next.tab !== at.tab || next.pane !== at.pane;
  at = next;
  if (moved) watch();
}

function watch() {
  if (!at) return send({ type: "watch", panes: [] });
  const t = tabOf(win(at.window), at.tab);
  const panes = level === "pane" ? [[at.window, at.pane]]
    : level === "tab" && t ? t.panes.map((p) => [at.window, p.id]) : [];
  send({ type: "watch", panes });
}

function go(newLevel, where) {
  level = newLevel;
  if (where) at = { ...at, ...where };
  // A pane opened here is the one in front on the computer too.
  if (level === "pane" && at && at.pane != null) send({ type: "focus", window: at.window, pane: at.pane });
  watch();
  render();
}

const dot = (state) => `<span class="dot ${state || "none"}"></span>`;
const RANK = { idle: 1, running: 2, waiting: 3, done: 3 };
const urgency = (a, b) => (RANK[a] || 0) - (RANK[b] || 0);
const machineName = () => (devices.find((d) => d.id === machine) || {}).name || "Temino";

function render() {
  if (!relay) return;
  const main = $("main");
  $("out").disabled = level === "user";
  if (level === "user" || !machine) return renderUser();
  if (denied) {
    center(`<h1>Not connected</h1><p>${esc(machineName())} said no, or disconnected this device. To control it again, ask, then allow it there.</p><button id="again">Ask Again</button>`);
    $("again").onclick = () => start(machine).then(render);
    return;
  }
  if (mismatch) {
    center(`<h1>The codes don't match</h1><p>Someone may be in between this device and ${esc(machineName())}, so nothing was sent. Try again; if it keeps happening, don't approve this device there.</p><button id="again">Try Again</button>`);
    $("again").onclick = () => start(machine).then(render);
    return;
  }
  if (pending) {
    center(`<h1>Approve on ${esc(machineName())}</h1><p>Temino on your Mac is asking whether to let this device control it. Check that it shows the same code:</p><div class="code">${esc(pending)}</div><p>Then choose Allow there.</p>`);
    return;
  }
  if (!at) { center(`<p>Connecting to ${esc(machineName())}…</p>`); return; }
  const w = win(at.window), t = tabOf(w, at.tab), p = paneOf(t, at.pane);
  const crumbs = ["You", machineName(), `Window ${w.no}`, t && t.title, p && p.title];
  const depth = LEVELS.length - LEVELS.indexOf(level);
  $("crumbs").innerHTML = crumbs.slice(0, depth).map((c, i) => i === depth - 1 ? `<b>${esc(c)}</b>` : esc(c)).join(" › ");
  $("footer").hidden = level !== "pane";
  document.body.classList.toggle("wide-off", level !== "pane");
  if (level !== "pane") document.body.classList.remove("magfull");
  side(w);
  strip(w);
  if (level === "pane") {
    const stick = !main.firstElementChild || main.scrollHeight - main.scrollTop - main.clientHeight < 40;
    main.innerHTML = `<div id="screen" class="${p && p.screen && p.screen.mode === "grid" ? "full" : ""}">${screenHtml(p, true, shown)}</div>`;
    fit(main.querySelector("#screen"), p);
    drawMag(p);
    if (stick) main.scrollTop = main.scrollHeight;
    $("screen").onclick = (e) => {
      const item = e.target.closest("[data-mi]");
      const ed = p.screen && p.screen.editor;
      if (item && ed && ed.menu) {
        // The Mac's own keys: move to the item, then take it.
        const n = ed.menu.items.length, steps = (+item.dataset.mi - ed.menu.selected + n) % n;
        for (let i = 0; i < steps; i++) key("Down");
        key("Enter");
      } else if (e.target.id === "ghost") {
        key("End");
      }
      $("type").focus();
    };
  } else if (level === "tab") {
    const g = tabRows(w).find((x) => x.tab.index === t.index);
    main.innerHTML = `<div class="grid">${(g ? g.panes : t.panes).map((q) => `
      <div class="mini" data-pane="${q.id}"><div class="h">${g && g.group ? num(q.number, q.agent) : dot(q.agent)}${esc(q.title)}</div>
      <div class="m">${screenHtml(q, false)}</div></div>`).join("")}</div>`;
    main.querySelectorAll(".mini .m").forEach((m) => { m.scrollTop = m.scrollHeight; });
    main.querySelectorAll("[data-pane]").forEach((el) => el.onclick = () => go("pane", { pane: +el.dataset.pane }));
  } else if (level === "window") {
    main.innerHTML = `<div class="cards">` + tabRows(w).map((g) => g.group ? groupHtml(g, g.tab.index === w.active, g.tab.focus, true)
      : cardHtml(g, g.tab.index === w.active, `${g.panes.length} pane${g.panes.length === 1 ? "" : "s"} · ${g.panes[0].cwd ?? ""}`, true)).join("")
      + `</div><button id="newtab">New Tab</button>`;
    // A tab opens to its panes; a group's row, to that pane.
    main.querySelector(".cards").onclick = (e) => {
      const el = e.target.closest("[data-tab]"), u = el && tabOf(w, +el.dataset.tab);
      if (u) go("pane" in el.dataset ? "pane" : "tab", { tab: u.index, pane: "pane" in el.dataset ? +el.dataset.pane : u.focus });
    };
    $("newtab").onclick = () => send({ type: "new_tab", window: w.no });
  } else {
    main.innerHTML = `<div class="cards">` + windows.map((v) => `
      <div class="card" data-window="${v.no}">${dot(v.tabs.map((u) => u.agent).sort(urgency).pop())}
        <div class="t"><div>Window ${v.no}</div><div>${v.tabs.length} tab${v.tabs.length === 1 ? "" : "s"} · ${esc(v.title)}</div></div>
      </div>`).join("") + `</div><button id="newwin">New Window</button>`;
    main.querySelectorAll("[data-window]").forEach((el) => el.onclick = () => {
      const v = win(+el.dataset.window);
      const u = tabOf(v, v.active);
      go("window", { window: v.no, tab: u.index, pane: u.focus });
    });
    $("newwin").onclick = () => send({ type: "new_window", window: at.window });
  }
}

// Who this phone is signed in as: "you@example.com (Google)".
// A Mac shows the same in Settings, so the two can be told apart.
function phoneAccount() {
  const self = devices.find((d) => d.id === me);
  const provider = { apple: " (Apple)", google: " (Google)" }[self && self.provider] || "";
  return self ? (self.email ? self.email + provider : self.person) : "";
}
const signedInAs = () => phoneAccount() ? `Signed in as ${phoneAccount()}` : "Signed in";

// Signed in to another account than the Mac whose code was scanned: no Mac
// of that account is online here, and its email isn't this one's. (Apple
// and Google with the same address share an account, so compare emails.)
function wrongAccount() {
  const self = devices.find((d) => d.id === me);
  if (!macEmail() || !self || !self.email || self.email.toLowerCase() === macEmail()) return false;
  return !devices.some((d) => d.kind === "desktop" && d.online);
}

// Every machine on your account.
let userHtml = "", userTop = null;
function renderUser() {
  $("tabs").hidden = true;
  $("crumbs").innerHTML = "<b>You</b>";
  $("footer").hidden = true;
  document.body.classList.add("wide-off");
  const desktops = devices.filter((d) => d.kind === "desktop");
  const wrong = wrongAccount()
    ? `<div class="center"><h1>Wrong account</h1><p>This phone is signed in as <b>${esc(phoneAccount())}</b>, but your Mac is signed in as <b>${esc(macAccount())}</b>. Sign out, then sign in with ${esc(macAccount())}.</p></div>`
    : "";
  // Each Mac's row swipes left (or its ⋯ opens) to show Remove. Removing
  // an online Mac signs it out of Remote Control, so that one asks twice.
  const html = wrong + (wrong && !desktops.length ? "" : desktops.length ? `<div class="cards">` + desktops.map((d) => `
    <div class="swipe">
      <div class="card ${d.id === machine ? "current" : ""}" data-machine="${esc(d.id)}">${dot(d.online ? "idle" : null)}
        <div class="t"><div>${esc(d.name)}</div><div>${d.online ? "Online" : "Offline"}</div></div>
        <button class="more" aria-label="${esc(d.name)} actions" aria-expanded="false">⋯</button>
      </div>
      <div class="acts" role="group" aria-label="${esc(d.name)} actions">
        <button class="danger" data-forget="${esc(d.id)}" tabindex="-1">${d.online ? "Sign Out" : "Remove"}</button>
      </div>
    </div>`).join("") + `</div>` : `<div class="center"><p>No Mac on this account yet. In Temino, open Settings and sign in to Remote Control.</p></div>`)
    + `<p class="note">${esc(signedInAs())}</p>`
    + `<div class="signout"><button id="notify">${notifyLabel()}</button><button id="signout">Sign Out</button></div>`
    + `<p class="note" id="notifynote">${notifyNote()}</p>`;
  // Unchanged: keep the page as it is, so a row swiped open stays open.
  if (html === userHtml && $("main").firstElementChild === userTop) return;
  $("main").innerHTML = userHtml = html;
  userTop = $("main").firstElementChild;
  $("notify").onclick = notify;
  const rows = [...$("main").querySelectorAll(".swipe")];
  const reveal = (row, open) => row.scrollTo({ left: open ? row.scrollWidth : 0, behavior: "smooth" });
  for (const row of rows) {
    const card = row.querySelector(".card"), more = row.querySelector(".more"), acts = row.querySelector(".acts");
    // Open or shut by swipe or by ⋯: its buttons take focus only while showing.
    row.addEventListener("scroll", () => {
      const open = row.scrollLeft > acts.offsetWidth / 2;
      if (open === (more.getAttribute("aria-expanded") === "true")) return;
      more.setAttribute("aria-expanded", open);
      acts.querySelectorAll("button").forEach((b) => b.tabIndex = open ? 0 : -1);
      if (open) for (const other of rows) if (other !== row && other.scrollLeft > 0) reveal(other, false);
    }, { passive: true });
    more.onclick = (e) => { e.stopPropagation(); reveal(row, more.getAttribute("aria-expanded") !== "true"); };
    card.onclick = async () => {
      // Open: a tap on the row shuts it, as in iOS lists.
      if (row.scrollLeft > 4) return reveal(row, false);
      const d = devices.find((x) => x.id === card.dataset.machine);
      if (!d || !d.online) return;
      if (d.id !== machine || !session) await start(d.id);
      go("machine");
    };
  }
  $("main").querySelectorAll("[data-forget]").forEach((button) => button.onclick = () => {
    const d = devices.find((x) => x.id === button.dataset.forget);
    if (!d || !relay || relay.readyState !== 1) return;
    if (d.online && !button.dataset.armed) {
      button.dataset.armed = "1";
      button.textContent = "Sign it out?";
      setTimeout(() => { delete button.dataset.armed; button.textContent = "Sign Out"; }, 4000);
      return;
    }
    if (store.get("temino-machine") === d.id) store.set("temino-machine", null);
    relay.send(JSON.stringify({ type: "forget", id: d.id }));
  });
  $("signout").onclick = () => {
    if (relay && me) relay.send(JSON.stringify({ type: "forget", id: me }));
    store.set("temino-token", null);
    location.reload();
  };
}

// The window's tabs, along the top on a phone, numbered as on the Mac:
// tap to switch (a group's pane, to that pane), × closes the current tab,
// + opens one. Swiping the screen sideways goes to the next row too.
function strip(w) {
  const el = $("tabs");
  el.hidden = level !== "pane" && level !== "tab";
  if (el.hidden) return;
  el.innerHTML = stripHtml(tabRows(w), at) + `<div class="tab add" id="addtab">${choosing ? "×" : "+"}</div>`
    + (choosing ? (w.shells || []).map((name, i) => `<div class="tab shell" data-shell="${esc(name)}">${esc(name)}${i === 0 ? ` <span class="n">usual</span>` : ""}</div>`).join("") : "");
  el.onclick = (e) => {
    const close = e.target.closest("[data-close]");
    // By the tab's own id too: the desktop goes by that, since the tab at
    // this place there may be another by the time it hears.
    if (close) return send({ type: "close_tab", window: w.no, index: +close.dataset.close, tab: tabOf(w, +close.dataset.close)?.id });
    const shell = e.target.closest("[data-shell]");
    if (shell) { choosing = false; return newTab(w, shell.dataset.shell); }
    if (e.target.closest("#addtab")) {
      // One shell: just open it. Several: + shows them, the usual one first.
      if ((w.shells || []).length < 2) return newTab(w);
      choosing = !choosing;
      return render();
    }
    const t = e.target.closest("[data-tab]");
    if (t) switchTab(w, +t.dataset.tab, "pane" in t.dataset ? +t.dataset.pane : undefined);
  };
  const cur = el.querySelector(".tab.current");
  // Center the current tab when it changes, not on every render: renders
  // arrive with every screen update, and re-centering each time snaps
  // the strip back whenever it's been scrolled sideways by hand.
  const centered = `${at.window}:${at.tab}:${at.pane}`;
  if (cur && stripCentered !== centered) { stripCentered = centered; cur.scrollIntoView({ inline: "center", block: "nearest" }); }
}

let choosing = false;
let stripCentered = "";
function newTab(w, shell) {
  follow = w.tabs.length;
  send({ type: "new_tab", window: w.no, ...(shell ? { shell } : {}) });
  // Ready to type in it: focus now, inside the tap (iOS raises the keyboard
  // only then); keys wait until the Mac has the tab.
  if (level === "tab") level = "pane";
  $("type").focus();
  // No tab after all: type where you were.
  setTimeout(() => { if (follow || starting) { follow = 0; flushHeld(); } }, 6000);
}

// Tab `index`, or with `pane` that pane of it: it opens, and comes to the
// front on the Mac too (go sends the pane's focus, which brings its tab).
function switchTab(w, index, pane) {
  const u = tabOf(w, index);
  if (!u) return;
  if (pane === undefined) send({ type: "tab", window: w.no, index, tab: u.id });
  go(pane === undefined && level === "tab" ? "tab" : "pane", { tab: u.index, pane: pane ?? u.focus });
}

// Swipe sideways across the pane: the next or previous row of the list.
let swipe = null;
$("main").addEventListener("touchstart", (e) => {
  const t = e.touches[0];
  swipe = e.touches.length === 1 ? { x: t.clientX, y: t.clientY, at: Date.now() } : null;
}, { passive: true });
$("main").addEventListener("touchend", (e) => {
  if (!swipe || level !== "pane") return;
  const t = e.changedTouches[0], dx = t.clientX - swipe.x, dy = t.clientY - swipe.y;
  const quick = Date.now() - swipe.at < 500;
  swipe = null;
  // Only a clear, quick sideways flick, and not over something that scrolls sideways.
  if (!quick || Math.abs(dx) < 70 || Math.abs(dy) > Math.abs(dx) / 2) return;
  const scroller = e.target.closest(".block, #screen.full");
  if (scroller && scroller.scrollWidth > scroller.clientWidth + 2) return;
  const rows = rowsInOrder(win(at.window));
  let i = rows.findIndex((r) => r.tab === at.tab && r.pane === at.pane);
  if (i < 0) i = rows.findIndex((r) => r.tab === at.tab);
  const next = i < 0 ? null : rows[i + (dx < 0 ? 1 : -1)];
  if (next) switchTab(win(at.window), next.tab, next.pane);
}, { passive: true });

// ---- notifications while the page is closed (Web Push, push.js)
async function notify() {
  try {
    await toggleNotify((message) => relay.send(JSON.stringify(message)));
  } catch (error) {
    $("notifynote").textContent = error.message || String(error);
    return;
  }
  render();
}

// The relay pushes only to phones not looking at the page.
const visible = () => relay && relay.readyState === 1 && relay.send(JSON.stringify({ type: "visible", on: !document.hidden }));
document.addEventListener("visibilitychange", visible);

// Wide screens: the window's tabs beside the pane, as the Mac's sidebar
// lists them.
function side(w) {
  $("side").innerHTML = tabRows(w).map((g) => g.group ? groupHtml(g, g.tab.index === at.tab, at.pane, false)
    : cardHtml(g, g.tab.index === at.tab, "", false)).join("");
  $("side").insertAdjacentHTML("beforeend", (w.shells || []).length < 2 ? `<button class="add" data-shell="">+ New Tab</button>`
    : (w.shells || []).map((name, i) => `<button class="add" data-shell="${esc(name)}">+ New ${esc(name)} Tab</button>`).join(""));
  $("side").querySelectorAll("[data-shell]").forEach((b) => b.onclick = () => newTab(w, b.dataset.shell || undefined));
  $("side").querySelectorAll("[data-tab]").forEach((el) => el.onclick = () => switchTab(w, +el.dataset.tab, "pane" in el.dataset ? +el.dataset.pane : undefined));
}

// ---- the magnifier: the input line and the output above it, large
// A phone fits a whole pane only in small type, so the line being typed on
// is repeated big, with the last lines of output above it (mag.js picks
// them). It follows the cursor: the Mac's command line when one is up, else
// the row the cursor is on in a full-screen program (Claude Code's input
// box, vim) or a running command. The grip on top sets how many lines of
// output it shows (5 unless changed), kept on this phone. Dragged all the
// way up, the magnifier takes the whole pane ("full"); dragging back down,
// or the magnifier key, brings the pane back above it.
let magOn = store.get("temino-mag") != null ? store.get("temino-mag") === "1" : !matchMedia("(min-width: 768px)").matches;
let magLines = store.get("temino-mag-lines") != null ? clampLines(Number(store.get("temino-mag-lines")) || 0) : MAG_DEFAULT;
let magFull = store.get("temino-mag-full") === "1";
let magDrag = null; // the height, in px, the grip is being dragged to
// The pane keeps at least this much above the magnifier; drag past it and
// the magnifier takes the whole pane.
const MAG_KEEP = 72;
const magRow = () => parseFloat(getComputedStyle($("mag").querySelector("pre, .cmd") || $("mag")).lineHeight) || 22;
// Lines to show: full, enough to fill the screen however long they are.
const magWant = () => magFull ? Math.ceil(innerHeight / magRow()) + 2 : magLines;
const termRows = (rows, cursor) => {
  const m = magRows(rows, cursor);
  return m.rows.length ? `<pre class="term">${m.rows.map((r, i) => rowHtml(r, i === m.cursor?.[0] ? m.cursor[1] : null, true)).join("\n")}</pre>` : "";
};
// The lines shown are the bottom of the panel; what came before them is kept
// above, so dragging inside the panel scrolls back through it. Scrolled
// back, it stays put as the screen changes; typing, or a tap, brings it
// back to the cursor.
let magBack = 0; // px scrolled up from the bottom; 0 follows the cursor
function magHtml(p) {
  const sc = p && p.screen;
  if (!sc) return null;
  const around = (lines, cr, cc) => {
    const span = aroundCursor(lines, cr, magWant());
    return span && { hist: termRows(lines.slice(0, span.from)), win: termRows(lines.slice(span.from, span.to), [cr - span.from, cc]) };
  };
  if (sc.mode === "grid") {
    const [cr, cc] = sc.cursor || [-1, -1];
    return around(sc.lines, cr, cc);
  }
  const ed = sc.editor && shown(p.id, sc.editor);
  if (ed) {
    const atEnd = ed.cursor >= Array.from(ed.text).length, ghost = atEnd && ed.suggestion;
    const want = magWant(), out = lastOutput(sc.blocks, MAG_HISTORY + want), k = tailStart(out, want);
    return { hist: termRows(out.slice(0, k)), win: termRows(out.slice(k))
      + `<div class="cmd"><span class="pr">${ed.ai ? "✦" : "❯"}</span> ${rowHtml(colored(ed), ghost ? null : ed.cursor)}`
      + (ghost ? `<span class="cur"> </span><span class="ghost">${esc(ed.suggestion)}</span>` : "") + `</div>` };
  }
  const b = [...sc.blocks].reverse().find((x) => x.running && x.cursor);
  return b ? around(b.lines, b.cursor[0], b.cursor[1]) : null;
}
function drawMag(p) {
  const mag = $("mag");
  const m = magOn && level === "pane" ? magHtml(p) : null;
  mag.hidden = $("maggrip").hidden = !(m && m.win);
  document.body.classList.toggle("magfull", !mag.hidden && magFull);
  $("magkey").classList.toggle("on", magOn);
  if (mag.hidden) return;
  const top = mag.scrollTop;
  // What it may take beside the pane: its own height and the pane's, less
  // what the pane keeps.
  const room = (magFull ? 0 : $("main").offsetHeight + mag.offsetHeight) - MAG_KEEP;
  mag.innerHTML = `<div>${m.hist}</div><div class="win">${m.win}</div>`;
  // As tall as the shown lines (no top padding, or a sliver of history
  // shows), the history out of view above them; full, as tall as the pane
  // (CSS). Dragged back, it keeps its place as new output comes in below.
  const cs = getComputedStyle(mag), px = (k) => parseFloat(cs[k]) || 0;
  const fits = mag.querySelector(".win").offsetHeight + px("paddingBottom") + px("borderBottomWidth");
  // Dragged, it's where the finger is, but no taller than all there is.
  const h = magDrag != null ? Math.min(magDrag, fits) : Math.min(fits, Math.max(room, magRow()));
  mag.style.height = magFull ? "" : `${Math.round(h)}px`;
  mag.scrollTop = magBack ? top : mag.scrollHeight;
}
$("mag").onscroll = () => {
  const mag = $("mag"), back = mag.scrollHeight - mag.scrollTop - mag.clientHeight;
  magBack = back < 4 ? 0 : back;
};
const magHome = () => { if (magBack) { magBack = 0; drawMag(currentPane()); } };

// Drag the grip up for more lines of output, down for fewer: the divider
// stays under your finger, and lets go on a whole line. A line is the
// magnifier's line height; the count shows on the grip while dragging. Up
// past what the pane keeps, the magnifier takes the whole pane.
const setMagFull = (on) => { magFull = on; store.set("temino-mag-full", on ? "1" : "0"); };
{
  const grip = $("maggrip");
  let start = null;
  const label = () => {
    grip.dataset.n = magFull ? "Full screen" : `${magLines} line${magLines === 1 ? "" : "s"}`;
  };
  grip.onpointerdown = (e) => {
    e.preventDefault();
    grip.setPointerCapture(e.pointerId);
    const mag = $("mag"), cs = getComputedStyle(mag);
    const pad = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0) + (parseFloat(cs.borderBottomWidth) || 0);
    // The pane and the magnifier share this; full, the magnifier has it all.
    const room = (magFull ? 0 : $("main").offsetHeight) + mag.offsetHeight;
    start = { y: e.clientY, h: mag.offsetHeight, room, row: magRow(), pad, lines: magLines };
    grip.classList.add("on");
    label();
  };
  grip.onpointermove = (e) => {
    if (!start) return;
    const h = start.h + start.y - e.clientY;
    const full = h > start.room - MAG_KEEP;
    // The input line takes a row; the rest are lines of output. Full keeps
    // the count it started with, to come back to.
    const n = full ? start.lines : clampLines((h - start.pad) / start.row - 1);
    const drag = full ? null : Math.max(start.row + start.pad, h);
    if (full === magFull && n === magLines && drag === magDrag) return;
    if (full !== magFull) setMagFull(full);
    magLines = n;
    magDrag = drag;
    drawMag(currentPane());
    // Fewer lines on the screen than asked for: count the ones there are.
    const win = $("mag").querySelector(".win");
    if (!full && win && $("mag").offsetHeight < drag) {
      magLines = clampLines(win.innerText.split("\n").filter((l) => /[\p{L}\p{N}]/u.test(l)).length - 1);
    }
    label();
  };
  grip.onpointerup = grip.onpointercancel = () => {
    if (!start) return;
    start = null;
    grip.classList.remove("on");
    // Let go on the whole line at or below the finger (wrapped lines are
    // taller than the estimate).
    const at = $("mag").offsetHeight;
    magDrag = null;
    drawMag(currentPane());
    while (!magFull && magLines > 0 && $("mag").offsetHeight > at + 1) {
      magLines--;
      drawMag(currentPane());
    }
    store.set("temino-mag-lines", String(magLines));
  };
}

// ---- an agent waiting on you, or done
// A tab whose agent goes from running to waiting or done gets a banner,
// unless you're already looking at it. Waiting ones answer from here.
const agents = new Map(); // "window:pane" -> last state
const alerts = new Map(); // same key -> { w, t, p, state }
function notice() {
  const seen = new Set();
  for (const w of windows) for (const t of w.tabs) for (const p of t.panes) {
    const id = `${w.no}:${p.id}`, was = agents.get(id);
    seen.add(id);
    agents.set(id, p.agent);
    const looking = level === "pane" && at && at.window === w.no && at.pane === p.id && !document.hidden;
    if ((p.agent === "waiting" || p.agent === "done") && was && was !== p.agent && !looking) {
      alerts.set(id, { w: w.no, t: t.index, p: p.id, state: p.agent, title: t.title, what: p.title });
      if (navigator.vibrate) navigator.vibrate(60);
    } else if (p.agent !== "waiting" && p.agent !== "done" || looking) {
      alerts.delete(id);
    }
  }
  for (const id of alerts.keys()) if (!seen.has(id)) alerts.delete(id);
  drawAlerts();
}
function drawAlerts() {
  $("alerts").innerHTML = [...alerts.entries()].slice(-3).map(([id, a]) => `
    <div class="alert ${a.state}" data-alert="${id}">${dot(a.state)}
      <div class="t"><div>${a.t + 1}. ${esc(a.title)} ${a.state === "waiting" ? "needs you" : "is done"}</div><div>${esc(a.what)}</div></div>
      ${a.state === "waiting" ? `<button data-do="deny">Deny</button><button class="yes" data-do="allow">Allow</button>` : ""}
      <button data-do="open">Open</button>
    </div>`).join("");
}
$("alerts").onclick = (e) => {
  const el = e.target.closest("[data-alert]"), act = e.target.dataset.do;
  if (!el || !act) return;
  const a = alerts.get(el.dataset.alert);
  alerts.delete(el.dataset.alert);
  drawAlerts();
  if (!a) return;
  // Claude Code's prompt: Return takes the first choice (yes), Esc declines.
  if (act === "allow") send({ type: "key", window: a.w, pane: a.p, key: "Enter", mods: [] });
  else if (act === "deny") send({ type: "key", window: a.w, pane: a.p, key: "Escape", mods: [] });
  else go("pane", { window: a.w, tab: a.t, pane: a.p });
};

// Typing shows at once: keys that edit the line are applied here too, and
// the Mac's line takes over as soon as it catches up (or after a moment,
// if it went another way).
const predicted = new Map(); // pane id -> { text, cursor, at, base }
function shown(id, ed) {
  const guess = predicted.get(id);
  if (!guess) return ed;
  if ((guess.text === ed.text && guess.cursor === ed.cursor) || Date.now() - guess.at > 1500) { predicted.delete(id); return ed; }
  // The Mac's suggestion still fits if what's been typed since is its start.
  let suggestion = null;
  if (ed.suggestion && guess.text.startsWith(ed.text)) {
    const extra = guess.text.slice(ed.text.length);
    if (ed.suggestion.startsWith(extra) && ed.suggestion.length > extra.length) suggestion = ed.suggestion.slice(extra.length);
  }
  return { ...ed, text: guess.text, cursor: guess.cursor, suggestion, menu: null };
}
// After a key that can't be guessed (Tab, ^U…), guesses wait for the Mac's
// next state: built on the old line, they'd be wrong.
let unsure = false;
function predict(op, arg) {
  const p = currentPane(), sc = p && p.screen;
  if (!sc || sc.mode !== "blocks" || !sc.editor || sc.editor.menu || unsure) return;
  const now = shown(p.id, sc.editor);
  const chars = Array.from(now.text);
  let cursor = Math.min(now.cursor, chars.length);
  if (op === "text") { if (/[\r\n]/.test(arg)) return predicted.delete(p.id); chars.splice(cursor, 0, ...Array.from(arg)); cursor += Array.from(arg).length; }
  else if (op === "Backspace") { if (cursor > 0) { chars.splice(cursor - 1, 1); cursor--; } }
  else if (op === "Delete") chars.splice(cursor, 1);
  else if (op === "Left") cursor = Math.max(0, cursor - 1);
  else if (op === "Right" && cursor < chars.length) cursor++;
  else if (op === "Home") cursor = 0;
  else if (op === "End" && !now.suggestion) cursor = chars.length;
  else { unsure = true; return predicted.delete(p.id); } // Enter, Tab, Up…: wait for the Mac
  predicted.set(p.id, { text: chars.join(""), cursor, at: Date.now() });
  render();
}
function currentPane() {
  const w = at && win(at.window);
  return w && paneOf(tabOf(w, at.tab), at.pane);
}

// Text size: a full-screen program is laid out for its columns, so they
// all fit (down to a floor, then it scrolls sideways); block output fits
// its longest line so a wide desktop pane stays readable.
function fit(el, p) {
  const sc = p && p.screen;
  if (!el || !sc) return;
  const width = el.clientWidth - (sc.mode === "grid" ? 4 : 26); // a block's padding and border
  let cols = sc.columns;
  if (sc.mode !== "grid") {
    const used = Math.max(40, ...Array.from(el.querySelectorAll("pre")).flatMap((pre) => pre.textContent.split("\n").map((l) => l.length)));
    cols = Math.min(cols, used);
  }
  const floor = sc.mode === "grid" ? 7 : 9;
  el.style.setProperty("--fs", Math.max(floor, Math.min(14, width / (cols * 0.6))) + "px");
}

// The Mac's theme, so the page looks like the app it drives.
let painted = "";
function paint(theme) {
  if (!theme || JSON.stringify(theme) === painted) return;
  painted = JSON.stringify(theme);
  const r = document.documentElement.style;
  const set = { bg: "background", panel: "surface", raised: "raised", line: "divider", text: "text", dim: "dim",
    faint: "faint", accent: "accent", done: "success", error: "error", waiting: "warning", string: "string",
    variable: "variable", cursor: "cursor" };
  for (const [v, k] of Object.entries(set)) if (/^#[0-9a-f]{6}$/i.test(theme[k])) r.setProperty(`--${v}`, theme[k]);
}

$("out").onclick = () => {
  const next = LEVELS[LEVELS.indexOf(level) + 1];
  if (next) go(next);
};
let pinch = 1;
document.addEventListener("gesturestart", (e) => { e.preventDefault(); pinch = 1; });
document.addEventListener("gesturechange", (e) => { e.preventDefault(); pinch = e.scale; });
document.addEventListener("gestureend", (e) => {
  e.preventDefault();
  const i = LEVELS.indexOf(level);
  if (pinch < 0.7 && i < LEVELS.length - 1) go(LEVELS[i + 1]);
  if (pinch > 1.4 && i > 0) go(LEVELS[i - 1]);
});

const KEYS = [["Esc", "Escape"], ["Tab", "Tab"], ["^C", "c", ["ctrl"]], ["↑", "Up"], ["↓", "Down"], ["←", "Left"], ["→", "Right"],
  ["⌫", "Backspace"], ["⏎", "Enter"], ["^D", "d", ["ctrl"]], ["^R", "r", ["ctrl"]], ["^L", "l", ["ctrl"]]];
$("keys").innerHTML = `<button id="kb" aria-label="Keyboard">⌨︎</button><button id="magkey" aria-label="Magnifier">🔍</button>` + KEYS.map(([label], i) => `<button data-key="${i}">${label}</button>`).join("");
const key = (k, mods = []) => {
  if (!at) return;
  if (follow || starting) return held.push(() => key(k, mods));
  if (!mods.length) predict(k); else { const p = currentPane(); if (p) predicted.delete(p.id); unsure = true; }
  send({ type: "key", window: at.window, pane: at.pane, key: k, mods });
};
const held = []; // typed before a new tab arrived: for that tab
const text = (t) => { if (!at || !t) return; if (follow || starting) return held.push(() => text(t)); predict("text", t); send({ type: "text", window: at.window, pane: at.pane, text: t }); };
$("keys").onpointerdown = (e) => e.preventDefault(); // keep the keyboard up
$("mag").onclick = () => { magHome(); $("type").focus(); };
$("keys").onclick = (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  if (b.id === "kb") { const t = $("type"); document.activeElement === t ? t.blur() : t.focus(); return; }
  if (b.id === "magkey") {
    // Full: back to the pane with the magnifier under it. Else on or off.
    if (magFull) setMagFull(false);
    else { magOn = !magOn; store.set("temino-mag", magOn ? "1" : "0"); }
    drawMag(currentPane());
    return;
  }
  const [, k, mods] = KEYS[b.dataset.key];
  key(k, mods || []);
};

// Typing goes straight to the pane, a key at a time, like at the Mac: the
// Mac's own editor shows it, completes it, and runs it on Return.
const NAMED = { ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right", Escape: "Escape", Tab: "Tab",
  Enter: "Enter", Backspace: "Backspace", Delete: "Delete", Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown" };
const type = $("type");
type.addEventListener("keydown", (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  const mods = [e.ctrlKey && "ctrl", e.altKey && "alt", e.metaKey && "cmd", e.shiftKey && "shift"].filter(Boolean);
  if (NAMED[e.key]) { e.preventDefault(); key(NAMED[e.key], mods); return; }
  if ((e.ctrlKey || e.metaKey) && e.key.length === 1) {
    if (e.metaKey && e.key === "v") return; // paste comes as a paste event
    e.preventDefault();
    key(e.key.toLowerCase(), mods.filter((m) => m !== "shift"));
  }
});
type.addEventListener("beforeinput", (e) => {
  if (e.isComposing) return;
  if (e.inputType === "insertText" && e.data) { e.preventDefault(); text(e.data); }
  else if (e.inputType === "insertLineBreak" || e.inputType === "insertParagraph") { e.preventDefault(); key("Enter"); }
  else if (e.inputType === "deleteContentBackward") { e.preventDefault(); key("Backspace"); }
  else if (e.inputType === "insertReplacementText" || e.inputType === "insertFromPaste") {
    e.preventDefault();
    text(e.data || (e.dataTransfer && e.dataTransfer.getData("text/plain")) || "");
  }
});
// CJK and other input methods: what the IME commits goes over whole.
type.addEventListener("compositionend", (e) => { text(e.data); type.value = ""; });
type.addEventListener("paste", (e) => { e.preventDefault(); text(e.clipboardData.getData("text/plain")); });
type.addEventListener("input", () => { if (!type.matches(":focus") || !type.value) return; /* leftovers */ });
type.addEventListener("focus", () => document.body.classList.add("typing"));
type.addEventListener("blur", () => document.body.classList.remove("typing"));
addEventListener("resize", render);
// A code scanned while this page is open: go to the Mac it names.
addEventListener("hashchange", async () => {
  takeHint();
  const wanted = store.get("temino-machine");
  if (wanted !== machine && devices.some((d) => d.id === wanted && d.online)) await start(wanted);
  render();
});

try {
  keys = await loadKeys();
  takeHint();
  takeToken();
  connect();
} catch (error) {
  center(`<h1>Can't start</h1><p>${esc(error.message || error)}</p>`);
}
