// The desktop's Noise end in JS (the responder), talking hex lines over
// stdin/stdout, so the iOS app's Swift initiator can be checked against
// noise.js (ios/TeminoRemoteKit, InteropTests). noise-peer.mjs is the
// other way round: JS initiates.
import { createInterface } from "node:readline";
import { Session, generateKeys, hex, fromHex } from "../public/noise.js";

const lines = createInterface({ input: process.stdin })[Symbol.asyncIterator]();
const next = async () => fromHex((await lines.next()).value.trim());
const say = (bytes) => console.log(hex(bytes));

const keys = await generateKeys();
const session = await Session.respond(keys);
say(await session.handshake(await next()));
if ((await session.handshake(await next())) !== null) throw new Error("a reply after the last handshake message");
console.log(session.code);
console.log(hex(session.peer));
console.log(hex(keys.public));
// Echo back each message, reversed, until an empty one.
for (;;) {
  const frames = Number((await lines.next()).value);
  let message = null;
  for (let i = 0; i < frames; i++) message = await session.openFrame(await next());
  if (message.length === 0) break;
  const out = await session.seal(message.slice().reverse());
  console.log(out.length);
  for (const frame of out) say(frame);
}
process.exit(0);
