// Request bodies are read only up to their limit. Run: node test/limits.mjs
import assert from "node:assert/strict";
import { PING_BODY, readText } from "../src/limits.js";

// `duplex` is Node's requirement for a streamed body.
const post = (body) => new Request("https://relay/analytics", { method: "POST", body, duplex: "half" });

assert.equal(await readText(post('{"id":"x"}'), PING_BODY), '{"id":"x"}');
assert.equal(await readText(new Request("https://relay/"), PING_BODY), "");
assert.equal(await readText(post("x".repeat(PING_BODY)), PING_BODY), "x".repeat(PING_BODY));

// One byte too big: refused.
assert.equal(await readText(post("x".repeat(PING_BODY + 1)), PING_BODY), null);

// Too big with no length given (a stream that never ends): refused after
// the limit, not read to its end. Before, `request.text()` took it all.
let sent = 0;
const endless = new ReadableStream({
  pull(controller) {
    sent += 1024;
    controller.enqueue(new Uint8Array(1024).fill(120));
  },
});
assert.equal(await readText(post(endless), PING_BODY), null);
assert.ok(sent < PING_BODY * 4, `read ${sent} bytes of an endless body`);

// Counted in bytes, not characters.
assert.equal(await readText(post("é".repeat(PING_BODY / 2)), PING_BODY), "é".repeat(PING_BODY / 2));
assert.equal(await readText(post("é".repeat(PING_BODY / 2 + 1)), PING_BODY), null);

console.log("limits: ok");
