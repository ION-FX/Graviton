// Media elements and media sources. Decoding and time live on the native side; here are the states
// and events that pages see, in the order that the HTML standard asks for.
const M = Symbol('media');
class MediaError { constructor(c, m) { hide(this, '_c', c); hide(this, '_t', m); } get code() { return this._c; } get message() { return this._t; } }
[MediaError, MediaError.prototype].forEach(o => ['ABORTED', 'NETWORK', 'DECODE', 'SRC_NOT_SUPPORTED'].forEach((k, i) => Object.defineProperty(o, 'MEDIA_ERR_' + k, { value: i + 1, enumerable: true })));
class TimeRanges {
  constructor(l) { hide(this, '_l', l); } get length() { return this._l.length / 2; }
  _at(i, k) { i >>>= 0; if (i >= this.length) throw new DOMException('The index is not in the allowed range.', 'IndexSizeError'); return this._l[2 * i + k]; } start(i) { return this._at(i, 0); } end(i) { return this._at(i, 1); }
}
class TextTrackCue extends EventTarget { constructor(a, b, t) { super(); this.startTime = a; this.endTime = b; hide(this, '_t', t); this.id = ''; this.pauseOnExit = false; } }
class VTTCue extends TextTrackCue { constructor(a, b, t) { super(a, b, t); this.text = String(t); } }
class TextTrack extends EventTarget { constructor(k, l, g) { super(); hide(this, '_c', []); Object.assign(this, { kind: k, label: l, language: g, id: '', mode: 'hidden' }); } get cues() { return this.mode === 'disabled' ? null : this._c; } get activeCues() { return this.mode === 'disabled' ? null : []; } addCue(c) { this._c.push(c); } removeCue(c) { const i = this._c.indexOf(c); if (i < 0) throw new DOMException('The cue is not in this track.', 'NotFoundError'); this._c.splice(i, 1); } }
// A list with numbered members that tells when one comes or goes.
const mList = C => { const add = (l, x) => { l._l.push(x); l[l._l.length - 1] = x; }, cut = (l, x) => { const i = l._l.indexOf(x); if (i < 0) return false; delete l[l._l.length - 1]; l._l.splice(i, 1); l._l.forEach((y, k) => { l[k] = y; }); return true; }; def(C.prototype, { get length() { return this._l.length; }, [Symbol.iterator]() { return this._l[Symbol.iterator](); } }); return [add, cut]; };
class TextTrackList extends EventTarget { constructor() { super(); hide(this, '_l', []); } getTrackById(i) { return this._l.find(t => t.id === i) || null; } }
class SourceBufferList extends EventTarget { constructor() { super(); hide(this, '_l', []); } }
const [addTrack, cutTrack] = mList(TextTrackList), [addBuf, cutBuf] = mList(SourceBufferList);
addHandlers(TextTrackList.prototype, ['addtrack', 'change', 'removetrack']); addHandlers(SourceBufferList.prototype, ['addsourcebuffer', 'removesourcebuffer']);

// Tasks run one after the other, each on its own. News from the player waits for those before it.
let mTasks = [], mTimer = false;
const mRun = () => { const l = mTasks; mTasks = []; for (const f of l) try { f(); } catch (e) { report(e); } };
const mTask = f => { mTasks.push(f); if (!mTimer) { mTimer = true; setTimeout(() => { mTimer = false; mRun(); }, 0); } };
// Many pages only ask what could be played. When one with a video asks in vain because a library is
// missing, the user hears about it.
let mAsked = false;
const mCan = t => {
  const r = N.mCan(t);
  if (!r && !mAsked && N.mLack(t)) {
    mAsked = true;
    const look = left => setTimeout(() => { if ([...document.querySelectorAll('video')].some(v => v.offsetWidth >= 200 && v.offsetHeight >= 100)) N.mNote(); else if (left) look(left - 1); }, 2000);
    look(5);
  }
  return r;
};
const mFire = (t, type) => deliver(t, new Event(type));
const med = el => el[M] || (hide(el, M, { net: 0, ready: 0, paused: true, ended: false, seeking: false, vol: 1, muted: el.hasAttribute('muted'), rate: 1, defRate: 1, pitch: true, plays: [], auto: true, err: null, open: false, wait: null, src: '', attr: null, obj: null, ms: null, gen: 0, from: 0, dur: NaN, played: [], mark: null, first: false, rvfc: [], no: 0, told: 0 }), el[M]);
// A task that is forgotten when something else is loaded.
const later = (el, f) => { const m = med(el), g = m.gen; mTask(() => { if (m.gen === g) f(m); }); };
const tell = (el, ...l) => { for (const t of l) later(el, () => mFire(el, t)); };
const mSound = el => { const m = med(el); if (m.open) N.mDo(el[I], 2, m.muted ? 0 : m.vol); };
const mAllowed = m => m.muted || m.vol === 0 || N.touched();
const mReject = (l, name, text) => { if (l.length) mTask(() => { for (const p of l) p[1](new DOMException(text, name)); }); };
const takePlays = m => { const l = m.plays; m.plays = []; return l; };
// Elements that play stay alive even if nothing refers to them.
const mHold = el => { const m = med(el); if (m.open && !m.paused) strong.add(el); else strong.delete(el); };
const mDur = (el, d) => { const m = med(el); if (Object.is(m.dur, d)) return; m.dur = d; mFire(el, 'durationchange'); mReturn(el, m); if (el[I] && m.open && N.mNow(el[I]) > d) mSeek(el, d); };

