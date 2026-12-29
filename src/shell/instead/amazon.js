// Amazon's auctions for publishers. Nobody ever bids.
{
  const old = W.apstag && W.apstag._Q || [], done = a => late([...a].reverse().find(f => typeof f === 'function'), []);
  const tag = any({ init(...a) { done(a); }, fetchBids(...a) { done(a); }, setDisplayBids: none, targetingKeys: () => [], renderImp: none, isAAXEnabled: () => false, _Q: { push(q) { run(q); return 1; } } }), run = q => { if (Array.isArray(q) && q[1]) done(q[1]); };
  W.apstag = tag; old.forEach(run);
  W.amznads = W.amznads || any({ getAdsCallback(...a) { done(a); }, getAdsAsync(...a) { done(a); }, doGetAdsAsync(...a) { done(a); }, getTargeting: () => ({}), getTokens: () => [], getKeys: () => '', hasAds: () => false }); W.amzn_ads = W.amzn_ads || none; W.aax_write = W.aax_write || none; W.aax_render_ad = W.aax_render_ad || none;
}
