// Google's tag for publishers (GPT). Every place for an ad is reported as empty, so that pages close the gap.
{
  const old = W.googletag || {}, wait = Array.isArray(old.cmd) ? old.cmd : [], heard = new Map(), slots = [], shown = new Set();
  const tell = (t, slot, more) => { for (const f of [...heard.get(t) || []]) try { f({ serviceName: 'publisher_ads', slot, ...more }); } catch (e) { console.error(e); } };
  const targets = () => { const m = new Map(); return { getTargeting: k => m.get(k) || [], getTargetingKeys: () => [...m.keys()], _t: m }; };
  const pubads = any({
    ...targets(), addEventListener(t, f) { if (!heard.has(t)) heard.set(t, new Set()); heard.get(t).add(f); return pubads; }, removeEventListener(t, f) { const l = heard.get(t); return !!l && l.delete(f); },
    setTargeting(k, v) { pubads._t.set(k, [].concat(v).map(String)); return pubads; }, clearTargeting(k) { if (k === undefined) pubads._t.clear(); else pubads._t.delete(k); return pubads; },
    enableSingleRequest: () => true, enableAsyncRendering: () => true, enableSyncRendering: () => true, isInitialLoadDisabled: () => false, isSRA: () => false, getSlots: () => [...slots], getName: () => 'publisher_ads', getAttributeKeys: () => [], get: () => null, getCorrelator: () => '', clear: () => true, getVersion: () => '', refresh(l) { for (const s of l || slots) show(s); },
  });
  const show = s => { if (typeof s === 'string') s = slots.find(x => x.getSlotElementId() === s); else if (s && s.nodeType) s = slots.find(x => x.getSlotElementId() === s.id); if (!s || shown.has(s)) return; shown.add(s); setTimeout(() => { shown.delete(s); for (const t of ['slotRequested', 'slotResponseReceived']) tell(t, s); tell('slotRenderEnded', s, { isEmpty: true, size: null, advertiserId: null, campaignId: null, creativeId: null, lineItemId: null, isBackfill: false, slotContentChanged: false }); }, 1); };
  const slot = (path, sizes, id) => {
    const s = any({ ...targets(), getAdUnitPath: () => path || '', getSlotElementId: () => id || '', getSlotId: () => ({ getId: () => id || '', getDomId: () => id || '', getAdUnitPath: () => path || '', getName: () => path || '' }), getSizes: () => [], getServices: () => [pubads], getResponseInformation: () => null, getAttributeKeys: () => [], getCategoryExclusions: () => [], getContentUrl: () => '', getHtml: () => '', get: () => null, getConfig: () => ({}), setTargeting(k, v) { if (k && typeof k === 'object') for (const x of Object.keys(k)) s._t.set(x, [].concat(k[x]).map(String)); else s._t.set(k, [].concat(v).map(String)); return s; }, clearTargeting(k) { if (k === undefined) s._t.clear(); else s._t.delete(k); return s; } });
    slots.push(s); return s;
  };
  const gt = Object.assign(old, {
    apiReady: true, pubadsReady: true, pubads: () => pubads, companionAds: () => any({ addEventListener: none }), content: () => any({}), defineSlot: slot, defineOutOfPageSlot: (path, id) => slot(path, [], typeof id === 'string' ? id : ''), destroySlots(l) { for (const s of l || [...slots]) { const i = slots.indexOf(s); if (i >= 0) slots.splice(i, 1); } return true; }, display: show,
    enableServices: none, disablePublisherConsole: none, openConsole: none, setAdIframeTitle: none, setConfig: none, getConfig: () => ({}), getVersion: () => '', getEventLog: () => ({ getAllEvents: () => [] }),
    sizeMapping: () => { const l = [], m = { addSize(a, b) { l.push([a, b]); return m; }, build: () => l }; return m; }, secureSignalProviders: { push: none, clearAllCache: none },
    enums: { OutOfPageFormat: { REWARDED: 4, TOP_ANCHOR: 2, BOTTOM_ANCHOR: 3, INTERSTITIAL: 5, GAME_MANUAL_INTERSTITIAL: 6, LEFT_SIDE_RAIL: 8, RIGHT_SIDE_RAIL: 9 }, TrafficSource: { ORGANIC: 2, PURCHASED: 1 } },
  });
  const run = f => { try { if (typeof f === 'function') f.call(gt); } catch (e) { console.error(e); } };
  gt.cmd = { push(...l) { l.forEach(run); return 1; }, unshift(...l) { l.forEach(run); return 1; }, length: 0 };
  W.googletag = gt; wait.forEach(run);
}