// Where a video was when the page was put to sleep, until the same one is here again.
let mPlace = null;
const mRest = () => {
  let best = null;
  for (const id of N.mAll()) {
    const el = wrap(id), m = med(el), t = el.currentTime;
    if (!m.open || !(m.dur > 20 && m.dur < Infinity) || t < 3 || t > m.dur - 3) continue;
    if (!best || !m.paused && best.p || m.dur > best.dur && m.paused === best.p) best = { t, dur: m.dur, p: m.paused, kind: el.localName, path: location.origin + location.pathname };
  }
  return best || mPlace ? JSON.stringify(best || mPlace) : '';
};
const mReturn = (el, m) => {
  const p = mPlace; if (!p || !m.ready || p.kind !== el.localName || Math.abs(m.dur - p.dur) > 2) return;
  // Pages that show something else by now have no use for it.
  mPlace = null; if (p.path === location.origin + location.pathname && el.currentTime < p.t) mSeek(el, p.t);
};

const mClose = el => {
  const m = med(el);
  if (m.open) { m.open = false; N.mClose(el[I]); }
  const s = m.ms; m.ms = null;
  if (s) { s._el = null; s._state = 'closed'; s._dur = NaN; for (const b of [...s.sourceBuffers]) { b._gone = true; cutBuf(s.sourceBuffers, b); cutBuf(s.activeSourceBuffers, b); } mTask(() => mFire(s, 'sourceclose')); }
};
const mLoad = el => {
  const m = med(el), was = m.net; m.gen++;
  // Before there was a source, play() only waits for one.
  if (was) mReject(takePlays(m), 'AbortError', 'The play() request was interrupted by a new load request.');
  if (was === 1 || was === 2) tell(el, 'abort');
  mClose(el);
  if (was) { tell(el, 'emptied'); m.ready = 0; m.paused = true; m.seeking = false; m.ended = false; m.dur = NaN; m.played = []; m.mark = null; }
  Object.assign(m, { rate: m.defRate, err: null, auto: true, net: 3, wait: null, now: false, first: false, attr: el.getAttribute('src') });
  mHold(el);
  const g = m.gen;
  queueMicrotask(() => { if (m.gen === g) mSelect(el); });
};
const mSelect = el => {
  const m = med(el);
  if (m.obj === null && m.attr === null && ![...el.children].some(c => c.localName === 'source')) { m.net = 0; return; }
  m.net = 2; tell(el, 'loadstart');
  if (m.obj !== null) return m.obj instanceof MediaSource ? mAttach(el, m.obj) : mUnsupported(el, 'Only media sources can be played as objects.');
  if (m.attr !== null) { m.src = m.attr === '' ? '' : el.src; return m.attr === '' ? mUnsupported(el, 'The address is empty.') : mOpen(el, m.src); }
  mNext(el, null);
};
// Tries the next `<source>`.
const mNext = (el, at) => {
  const m = med(el), l = [...el.children].filter(c => c.localName === 'source');
  for (let i = at ? l.indexOf(at) + 1 : 0; i < l.length; i++) {
    const s = l[i], t = s.getAttribute('type');
    if (s.getAttribute('src') && !(t && !N.mCan(t))) { m.at = s; m.src = s.src; return mOpen(el, m.src); }
    later(el, () => mFire(s, 'error'));
  }
  m.at = null; m.net = 3; m.none = true; N.mMissing(el[I]);
  mReject(takePlays(m), 'NotSupportedError', 'The element has no supported sources.');
};
const mUnsupported = (el, text) => {
  const m = med(el), s = m.at; mClose(el);
  if (s && m.attr === null && m.obj === null) { later(el, () => mFire(s, 'error')); return mNext(el, s); }
  m.err = new MediaError(4, text); m.net = 3; m.ready = 0; N.mMissing(el[I]); tell(el, 'error');
  mReject(takePlays(m), 'NotSupportedError', text); if (!m.paused) { m.paused = true; tell(el, 'pause'); }
};
const mOpen = (el, url) => {
  const m = med(el), s = msUrls.get(url);
  if (s) return mAttach(el, s);
  const go = () => {
    m.wait = null; m.net = 2;
    const e = N.mOpen(el[I], url, el.hasAttribute('crossorigin'));
    if (e !== null) return later(el, () => mUnsupported(el, e));
    mStart(el);
  };
  // Nothing is fetched before someone wants to play it.
  if (el.getAttribute('preload') === 'none' && m.paused && !m.now && !el.hasAttribute('autoplay')) { m.wait = go; m.net = 1; tell(el, 'suspend'); } else go();
};
const mStart = el => {
  const m = med(el), i = el[I]; m.open = true; mSound(el);
  if (m.rate !== 1) N.mDo(i, 3, m.rate);
  if (el.getAttribute('preload') === 'auto' || el.hasAttribute('autoplay')) N.mDo(i, 4, 1);
  if (m.rvfc.length) N.mDo(i, 5, 1);
  if (!m.paused) { N.mDo(i, 8, 1); N.mDo(i, 0, 1); }
  mHold(el);
};
const mAttach = (el, s) => {
  if (s._el) return later(el, () => mUnsupported(el, 'The media source is in use.'));
  const m = med(el), e = N.mOpen(el[I], '', false);
  if (e !== null) return later(el, () => mUnsupported(el, e));
  m.ms = s; s._el = el; s._state = 'open'; mStart(el); mTask(() => { if (s._el === el) mFire(s, 'sourceopen'); });
};
const mFail = (el, text) => {
  const m = med(el);
  if (!m.ready) return mUnsupported(el, text);
  m.err = new MediaError(/server|network|connect/i.test(text) ? 2 : 3, text); m.net = 1; mFire(el, 'error');
  mReject(takePlays(m), 'AbortError', text);
};

