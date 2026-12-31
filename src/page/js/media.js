// Media elements and media sources. Decoding and time live on the native side; here are the states
// and events that pages see, in the order that the HTML standard asks for.
const M = secret('media');
class MediaError { constructor(c, m) { hide(this, '_c', c); hide(this, '_t', m); } get code() { return this._c; } get message() { return this._t; } }
[MediaError, MediaError.prototype].forEach(o => ['ABORTED', 'NETWORK', 'DECODE', 'SRC_NOT_SUPPORTED'].forEach((k, i) => Object.defineProperty(o, 'MEDIA_ERR_' + k, { value: i + 1, enumerable: true })));
class TimeRanges {
  constructor(l) { hide(this, '_l', l); } get length() { return this._l.length / 2; }
  _at(i, k) { i >>>= 0; if (i >= this.length) throw new DOMException('The index is not in the allowed range.', 'IndexSizeError'); return this._l[2 * i + k]; } start(i) { return this._at(i, 0); } end(i) { return this._at(i, 1); }
}
class TextTrackCue extends EventTarget { get track() { return null; } constructor(a, b, t) { super(); this._startTime = a; this._endTime = b; hide(this, '_t', t); this._id = ''; this._pauseOnExit = false; } }
class VTTCue extends TextTrackCue { constructor(a, b, t) { super(a, b, t); assignTo(this, { text: String(t), vertical: '', snapToLines: true, line: 'auto', lineAlign: 'start', position: 'auto', positionAlign: 'auto', size: 100, align: 'center', region: null }); } }
class TextTrack extends EventTarget { constructor(k, l, g) { super(); hide(this, '_c', []); assignTo(this, { kind: k, label: l, language: g, id: '' }); hide(this, '_md', 'hidden'); } get mode() { return this._md; } set mode(v) { if (v === 'disabled' || v === 'hidden' || v === 'showing') this._md = v; } get cues() { return this.mode === 'disabled' ? null : this._c; } get activeCues() { return this.mode === 'disabled' ? null : []; } addCue(c) { this._c.push(c); } removeCue(c) { const i = this._c.indexOf(c); if (i < 0) throw new DOMException('The cue is not in this track.', 'NotFoundError'); this._c.splice(i, 1); } }
// A list with numbered members that tells when one comes or goes.
const mList = C => { const add = (l, x) => { l._l.push(x); l[l._l.length - 1] = x; }, cut = (l, x) => { const i = l._l.indexOf(x); if (i < 0) return false; delete l[l._l.length - 1]; l._l.splice(i, 1); l._l.forEach((y, k) => { l[k] = y; }); return true; }; def(C.prototype, { get length() { return this._l.length; }, [Symbol.iterator]() { return this._l[Symbol.iterator](); } }); return [add, cut]; };
class TextTrackList extends EventTarget { constructor() { super(); hide(this, '_l', []); } getTrackById(i) { return this._l.find(t => t.id === i) || null; } }
addHandlers(TextTrack.prototype, ['cuechange']); addHandlers(TextTrackCue.prototype, ['enter', 'exit']);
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
const med = el => el[M] || (hide(el, M, { net: 0, ready: 0, paused: true, ended: false, seeking: false, vol: 1, muted: el.hasAttribute('muted'), rate: 1, defRate: 1, pitch: true, plays: [], auto: true, err: null, open: false, wait: null, src: '', attr: null, obj: null, ms: null, live: null, gen: 0, from: 0, dur: NaN, played: [], mark: null, first: false, rvfc: [], no: 0, told: 0 }), el[M]);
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
  if (m.live) { m.live._ms.els.delete(el); m.live = null; }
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
  assignTo(m, { rate: m.defRate, err: null, auto: true, net: 3, wait: null, now: false, first: false, attr: el.getAttribute('src') });
  mHold(el);
  const g = m.gen;
  queueMicrotask(() => { if (m.gen === g) mSelect(el); });
};
const mSelect = el => {
  const m = med(el);
  if (m.obj === null && m.attr === null && ![...el.children].some(c => c.localName === 'source')) { m.net = 0; return; }
  m.net = 2; tell(el, 'loadstart');
  if (m.obj !== null) { if (m.obj instanceof MediaSource) return mAttach(el, m.obj); m.live = m.obj; m.live._ms.els.add(el); return mLives(el); }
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
// Goes on with the tracks that a stream has now. One without any waits for the first, and has ended when all of them have.
const mLives = el => {
  const m = med(el), l = m.live ? [...m.live._ms.l].filter(t => !t._mt.over) : [];
  if (!l.length) { if (m.live && m.open && !m.ended) later(el, () => { if (m.live && ![...m.live._ms.l].some(t => !t._mt.over)) mNews.ended(el, m); }); if (m.open) N.mLive(el[I], []); return; }
  // It begins anew once there is something again.
  if (m.open && m.ended) { if (m.auto || el.hasAttribute('autoplay')) mLoad(el); return; }
  const e = N.mLive(el[I], l.map(strTap)); if (e !== null) return later(el, () => mUnsupported(el, e)); if (!m.open) mStart(el);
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
  if (m.ended && !m.live) if (m.ms && m.dur < Infinity && el.currentTime < m.dur - .1) m.ended = false; else mSeek(el, 0);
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
  const m = med(el); if (m.live) return;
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
    m.dur = d; m.ready = 1; if (m.live) m.net = 1; mFire(el, 'durationchange'); if (s[2]) mFire(el, 'resize'); mFire(el, 'loadedmetadata');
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
    // Whoever has jumped since then hears of the jump first. If it is at its end again, that is told as well.
    if (m.seeking) return;
    if (el.hasAttribute('loop') && !m.live) { mSeek(el, 0); return; }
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

const HTMLMediaElement = html('HTMLMediaElement', '', { autoplay: 'b', loop: 'b', controls: 'b', defaultMuted: ['b', 'muted'], preload: ['e', 'preload', 'metadata', 'none metadata auto'] }, {
  get src() { const v = this.getAttribute('src'); return v === null ? '' : N.resolve(v) ?? v; }, set src(v) { this.setAttribute('src', v); mLoad(this); },
  get srcObject() { return med(this).obj; }, set srcObject(v) { if (v !== null && !(v instanceof MediaSource || v instanceof MediaStream)) throw new TypeError('The provided value is not of a supported type'); med(this).obj = v; mLoad(this); },
  get paused() { return med(this).paused; }, get ended() { return med(this).ended; }, get duration() { return med(this).dur; }, get readyState() { return med(this).ready; }, get networkState() { return med(this).net; }, get error() { return med(this).err; }, get currentSrc() { return med(this).src; }, get seeking() { return med(this).seeking; },
  get currentTime() { const m = med(this); if (!m.ready) return m.from; const t = N.mNow(this[I]); return m.dur === m.dur ? Math.min(t, m.dur) : t; }, set currentTime(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); mSeek(this, v); },
  fastSeek(t) { this.currentTime = t; },
  get muted() { return med(this).muted; }, set muted(v) { const m = med(this); v = !!v; if (m.muted === v) return; m.muted = v; if (!v && !m.paused && !mAllowed(m)) mPause(this); mSound(this); tell(this, 'volumechange'); },
  get volume() { return med(this).vol; }, set volume(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); if (v < 0 || v > 1) throw new DOMException('The volume is outside the range [0, 1].', 'IndexSizeError'); const m = med(this); if (m.vol === v) return; m.vol = v; mSound(this); tell(this, 'volumechange'); },
  get playbackRate() { return med(this).rate; }, set playbackRate(v) { v = +v; if (!isFinite(v)) throw new TypeError('The provided double value is non-finite.'); if (v < 0 || v > 16 || v > 0 && v < .0625) throw new DOMException('The playback rate is not supported.', 'NotSupportedError'); const m = med(this); if (m.rate === v) return; const stop = !v || !m.rate; m.rate = v; if (m.open) { if (v) N.mDo(this[I], 3, v); if (stop) N.mDo(this[I], 0, v && !m.paused ? 1 : 0); } tell(this, 'ratechange'); },
  get defaultPlaybackRate() { return med(this).defRate; }, set defaultPlaybackRate(v) { med(this).defRate = +v; tell(this, 'ratechange'); }, get preservesPitch() { return med(this).pitch; }, set preservesPitch(v) { med(this).pitch = !!v; },
  get buffered() { const m = med(this); return new TimeRanges(m.open ? N.mRanges(this[I]) : []); }, get played() { mPlayed(this); return new TimeRanges(med(this).played); },
  get seekable() { const m = med(this), d = m.dur; if (!m.ready || m.live || !(d > 0)) return new TimeRanges([]); if (d !== Infinity) return new TimeRanges([0, d]); const l = m.ms && m.ms._live, b = N.mRanges(this[I]); return new TimeRanges(l ? [l[0], Math.max(l[1], b.length ? b[b.length - 1] : 0)] : b.length ? [0, b[b.length - 1]] : []); },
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
html('HTMLVideoElement', 'video', { poster: 'u', width: 'w', height: 'w', playsInline: 'b', disablePictureInPicture: 'b' }, {
  get videoWidth() { const m = med(this); return m.ready ? N.mState(this[I])[2] : 0; }, get videoHeight() { const m = med(this); return m.ready ? N.mState(this[I])[3] : 0; },
    getVideoPlaybackQuality() { const s = med(this).open ? N.mState(this[I]) : []; return { creationTime: N.now(), totalVideoFrames: s[4] || 0, droppedVideoFrames: s[5] || 0, corruptedVideoFrames: 0 }; },
  requestVideoFrameCallback(f) { const m = med(this); m.rvfc.push([++m.no, f]); if (m.open) N.mDo(this[I], 5, 1); return m.no; }, cancelVideoFrameCallback(i) { const m = med(this); m.rvfc = m.rvfc.filter(x => x[0] !== i); },
}, HTMLMediaElement);
html('HTMLAudioElement', 'audio', null, null, HTMLMediaElement); html('HTMLTrackElement', 'track', { src: 'u', kind: ['e', 'kind', 'subtitles', 'subtitles captions descriptions chapters metadata', 'metadata'], srclang: 's', label: 's', default: 'b' }, {
  // Subtitles in files are not loaded: the track is there, switched off and without cues.
  get track() { if (!this._track) { hide(this, '_track', assignTo(new TextTrack(this.kind, this.label, this.srclang), { mode: 'disabled' })); hide(this._track, '_own', true); } return this._track; }, get readyState() { return 0; },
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
  constructor() { super(); hide(this, '_state', 'closed'); hide(this, '_dur', NaN); hide(this, '_el', null); hide(this, '_live', null); this._sourceBuffers = new SourceBufferList(); this._activeSourceBuffers = new SourceBufferList(); }
  get readyState() { return this._state; } get duration() { return this._state === 'closed' ? NaN : this._dur; }
  set duration(v) { v = +v; if (!(v >= 0)) throw new TypeError('The duration is not valid.'); msState(this._state === 'open' && !this._sourceBuffers._l.some(b => b._busy), 'The media source is not open or a buffer is updating.'); msDuration(this, v); }
  addSourceBuffer(t) {
    t = String(t); if (!t) throw new TypeError('The type is empty.');
    if (!msCan(t)) throw new DOMException(`The type '${t}' is not supported.`, 'NotSupportedError');
    msState(this._state === 'open', 'The media source is not open.');
    const b = mk(SourceBuffer, this, ++sbNo);
    if (!N.msAdd(this._el[I], b._id, t)) throw new DOMException('No more buffers of this kind can be added.', 'QuotaExceededError');
    addBuf(this._sourceBuffers, b); addBuf(this._activeSourceBuffers, b); mTask(() => mFire(this._sourceBuffers, 'addsourcebuffer')); return b;
  }
  removeSourceBuffer(b) { if (!cutBuf(this._sourceBuffers, b)) throw new DOMException('The buffer is not in this media source.', 'NotFoundError'); cutBuf(this._activeSourceBuffers, b); if (b._busy) sbStop(b); b._gone = true; if (this._el) N.msDrop(this._el[I], b._id); mTask(() => mFire(this._sourceBuffers, 'removesourcebuffer')); }
  endOfStream(why) { msState(this._state === 'open' && !this._sourceBuffers._l.some(b => b._busy), 'The media source is not open or a buffer is updating.'); msEnd(this, why); }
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
  constructor(s, i) { if (!mk.ok) throw new TypeError('Illegal constructor'); super(); def(this, { _ms: s, _id: i, _busy: false, _gone: false, _turn: 0, _off: 0, _a: 0, _z: Infinity, _mode: 'segments' }); }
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

// ---------------------------------------------------------------- Web Audio API
// The graph, its parameters and all sound are native (media/webaudio.rs). Here are the things that a page has in its hands,
// which know the native ones by number: `[WA]` has the context `c`, the number `n` and what script can read.
const WA = secret('audio'), waKey = {};
// The contexts that can still tell something, and what is being decoded.
const waAll = new Map(), waDecoding = new Map();
let waBufNo = 0, waOver = false;
// What nobody has any more is taken out of the graph as soon as it is silent.
const waLost = new FinalizationRegistry(([c, n]) => { if (n) N.waLeave(c, n); else N.waClose(c); });
const waNo = (name, text) => { throw new DOMException(text, name); };
const waReal = v => { v = Number(v); if (!Number.isFinite(v)) throw new TypeError('The provided double value is non-finite.'); return v; };
const waSingle = v => { v = Math.fround(Number(v)); if (!Number.isFinite(v)) throw new TypeError('The provided float value is non-finite.'); return v; };
const waAfter = (v, what = 'The time') => { v = waReal(v); if (v < 0) throw new RangeError(`${what} (${v}) must not be negative.`); return v; };
const waOneOf = (l, v, what) => { v = String(v); if (!l.includes(v)) throw new TypeError(`The provided value '${v}' is not a valid enum value of type ${what}.`); return v; };
const waDict = (o, what) => { if (o === undefined || o === null) return {}; if (typeof o !== 'object' && typeof o !== 'function') throw new TypeError(`${what}: The provided value is not an object.`); return o; };
const waFloats = v => { const l = Array.from(v), r = new Float32Array(l.length); for (let i = 0; i < l.length; i++) r[i] = waSingle(l[i]); return r; };
const waIsRate = v => v >= 3000 && v <= 768000;
const WA_MOST = 3.4028234663852886e38, WA_CENTS = 153600, waModes = ['max', 'clamped-max', 'explicit'], waWays = ['speakers', 'discrete'];

class AudioParam {
  constructor(...of) { const [k, s] = of; if (k !== waKey) throw new TypeError('Illegal constructor'); hide(this, WA, s); }
  get value() { const s = this[WA]; return N.waParamGet(s.c.id, s.n, s.i) ?? s.def; }
  set value(v) { const s = this[WA]; v = waSingle(v); if (!N.waParamSet(s.c.id, s.n, s.i, v)) waNo('NotSupportedError', 'The value is given by a curve now.'); }
  get automationRate() { return this[WA].rate; }
  set automationRate(v) {
    const s = this[WA]; v = String(v); if (v !== 'a-rate' && v !== 'k-rate') return;
    if (s.fixed && v !== s.rate) waNo('InvalidStateError', `The automationRate of this parameter is always '${s.rate}'.`);
    s.rate = v; N.waParamSlow(s.c.id, s.n, s.i, v === 'k-rate');
  }
  get defaultValue() { return this[WA].def; }
  get minValue() { return this[WA].min; }
  get maxValue() { return this[WA].max; }
  setValueAtTime(value, startTime) { return waPlan(this, 0, waSingle(value), waAfter(startTime)); }
  linearRampToValueAtTime(value, endTime) { return waPlan(this, 1, waSingle(value), waAfter(endTime)); }
  exponentialRampToValueAtTime(value, endTime) {
    value = waSingle(value); endTime = waReal(endTime);
    if (value === 0) throw new RangeError('The value must not be 0.');
    return waPlan(this, 2, value, waAfter(endTime));
  }
  setTargetAtTime(target, startTime, timeConstant) { target = waSingle(target); startTime = waReal(startTime); timeConstant = waSingle(timeConstant); return waPlan(this, 3, target, waAfter(startTime), waAfter(timeConstant, 'The time constant')); }
  setValueCurveAtTime(values, startTime, duration) {
    const s = this[WA], l = waFloats(values); startTime = waReal(startTime); duration = waReal(duration);
    if (l.length < 2) waNo('InvalidStateError', 'A curve has to have at least 2 values.');
    waAfter(startTime); if (duration <= 0) throw new RangeError('The duration must be more than 0.');
    if (!N.waParamCurve(s.c.id, s.n, s.i, startTime, duration, l.buffer)) waNo('NotSupportedError', 'The curve overlaps something else.');
    return this;
  }
  cancelScheduledValues(cancelTime) { return waPlan(this, 4, 0, waAfter(cancelTime)); }
  cancelAndHoldAtTime(cancelTime) { return waPlan(this, 5, 0, waAfter(cancelTime)); }
}
const waPlan = (p, kind, v, t, x = 0) => { const s = p[WA]; if (!N.waParamPlan(s.c.id, s.n, s.i, kind, v, t, x)) waNo('NotSupportedError', 'This overlaps a curve.'); return p; };
// The parameters of a kind of node: name, what they are by themselves, the least, the most, and 1 if one value counts for
// a piece at a time and nobody can change that.
const waParams = (c, n, l, o) => l.map(([name, def, min, max, slow], i) => new AudioParam(waKey, { c, n, i, def: Math.fround(def), min: Math.fround(min), max: Math.fround(max), rate: slow ? 'k-rate' : 'a-rate', fixed: slow || o }));
const waWide = (name, def) => [name, def, -WA_MOST, WA_MOST];

class AudioNode extends EventTarget {
  // `how` has the number of the native kind, two numbers for it, the parameters `p`, how many inputs and outputs it has, how it
  // takes channels, and `no`, which says what a page cannot set. `o` are the options.
  constructor(...of) {
    const [k, ctx, kind, how, o] = of; if (k !== waKey) throw new TypeError('Illegal constructor');
    super();
    const c = ctx[WA], { a = 0, b = 0, p = [], ins = 1, outs = 1, count = 2, mode = 'max', way = 'speakers', no } = how;
    const n = typeof kind === 'function' ? kind(c) : N.waNode(c.id, kind, a, b, ...p.flatMap(([name, def, min, max, slow]) => [o[name] === undefined ? def : waSingle(o[name]), def, min, max, slow ? 1 : 0]));
    if (!n) waNo('NotSupportedError', 'There is no room for such a node.');
    const s = { c, n, ins, outs, count, mode, way, no, p: {} };
    hide(this, WA, s); waParams(c, n, p).forEach((x, i) => { s.p[p[i][0]] = x; });
    if (count !== 2) N.waPut(c.id, n, 0, count);
    if (mode !== 'max') N.waPut(c.id, n, 1, waModes.indexOf(mode));
    if (way !== 'speakers') N.waPut(c.id, n, 2, 1);
    if (o.channelCount !== undefined) this.channelCount = o.channelCount;
    if (o.channelCountMode !== undefined) this.channelCountMode = waOneOf(waModes, o.channelCountMode, 'ChannelCountMode');
    if (o.channelInterpretation !== undefined) this.channelInterpretation = waOneOf(waWays, o.channelInterpretation, 'ChannelInterpretation');
    waLost.register(this, [c.id, n]);
  }
  get context() { return this[WA].c.self; }
  get numberOfInputs() { return this[WA].ins; }
  get numberOfOutputs() { return this[WA].outs; }
  get channelCount() { return this[WA].count; }
  set channelCount(v) {
    const s = this[WA]; v = v >>> 0;
    if (s.no) s.no(s, 'count', v);
    if (v < 1 || v > 32) waNo('NotSupportedError', `The channel count provided (${v}) is outside the range [1, 32].`);
    s.count = v; N.waPut(s.c.id, s.n, 0, v);
  }
  get channelCountMode() { return this[WA].mode; }
  set channelCountMode(v) { const s = this[WA]; v = String(v); if (!waModes.includes(v)) return; if (s.no) s.no(s, 'mode', v); s.mode = v; N.waPut(s.c.id, s.n, 1, waModes.indexOf(v)); }
  get channelInterpretation() { return this[WA].way; }
  set channelInterpretation(v) { const s = this[WA]; v = String(v); if (!waWays.includes(v)) return; if (s.no) s.no(s, 'way', v); s.way = v; N.waPut(s.c.id, s.n, 2, waWays.indexOf(v)); }
  connect(destination, output = 0, input = 0) {
    
    const s = this[WA], param = destination instanceof AudioParam, d = (param || destination instanceof AudioNode) && destination[WA];
    if (!d) throw new TypeError("Failed to execute 'connect' on 'AudioNode': Overload resolution failed.");
    output = output >>> 0; input = input >>> 0;
    if (output >= s.outs) waNo('IndexSizeError', `The output index (${output}) is outside the range [0, ${s.outs}).`);
    if (d.c !== s.c) waNo('InvalidAccessError', 'The destination belongs to another audio context.');
    if (!param && input >= d.ins) waNo('IndexSizeError', `The input index (${input}) is outside the range [0, ${d.ins}).`);
    if (!N.waConnect(s.c.id, s.n, output, d.n, param ? d.i : input, param)) waNo('NotSupportedError', 'There is no room for more connections.');
    if (!param) return destination;
  }
  disconnect(...how) {
    const s = this[WA], [destination, output, input] = how, l = how.length, off = (out, to, at, param) => N.waDisconnect(s.c.id, s.n, out, to, at, param);
    const out = v => { v = v >>> 0; if (v >= s.outs) waNo('IndexSizeError', `The output index (${v}) is outside the range [0, ${s.outs}).`); return v; };
    if (!l) return void off(-1, -1, -1, false);
    const param = destination instanceof AudioParam, d = (param || destination instanceof AudioNode) && destination[WA];
    if (!d) { if (l > 1) throw new TypeError("Failed to execute 'disconnect' on 'AudioNode': Overload resolution failed."); return void off(out(destination), -1, -1, false); }
    const from = l > 1 ? out(output) : -1; let at = param ? d.i : -1;
    if (l > 2 && !param) { at = input >>> 0; if (at >= d.ins) waNo('IndexSizeError', `The input index (${at}) is outside the range [0, ${d.ins}).`); }
    if (d.c !== s.c || !off(from, d.n, at, param)) waNo('InvalidAccessError', 'The given destination is not connected.');
  }
}
// What some nodes do not let a page set.
const waTwo = (s, k, v) => { if (k === 'count' && v > 2) waNo('NotSupportedError', `The channel count (${v}) must not be more than 2.`); if (k === 'mode' && v === 'max') waNo('NotSupportedError', "The channelCountMode must not be 'max'."); };
const waAlways = (s, k, v) => { if (v !== s[k]) waNo('InvalidStateError', 'This cannot be changed for such a node.'); };
const waOnly = (s, k, v) => { if (k !== 'way') waAlways(s, k, v); };
const waCheck = (l, name) => { if (!(l[0] instanceof BaseAudioContext)) throw new TypeError(`Failed to construct '${name}': parameter 1 is not of type 'BaseAudioContext'.`); return waDict(l[1], `Failed to construct '${name}'`); };

class AudioDestinationNode extends AudioNode {
  constructor(...of) { const [k, ctx, count, most, no] = of; super(k, ctx, () => 1, { outs: 0, count, mode: 'explicit', no }, {}); this[WA].most = most; }
  get maxChannelCount() { return this[WA].most; }
}
class AudioListener { constructor(...of) { const [k, c] = of; if (k !== waKey) throw new TypeError('Illegal constructor'); hide(this, WA, waParams(c, 2, [0, 0, 0, 0, 0, -1, 0, 1, 0].map(v => waWide('', v)))); } }
['positionX', 'positionY', 'positionZ', 'forwardX', 'forwardY', 'forwardZ', 'upX', 'upY', 'upZ'].forEach((k, i) => def(AudioListener.prototype, Object.defineProperty({}, k, { get() { return this[WA][i]; }, enumerable: true, configurable: true })));
def(AudioListener.prototype, {
  setPosition(x, y, z) { [x, y, z].map(waSingle).forEach((v, i) => { this[WA][i].value = v; }); },
  setOrientation(x, y, z, xUp, yUp, zUp) { [x, y, z, xUp, yUp, zUp].map(waSingle).forEach((v, i) => { this[WA][3 + i].value = v; }); },
});
const waHas = (C, l) => { for (const k of l.split(' ')) def(C.prototype, Object.defineProperty({}, k, { get() { return this[WA].p[k]; }, enumerable: true, configurable: true })); };

class GainNode extends AudioNode { constructor(context, options = undefined) { const o = waCheck(arguments, 'GainNode'); super(waKey, context, 1, { p: [waWide('gain', 1)] }, o); } }
waHas(GainNode, 'gain');
class StereoPannerNode extends AudioNode { constructor(context, options = undefined) { const o = waCheck(arguments, 'StereoPannerNode'); super(waKey, context, 2, { p: [['pan', 0, -1, 1]], mode: 'clamped-max', no: waTwo }, o); } }
waHas(StereoPannerNode, 'pan');

const waDistances = ['linear', 'inverse', 'exponential'], waModels = ['equalpower', 'HRTF'], waPlace = ['refDistance', 'maxDistance', 'rolloffFactor', 'coneInnerAngle', 'coneOuterAngle', 'coneOuterGain'];
class PannerNode extends AudioNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'PannerNode');
    super(waKey, context, 3, { p: [waWide('positionX', 0), waWide('positionY', 0), waWide('positionZ', 0), waWide('orientationX', 1), waWide('orientationY', 0), waWide('orientationZ', 0)], mode: 'clamped-max', no: waTwo }, o);
    Object.assign(this[WA], { model: 'equalpower', far: 'inverse', set: [1, 10000, 1, 360, 360, 0] });
    if (o.panningModel !== undefined) this.panningModel = waOneOf(waModels, o.panningModel, 'PanningModelType');
    if (o.distanceModel !== undefined) this.distanceModel = waOneOf(waDistances, o.distanceModel, 'DistanceModelType');
    for (const k of waPlace) if (o[k] !== undefined) this[k] = o[k];
  }
  get panningModel() { return this[WA].model; }
  set panningModel(v) { v = String(v); if (waModels.includes(v)) this[WA].model = v; }
  get distanceModel() { return this[WA].far; }
  set distanceModel(v) { const s = this[WA]; v = String(v); if (!waDistances.includes(v)) return; s.far = v; N.waPut(s.c.id, s.n, 3, waDistances.indexOf(v)); }
  setPosition(x, y, z) { const { p } = this[WA]; [x, y, z].map(waSingle).forEach((v, i) => { p[['positionX', 'positionY', 'positionZ'][i]].value = v; }); }
  setOrientation(x, y, z) { const { p } = this[WA]; [x, y, z].map(waSingle).forEach((v, i) => { p[['orientationX', 'orientationY', 'orientationZ'][i]].value = v; }); }
}
waHas(PannerNode, 'positionX positionY positionZ orientationX orientationY orientationZ');
waPlace.forEach((k, i) => prop(PannerNode.prototype, k, Object.getOwnPropertyDescriptor({ get [k]() { return this[WA].set[i]; } }, k).get, Object.getOwnPropertyDescriptor({ set [k](v) {
  const s = this[WA]; v = waReal(v);
  if (i < 3 && (v < 0 || i === 1 && v === 0)) throw new RangeError(`The value ${v} is not allowed for ${k}.`);
  if (i === 5 && !(v >= 0 && v <= 1)) waNo('InvalidStateError', `The value ${v} is outside the range [0, 1].`);
  s.set[i] = v; N.waPut(s.c.id, s.n, 10 + i, v);
} }, k).set));

const waFilters = ['lowpass', 'highpass', 'bandpass', 'lowshelf', 'highshelf', 'peaking', 'notch', 'allpass'];
// What a filter does with the tones in `hz` goes into the other two.
const waAnswer = (node, l) => {
  for (const a of l) if (!(a instanceof Float32Array)) throw new TypeError("getFrequencyResponse: The provided value is not of type 'Float32Array'.");
  const [hz, mag, phase] = l, s = node[WA]; if (mag.length !== hz.length || phase.length !== hz.length) waNo('InvalidAccessError', 'All arrays have to have the same length.');
  const r = new Float32Array(N.waAsk(s.c.id, s.n, 2, 0, 0, new Float32Array(hz).buffer)); mag.set(r.subarray(0, hz.length)); phase.set(r.subarray(hz.length));
};
class BiquadFilterNode extends AudioNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'BiquadFilterNode'), type = o.type === undefined ? 'lowpass' : waOneOf(waFilters, o.type, 'BiquadFilterType');
    super(waKey, context, 4, { p: [['frequency', 350, 0, context.sampleRate / 2], ['detune', 0, -WA_CENTS, WA_CENTS], waWide('Q', 1), ['gain', 0, -WA_MOST, 1541.273681640625]] }, o);
    this[WA].type = 'lowpass'; this.type = type;
  }
  get type() { return this[WA].type; }
  set type(v) { const s = this[WA]; v = String(v); if (!waFilters.includes(v)) return; s.type = v; N.waPut(s.c.id, s.n, 3, waFilters.indexOf(v)); }
  getFrequencyResponse(frequencyHz, magResponse, phaseResponse) { waAnswer(this, arguments); }
}
waHas(BiquadFilterNode, 'frequency detune Q gain');
class IIRFilterNode extends AudioNode {
  constructor(context, options) {
    const o = waCheck(arguments, 'IIRFilterNode'), [f, b] = ['feedforward', 'feedback'].map(k => { if (o[k] === undefined) throw new TypeError(`Failed to construct 'IIRFilterNode': required member ${k} is undefined.`); return Array.from(o[k], waReal); });
    for (const l of [f, b]) if (!l.length || l.length > 20) waNo('NotSupportedError', `The number of coefficients (${l.length}) is outside the range [1, 20].`);
    if (f.every(v => v === 0)) waNo('InvalidStateError', 'At least one of the feedforward coefficients must not be 0.');
    if (b[0] === 0) waNo('InvalidStateError', 'The first feedback coefficient must not be 0.');
    super(waKey, context, c => N.waIir(c.id, new Float64Array(f).buffer, new Float64Array(b).buffer), {}, o);
  }
  getFrequencyResponse(frequencyHz, magResponse, phaseResponse) { waAnswer(this, arguments); }
}
class DelayNode extends AudioNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'DelayNode'), most = o.maxDelayTime === undefined ? 1 : waReal(o.maxDelayTime);
    if (!(most > 0 && most < 180)) waNo('NotSupportedError', `The maximum delay (${most}) must be between 0 and 180 seconds.`);
    super(waKey, context, 10, { a: most, p: [['delayTime', 0, 0, most]] }, o);
  }
}
waHas(DelayNode, 'delayTime');
class DynamicsCompressorNode extends AudioNode {
  constructor(context, options = undefined) { const o = waCheck(arguments, 'DynamicsCompressorNode'); super(waKey, context, 8, { p: [['threshold', -24, -100, 0, 1], ['knee', 30, 0, 40, 1], ['ratio', 12, 1, 20, 1], ['attack', 0.003, 0, 1, 1], ['release', 0.25, 0, 1, 1]], mode: 'clamped-max', no: waTwo }, o); }
  get reduction() { const s = this[WA]; return new Float32Array(N.waAsk(s.c.id, s.n, 3, 0, 0, null))[0] ?? 0; }
}
waHas(DynamicsCompressorNode, 'threshold knee ratio attack release');
class AnalyserNode extends AudioNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'AnalyserNode');
    super(waKey, context, 9, {}, o); Object.assign(this[WA], { size: 2048, low: -100, high: -30, smooth: 0.8 });
    if (o.fftSize !== undefined) this.fftSize = o.fftSize;
    const low = o.minDecibels === undefined ? -100 : waReal(o.minDecibels), high = o.maxDecibels === undefined ? -30 : waReal(o.maxDecibels);
    if (low >= high) waNo('IndexSizeError', `minDecibels (${low}) must be less than maxDecibels (${high}).`);
    Object.assign(this[WA], { low, high }); if (o.smoothingTimeConstant !== undefined) this.smoothingTimeConstant = o.smoothingTimeConstant;
  }
  get fftSize() { return this[WA].size; }
  set fftSize(v) { const s = this[WA]; v = v >>> 0; if (v < 32 || v > 32768 || v & v - 1) waNo('IndexSizeError', `The value ${v} is not a power of two between 32 and 32768.`); if (s.size !== v) N.waPut(s.c.id, s.n, 7, 0); s.size = v; }
  get frequencyBinCount() { return this[WA].size / 2; }
  get minDecibels() { return this[WA].low; }
  set minDecibels(v) { const s = this[WA]; v = waReal(v); if (v >= s.high) waNo('IndexSizeError', `minDecibels (${v}) must be less than maxDecibels (${s.high}).`); s.low = v; }
  get maxDecibels() { return this[WA].high; }
  set maxDecibels(v) { const s = this[WA]; v = waReal(v); if (v <= s.low) waNo('IndexSizeError', `maxDecibels (${v}) must be more than minDecibels (${s.low}).`); s.high = v; }
  get smoothingTimeConstant() { return this[WA].smooth; }
  set smoothingTimeConstant(v) { v = waReal(v); if (v < 0 || v > 1) waNo('IndexSizeError', `The value ${v} is outside the range [0, 1].`); this[WA].smooth = v; }
  getFloatFrequencyData(array) { waLook(this, 1, array, Float32Array, v => v); }
  getByteFrequencyData(array) { const { low, high } = this[WA]; waLook(this, 1, array, Uint8Array, v => 255 / (high - low) * (v - low)); }
  getFloatTimeDomainData(array) { waLook(this, 0, array, Float32Array, v => v); }
  getByteTimeDomainData(array) { waLook(this, 0, array, Uint8Array, v => 128 * (1 + v)); }
}
const waLook = (node, what, to, C, f) => {
  if (!(to instanceof C)) throw new TypeError(`parameter 1 is not of type '${C.name}'.`);
  const s = node[WA], l = new Float32Array(N.waAsk(s.c.id, s.n, what, s.size, s.smooth, null)), n = Math.min(l.length, to.length);
  for (let i = 0; i < n; i++) { const v = f(l[i]); to[i] = C === Uint8Array ? Math.max(0, Math.min(255, Math.floor(v))) : v; }
};
// A buffer whose sound has been given away has none.
const waBuffers = (s, b, flag = false) => { const { key, rate, ch } = b && !b[WA].ch.some(c => c.buffer.detached) ? b[WA] : { key: 0, rate: 0, ch: [] }; N.waData(s.c.id, s.n, key, rate, flag, ...ch.map(c => c.buffer)); };
class ConvolverNode extends AudioNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'ConvolverNode'); super(waKey, context, 11, { mode: 'clamped-max', no: waTwo }, o);
    Object.assign(this[WA], { buffer: null, even: !o.disableNormalization }); if (o.buffer !== undefined) this.buffer = o.buffer;
  }
  get buffer() { return this[WA].buffer; }
  set buffer(v) {
    const s = this[WA]; if (v === undefined) v = null; if (v !== null && !(v instanceof AudioBuffer)) throw new TypeError("Failed to set 'buffer' on 'ConvolverNode': The provided value is not of type 'AudioBuffer'.");
    if (v && (![1, 2, 4].includes(v.numberOfChannels) || v.sampleRate !== s.c.rate)) waNo('NotSupportedError', 'The buffer must have 1, 2 or 4 channels and the sample rate of the context.');
    waBuffers(s, v, s.even); s.buffer = v;
  }
  get normalize() { return this[WA].even; }
  set normalize(v) { this[WA].even = !!v; }
}
const waTimes = ['none', '2x', '4x'];
class WaveShaperNode extends AudioNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'WaveShaperNode'), times = o.oversample === undefined ? 'none' : waOneOf(waTimes, o.oversample, 'OverSampleType'), curve = o.curve === undefined ? null : waFloats(o.curve);
    super(waKey, context, 12, {}, o); Object.assign(this[WA], { curve: null, times: 'none' }); this.oversample = times; if (curve) this.curve = curve;
  }
  get curve() { return this[WA].curve; }
  set curve(v) {
    const s = this[WA]; if (v === undefined) v = null; if (v !== null && !(v instanceof Float32Array)) throw new TypeError("Failed to set the 'curve' property on 'WaveShaperNode': The provided value is not of type 'Float32Array'.");
    if (v && v.length < 2) waNo('InvalidStateError', `The curve length provided (${v.length}) is less than the minimum bound (2).`);
    s.curve = v && new Float32Array(v); N.waData(s.c.id, s.n, 0, 0, false, ...(v ? [s.curve.buffer] : []));
  }
  get oversample() { return this[WA].times; }
  set oversample(v) { const s = this[WA]; v = String(v); if (!waTimes.includes(v)) return; s.times = v; N.waPut(s.c.id, s.n, 3, 1 << waTimes.indexOf(v)); }
}
const waMany = (v, what) => { v = v === undefined ? 6 : v >>> 0; if (v < 1 || v > 32) waNo('IndexSizeError', `The number of ${what} provided (${v}) is outside the range [1, 32].`); return v; };
class ChannelSplitterNode extends AudioNode { constructor(context, options = undefined) { const o = waCheck(arguments, 'ChannelSplitterNode'), n = waMany(o.numberOfOutputs, 'outputs'); super(waKey, context, 13, { b: n, outs: n, count: n, mode: 'explicit', way: 'discrete', no: waAlways }, o); } }
class ChannelMergerNode extends AudioNode { constructor(context, options = undefined) { const o = waCheck(arguments, 'ChannelMergerNode'), n = waMany(o.numberOfInputs, 'inputs'); super(waKey, context, 14, { a: n, ins: n, count: 1, mode: 'explicit', no: waOnly }, o); } }

