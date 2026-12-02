// Notifications while the page is closed (Web Push). iOS delivers them
// only to the page added to the Home Screen.

import { store } from "./device.js";

const standalone = matchMedia("(display-mode: standalone)").matches || navigator.standalone;
const pushable = "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
const notifyOn = () => store.get("temino-push") === "on" && pushable && Notification.permission === "granted";
export const notifyLabel = () => notifyOn() ? "Notifications On" : "Notify Me";
export function notifyNote() {
  if (notifyOn()) return "You'll hear when an agent waits on you or finishes while you're away from the Mac.";
  if (!pushable && /iPhone|iPad/.test(navigator.userAgent) && !standalone) return "To get notifications, tap Share ▸ Add to Home Screen, then open Temino from there.";
  if (!pushable) return "This browser can't show notifications.";
  return "Get a notification when an agent waits on you or finishes.";
}
// Turns notifications on or off; `send` gives the relay a message. Throws
// with a message to show when the browser or the person says no.
export async function toggleNotify(send) {
  const registration = await navigator.serviceWorker.register("/sw.js");
  if (notifyOn()) {
    const sub = await registration.pushManager.getSubscription();
    if (sub) await sub.unsubscribe();
    send({ type: "push", sub: null });
    store.set("temino-push", null);
  } else {
    if (await Notification.requestPermission() !== "granted") throw new Error("Notifications are turned off for this page in Settings.");
    const key = await (await fetch("/vapid")).text();
    const sub = await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: fromB64url(key) });
    send({ type: "push", sub: sub.toJSON() });
    store.set("temino-push", "on");
  }
}
const fromB64url = (t) => Uint8Array.from(atob(t.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((t.length + 3) % 4)), (c) => c.charCodeAt(0));
