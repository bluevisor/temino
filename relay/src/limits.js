// Size limits on what the relay reads from the internet, in one place (the
// app keeps its own in src/limits.rs). A body is read only up to its
// limit: `await request.text()` first and checking after would have taken
// in whatever anyone sent before refusing it.

// An analytics ping: a few fixed fields and counters.
export const PING_BODY = 4096;
// Apple's sign-in callback, a form_post of a code, a state and an id token.
export const FORM_BODY = 64 * 1024;
// One WebSocket message from a device. Cloudflare takes up to 1 MiB a
// message; Noise frames are under 64 KiB (base64 and JSON around them).
export const SOCKET_MESSAGE = 200 * 1024;

// The body of `request` as text, or null when it is over `max` bytes, by
// its Content-Length or as it arrives: never read past the limit.
export async function readText(request, max) {
  const declared = request.headers.get("content-length");
  if (declared !== null && !(Number(declared) <= max)) return null;
  if (!request.body) return "";
  const reader = request.body.getReader();
  const chunks = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    if (size > max) {
      await reader.cancel();
      return null;
    }
    chunks.push(value);
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const chunk of chunks) {
    all.set(chunk, at);
    at += chunk.byteLength;
  }
  return new TextDecoder().decode(all);
}
