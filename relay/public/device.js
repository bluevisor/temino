// What this phone keeps: its settings (localStorage) and its device key
// (IndexedDB).

import { generateKeys } from "./noise.js";

export const store = {
  get: (k) => { try { return localStorage.getItem(k); } catch { return null; } },
  set: (k, v) => { try { v == null ? localStorage.removeItem(k) : localStorage.setItem(k, v); } catch {} },
};

// ---- this device's key: made once, kept in IndexedDB
function idb() {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("temino", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
}
export async function loadKeys() {
  const db = await idb();
  const get = (k) => new Promise((r) => { const q = db.transaction("keys").objectStore("keys").get(k); q.onsuccess = () => r(q.result); q.onerror = () => r(null); });
  const usable = async (found) => {
    if (!found || !(found.public instanceof Uint8Array) || found.public.length !== 32) return null;
    if (found.wrapped && found.wrapKey instanceof CryptoKey) {
      const privateKey = await crypto.subtle.unwrapKey("pkcs8", found.wrapped, found.wrapKey, { name: "AES-GCM", iv: found.iv },
        { name: "X25519" }, false, ["deriveBits"]).catch(() => null);
      return privateKey && { privateKey, public: found.public };
    }
    return found.privateKey instanceof CryptoKey ? found : null;
  };
  const stored = await get("device");
  const found = await usable(stored);
  if (found) return found;
  // Safari can't read an X25519 CryptoKey back out of IndexedDB after a
  // reload, but can an AES one. So the key is kept wrapped under a
  // non-extractable AES key and unwrapped, non-extractable, on load.
  const made = await generateKeys(true);
  const wrapKey = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["wrapKey", "unwrapKey"]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const wrapped = new Uint8Array(await crypto.subtle.wrapKey("pkcs8", made.privateKey, wrapKey, { name: "AES-GCM", iv }));
  // add, not put: of two tabs making a key at once, the second reads back
  // the first's. One it can't use (an older format) is replaced.
  await new Promise((r) => {
    const t = db.transaction("keys", "readwrite");
    const record = { wrapped, wrapKey, iv, public: made.public };
    const store = t.objectStore("keys");
    (stored ? store.put(record, "device") : store.add(record, "device")).onerror = (e) => e.preventDefault();
    t.oncomplete = r; t.onerror = r; t.onabort = r;
  });
  const kept = await usable(await get("device"));
  if (!kept) throw new Error("this browser can't keep a device key");
  return kept;
}
