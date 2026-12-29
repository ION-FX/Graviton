// Google Analytics, its older versions and the Tag Manager. Nothing is measured, but pages that wait until
// something has been sent, as before they follow a link, get to know that it has.
{
  const told = l => { for (const x of l) if (x && typeof x === 'object') { late(x.hitCallback); late(x.eventCallback); late(x.event_callback); } };
  const tracker = any({ get: () => undefined, send(...a) { told(a); }, set(...a) { told(a); } });
  const name = W.GoogleAnalyticsObject || 'ga', old = W[name];
  const ga = function (...a) { if (typeof a[0] === 'function') late(a[0], tracker); else told(a); };
  Object.assign(ga, { create: () => tracker, getByName: () => tracker, getAll: () => [tracker], remove: none, answer: 42, loaded: true, l: Date.now() });
  W[name] = ga; for (const a of old && old.q || []) ga(...a);
  // The first version: a list of commands.
  const first = any({ _getLinkerUrl: u => u, _getName: () => '', _getAccount: () => '', _getVisitorCustomVar: () => undefined, _link(u) { if (typeof u === 'string' && /^(https?:|\/|\?|\.)/i.test(u)) location.assign(u); } });
  const command = c => { if (typeof c === 'function') return late(c); if (!Array.isArray(c)) return; const n = String(c[0]).replace(/^.*\./, ''); if (n === '_link') first._link(c[1]); else if (n === '_set' && c[1] === 'hitCallback') late(c[2]); };
  const gaq = W._gaq; W._gaq = { push(...l) { l.forEach(command); return 0; } }; W._gat = any({ _getTracker: () => first, _createTracker: () => first, _getTrackerByName: () => first, _anonymizeIp: none });
  if (Array.isArray(gaq)) gaq.forEach(command);
  W.cxApi = W.cxApi || any({ chooseVariation: () => 0, getChosenVariation: () => 0, ORIGINAL_VARIATION: 0, NO_CHOSEN_VARIATION: -1, NOT_PARTICIPATING: -2 });
  // The Tag Manager and `gtag()`, whose calls end up in the same list.
  const layer = W.dataLayer = Array.isArray(W.dataLayer) ? W.dataLayer : [], push = layer.push;
  const see = x => { if (!x || typeof x !== 'object') return; if (typeof x[0] === 'string') { told(Array.from(x).slice(1)); if (x[0] === 'get') late(x[3], undefined); } else told([x]); };
  layer.push = function (...l) { const n = push.apply(layer, l); l.forEach(see); return n; }; layer.forEach(see);
  const hide = layer.hide; if (hide && typeof hide.end === 'function') try { hide.end(); } catch { }
}
