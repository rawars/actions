/* Actions: self-hosted page views. No cookies, query strings, titles or form data. */
(() => {
 try {
  if (window.__actionsAnalytics || navigator.doNotTrack === '1' || navigator.globalPrivacyControl) return;
  window.__actionsAnalytics = true;
  let session;
  const random = () => crypto.randomUUID();
  try {
    session = sessionStorage.getItem('actions-analytics-session');
    if (!session) { session = random(); sessionStorage.setItem('actions-analytics-session', session); }
  } catch { session = random(); }
  let previous;
  let loaded = false;
  function track(load) {
   try {
    const path = location.pathname;
    if (path === previous) return;
    previous = path;
    const navigation = performance.getEntriesByType('navigation')[0];
    const load_ms = load && navigation && navigation.loadEventEnd > 0 ? navigation.loadEventEnd : null;
    const payload = { id: random(), path, session, referrer: document.referrer ? new URL(document.referrer).origin : '', load_ms, device: innerWidth < 768 ? 'mobile' : innerWidth < 1024 ? 'tablet' : 'desktop' };
    fetch('/_actions/events', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload), keepalive: true, credentials: 'omit' }).catch(() => {});
   } catch { /* Telemetry must never throw into application navigation. */ }
  }
  const initial = () => setTimeout(() => { loaded = true; track(true); }, 0);
  if (document.readyState === 'complete') initial();
  else addEventListener('load', initial, { once: true });
  for (const name of ['pushState', 'replaceState']) {
    const original = history[name];
    history[name] = function (...args) { const result = original.apply(this, args); if (loaded) track(false); return result; };
  }
  addEventListener('popstate', () => { if (loaded) track(false); });
 } catch { /* Unsupported browser APIs disable analytics, not the application. */ }
})();
