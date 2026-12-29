// Copies the day's feature counts to Google Analytics (Measurement
// Protocol, property "Bucaa Studio native apps"). Off until the secret
// GA_APPS_API_SECRET is set: set it only once a release whose Settings
// text names Google Analytics is out.
//
// Google gets the hashed install id, the version, OS, CPU, shell and GPU
// kinds, the country and the counts. The relay makes the call, so
// Google never sees an IP address. A failure here changes nothing in the
// relay's own records.

const MEASUREMENT_ID = "G-5LR0HY3TGC";

/// What Google gets for a ping, or null when it said nothing new.
/// `grew` is how far each counter moved since the install's last ping
/// that day (recordPing), so a replayed ping doesn't count twice.
export function gaBody(ping, hash, grew, first, country, now) {
  if (!first && Object.keys(grew).length === 0) return null;
  const params = {
    app: "temino", app_version: ping.version, app_os: ping.os, app_arch: ping.arch, gpu: ping.gpu,
    // Without these two, Google doesn't count the install as active.
    session_id: String(Math.floor(now / 1000)), engagement_time_msec: 1,
    ...(ping.shell ? { shell: ping.shell } : {}),
  };
  for (const [name, n] of Object.entries(grew)) params[`count_${name}`] = n;
  const body = {
    client_id: hash.slice(0, 32), non_personalized_ads: true,
    events: [{ name: "app_daily", params }],
  };
  if (/^[A-Z]{2}$/.test(country || "") && country !== "XX") body.user_location = { country_id: country };
  return body;
}

/// Never throws, and never logs the address: it carries the secret.
export async function sendToGa(env, body, send = fetch) {
  if (!env.GA_APPS_API_SECRET || !body) return;
  const query = new URLSearchParams({ measurement_id: MEASUREMENT_ID, api_secret: env.GA_APPS_API_SECRET });
  try {
    const response = await send(`https://www.google-analytics.com/mp/collect?${query}`, {
      method: "POST", body: JSON.stringify(body), signal: AbortSignal.timeout(5000),
    });
    if (!response.ok) console.error("analytics: Google answered", response.status);
  } catch (error) {
    console.error("analytics: Google unreachable", error?.name);
  }
}