const mPlaying = el => { const m = med(el), l = takePlays(m); mFire(el, 'playing'); for (const p of l) p[0](); };
const mPlay = el => {
  const m = med(el), i = el[I];
  if (!m.net) mLoad(el); else if (m.wait) m.wait();
  // A media source may have grown since.
  if (m.ended) if (m.ms && m.dur < Infinity && el.currentTime < m.dur - .1) m.ended = false; else mSeek(el, 0);
  if (m.paused) {
    m.paused = false; m.auto = false; tell(el, 'play');
    if (m.ready < 3) tell(el, 'waiting'); else later(el, () => mFire(el, 'playing'));
  }
  // What comes next does not change the answer.
  if (m.ready >= 3) { const l = takePlays(m); mTask(() => { for (const p of l) p[0](); }); }
  m.auto = false;
  if (m.open) { N.mDo(i, 8, 1); N.mDo(i, 0, 1); }
  mHold(el);
};
const mPause = el => {
  const m = med(el); m.auto = false;
  if (m.paused) return;
  m.paused = true; mPlayed(el); m.mark = null;
  if (m.open) N.mDo(el[I], 0, 0);
  const l = takePlays(m); tell(el, 'timeupdate', 'pause'); mReject(l, 'AbortError', 'The play() request was interrupted by a call to pause().'); mHold(el);
};
const mSeek = (el, t) => {
  const m = med(el);
  if (!m.ready) { m.from = t; return; }
  mPlayed(el); m.mark = null; const stop = !m.paused && m.ready > 2;
  m.seeking = true; m.ended = false; m.ready = 1; t = Math.max(0, m.dur === m.dur ? Math.min(t, m.dur) : t);
  N.mDo(el[I], 1, t); if (t > 0) N.mDo(el[I], 8, 1); if (!m.paused) N.mDo(el[I], 0, 1);
  tell(el, 'seeking', ...(stop ? ['timeupdate', 'waiting'] : []));
};
// Notes which parts have been played.
const mPlayed = el => {
  const m = med(el); if (!m.open || !m.ready) return; const t = N.mNow(el[I]);
  if (m.mark !== null && t > m.mark) { const l = [[m.mark, t]]; for (let i = 0; i < m.played.length; i += 2) l.push([m.played[i], m.played[i + 1]]); l.sort((a, b) => a[0] - b[0]); const o = [l[0]]; for (const r of l.slice(1)) { const p = o[o.length - 1]; if (r[0] <= p[1] + .1) p[1] = Math.max(p[1], r[1]); else o.push(r); } m.played = o.flat(); }
  m.mark = m.paused ? null : t;
};
// Starts by itself if the page wants that and people would not be startled.
const mAuto = el => { const m = med(el); if (m.auto && m.paused && el.hasAttribute('autoplay') && m.ready >= 3 && mAllowed(m)) mPlay(el); };

