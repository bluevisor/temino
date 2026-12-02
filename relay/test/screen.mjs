// Drawing a pane (public/screen.js): node test/screen.mjs
import assert from "node:assert/strict";
import { clustersOf, colored, rowHtml, screenHtml } from "../public/screen.js";

// A letter with its combining mark, a ZWJ family, a flag pair and a skin
// tone each count as one character, as the grid counts them.
assert.deepEqual(clustersOf("éx"), ["é", "x"]);
assert.deepEqual(clustersOf("👨‍👩‍👧!"), ["👨‍👩‍👧", "!"]);
assert.deepEqual(clustersOf("🇯🇵🇫🇷"), ["🇯🇵", "🇫🇷"]);
assert.deepEqual(clustersOf("👍🏽a"), ["👍🏽", "a"]);

// ASCII sits on the grid as is, escaped; the cursor lands on its column,
// past a clustered character as one cell.
assert.equal(rowHtml([["a<b", "#fff", null, 0]], null), `<span style="color:#fff">a&lt;b</span>`);
assert.match(rowHtml([["éxy", "#fff", null, 0]], 1, true), /<span class="cur">x<\/span>/);
assert.match(rowHtml([["ab", "#fff", null, 0]], 4), /ab<\/span>  <span class="cur"> <\/span>$/);

// The command line keeps the Mac's colors for the part it has seen.
const runs = [["ls", "#0f0", null, 0]];
assert.equal(colored({ text: "ls", runs }), runs);
assert.deepEqual(colored({ text: "ls -l", runs }), [...runs, [" -l", "var(--text)", null, 0]]);
assert.deepEqual(colored({ text: "cd", runs }), [["cd", "var(--text)", null, 0]]);

// A pane: nothing yet, a grid, and blocks with a prompt. Only the live
// pane shows what's been typed ahead of the Mac.
assert.equal(screenHtml(null, true), `<div class="wait">…</div>`);
assert.match(screenHtml({ screen: { mode: "grid", lines: [[["hi", "#fff", null, 0]]], cursor: [0, 1] } }, true),
  /^<pre class="term">.*<span class="cur">i<\/span>/);
const pane = { id: 7, screen: { mode: "blocks", blocks: [
  { kind: "command", command: "make", cwd: "/Users/someone/src", exit: 2, secs: 61, lines: [] },
], editor: { text: "gi", cursor: 2, runs: [], cwd: "/tmp" } } };
const typedAhead = (id, ed) => (id === 7 ? { ...ed, text: "git", cursor: 3 } : ed);
const live = screenHtml(pane, true, typedAhead);
assert.match(live, /<span class="chip">~\/src<\/span>/);
assert.match(live, /✗ 2 · 1m 1s/);
assert.match(live, />git<\/span><span class="cur"> <\/span>/);
assert.doesNotMatch(screenHtml(pane, false, typedAhead), /git/);

console.log("screen: ok");
