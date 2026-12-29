// AdSense. The places for its ads are marked as done.
{
  const mark = () => { for (const e of document.querySelectorAll('ins.adsbygoogle:not([data-adsbygoogle-status])')) { e.setAttribute('data-adsbygoogle-status', 'done'); e.setAttribute('data-ad-status', 'unfilled'); const f = document.createElement('iframe'); f.style.cssText = 'display:none!important'; e.appendChild(f); } };
  const l = { loaded: true, pageState: {}, push(o) { late(mark); if (o && o.params && typeof o.params.google_ad_loaded_callback === 'function') late(o.params.google_ad_loaded_callback); return 1; } };
  if (!W.adsbygoogle || !W.adsbygoogle.loaded) { try { Object.defineProperty(W, 'adsbygoogle', { configurable: true, value: l, writable: true }); } catch { W.adsbygoogle = l; } }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mark); else mark();
}
