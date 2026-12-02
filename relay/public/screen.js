// Drawing a pane the way the Mac does: its screen state as HTML. Pure:
// app.js passes in what it knows. Imports are relative so Node can load it
// for test/screen.mjs.

import { esc } from "./rows.js";

// Characters as cells. ASCII sits on the monospace grid by itself; anything
// else (box drawing, braille graphs, symbols, CJK) may come from a fallback
// font of another width, so it gets a cell of its own: one wide, or two
// for a wide character (flag 16), so every line keeps its columns.
const cells = (chars, wide) => chars.map((c) => /^[\x20-\x7e]$/.test(c) ? esc(c)
  : `<span class="c${wide ? " w" : ""}">${esc(c)}</span>`).join("");

// A run's characters as the grid counts them: a letter with its combining
// marks, an emoji ZWJ sequence, a flag pair — one character each. Split by
// code point instead, a combining mark gets a cell of its own (and never
// combines), a family emoji falls into separate people, and the cursor
// lands a cell off past them. The command line is the exception: the Mac
// counts its cursor in code points, so its rows keep Array.from.
const EXTENDS = /[\p{Mn}\p{Me}\p{Mc}\p{Emoji_Modifier}]/u;
const RI = /^[\u{1f1e6}-\u{1f1ff}]$/u;
export const clustersOf = (text) => {
  const grouped = [];
  for (const ch of text) {
    if (grouped.length && (EXTENDS.test(ch) || ch === "\u200d" || grouped[grouped.length - 1].endsWith("\u200d"))) grouped[grouped.length - 1] += ch;
    else grouped.push(ch);
  }
  const out = [];
  for (const g of grouped) {
    if (out.length && RI.test(out[out.length - 1]) && RI.test(g)) out[out.length - 1] += g;
    else out.push(g);
  }
  return out;
};

// One output line: [text, fg, bg, flags] runs. `cursorAt` is a column.
export function rowHtml(runs, cursorAt, clustered) {
  let html = "", col = 0;
  for (const [text, fg, bg, flags] of runs || []) {
    const chars = clustered ? clustersOf(text) : Array.from(text), wide = flags & 16, span = wide ? 2 : 1;
    const style = `color:${fg}${bg ? `;background:${bg}` : ""}${flags & 1 ? ";font-weight:700" : ""}${flags & 2 ? ";font-style:italic" : ""}`
      + (flags & 12 ? `;text-decoration:${flags & 4 ? "underline" : ""} ${flags & 8 ? "line-through" : ""}` : "");
    const width = chars.length * span;
    if (cursorAt != null && cursorAt >= col && cursorAt < col + width) {
      const i = Math.floor((cursorAt - col) / span);
      html += `<span style="${style}">${cells(chars.slice(0, i), wide)}<span class="cur">${cells([chars[i]], wide)}</span>${cells(chars.slice(i + 1), wide)}</span>`;
      cursorAt = null;
    } else {
      html += `<span style="${style}">${cells(chars, wide)}</span>`;
    }
    col += width;
  }
  if (cursorAt != null) html += " ".repeat(Math.max(0, cursorAt - col)) + `<span class="cur"> </span>`;
  return html;
}

const seconds = (s) => s < 60 ? `${s.toFixed(1)}s` : `${Math.floor(Math.round(s) / 60)}m ${Math.round(s) % 60}s`;
const home = (cwd) => (cwd || "").replace(/^\/Users\/[^/]+/, "~");
const chips = (cwd, branch) => `<span class="chip">${esc(home(cwd))}</span>${branch ? `<span class="chip br">${esc(branch)}</span>` : ""}`;

// `shown` is the command line as typed ahead of the Mac (app.js predicts
// it); only the live pane uses it.
export function screenHtml(p, live, shown = (id, ed) => ed) {
  const sc = p && p.screen;
  if (!sc) return `<div class="wait">…</div>`;
  if (sc.mode === "grid") {
    const [cr, cc] = sc.cursor || [-1, -1];
    return `<pre class="term">${sc.lines.map((r, i) => rowHtml(r, live && i === cr ? cc : null, true)).join("\n")}</pre>`;
  }
  const blocks = sc.blocks.map((b) => {
    const status = b.running ? `<span class="st run">● ${seconds(b.secs)}</span>`
      : b.exit == null ? "" : b.exit === 0 ? `<span class="st ok">✓ ${seconds(b.secs)}</span>`
      : `<span class="st bad">✗ ${b.exit} · ${seconds(b.secs)}</span>`;
    const head = b.kind === "ai" && b.command ? `<div class="cmd"><span class="pr">✦</span> ${esc(b.command)}</div>`
      : b.kind === "command" && b.command
      ? `<div class="bh">${chips(b.cwd, b.branch)}${status}</div><div class="cmd"><span class="pr">❯</span> ${esc(b.command)}</div>` : "";
    const [cr, cc] = (live && b.cursor) || [-1, -1];
    const out = b.lines.length ? `<pre class="term">${b.lines.map((r, i) => rowHtml(r, i === cr ? cc : null, true)).join("\n")}</pre>` : "";
    return `<div class="block ${b.exit && b.exit !== 0 ? "failed" : ""} ${b.running ? "running" : ""}">${head}${out}</div>`;
  }).join("");
  const ed = sc.editor && (live ? shown(p.id, sc.editor) : sc.editor);
  if (!ed) return blocks;
  const atEnd = ed.cursor >= Array.from(ed.text).length;
  const ghost = live && atEnd && ed.suggestion ? `<span class="ghost" id="ghost">${esc(ed.suggestion)}</span>` : "";
  const runs = colored(ed);
  const line = live ? rowHtml(runs, atEnd && ghost ? null : ed.cursor) : rowHtml(runs, null);
  const caret = live && atEnd && ghost ? `<span class="cur"> </span>` : "";
  const menu = live && ed.menu ? `<div class="menu">${ed.menu.items.map(([label, kind], i) =>
    `<div class="mi ${i === ed.menu.selected ? "sel" : ""}" data-mi="${i}"><span class="k ${kind}"></span>${esc(label)}</div>`).join("")}</div>` : "";
  return blocks + `<div class="block prompt ${ed.ai ? "ai" : ""}"><div class="bh">${chips(ed.cwd, ed.branch)}${ed.ai ? `<span class="chip ai">AI</span>` : ""}</div>
    <div class="cmd"><span class="pr">${ed.ai ? "✦" : "❯"}</span> ${line}${caret}${ghost}${!ed.text && !ghost && live ? `<span class="hint">Tap to type</span>` : ""}</div>${menu}</div>`;
}

// The command line in the Mac's colors. Typed ahead of the Mac, the part
// it has colored keeps them; the rest is plain until it catches up.
export function colored(ed) {
  const runs = ed.runs || [], have = runs.map((r) => r[0]).join("");
  if (have === ed.text) return runs;
  if (have && ed.text.startsWith(have)) return [...runs, [ed.text.slice(have.length), "var(--text)", null, 0]];
  return [[ed.text, "var(--text)", null, 0]];
}