class AudioScheduledSourceNode extends AudioNode {
  constructor(...of) { const [k, ctx, kind, how, o] = of; if (k !== waKey) throw new TypeError('Illegal constructor'); super(k, ctx, kind, { ins: 0, ...how }, o); this[WA].begun = false; }
  start(when = 0) { waStart(this, waAfter(when), 0, -1); }
  stop(when = 0) { const s = this[WA]; when = waAfter(when); if (!s.begun) waNo('InvalidStateError', 'cannot call stop without calling start first.'); N.waStop(s.c.id, s.n, when); }
}
addHandlers(AudioScheduledSourceNode.prototype, ['ended']);
// What plays is kept until it ends, as it tells of that.
const waStart = (node, when, offset, length) => {
  const s = node[WA]; if (s.begun) waNo('InvalidStateError', 'cannot call start more than once.');
  s.begun = true; if (s.c.state !== 'closed') s.c.playing.set(s.n, node); N.waStart(s.c.id, s.n, when, offset, length);
};
class AudioBufferSourceNode extends AudioScheduledSourceNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'AudioBufferSourceNode'); super(waKey, context, 5, { p: [[...waWide('playbackRate', 1), 1], [...waWide('detune', 0), 1]] }, o);
    Object.assign(this[WA], { buffer: null, given: false, loop: false, from: 0, to: 0 });
    for (const k of ['buffer', 'loop', 'loopStart', 'loopEnd']) if (o[k] !== undefined) this[k] = o[k];
  }
  get buffer() { return this[WA].buffer; }
  set buffer(v) {
    const s = this[WA]; if (v === undefined) v = null; if (v !== null && !(v instanceof AudioBuffer)) throw new TypeError("Failed to set the 'buffer' property on 'AudioBufferSourceNode': Failed to convert value to 'AudioBuffer'.");
    if (v && s.given) waNo('InvalidStateError', 'Cannot set buffer to non-null after it has been already been set to a non-null buffer');
    s.given ||= !!v; s.buffer = v; if (s.begun) waBuffers(s, v);
  }
  get loop() { return this[WA].loop; }
  set loop(v) { const s = this[WA]; s.loop = !!v; N.waPut(s.c.id, s.n, 4, +s.loop); }
  get loopStart() { return this[WA].from; }
  set loopStart(v) { const s = this[WA]; s.from = waReal(v); N.waPut(s.c.id, s.n, 5, s.from); }
  get loopEnd() { return this[WA].to; }
  set loopEnd(v) { const s = this[WA]; s.to = waReal(v); N.waPut(s.c.id, s.n, 6, s.to); }
  start(when = 0, offset = 0, duration = undefined) {
    const s = this[WA]; when = waReal(when); offset = waReal(offset); if (duration !== undefined) duration = waReal(duration);
    if (s.begun) waNo('InvalidStateError', 'cannot call start more than once.');
    waAfter(when); waAfter(offset, 'The offset'); if (duration !== undefined) waAfter(duration, 'The duration');
    if (s.buffer) waBuffers(s, s.buffer); waStart(this, when, offset, duration ?? -1);
  }
}
waHas(AudioBufferSourceNode, 'playbackRate detune');
class ConstantSourceNode extends AudioScheduledSourceNode { constructor(context, options = undefined) { const o = waCheck(arguments, 'ConstantSourceNode'); super(waKey, context, 7, { p: [waWide('offset', 1)] }, o); } }
waHas(ConstantSourceNode, 'offset');
class PeriodicWave {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'PeriodicWave'); let re = o.real === undefined ? null : waFloats(o.real), im = o.imag === undefined ? null : waFloats(o.imag);
    if (re && im && re.length !== im.length) waNo('IndexSizeError', `The length of the real array (${re.length}) and the length of the imaginary array (${im.length}) must match.`);
    if ((re || im || [0, 0]).length < 2) waNo('IndexSizeError', 'The length of the arrays must be at least 2.');
    if (!re && !im) { re = new Float32Array(2); im = new Float32Array([0, 1]); }
    hide(this, WA, { c: context[WA], l: [re || new Float32Array(im.length), im || new Float32Array(re.length)], even: !o.disableNormalization });
  }
}
const waShapes = ['sine', 'square', 'sawtooth', 'triangle', 'custom'];
class OscillatorNode extends AudioScheduledSourceNode {
  constructor(context, options = undefined) {
    const o = waCheck(arguments, 'OscillatorNode'), type = o.type === undefined ? 'sine' : waOneOf(waShapes, o.type, 'OscillatorType'), wave = o.periodicWave;
    if (wave !== undefined && !(wave instanceof PeriodicWave)) throw new TypeError("Failed to construct 'OscillatorNode': Failed to convert value to 'PeriodicWave'.");
    if (type === 'custom' && !wave) waNo('InvalidStateError', "A PeriodicWave must be specified if the type is set to 'custom'");
    super(waKey, context, 6, { p: [['frequency', 440, -context.sampleRate / 2, context.sampleRate / 2], ['detune', 0, -WA_CENTS, WA_CENTS]] }, o);
    this[WA].type = 'sine'; if (wave) this.setPeriodicWave(wave); else if (type !== 'sine') this.type = type;
  }
  get type() { return this[WA].type; }
  set type(v) { const s = this[WA]; v = String(v); if (!waShapes.includes(v)) return; if (v === 'custom') { if (s.type === v) return; waNo('InvalidStateError', "'type' cannot be set directly to 'custom'.  Use setPeriodicWave() to create a custom Oscillator type."); } s.type = v; N.waPut(s.c.id, s.n, 3, waShapes.indexOf(v)); }
  setPeriodicWave(periodicWave) {
    const s = this[WA]; if (!(periodicWave instanceof PeriodicWave)) throw new TypeError("Failed to execute 'setPeriodicWave' on 'OscillatorNode': parameter 1 is not of type 'PeriodicWave'.");
    const w = periodicWave[WA]; if (w.c !== s.c) waNo('InvalidAccessError', 'The wave belongs to another audio context.');
    N.waData(s.c.id, s.n, 0, 0, w.even, w.l[0].buffer, w.l[1].buffer); s.type = 'custom';
  }
}
waHas(OscillatorNode, 'frequency detune');