const mNews = {
  known(el, m) {
    const s = N.mState(el[I]), d = m.ms ? m.ms._dur : s[1] === s[1] ? s[1] : Infinity;
    if (m.ready) { if (!m.ms) mDur(el, d); return; }
    m.dur = d; m.ready = 1; mFire(el, 'durationchange'); if (s[2]) mFire(el, 'resize'); mFire(el, 'loadedmetadata');
    if (m.from > 0) { const t = m.from; m.from = 0; mSeek(el, t); }
    mReturn(el, m);
  },
  size(el, m) { if (m.ready) mFire(el, 'resize'); },
  ready(el, m, n) {
    if (!m.ready || m.err || m.seeking) return;
    const was = m.ready; m.ready = Math.max(1, n);
    if (n >= 2 && !m.first) { m.first = true; N.mDo(el[I], 8, !m.paused || N.mNow(el[I]) > 0 || !N.image(el[I])[0] ? 1 : 0); mFire(el, 'loadeddata'); }
    if (was >= 3 && n < 3 && !m.ended && !m.seeking) { mFire(el, 'timeupdate'); if (!m.paused) mFire(el, 'waiting'); }
    if (was < 3 && n >= 3) { mFire(el, 'canplay'); if (!m.paused) mPlaying(el); }
    if (was < 4 && n >= 4) mFire(el, 'canplaythrough');
    if (n >= 3) mAuto(el);
  },
  time(el, m) { mPlayed(el); if (!m.paused) mFire(el, 'timeupdate'); },
  progress(el, m) {
    const t = N.now(), all = N.mState(el[I])[6];
    if (all && m.net === 2) { m.net = 1; mFire(el, 'progress'); mFire(el, 'suspend'); } else if (!all && t - m.told > 350) { m.net = 2; m.told = t; mFire(el, 'progress'); }
  },
  // How much is there is told together with it.
  seeked(el, m, n) {
    if (!m.seeking) return;
    const g = m.gen; m.seeking = false; m.ready = Math.max(1, n); if (N.mNow(el[I]) >= m.dur && !el.hasAttribute('loop')) m.ended = true; if (!m.paused && n >= 3) m.mark = N.mNow(el[I]);
    mFire(el, 'timeupdate'); mFire(el, 'seeked'); if (m.seeking || m.gen !== g) return; m.ready = 1; mNews.ready(el, m, n);
  },
  ended(el, m) {
    if (el.hasAttribute('loop')) { mSeek(el, 0); return; }
    mPlayed(el); m.ended = true; m.mark = null; mFire(el, 'timeupdate');
    if (!m.paused) { m.paused = true; mFire(el, 'pause'); mReject(takePlays(m), 'AbortError', 'Playback has ended.'); }
    mHold(el); mFire(el, 'ended');
  },
  failed(el, m, n, text) { N.log('warn', 'Media: ' + text); mFail(el, text); },
  gone(el, m) { if (!m.paused && !N.connected(el[I])) mPause(el); },
  frame(el, m, t) {
    const l = m.rvfc; m.rvfc = []; if (!l.length) return void N.mDo(el[I], 5, 0);
    const s = N.mState(el[I]), now = N.now(), meta = { presentationTime: now, expectedDisplayTime: now, width: s[2], height: s[3], mediaTime: t, presentedFrames: s[4] - s[5], processingDuration: 0 };
    for (const [, f] of l) try { f(now, meta); } catch (e) { report(e); }
  },
};
// Default actions of the control bar.
const mActs = { toggle(el, m) { if (m.paused) el.play().catch(() => { }); else el.pause(); }, mute(el, m) { el.muted = !m.muted; }, seek(el, m, k) { if (m.dur > 0 && isFinite(m.dur)) el.currentTime = k * m.dur; }, full(el) { (document.fullscreenElement === el ? fsLeave() : fsEnter(el, '')).catch(() => { }); } };

const HTMLMediaElement = html('HTMLMediaElement', '', { autoplay: 'b', loop: 'b', controls: 'b', defaultMuted: ['b', 'muted'], preload: 's', crossOrigin: ['n', 'crossorigin'] }, {
  get src() { const v = this.getAttribute('src'); return v === null ? '' : N.resolve(v) ?? v; }, set src(v) { this.setAttribute('src', v); mLoad(this); },
  get srcObject() { return med(this).obj; }, set srcObject(v) { if (v !== null && !(v instanceof MediaSource)) throw new TypeError('The provided value is not of a supported type'); med(this).obj = v; mLoad(this); },
  get paused() { return med(this).paused; }, get ended() { return med(this).ended; }, get duration() { return med(this).dur; }, get readyState() { return med(this).ready; }, get networkState() { return med(this).net; }, get error() { return med(this).err; }, get currentSrc() { return med(this).src; }, get seeking() { return med(this).seeking; },
  get currentTime() { const m = med(this); if (!m.ready) return m.from; const t = N.mNow(this[I]); return m.dur === m.dur ? Math.min(t, m.dur) : t; }, set currentTime(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); mSeek(this, v); },
  fastSeek(t) { this.currentTime = t; },
  get muted() { return med(this).muted; }, set muted(v) { const m = med(this); v = !!v; if (m.muted === v) return; m.muted = v; if (!v && !m.paused && !mAllowed(m)) mPause(this); mSound(this); tell(this, 'volumechange'); },
  get volume() { return med(this).vol; }, set volume(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); if (v < 0 || v > 1) throw new DOMException('The volume is outside the range [0, 1].', 'IndexSizeError'); const m = med(this); if (m.vol === v) return; m.vol = v; mSound(this); tell(this, 'volumechange'); },
  get playbackRate() { return med(this).rate; }, set playbackRate(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); if (v < 0 || v > 16 || v > 0 && v < .0625) throw new DOMException('The playback rate is not supported.', 'NotSupportedError'); const m = med(this); if (m.rate === v) return; const stop = !v || !m.rate; m.rate = v; if (m.open) { if (v) N.mDo(this[I], 3, v); if (stop) N.mDo(this[I], 0, v && !m.paused ? 1 : 0); } tell(this, 'ratechange'); },
  get defaultPlaybackRate() { return med(this).defRate; }, set defaultPlaybackRate(v) { med(this).defRate = +v; tell(this, 'ratechange'); }, get preservesPitch() { return med(this).pitch; }, set preservesPitch(v) { med(this).pitch = !!v; },
  get buffered() { const m = med(this); return new TimeRanges(m.open ? N.mRanges(this[I]) : []); }, get played() { mPlayed(this); return new TimeRanges(med(this).played); },
  get seekable() { const m = med(this), d = m.dur; if (!m.ready || !(d > 0)) return new TimeRanges([]); if (d !== Infinity) return new TimeRanges([0, d]); const l = m.ms && m.ms._live, b = N.mRanges(this[I]); return new TimeRanges(l ? [l[0], Math.max(l[1], b.length ? b[b.length - 1] : 0)] : b.length ? [0, b[b.length - 1]] : []); },
  get textTracks() {
    // Those of the <track> elements come first.
    const m = med(this), l = m.tracks || (m.tracks = new TextTrackList()), want = [...[...this.children].filter(e => e.localName === 'track').map(e => e.track), ...l._l.filter(t => !t._own)];
    if (want.length !== l._l.length || want.some((t, i) => t !== l._l[i])) { [...l._l].forEach(t => cutTrack(l, t)); want.forEach(t => addTrack(l, t)); }
    return l;
  },
  addTextTrack(k, l = '', g = '') { const t = new TextTrack(String(k), String(l), String(g)); addTrack(this.textTracks, t); return t; },
  play() {
    const m = med(this); mSync(this);
    if (m.err && m.err.code === 4 || m.none && m.net === 3) return Promise.reject(new DOMException(m.err ? m.err.message : 'The element has no supported sources.', 'NotSupportedError'));
    if (!mAllowed(m)) return Promise.reject(new DOMException('play() can only be initiated by a user gesture.', 'NotAllowedError'));
    return new Promise((...p) => { m.plays.push(p); mPlay(this); });
  },
  pause() { const m = med(this); if (!m.net) mSync(this); mPause(this); }, load() { const m = med(this); m.none = false; mLoad(this); m.now = true; }, canPlayType(t) { return ['', 'maybe', 'probably'][mCan(String(t))]; },
  getStartDate() { return new Date(NaN); },
});
for (const C of [HTMLMediaElement, HTMLMediaElement.prototype]) for (const [k, v] of Object.entries({ NETWORK_EMPTY: 0, NETWORK_IDLE: 1, NETWORK_LOADING: 2, NETWORK_NO_SOURCE: 3, HAVE_NOTHING: 0, HAVE_METADATA: 1, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, HAVE_ENOUGH_DATA: 4 })) Object.defineProperty(C, k, { value: v, enumerable: true });
// The attributes may have changed behind the back of this file.
const mSync = el => { const m = med(el), a = el.getAttribute('src'); if (a !== null ? a !== m.attr : !m.net && [...el.children].some(c => c.localName === 'source')) { m.none = false; mLoad(el); } };
addHandlers(HTMLMediaElement.prototype, ['abort', 'canplay', 'canplaythrough', 'durationchange', 'emptied', 'ended', 'error', 'loadeddata', 'loadedmetadata', 'loadstart', 'pause', 'play', 'playing', 'progress', 'ratechange', 'seeked', 'seeking', 'stalled', 'suspend', 'timeupdate', 'volumechange', 'waiting']);
html('HTMLVideoElement', 'video', { poster: 'u', playsInline: 'b', disablePictureInPicture: 'b' }, {
  get videoWidth() { const m = med(this); return m.ready ? N.mState(this[I])[2] : 0; }, get videoHeight() { const m = med(this); return m.ready ? N.mState(this[I])[3] : 0; },
  get width() { return parseInt(this.getAttribute('width')) || 0; }, set width(v) { this.setAttribute('width', v); }, get height() { return parseInt(this.getAttribute('height')) || 0; }, set height(v) { this.setAttribute('height', v); },
  getVideoPlaybackQuality() { const s = med(this).open ? N.mState(this[I]) : []; return { creationTime: N.now(), totalVideoFrames: s[4] || 0, droppedVideoFrames: s[5] || 0, corruptedVideoFrames: 0 }; },
  requestVideoFrameCallback(f) { const m = med(this); m.rvfc.push([++m.no, f]); if (m.open) N.mDo(this[I], 5, 1); return m.no; }, cancelVideoFrameCallback(i) { const m = med(this); m.rvfc = m.rvfc.filter(x => x[0] !== i); },
}, HTMLMediaElement);
html('HTMLAudioElement', 'audio', null, null, HTMLMediaElement); html('HTMLTrackElement', 'track', { src: 'u', kind: 's', srclang: 's', label: 's', default: 'b' }, {
  // Subtitles in files are not loaded: the track is there, switched off and without cues.
  get track() { if (!this._track) { hide(this, '_track', Object.assign(new TextTrack(this.getAttribute('kind') || 'subtitles', this.label, this.srclang), { mode: 'disabled' })); hide(this._track, '_own', true); } return this._track; }, get readyState() { return 0; },
});