class AudioBuffer {
  constructor(options) {
    const o = waDict(options, "Failed to construct 'AudioBuffer'");
    for (const k of ['length', 'sampleRate']) if (o[k] === undefined) throw new TypeError(`Failed to construct 'AudioBuffer': Failed to read the '${k}' property from 'AudioBufferOptions': Required member is undefined.`);
    const len = o.length >>> 0, n = o.numberOfChannels === undefined ? 1 : o.numberOfChannels >>> 0, rate = waSingle(o.sampleRate);
    if (n < 1 || n > 32) waNo('NotSupportedError', `The number of channels provided (${n}) is outside the range [1, 32].`);
    if (!waIsRate(rate)) waNo('NotSupportedError', `The sample rate provided (${rate}) is outside the range [3000, 768000].`);
    if (!len) waNo('NotSupportedError', 'The number of frames provided (0) is less than or equal to the minimum bound (0).');
    if (len > 1 << 28) waNo('NotSupportedError', 'There is no room for so many frames.');
    waSound(this, rate, len, Array.from({ length: n }, () => new Float32Array(len)));
  }
  get length() { return this[WA].len; }
  get duration() { const s = this[WA]; return s.len / s.rate; }
  get numberOfChannels() { return this[WA].ch.length; }
  get sampleRate() { return this[WA].rate; }
  getChannelData(channel) { return waChannel(this, channel); }
  copyFromChannel(destination, channelNumber, bufferOffset = 0) {
    if (!(destination instanceof Float32Array)) throw new TypeError("Failed to execute 'copyFromChannel' on 'AudioBuffer': parameter 1 is not of type 'Float32Array'.");
    const l = waChannel(this, channelNumber); bufferOffset = bufferOffset >>> 0; if (bufferOffset < l.length) destination.set(l.subarray(bufferOffset, bufferOffset + destination.length));
  }
  copyToChannel(source, channelNumber, bufferOffset = 0) {
    if (!(source instanceof Float32Array)) throw new TypeError("Failed to execute 'copyToChannel' on 'AudioBuffer': parameter 1 is not of type 'Float32Array'.");
    const l = waChannel(this, channelNumber); bufferOffset = bufferOffset >>> 0; if (bufferOffset < l.length) l.set(source.subarray(0, l.length - bufferOffset), bufferOffset);
  }
}
const waSound = (b, rate, len, ch) => { hide(b, WA, { key: ++waBufNo, rate, len, ch }); return b; };
const waChannel = (b, i) => { const { ch } = b[WA]; i = i >>> 0; if (i >= ch.length) waNo('IndexSizeError', `channel index (${i}) exceeds number of channels (${ch.length})`); return ch[i]; };
// Sound that is already there, without a round of silence first.
const waFilled = (rate, len, ch) => waSound(Object.create(AudioBuffer.prototype), rate, len, ch);