// ---------------------------------------------------------------- media sources

const msUrls = new Map(); let sbNo = 0;
const msState = (ok, text) => { if (!ok) throw new DOMException(text, 'InvalidStateError'); };
const msReopen = s => { if (s._state !== 'ended') return; s._state = 'open'; N.mDo(s._el[I], 7, 0); mTask(() => mFire(s, 'sourceopen')); };
const msDuration = (s, d) => { if (Object.is(s._dur, d)) return; s._dur = d; const el = s._el; if (!el) return; N.mDo(el[I], 6, d); if (med(el).ready) mTask(() => { if (s._el === el) mDur(el, s._dur); }); };
const msEnd = (s, why) => {
  s._state = 'ended'; mTask(() => mFire(s, 'sourceended')); const el = s._el;
  if (why) return mTask(() => { if (s._el === el) why === 'network' ? mFail(el, 'The page reported a network error.') : mFail(el, 'The page reported data that cannot be decoded.'); });
  const e = N.mState(el[I])[7]; if (e > 0) msDuration(s, e); N.mDo(el[I], 7, 1);
};
// A page that takes a format that it was told to avoid still gets it.
const msCan = t => /^(video|audio)\/(mp4|webm)/i.test(t.trim()) && mCan(t) > (/codecs/i.test(t) ? 1 : 0);
class MediaSource extends EventTarget {
  constructor() { super(); hide(this, '_state', 'closed'); hide(this, '_dur', NaN); hide(this, '_el', null); hide(this, '_live', null); hide(this, 'sourceBuffers', new SourceBufferList()); hide(this, 'activeSourceBuffers', new SourceBufferList()); }
  get readyState() { return this._state; } get duration() { return this._state === 'closed' ? NaN : this._dur; }
  set duration(v) { v = +v; if (!(v >= 0)) throw new TypeError('The duration is not valid.'); msState(this._state === 'open' && !this.sourceBuffers._l.some(b => b._busy), 'The media source is not open or a buffer is updating.'); msDuration(this, v); }
  addSourceBuffer(t) {
    t = String(t); if (!t) throw new TypeError('The type is empty.');
    if (!msCan(t)) throw new DOMException(`The type '${t}' is not supported.`, 'NotSupportedError');
    msState(this._state === 'open', 'The media source is not open.');
    const b = mk(SourceBuffer, this, ++sbNo);
    if (!N.msAdd(this._el[I], b._id, t)) throw new DOMException('No more buffers of this kind can be added.', 'QuotaExceededError');
    addBuf(this.sourceBuffers, b); addBuf(this.activeSourceBuffers, b); mTask(() => mFire(this.sourceBuffers, 'addsourcebuffer')); return b;
  }
  removeSourceBuffer(b) { if (!cutBuf(this.sourceBuffers, b)) throw new DOMException('The buffer is not in this media source.', 'NotFoundError'); cutBuf(this.activeSourceBuffers, b); if (b._busy) sbStop(b); b._gone = true; if (this._el) N.msDrop(this._el[I], b._id); mTask(() => mFire(this.sourceBuffers, 'removesourcebuffer')); }
  endOfStream(why) { msState(this._state === 'open' && !this.sourceBuffers._l.some(b => b._busy), 'The media source is not open or a buffer is updating.'); msEnd(this, why); }
  setLiveSeekableRange(a, b) { msState(this._state === 'open', 'The media source is not open.'); if (!(a >= 0 && a <= b)) throw new TypeError('The range is not valid.'); this._live = [+a, +b]; } clearLiveSeekableRange() { msState(this._state === 'open', 'The media source is not open.'); this._live = null; }
  static isTypeSupported(t) { t = String(t); return msCan(t) && !N.mAvoid(t); }
}
addHandlers(MediaSource.prototype, ['sourceopen', 'sourceended', 'sourceclose']);
const mk = (C, ...a) => { mk.ok = true; try { return new C(...a); } finally { mk.ok = false; } };
const sbStop = b => { b._turn++; b._busy = false; mTask(() => { mFire(b, 'abort'); mFire(b, 'updateend'); }); };
// Runs `f` as the asynchronous part of a change.
const sbWork = (b, f) => {
  const turn = ++b._turn, s = b._ms; b._busy = true; const e = f();
  mTask(() => { if (b._turn === turn) mFire(b, 'updatestart'); });
  mTask(() => { if (b._turn !== turn) return; b._busy = false; mFire(b, e ? 'error' : 'update'); mFire(b, 'updateend'); if (e) { N.log('warn', 'SourceBuffer: ' + e); if (s._state === 'open') msEnd(s, 'decode'); } });
};
class SourceBuffer extends EventTarget {
  constructor(s, i) { if (!mk.ok) throw new TypeError('Illegal constructor'); super(); for (const [k, v] of Object.entries({ _ms: s, _id: i, _busy: false, _gone: false, _turn: 0, _off: 0, _a: 0, _z: Infinity, _mode: 'segments' })) hide(this, k, v); }
  _ok() { msState(!this._gone && !this._busy, this._gone ? 'The buffer has been removed.' : 'The buffer is still updating.'); return this._ms._el[I]; }
  get updating() { return this._busy; } get buffered() { msState(!this._gone, 'The buffer has been removed.'); return new TimeRanges(this._ms._el ? N.msRanges(this._ms._el[I], this._id) : []); }
  get mode() { return this._mode; } set mode(v) { if (v !== 'segments' && v !== 'sequence') return; const n = this._ok(); msReopen(this._ms); if (v !== this._mode) N.msReset(n, this._id, NaN); this._mode = v; }
  get timestampOffset() { return this._off; } set timestampOffset(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); const n = this._ok(); msReopen(this._ms); if (this._mode === 'sequence') N.msReset(n, this._id, v); this._off = v; }
  get appendWindowStart() { return this._a; } set appendWindowStart(v) { this._ok(); v = +v; if (!(v >= 0 && v < this._z)) throw new TypeError('The window is not valid.'); this._a = v; }
  get appendWindowEnd() { return this._z; } set appendWindowEnd(v) { this._ok(); v = +v; if (!(v > this._a)) throw new TypeError('The window is not valid.'); this._z = v; }
  appendBuffer(d) {
    if (!(d instanceof ArrayBuffer || ArrayBuffer.isView(d))) throw new TypeError("parameter 1 is not of type 'ArrayBuffer' or 'ArrayBufferView'");
    const n = this._ok(), s = this._ms, u = bytes(d); msState(!med(s._el).err, 'The element has an error.'); msReopen(s);
    if (!N.msRoom(n, this._id, u.length)) throw new DOMException('The buffer is full.', 'QuotaExceededError');
    sbWork(this, () => {
      const e = u.length ? N.msAppend(n, this._id, u, this._off, this._a, this._z, this._mode === 'sequence') : null;
      if (e !== null) return e;
      if (this._mode === 'sequence') this._off = N.msShift(n, this._id) ?? this._off;
      if (s._dur !== s._dur) { const t = N.msDur(n, this._id); if (t !== null) msDuration(s, t); }
      if (s._dur < Infinity) { const r = N.msRanges(n, this._id), z = r[r.length - 1]; if (z > s._dur) msDuration(s, z); }
    });
  }
  remove(a, z) { a = +a; z = +z; const n = this._ok(); if (!(a >= 0 && z > a)) throw new TypeError('The range is not valid.'); msReopen(this._ms); sbWork(this, () => { N.msErase(n, this._id, a, z); }); }
  abort() { const s = this._ms; msState(!this._gone && s._state === 'open', 'The media source is not open.'); if (this._busy) sbStop(this); N.msReset(s._el[I], this._id, NaN); this._a = 0; this._z = Infinity; }
  changeType(t) { const n = this._ok(); t = String(t); if (!msCan(t)) throw new DOMException(`The type '${t}' is not supported.`, 'NotSupportedError'); msReopen(this._ms); N.msType(n, this._id, String(t)); }
}
addHandlers(SourceBuffer.prototype, ['updatestart', 'update', 'updateend', 'error', 'abort']);
const mediaCapabilities = { decodingInfo: async c => {
  if (!c || !c.video && !c.audio) throw new TypeError('The configuration has neither video nor audio.');
  // Decryption is not available, and the page must hear that before it relies on it.
  if (c.keySystemConfiguration || c.video && c.type === 'media-source' && N.mAvoid(String(c.video.contentType))) return { supported: false, smooth: false, powerEfficient: false, keySystemAccess: null, configuration: c };
  const v = c.video ? N.mSmooth(String(c.video.contentType), +c.video.width || 0, +c.video.height || 0, +c.video.framerate || 0) : [true, true], a = c.audio ? N.mSmooth(String(c.audio.contentType), 0, 0, 0) : [true, true], ok = v[0] && a[0];
  return { supported: ok, smooth: ok && v[1], powerEfficient: ok && !c.video, keySystemAccess: null, configuration: c };
}, encodingInfo: async c => ({ supported: false, smooth: false, powerEfficient: false, configuration: c }) };
def(G, { MediaError, TimeRanges, TextTrack, TextTrackCue, VTTCue, TextTrackList, MediaSource, SourceBuffer, SourceBufferList });