class BaseAudioContext extends EventTarget {
  constructor(...of) {
    const [k, rate, count, len] = of; if (k !== waKey) throw new TypeError('Illegal constructor');
    if (waOver) waNo('InvalidStateError', 'The window has been closed.');
    super();
    const id = N.waOpen(rate, count, len);
    const s = { id, rate, len, self: this, state: 'suspended', playing: new Map(), auto: false, waits: new Map(), done: null };
    hide(this, WA, s);
    s.dest = new AudioDestinationNode(waKey, this, count, len ? count : 2, len ? waOnly : (d, k, v) => { if (k === 'count' && v > d.most) waNo('IndexSizeError', `The channel count provided (${v}) is more than ${d.most}.`); });
    s.ears = new AudioListener(waKey, s);
    waLost.register(this, [id, 0]);
  }
  get destination() { return this[WA].dest; }
  get sampleRate() { return this[WA].rate; }
  get currentTime() { const s = this[WA]; return N.waTime(s.id) / s.rate; }
  get listener() { return this[WA].ears; }
  get state() { return waOver ? 'closed' : this[WA].state; }
  get renderQuantumSize() { return 128; }
  createAnalyser() { return new AnalyserNode(this); }
  createBiquadFilter() { return new BiquadFilterNode(this); }
  createBuffer(numberOfChannels, length, sampleRate) { return new AudioBuffer({ numberOfChannels, length, sampleRate }); }
  createBufferSource() { return new AudioBufferSourceNode(this); }
  createChannelMerger(numberOfInputs = 6) { return new ChannelMergerNode(this, { numberOfInputs }); }
  createChannelSplitter(numberOfOutputs = 6) { return new ChannelSplitterNode(this, { numberOfOutputs }); }
  createConstantSource() { return new ConstantSourceNode(this); }
  createConvolver() { return new ConvolverNode(this); }
  createDelay(maxDelayTime = 1) { return new DelayNode(this, { maxDelayTime }); }
  createDynamicsCompressor() { return new DynamicsCompressorNode(this); }
  createGain() { return new GainNode(this); }
  createIIRFilter(feedforward, feedback) { return new IIRFilterNode(this, { feedforward, feedback }); }
  createOscillator() { return new OscillatorNode(this); }
  createPanner() { return new PannerNode(this); }
  createPeriodicWave(real, imag, constraints = undefined) { return new PeriodicWave(this, { real, imag, disableNormalization: !!waDict(constraints, 'createPeriodicWave').disableNormalization }); }
  createStereoPanner() { return new StereoPannerNode(this); }
  createWaveShaper() { return new WaveShaperNode(this); }
  decodeAudioData(audioData, successCallback = undefined, errorCallback = undefined) {
    if (!(this instanceof BaseAudioContext) || !(audioData instanceof ArrayBuffer)) return Promise.reject(new TypeError("Failed to execute 'decodeAudioData' on 'BaseAudioContext': parameter 1 is not of type 'ArrayBuffer'."));
    if (waOver) return Promise.reject(new DOMException('The window has been closed.', 'InvalidStateError'));
    const call = f => typeof f === 'function' ? f : null;
    if (audioData.detached) { const e = new DOMException('Cannot decode detached ArrayBuffer', 'DataCloneError'), f = call(errorCallback); if (f) soon(() => f(e)); return Promise.reject(e); }
    const id = N.waDecStart(audioData, this[WA].rate); audioData.transfer();
    const [then, or] = [successCallback, errorCallback].map(call);
    return new Promise((ok, no) => waDecoding.set(id, { c: this, end(fine, v) { (fine ? ok : no)(v); const f = fine ? then : or; if (f) try { f(v); } catch (e) { report(e); } } }));
  }
}
addHandlers(BaseAudioContext.prototype, ['statechange']);
const waState = (s, v) => { if (s.state === v) return; s.state = v; soon(() => deliver(s.self, new Event('statechange'))); };
const waDecoded = (id, raw) => {
  const w = waDecoding.get(id), h = new Uint32Array(raw, 0, 4); waDecoding.delete(id);
  if (h[0] !== 1 || !h[2]) { const e = new DOMException('Unable to decode audio data', 'EncodingError'); return void w.end(false, e); }
  const b = waFilled(h[3], h[2], Array.from({ length: h[1] }, (_, c) => new Float32Array(raw.slice(16 + c * h[2] * 4, 16 + (c + 1) * h[2] * 4))));
  w.end(true, b);
};
// The native side has news: something has ended, waits, or is there.
const waTurn = () => {
  for (const ctx of [...waAll.values()]) for (let s = ctx[WA], l = N.waNews(s.id), i = 0; i < l.length; i += 2) {
    const at = l[i + 1];
    if (l[i] === 0) { const n = s.playing.get(at); s.playing.delete(at); if (n) deliver(n, new Event('ended')); }
    else if (l[i] === 1) { const w = s.waits.get(at); if (!w) continue; s.waits.delete(at); s.held = true; waState(s, 'suspended'); w(); }
    else if (s.done) {
      const { ok, no } = s.done, ch = N.waTake(s.id).map(c => new Float32Array(c)); s.done = null; waAll.delete(s.id); s.playing.clear();
      if (!ch.length) { no(new DOMException('There is no room for the sound.', 'EncodingError')); continue; }
      const renderedBuffer = waFilled(s.rate, s.len, ch); ok(renderedBuffer);
      soon(() => deliver(ctx, new OfflineAudioCompletionEvent('complete', { renderedBuffer }))); waState(s, 'closed');
    }
  }
  for (const id of [...waDecoding.keys()]) { const raw = N.waDecPoll(id); if (raw) waDecoded(id, raw); }
};
// The document goes, and the window too if it is `over`.
const waEnd = over => { for (const c of waAll.values()) c[WA].state = 'closed'; waAll.clear(); waOver = over; };

let waBound = false;
// A page may make sound once somebody has touched it.
const waTouch = () => {
  if (waBound) return; waBound = true;
  const go = () => { for (const c of [...waAll.values()]) if (c[WA].auto && c[WA].state === 'suspended') c.resume().catch(() => {}); };
  for (const t of ['click', 'keydown', 'pointerdown', 'touchend']) G.addEventListener(t, go, true);
};
class AudioContext extends BaseAudioContext {
  constructor(contextOptions = undefined) {
    const o = waDict(contextOptions, "Failed to construct 'AudioContext'"), rate = o.sampleRate === undefined ? 48000 : waSingle(o.sampleRate);
    if (o.latencyHint !== undefined && typeof o.latencyHint !== 'number') waOneOf(['balanced', 'interactive', 'playback'], o.latencyHint, 'AudioContextLatencyCategory');
    if (!waIsRate(rate)) waNo('NotSupportedError', `The hardware sample rate provided (${rate}) is outside the range [3000, 768000].`);
    super(waKey, Math.round(rate), 2, 0);
    const s = this[WA]; waAll.set(s.id, this);
    // It begins by itself if it may.
    s.auto = true; if (N.touched()) soon(() => { if (s.auto && s.state === 'suspended') this.resume().catch(() => {}); }); else waTouch();
  }
  get baseLatency() { return 128 / this[WA].rate; }
  get outputLatency() { const s = this[WA]; return s.state === 'running' ? N.waLate(s.id) / s.rate : 0; }
  getOutputTimestamp() { return { contextTime: Math.max(0, this.currentTime - this.outputLatency), performanceTime: performance.now() }; }
  resume() { return waGo(this, 'running'); }
  suspend() { return waGo(this, 'suspended'); }
  close() { return waGo(this, 'closed'); }
}
addHandlers(AudioContext.prototype, ['error']);
const waGo = async (ctx, to) => {
  const s = ctx[WA]; if (ctx.state === 'closed') waNo('InvalidStateError', `Cannot ${to === 'running' ? 'resume' : to === 'closed' ? 'close' : 'suspend'} a closed AudioContext.`);
  s.auto = false;
  if (to === 'closed') { N.waEnd(s.id); waAll.delete(s.id); s.playing.clear(); waState(s, to); } else if (!N.waRun(s.id, to === 'running')) waNo('InvalidStateError', 'There are too many audio contexts.');
  await new Promise(soon); if (s.state !== 'closed') waState(s, to);
};
class OfflineAudioContext extends BaseAudioContext {
  constructor(numberOfChannels, length = undefined, sampleRate = undefined) {
    if (arguments.length < 3) {
      const o = numberOfChannels; if (arguments.length > 1 || Object(o) !== o) throw new TypeError("Failed to construct 'OfflineAudioContext': Overload resolution failed.");
      for (const k of ['length', 'sampleRate']) if (o[k] === undefined) throw new TypeError(`Failed to construct 'OfflineAudioContext': Failed to read the '${k}' property from 'OfflineAudioContextOptions': Required member is undefined.`);
      [numberOfChannels, length, sampleRate] = [o.numberOfChannels === undefined ? 1 : o.numberOfChannels, o.length, o.sampleRate];
    }
    const n = numberOfChannels >>> 0, len = length >>> 0, rate = waSingle(sampleRate);
    if (n < 1 || n > 32) waNo('NotSupportedError', `The number of channels provided (${n}) is outside the range [1, 32].`);
    if (!len || len * n > 1 << 28) waNo('NotSupportedError', `The number of frames provided (${len}) is outside of what is possible.`);
    if (!waIsRate(rate)) waNo('NotSupportedError', `The sample rate provided (${rate}) is outside the range [3000, 768000].`);
    super(waKey, rate, n, len);
  }
  get length() { return this[WA].len; }
  async startRendering() {
    const s = this[WA]; if (waOver) waNo('InvalidStateError', 'The window has been closed.'); if (s.begun) waNo('InvalidStateError', 'cannot call startRendering more than once');
    s.begun = true; if (!N.waRun(s.id, true)) waNo('NotSupportedError', 'There is no room for the sound.');
    waAll.set(s.id, this); waState(s, 'running'); return new Promise((ok, no) => { s.done = { ok, no }; });
  }
  async suspend(suspendTime) {
    const s = this[WA], t = waReal(suspendTime), at = Math.ceil(Math.max(0, Math.round(t * s.rate * 1e6) / 1e6) / 128) * 128;
    if (t < 0 || !N.waStopAt(s.id, at)) waNo('InvalidStateError', `Cannot suspend at ${t} seconds: that is over, too late, or has been asked for before.`);
    return new Promise(ok => s.waits.set(at, ok));
  }
  async resume() {
    const s = this[WA]; if (!s.begun || this.state === 'closed') waNo('InvalidStateError', s.begun ? 'cannot resume a closed offline context' : 'cannot resume an offline context that has not started');
    if (!s.held) return; s.held = false; waState(s, 'running'); N.waRun(s.id, true);
  }
}
addHandlers(OfflineAudioContext.prototype, ['complete']);
class OfflineAudioCompletionEvent extends Event {
  constructor(type, eventInitDict) { super(type, eventInitDict); const b = eventInitDict.renderedBuffer; if (!(b instanceof AudioBuffer)) throw new TypeError("Failed to construct 'OfflineAudioCompletionEvent': Failed to read the 'renderedBuffer' property from 'OfflineAudioCompletionEventInit': Failed to convert value to 'AudioBuffer'."); hide(this, WA, b); }
  get renderedBuffer() { return this[WA]; }
}
// The sound of a track, and a track with the sound of what is connected to it.
class MediaStreamAudioSourceNode extends AudioNode {
  constructor(context, options) {
    const where = "Failed to construct 'MediaStreamAudioSourceNode'"; need2('MediaStreamAudioSourceNode', arguments, 2); if (!(context instanceof AudioContext)) throw new TypeError(where + ": parameter 1 is not of type 'AudioContext'."); const o = waDict(options, where), m = o.mediaStream;
    if (!(m instanceof MediaStream)) throw new TypeError(`${where}: Failed to read the 'mediaStream' property from 'MediaStreamAudioSourceOptions': ${m === undefined ? 'Required member is undefined' : "Failed to convert value to 'MediaStream'"}.`);
    const t = [...m._ms.l].filter(t => t._mt.kind === 'audio').sort((a, b) => a._mt.id < b._mt.id ? -1 : 1)[0]; if (!t) waNo('InvalidStateError', where + ': MediaStream has no audio track'); super(waKey, context, c => { const n = strTap(t); if (n) return N.waHear(c.id, n); const f = N.strFeed(false), x = N.strTap(f, true), r = N.waHear(c.id, x); N.strOver(x); N.strDrop(f); return r; }, { ins: 0 }, o); Object.assign(this[WA], { m, t });
  }
  get mediaStream() { return this[WA].m; }
}
class MediaStreamAudioDestinationNode extends AudioNode {
  constructor(context, options = undefined) {
    if (arguments.length && !(context instanceof AudioContext)) throw new TypeError("Failed to construct 'MediaStreamAudioDestinationNode': parameter 1 is not of type 'AudioContext'."); const o = waCheck(arguments, 'MediaStreamAudioDestinationNode'), src = strSrc(false, { is: () => ({ channelCount: this.channelCount, sampleRate: context.sampleRate, latency: 0 }) }); strFeed(src); super(waKey, context, c => N.waTell(c.id, src.no), { outs: 0, mode: 'explicit' }, o);
    // As long as there is the track, somebody has to fill it.
    src.by = this; this[WA].m = new MediaStream([strNew('audio', 'MediaStreamAudioDestinationNode', src, false)]);
  }
  get stream() { return this[WA].m; }
}
def(AudioContext.prototype, { createMediaStreamDestination() { return new MediaStreamAudioDestinationNode(this); }, createMediaStreamSource(mediaStream) { need('AudioContext', 'createMediaStreamSource', arguments, 1); return new MediaStreamAudioSourceNode(this, { mediaStream }); } });
const waClasses = {
  BaseAudioContext, AudioContext, OfflineAudioContext, OfflineAudioCompletionEvent, AudioNode, AudioScheduledSourceNode, AudioDestinationNode, AudioListener, AudioParam, AudioBuffer, AudioBufferSourceNode, AnalyserNode, BiquadFilterNode,
  ChannelMergerNode, ChannelSplitterNode, ConstantSourceNode, ConvolverNode, DelayNode, DynamicsCompressorNode, GainNode, IIRFilterNode, MediaStreamAudioDestinationNode, MediaStreamAudioSourceNode, OscillatorNode, PannerNode, PeriodicWave, StereoPannerNode, WaveShaperNode,
};
for (const n in waClasses) Object.defineProperty(waClasses[n].prototype, Symbol.toStringTag, { value: n, configurable: true });
def(G, waClasses);
