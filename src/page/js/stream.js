// ---------------------------------------------------------------- tracks
// A track is a picture or a sound that goes on: what comes over a connection, or what a page makes with Web Audio. `src`
// is where it comes from, which all copies of a track share. It ends when nobody has one any more. Both have a number on
// the native side once something is to come through them.
const strSrc = (video, o = {}) => ({ users: new Set(), video, no: 0, end: null, told: null, can: null, is: null, ...o }), strFeed = s => s.no || (s.no = N.strFeed(s.video));
const strTap = t => { const m = t._mt; if (m.over || !m.src) return 0; if (!m.tap && strFeed(m.src)) { m.tap = N.strTap(m.src.no, m.on); if (m.tap) strLost.register(t, m.tap, t); } return m.tap; };
const strLost = new FinalizationRegistry(no => N.strOver(no));
const strState = (t, k, v, ev) => { if (t._mt[k] === v) return; t._mt[k] = v; t._mt.src?.told?.(t); deliver(t, new Event(ev)); };
class MediaStreamTrack extends EventTarget {
  get kind() { return this._mt.kind; } get id() { return this._mt.id; } get label() { return this._mt.label; } get muted() { return this._mt.muted; } get readyState() { return this._mt.over ? 'ended' : 'live'; }
  get enabled() { return this._mt.on; } set enabled(v) { v = !!v; if (v === this._mt.on) return; this._mt.on = v; if (this._mt.tap) N.strSet(this._mt.tap, v); }
  get contentHint() { return this._mt.hint; } set contentHint(v) { v = String(v); if ((this._mt.kind === 'audio' ? ['', 'speech', 'speech-recognition', 'music'] : ['', 'motion', 'detail', 'text']).includes(v)) this._mt.hint = v; }
  clone() { const m = this._mt, t = strNew(m.kind, m.label, m.src, m.muted); assignTo(t._mt, { on: m.on, hint: m.hint, over: m.over, want: m.want }); return t; }
  stop() { strEnd(this); }
  getCapabilities() { return { ...this._mt.src?.can?.() }; } getConstraints() { return { ...this._mt.want }; } getSettings() { return { ...this._mt.src?.is?.() }; }
  applyConstraints(c = undefined) {
    if (c !== undefined && c !== null && typeof c !== 'object') return Promise.reject(new TypeError("Failed to execute 'applyConstraints' on 'MediaStreamTrack': The provided value is not of type 'MediaTrackConstraints'."));
    // Nothing about these can be chosen, so only what they are already can be asked for with certainty.
    if (!this._mt.over && c) { const is = this.getSettings(); for (const k of Object.keys(strKnown)) { const v = c[k]; if (typeof v !== 'object' || v === null) continue; const { exact, min, max } = v; if (exact !== undefined && exact !== is[k] || min !== undefined && !(is[k] >= min) || max !== undefined && !(is[k] <= max)) return Promise.reject(new OverconstrainedError(k, 'Cannot satisfy constraints')); } }
    this._mt.want = c ? { ...c } : {}; return Promise.resolve();
  }
}
addHandlers(MediaStreamTrack.prototype, ['mute', 'unmute', 'ended']);
const strKnown = { width: 1, height: 1, aspectRatio: 1, frameRate: 1, sampleRate: 1, sampleSize: 1, channelCount: 1 };
const strNew = (kind, label, src, muted, id = uuid()) => { const t = Object.setPrototypeOf(new EventTarget(), MediaStreamTrack.prototype); hide(t, '_mt', { kind, id, label, src, muted, on: true, over: false, hint: '', want: {}, in: new Set(), out: new Set(), tap: 0 }); src?.users.add(t); return t; };
// `far` if it ends without the page having asked for it.
const strEnd = (t, far = false) => {
  const m = t._mt; if (m.over) return; m.over = true; const s = m.src; if (m.tap) { N.strOver(m.tap); strLost.unregister(t); } if (s) { s.users.delete(t); if (!s.users.size) { if (s.no) N.strDrop(s.no); s.end?.(); } } for (const x of m.out) rtcSay(x); if (far) deliver(t, new Event('ended'));
  for (const w of m.in) { const st = w.deref(); if (st) strActive(st); else m.in.delete(w); }
};
class OverconstrainedError extends DOMException { constructor(constraint, message = '') { need2('OverconstrainedError', arguments, 1); super(message, 'OverconstrainedError'); hide(this, '_oc', String(constraint)); } get constraint() { return this._oc; } }

const strActive = s => { const m = s._ms, on = [...m.l].some(t => !t._mt.over); for (const el of m.els) mLives(el); if (m.on === on) return; m.on = on; soon(() => deliver(s, new Event(on ? 'active' : 'inactive'))); };
const strHas = (C, f, t) => { if (!(t instanceof MediaStreamTrack)) throw new TypeError(`Failed to execute '${f}' on '${C}': parameter 1 is not of type 'MediaStreamTrack'.`); };
class MediaStream extends EventTarget {
  constructor(from = undefined) {
    super(); const l = from === undefined ? [] : from instanceof MediaStream ? [...from._ms.l] : [...from]; if (l.some(t => !(t instanceof MediaStreamTrack))) throw new TypeError("Failed to construct 'MediaStream': Failed to convert value to 'MediaStreamTrack'.");
    hide(this, '_ms', { id: uuid(), l: new Set(), on: false, els: new Set(), ref: new WeakRef(this) }); for (const t of l) strPut(this, t); this._ms.on = l.some(t => !t._mt.over);
  }
  get id() { return this._ms.id; } get active() { return [...this._ms.l].some(t => !t._mt.over); }
  getAudioTracks() { return [...this._ms.l].filter(t => t._mt.kind === 'audio'); } getVideoTracks() { return [...this._ms.l].filter(t => t._mt.kind === 'video'); } getTracks() { return [...this._ms.l]; }
  getTrackById(id) { id = String(id); return [...this._ms.l].find(t => t._mt.id === id) ?? null; }
  addTrack(t) { need('MediaStream', 'addTrack', arguments, 1); strHas('MediaStream', 'addTrack', t); if (this._ms.l.has(t)) return; strPut(this, t); strActive(this); }
  removeTrack(t) { need('MediaStream', 'removeTrack', arguments, 1); strHas('MediaStream', 'removeTrack', t); if (!this._ms.l.has(t)) return; strTake(this, t); strActive(this); }
  clone() { return new MediaStream([...this._ms.l].map(t => t.clone())); }
}
addHandlers(MediaStream.prototype, ['addtrack', 'removetrack', 'active', 'inactive']);
const strPut = (s, t) => { s._ms.l.add(t); t._mt.in.add(s._ms.ref); }, strTake = (s, t) => { s._ms.l.delete(t); t._mt.in.delete(s._ms.ref); };
const MediaStreamTrackEvent = rtcEvent('MediaStreamTrackEvent', { track: [null, rtcSame] }, { track: MediaStreamTrack }); rtcShows(MediaStreamTrackEvent, '_rv', 'track');

// ---------------------------------------------------------------- what a connection sends and hears
// The kinds of data that can be read here, the best ones first; those with `out` can be written as well.
const rtcAsk = ['transport-cc', 'nack', 'nack pli'];
const rtcTones = { pt: 126, name: 'telephone-event', clock: 8000, ch: 1, fmtp: '', fb: [], out: true };
const rtcKnown = {
  audio: [{ pt: 111, name: 'opus', clock: 48000, ch: 2, fmtp: 'minptime=10', fb: [] }, { pt: 0, name: 'PCMU', clock: 8000, ch: 1, fmtp: '', fb: [], out: true }, { pt: 8, name: 'PCMA', clock: 8000, ch: 1, fmtp: '', fb: [], out: true }, rtcTones],
  video: [{ pt: 96, name: 'VP8', clock: 90000, ch: 1, fmtp: '', fb: rtcAsk }, { pt: 98, name: 'VP9', clock: 90000, ch: 1, fmtp: 'profile-id=0', fb: rtcAsk }, { pt: 45, name: 'AV1', clock: 90000, ch: 1, fmtp: 'level-idx=5;profile=0;tier=0', fb: rtcAsk }],
};
const rtcMid = 'urn:ietf:params:rtp-hdrext:sdes:mid', rtcAll2 = 'http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01', rtcLook = 'http://www.webrtc.org/experiments/rtp-hdrext/color-space', rtcLoud = 'urn:ietf:params:rtp-hdrext:ssrc-audio-level', rtcExts = kind => kind === 'video' ? [[3, rtcAll2], [4, rtcMid], [5, rtcLook]] : [[1, rtcLoud], [4, rtcMid]], rtcHave = kind => rtcKnown[kind].filter(c => N.rtcPlays(c.name));
const rtcShape = c => ({ mimeType: `${c.clock === 90000 ? 'video' : 'audio'}/${c.name}`, clockRate: c.clock, ...c.clock === 90000 ? {} : { channels: c.ch }, ...c.fmtp ? { sdpFmtpLine: c.fmtp } : {} });
const rtcParts = f => Object.fromEntries(f.split(';').map(x => x.trim().split('=')).filter(x => x[0]).map(([k, v]) => ['$' + low(k), v ?? '']));
// Whether they mean the same: what makes two of a kind different is only in some of what is said about them.
const rtcLike = (a, b) => { if (low(a.name) !== low(b.name) || a.clock !== b.clock || a.ch !== b.ch) return false; const x = rtcParts(a.fmtp), y = rtcParts(b.fmtp), n = low(a.name); return n === 'vp9' ? (x['$profile-id'] ?? '0') === (y['$profile-id'] ?? '0') : n === 'av1' ? (x.$profile ?? '0') === (y.$profile ?? '0') : true; };
const rtcCan = kind => ({ codecs: rtcHave(kind).map(rtcShape), headerExtensions: rtcExts(kind).map(e => ({ uri: e[1] })) });

class RTCRtpSender {
  get track() { return this._sn.track; } get transport() { return this._sn.t.linked ? this._sn.t.r.dtls : null; } get dtmf() { return this._sn.dtmf; }
  static getCapabilities(kind) { need('RTCRtpSender', 'getCapabilities', arguments, 1); kind = String(kind); if (kind !== 'audio' && kind !== 'video') return null; const c = rtcCan(kind); c.codecs = rtcHave(kind).filter(c => c.out).map(rtcShape); return c; }
  getParameters() {
    const s = this._sn, t = s.t; if (!s.said) { s.said = { transactionId: uuid(), encodings: s.ways.map(e => ({ ...e })), headerExtensions: t.exts.map(e => ({ uri: e[1], id: e[0], encrypted: false })), rtcp: { cname: t.r.cname, reducedSize: true }, codecs: t.codecs.map(c => ({ payloadType: c.pt, ...rtcShape(c) })) }; soon(() => { s.said = null; }); }
    const p = s.said; return { ...p, encodings: p.encodings.map(e => ({ ...e })), headerExtensions: p.headerExtensions.map(e => ({ ...e })), rtcp: { ...p.rtcp }, codecs: p.codecs.map(c => ({ ...c })) };
  }
  setParameters(p, more = undefined) {
    const s = this._sn, t = s.t, where = "Failed to execute 'setParameters' on 'RTCRtpSender'", no = (n, m) => Promise.reject(n ? rtcFail(n, `${where}: ${m}`) : new TypeError(`${where}: ${m}`)); need('RTCRtpSender', 'setParameters', arguments, 1); if (typeof p !== 'object' || p === null) return no('', "parameter 1 is not of type 'RTCRtpSendParameters'.");
    for (const k of ['transactionId', 'encodings', 'headerExtensions', 'rtcp', 'codecs']) if (p[k] === undefined) return no('', `Failed to read the '${k}' property from 'RTCRtpSendParameters': Required member is undefined.`);
    if (t.stopping || t.stopped || t.r.closed) return no('InvalidStateError', 'The transceiver is stopped.'); const was = s.said; if (!was) return no('InvalidStateError', 'getParameters() needs to be called before setParameters().'); let l; try { l = [...p.encodings].map(e => rtcEncoding(e, t.kind, where)); } catch (e) { return Promise.reject(e); }
    if (more?.encodingOptions !== undefined && [...more.encodingOptions].length !== l.length && [...more.encodingOptions].length) return no('InvalidModificationError', 'There have to be as many encodingOptions as encodings.'); if (String(p.transactionId) !== was.transactionId) return no('InvalidModificationError', 'Invalid transactionId.'); if (l.length !== was.encodings.length || l.some((e, i) => e.rid !== was.encodings[i].rid)) return no('InvalidModificationError', 'The encodings cannot be other ones.');
    for (const e of l) if (e.codec && !(t.cur ? t.codecs : rtcHave(t.kind).filter(c => c.out)).some(c => rtcMeans(e.codec, c))) return no('InvalidModificationError', 'Codec is not available.');
    const same = (a, b) => JSON.stringify(a) === JSON.stringify(b); if (!same([...p.headerExtensions], was.headerExtensions) || !same({ ...p.rtcp }, was.rtcp) || !same([...p.codecs], was.codecs)) return no('InvalidModificationError', 'What cannot be changed was changed.');
    return new Promise(ok => soon(() => { s.ways = l; s.said = null; rtcSay(t); ok(); }));
  }
  replaceTrack(n) {
    need('RTCRtpSender', 'replaceTrack', arguments, 1); const s = this._sn, t = s.t, where = "Failed to execute 'replaceTrack' on 'RTCRtpSender'"; if (n !== null && !(n instanceof MediaStreamTrack)) return Promise.reject(new TypeError(where + ": parameter 1 is not of type 'MediaStreamTrack'.")); if (n && n._mt.kind !== t.kind) return Promise.reject(new TypeError(where + ': Track kind does not match Sender kind'));
    return rtcChain(t.r, () => { if (t.stopping || t.stopped) throw rtcFail('InvalidStateError', where + ': The transceiver is stopped.'); return new Promise(ok => rtcSoon(t.r, () => { rtcPut(t, n); rtcSay(t); ok(); })); });
  }
  setStreams(...l) { const t = this._sn.t; if (l.some(s => !(s instanceof MediaStream))) throw new TypeError("Failed to execute 'setStreams' on 'RTCRtpSender': parameter 1 is not of type 'MediaStream'."); if (t.r.closed) throw rtcFail('InvalidStateError', "Failed to execute 'setStreams' on 'RTCRtpSender': The RTCPeerConnection's signalingState is 'closed'."); t.streams = [...new Set(l.map(s => s._ms.id))]; rtcWant(t.r); }
  getStats() { return rtcStats(this._sn.t.r, this._sn.track, this._sn.t, true); }
}
// Whether what a page has written down about a kind means this one.
const rtcMeans = (a, c) => { const b = rtcShape(c), t = x => JSON.stringify(Object.entries(rtcParts(x ?? '')).sort()); return low(a.mimeType) === low(b.mimeType) && a.clockRate === b.clockRate && (a.channels ?? 1) === (b.channels ?? 1) && t(a.sdpFmtpLine) === t(b.sdpFmtpLine); };
const rtcEncoding = (e, kind, where) => {
  e = rtcBag(e, 'RTCRtpEncodingParameters', where); const o = { active: e.active === undefined ? true : !!e.active }; for (const k of ['maxBitrate']) if (e[k] !== undefined) o[k] = +e[k] >>> 0;
  if (e.codec !== undefined) { const c = rtcBag(e.codec, 'RTCRtpCodec', where); if (c.mimeType === undefined || c.clockRate === undefined) throw new TypeError(`${where}: Failed to read the 'codec' property from 'RTCRtpEncodingParameters': Required member is undefined.`); o.codec = { mimeType: String(c.mimeType), clockRate: +c.clockRate >>> 0, ...c.channels === undefined ? {} : { channels: +c.channels & 65535 }, ...c.sdpFmtpLine === undefined ? {} : { sdpFmtpLine: String(c.sdpFmtpLine) } }; }
  if (e.rid !== undefined) { o.rid = String(e.rid); if (!/^[a-z0-9]{1,16}$/i.test(o.rid)) throw new TypeError(`${where}: Invalid RID value provided.`); } if (e.priority !== undefined) o.priority = rtcPick(e.priority, ['very-low', 'low', 'medium', 'high'], 'RTCPriorityType', where); if (e.networkPriority !== undefined) o.networkPriority = rtcPick(e.networkPriority, ['very-low', 'low', 'medium', 'high'], 'RTCPriorityType', where);
  if (kind === 'video') { const by = e.scaleResolutionDownBy === undefined ? 0 : +e.scaleResolutionDownBy; if (by !== 0 && !(by >= 1) || by === 0 && e.scaleResolutionDownBy !== undefined) throw new RangeError(`${where}: scaleResolutionDownBy must be >= 1.0`); o.scaleResolutionDownBy = by; if (e.maxFramerate !== undefined) { o.maxFramerate = +e.maxFramerate; if (!(o.maxFramerate >= 0)) throw new RangeError(`${where}: maxFramerate must be >= 0.0`); } }
  return o;
};
class RTCRtpReceiver {
  get track() { return this._rc.track; } get transport() { return this._rc.t.linked ? this._rc.t.r.dtls : null; }
  get jitterBufferTarget() { return this._rc.wait; } set jitterBufferTarget(v) { if (v !== null) { v = +v; if (!(v >= 0 && v <= 4000)) throw new RangeError("Failed to set the 'jitterBufferTarget' property on 'RTCRtpReceiver': jitterBufferTarget must be between 0 and 4000."); } this._rc.wait = v; rtcSay(this._rc.t); }
  static getCapabilities(kind) { need('RTCRtpReceiver', 'getCapabilities', arguments, 1); kind = String(kind); return kind === 'audio' || kind === 'video' ? rtcCan(kind) : null; }
  getParameters() { const t = this._rc.t; return { headerExtensions: t.exts.map(e => ({ uri: e[1], id: e[0], encrypted: false })), rtcp: { reducedSize: true }, codecs: t.codecs.map(c => ({ payloadType: c.pt, ...rtcShape(c) })) }; }
  getContributingSources() { return []; } getSynchronizationSources() { const s = this._rc.seen; return s && performance.now() - s.at < 10000 ? [{ timestamp: performance.timeOrigin + s.at, rtpTimestamp: s.stamp, source: s.ssrc, ...s.level >= 0 ? { audioLevel: s.level === 127 ? 0 : 10 ** (-s.level / 20) } : {} }] : []; }
  getStats() { return rtcStats(this._rc.t.r, this._rc.track, this._rc.t, false); }
}
class RTCRtpTransceiver {
  get mid() { return this._tr.mid; } get sender() { return this._tr.sender; } get receiver() { return this._tr.receiver; } get currentDirection() { return this._tr.stopped ? 'stopped' : this._tr.cur; } get stopped() { return this._tr.stopped; }
  get direction() { return this._tr.stopping || this._tr.stopped ? 'stopped' : this._tr.dir; }
  set direction(v) { const t = this._tr; v = String(v); if (![...rtcWays, 'stopped'].includes(v)) return; const where = "Failed to set the 'direction' property on 'RTCRtpTransceiver'"; if (t.stopping || t.stopped || t.r.closed) throw rtcFail('InvalidStateError', where + ': The transceiver is stopped.'); if (v === 'stopped') throw new TypeError(where + ": 'stopped' cannot be set."); if (v === t.dir) return; t.dir = v; rtcWant(t.r); }
  stop() { const t = this._tr; if (t.r.closed) throw rtcFail('InvalidStateError', "Failed to execute 'stop' on 'RTCRtpTransceiver': The peer connection is closed."); if (t.stopping || t.stopped) return; t.stopping = true; soon(() => strEnd(t.receiver._rc.track, true)); rtcSay(t); rtcWant(t.r); }
  getHeaderExtensionsToNegotiate() { const t = this._tr; return rtcExts(t.kind).map(([, uri]) => ({ uri, direction: t.no2.has(uri) || t.no3.has(uri) ? 'stopped' : 'sendrecv' })); }
  getNegotiatedHeaderExtensions() { const t = this._tr; return rtcExts(t.kind).map(([, uri]) => ({ uri, direction: t.exts.some(e => e[1] === uri) ? 'sendrecv' : 'stopped' })); }
  setHeaderExtensionsToNegotiate(l) {
    need('RTCRtpTransceiver', 'setHeaderExtensionsToNegotiate', arguments, 1); const t = this._tr, where = "Failed to execute 'setHeaderExtensionsToNegotiate' on 'RTCRtpTransceiver'", have = rtcExts(t.kind);
    l = [...l].map(e => { e = rtcBag(e, 'RTCRtpHeaderExtensionCapability', where); if (e.uri === undefined || String(e.uri) === '') throw new TypeError(where + ': The uri is missing.'); return [String(e.uri), e.direction === undefined ? 'sendrecv' : rtcPick(e.direction, [...rtcWays, 'stopped'], 'RTCRtpTransceiverDirection', where)]; });
    if (l.length !== have.length || l.some((e, i) => e[0] !== have[i][1])) throw rtcFail('InvalidModificationError', where + ': The header extensions have to be the same ones.'); if (l.some(e => e[0] === rtcMid && e[1] !== 'sendrecv')) throw rtcFail('InvalidModificationError', where + ': The mid extension is needed.'); t.no2 = new Set(l.filter(e => e[1] === 'stopped').map(e => e[0])); t.no3.clear();
  }
  setCodecPreferences(l) {
    need('RTCRtpTransceiver', 'setCodecPreferences', arguments, 1); const t = this._tr, all = rtcHave(t.kind).map(rtcShape), key = c => JSON.stringify([low(c.mimeType), +c.clockRate, c.channels === undefined ? null : +c.channels, c.sdpFmtpLine === undefined ? null : String(c.sdpFmtpLine)]), known = all.map(key), want = [...new Set([...l].map(c => { c = rtcBag(c, 'RTCRtpCodec', "Failed to execute 'setCodecPreferences' on 'RTCRtpTransceiver'"); if (c.mimeType === undefined || c.clockRate === undefined) throw new TypeError("Failed to execute 'setCodecPreferences' on 'RTCRtpTransceiver': Required member is undefined."); return key({ ...c, mimeType: String(c.mimeType) }); }))];
    if (!want.length) { t.prefs = null; return; } if (want.every(k => k === key(rtcShape(rtcTones)))) throw rtcFail('InvalidModificationError', "Failed to execute 'setCodecPreferences' on 'RTCRtpTransceiver': Invalid codec preferences: codec list must have at least one non RTX, RED, FEC or Comfort Noise entry."); if (want.some(k => !known.includes(k))) throw rtcFail('InvalidModificationError', "Failed to execute 'setCodecPreferences' on 'RTCRtpTransceiver': Invalid codec preferences: Missing codec from codec capabilities."); t.prefs = want.map(k => known.indexOf(k));
  }
}
const RTCTrackEvent = rtcEvent('RTCTrackEvent', { receiver: [null, rtcSame], track: [null, rtcSame], streams: [Object.freeze([]), v => Object.freeze([...v])], transceiver: [null, rtcSame] }, { receiver: RTCRtpReceiver, track: MediaStreamTrack, transceiver: RTCRtpTransceiver }); rtcShows(RTCTrackEvent, '_rv', 'receiver track streams transceiver');

let rtcSource = 0;
const rtcTrans = (r, kind, dir, track, streams, more = {}, id = undefined) => {
  // Which header extensions are not wanted is taken over: those that the page has taken out, and those that were not agreed on.
  const first = r.trans.find(t => t.kind === kind && !t.stopping && !t.stopped), t = { r, kind, mid: null, dir, cur: null, fired: null, stopping: false, stopped: false, streams, prefs: null, byFar: false, used: false, byTrack: false, codecs: [], hears: [], says: [], exts: [], no2: new Set(first?.no2), no3: new Set(first?.no3), msids: [], linked: false, lone: null, m: null, ssrc: new Uint32Array(N.random(4))[0] >>> 0 || 1, no: ++rtcSource, ...more };
  t.sender = rtcNew(RTCRtpSender, '_sn', { t, track, dtmf: null, said: null, ways: rtcScaled([rtcEncoding({}, kind, '')], kind) }); if (kind === 'audio') t.sender._sn.dtmf = rtcOne(RTCDTMFSender, '_tm', { t, line: '', ms: 100, gap: 70, on: false }); t.src = strSrc(kind === 'video'); t.receiver = rtcNew(RTCRtpReceiver, '_rc', { t, track: strNew(kind, `remote ${kind}`, t.src, true, id), wait: null, seen: null }); t.obj = rtcNew(RTCRtpTransceiver, '_tr', t); r.trans.push(t); track?._mt.out.add(t); return t;
};
// Who says nothing about sizes means that each is half as large as the next.
const rtcScaled = (l, kind) => { if (kind === 'video') { const none = l.every(e => !e.scaleResolutionDownBy); l.forEach((e, i) => { e.scaleResolutionDownBy ||= none ? 2 ** (l.length - 1 - i) : 1; }); } return l; };
const rtcPut = (t, track) => { const s = t.sender._sn; s.track?._mt.out.delete(t); s.track = track; track?._mt.out.add(t); };
const rtcAble = t => t.stopping || t.stopped ? 'inactive' : t.dir;
const rtcMedia = (t, mid, dir, near = null, answers = false) => {
  let l = rtcHave(t.kind); if (t.prefs) l = t.prefs.map(i => l[i]); const same = c => near.codecs.find(x => rtcLike(x, c));
  // What has a number keeps it. An answer goes by what was offered, and by its order unless the page wants another one.
  if (answers) l = t.prefs ? l.flatMap(c => { const x = same(c); return x ? [{ ...c, pt: x.pt, fb: c.fb.filter(f => x.fb.includes(f)) }] : []; }) : near.codecs.flatMap(x => { const c = l.find(c => rtcLike(x, c)); return c ? [{ ...c, pt: x.pt, fb: c.fb.filter(f => x.fb.includes(f)) }] : []; });
  else if (near) { const taken = new Set(near.codecs.map(x => x.pt)); l = l.map(c => { const x = same(c); if (x) return { ...c, pt: x.pt }; let pt = c.pt; while (taken.has(pt)) pt = pt >= 127 ? 96 : Math.max(96, pt + 1); taken.add(pt); return { ...c, pt }; }); }
  // Who only sends says what can be sent, if that is anything.
  if (dir === 'sendonly' && l.some(c => c.out && c.name !== rtcTones.name)) l = l.filter(c => c.out);
  if (!l.some(c => c.name !== rtcTones.name)) return answers ? null : { kind: t.kind, proto: 'UDP/TLS/RTP/SAVPF', fmts: ['0'], mid, off: true };
  const know = rtcExts(t.kind).filter(e => !t.no2.has(e[1]) && (answers || !t.no3.has(e[1]))), have = know.map(e => e[1]), taken = new Set((near?.exts ?? []).map(e => e[0])), exts = near ? [...near.exts.filter(e => have.includes(e[1])), ...answers ? [] : know.filter(e => !near.exts.some(x => x[1] === e[1])).map(([id, u]) => { while (taken.has(id)) id = id % 14 + 1; taken.add(id); return [id, u]; })] : know, lines = exts.map(e => `a=extmap:${e[0]} ${e[1]}`); lines.push('a=' + dir);
  const s = t.sender._sn; if (rtcSends(dir)) for (const id of t.streams.length ? t.streams : ['-']) lines.push(`a=msid:${id} ${s.track?._mt.id ?? t.receiver._rc.track._mt.id}`);
  lines.push('a=rtcp-mux', 'a=rtcp-rsize'); for (const c of l) { lines.push(`a=rtpmap:${c.pt} ${c.name}/${c.clock}${c.ch > 1 ? '/' + c.ch : ''}`); for (const f of c.fb) lines.push(`a=rtcp-fb:${c.pt} ${f}`); if (c.fmtp) lines.push(`a=fmtp:${c.pt} ${c.fmtp}`); }
  if (rtcSends(dir)) lines.push(`a=ssrc:${t.ssrc} cname:${t.r.cname}`); return { kind: t.kind, proto: near && answers ? near.proto : 'UDP/TLS/RTP/SAVPF', fmts: l.map(c => String(c.pt)), mid, lines, off: false };
};
const rtcKeep = t => ({ linked: t.linked, mid: t.mid, cur: t.cur, msids: t.msids, fired: t.fired, m: t.m }), rtcOf = (r, m) => r.trans.find(t => t.mid !== null && t.mid === m.mid);
// Finds out which of ours each section of an offer is about.
const rtcMatch = (r, own, p, plan, was) => p.media.forEach((m, i) => {
  if (m.kind !== 'audio' && m.kind !== 'video') return; if (own) { const t = plan?.[i]; if (t && !m.off) t.mid = m.mid; return; } if (m.off && was[i]?.off || rtcOf(r, m)) return;
  let t = rtcHears(m.dir) ? r.trans.find(t => t.mid === null && t.kind === m.kind && !t.stopping && !t.stopped && t.byTrack) : null; if (!t) t = rtcTrans(r, m.kind, 'recvonly', null, [], { byFar: true }); t.mid = m.mid;
});
const rtcTracks = (r, own, type, news) => {
  const p = (own ? r.pendL || r.curL : r.pendR || r.curR).p, offer = type === 'offer';
  for (const m of p.media) {
    const t = rtcOf(r, m); if (!t) continue; if (m.off) { if (!offer || !own) rtcStopped(r, t, news); continue; } const dir = own ? m.dir : rtcTurned[m.dir];
    if (!own) t.msids = m.bare ? t.lone ??= [uuid()] : [...new Set(m.msids.map(x => x[0]).filter(x => x && x !== '-'))]; if (!own || !rtcHears(dir)) rtcHearing(r, t, rtcHears(dir), news);
    if (!offer) { t.cur = dir; t.fired = dir; if (rtcSends(dir)) t.sent = true; if (t.sender._sn.ways.length > 1) { t.sender._sn.ways.length = 1; delete t.sender._sn.ways[0].rid; } const s = own ? m : (r.pendL || r.curL).p.media.find(x => x.mid === m.mid) || m, f = own ? (r.pendR || r.curR).p.media.find(x => x.mid === m.mid) || m : m; t.m = f; const of = s => s.codecs.flatMap(x => { const c = rtcKnown[t.kind].find(c => rtcLike(x, c)); return c ? [{ ...c, pt: x.pt, fmtp: x.fmtp }] : []; }); t.codecs = of(own ? s : f); t.hears = of(s); t.says = of(f); t.exts = f.exts.filter(e => rtcExts(t.kind).some(x => x[1] === e[1])); t.no3 = new Set(rtcExts(t.kind).map(e => e[1]).filter(u => !t.exts.some(x => x[1] === u))); rtcSay(t); }
  }
  if (type === 'answer') for (const t of r.trans.slice()) if (t.stopped) { r.trans.splice(r.trans.indexOf(t), 1); t.mid = null; }
};
// Whether something comes from the other side now, and to which streams it belongs.
const rtcHearing = (r, t, on, news) => {
  const track = t.receiver._rc.track, was = rtcHears(t.fired ?? 'inactive'), have = t.inside ?? [], want = on ? t.msids.map(id => { let s = r.streams.get(id)?.deref(); if (!s) { s = new MediaStream(); s._ms.id = id; r.streams.set(id, new WeakRef(s)); } return s; }) : [];
  for (const s of have) if (!want.includes(s)) news.left.push([s, track]); for (const s of want) if (!have.includes(s)) news.gone.push([s, track]); t.inside = want; if (on && (!was || want.some(s => !have.includes(s)))) news.came.push([t, want]); if (!on && was) news.quiet.push(track); t.fired = on ? 'recvonly' : 'inactive';
};
const rtcPutBack = (r, t, k, news) => { if (t.byFar && t.used && k.mid === null) t.byTrack = true; if (rtcHears(k.fired ?? 'inactive') !== rtcHears(t.fired ?? 'inactive') || k.msids !== t.msids) { t.msids = k.msids; rtcHearing(r, t, rtcHears(k.fired ?? 'inactive'), news); } assignTo(t, k); rtcSay(t); };
const rtcEnds = (r, t, news) => { rtcHearing(r, t, false, news); t.stopping = t.stopped = true; t.mid = null; news.ended.push(t.receiver._rc.track); rtcSay(t); };
const rtcStopped = (r, t, news) => { if (t.stopped) return; rtcHearing(r, t, false, news); t.stopping = t.stopped = true; t.cur = null; news.ended.push(t.receiver._rc.track); rtcSay(t); };
const rtcStops = (r, t) => { if (t.stopped) return; t.stopping = t.stopped = true; strEnd(t.receiver._rc.track, true); };
const rtcTracksTell = (r, news) => {
  for (const t of news.quiet) strState(t, 'muted', true, 'mute'); for (const [s, t] of news.left) if (s._ms.l.has(t)) { strTake(s, t); deliver(s, new MediaStreamTrackEvent('removetrack', { track: t })); strActive(s); }
  for (const [s, t] of news.gone) if (!s._ms.l.has(t)) { strPut(s, t); deliver(s, new MediaStreamTrackEvent('addtrack', { track: t })); strActive(s); }
  for (const t of news.ended) strEnd(t, true); for (const [t, streams] of news.came) if (!r.closed) deliver(r.pc, new RTCTrackEvent('track', { receiver: t.receiver, track: t.receiver._rc.track, streams, transceiver: t.obj }));
};
const rtcOldWants = (r, o) => { for (const [k, kind] of [['offerToReceiveAudio', 'audio'], ['offerToReceiveVideo', 'video']]) { if (o[k] === undefined) continue; const l = r.trans.filter(t => t.kind === kind && !t.stopping); if (o[k]) { if (!l.some(t => rtcHears(t.dir))) rtcTrans(r, kind, 'recvonly', null, []); } else for (const t of l) t.dir = rtcWay(rtcSends(t.dir), false); } };
def(RTCPeerConnection.prototype, {
  getSenders() { return this._pc.trans.filter(t => !t.stopped).map(t => t.sender); }, getReceivers() { return this._pc.trans.filter(t => !t.stopped).map(t => t.receiver); }, getTransceivers() { return this._pc.trans.map(t => t.obj); },
  addTrack(track, ...streams) {
    const r = this._pc, where = "Failed to execute 'addTrack' on 'RTCPeerConnection'"; need('RTCPeerConnection', 'addTrack', arguments, 1); if (!(track instanceof MediaStreamTrack)) throw new TypeError(where + ": parameter 1 is not of type 'MediaStreamTrack'."); if (streams.some(s => !(s instanceof MediaStream))) throw new TypeError(where + ": parameter 2 is not of type 'MediaStream'.");
    if (r.closed) throw rtcFail('InvalidStateError', where + ": The RTCPeerConnection's signalingState is 'closed'."); if (r.trans.some(t => !t.stopped && t.sender._sn.track === track)) throw rtcFail('InvalidAccessError', where + ': A sender already exists for the track.'); const l = [...new Set(streams.map(s => s._ms.id))];
    let t = r.trans.find(t => t.kind === track._mt.kind && !t.sender._sn.track && !t.stopping && !t.stopped && !t.sent); if (t) { rtcPut(t, track); t.streams = l; t.dir = rtcWay(true, rtcHears(t.dir)); t.used = true; if (t.byFar && t.mid === null) t.byTrack = true; } else t = rtcTrans(r, track._mt.kind, 'sendrecv', track, l, { used: true, byTrack: true }); rtcSay(t); rtcWant(r); return t.sender;
  },
  removeTrack(s) {
    const r = this._pc, where = "Failed to execute 'removeTrack' on 'RTCPeerConnection'"; need('RTCPeerConnection', 'removeTrack', arguments, 1); if (!(s instanceof RTCRtpSender)) throw new TypeError(where + ": parameter 1 is not of type 'RTCRtpSender'."); if (r.closed) throw rtcFail('InvalidStateError', where + ": The RTCPeerConnection's signalingState is 'closed'."); const t = s._sn.t;
    if (t.r !== r) throw rtcFail('InvalidAccessError', where + ': The sender was not created by this peer connection.'); if (!r.trans.includes(t) || !s._sn.track || t.stopping || t.stopped) return; rtcPut(t, null); t.dir = rtcWay(false, rtcHears(t.dir)); rtcSay(t); rtcWant(r);
  },
  addTransceiver(what, o = undefined) {
    const r = this._pc, where = "Failed to execute 'addTransceiver' on 'RTCPeerConnection'"; need('RTCPeerConnection', 'addTransceiver', arguments, 1); const track = what instanceof MediaStreamTrack ? what : null, kind = track ? track._mt.kind : String(what); o = rtcBag(o, 'RTCRtpTransceiverInit', where);
    if (kind !== 'audio' && kind !== 'video') throw new TypeError(where + ": The argument provided as parameter 1 is not a valid MediaStreamTrack kind ('audio' or 'video')."); const dir = o.direction === undefined ? 'sendrecv' : rtcPick(o.direction, [...rtcWays, 'stopped'], 'RTCRtpTransceiverDirection', where); if (dir === 'stopped') throw new TypeError(where + ": 'stopped' cannot be set."); const l = o.streams === undefined ? [] : [...o.streams]; if (l.some(s => !(s instanceof MediaStream))) throw new TypeError(where + ": Failed to convert value to 'MediaStream'.");
    const ways = o.sendEncodings === undefined ? [] : [...o.sendEncodings].map(e => rtcEncoding(e, kind, where)); if (ways.length > 1 && (ways.some(e => e.rid === undefined) || new Set(ways.map(e => e.rid)).size < ways.length)) throw new TypeError(where + ': Every encoding needs a rid of its own.'); if (r.closed) throw rtcFail('InvalidStateError', where + ": The RTCPeerConnection's signalingState is 'closed'.");
    for (const e of ways) if (e.codec && !rtcHave(kind).some(c => c.out && rtcMeans(e.codec, c))) throw rtcFail('OperationError', where + ': Codec is not available.');
    const t = rtcTrans(r, kind, dir, track, [...new Set(l.map(s => s._ms.id))]); if (ways.length) { const l = ways.slice(0, kind === 'video' ? 3 : 1); if (l.length === 1) delete l[0].rid; t.sender._sn.ways = rtcScaled(l, kind); } rtcWant(r); return t.obj;
  },
});

// ---- the keys of a telephone
class RTCDTMFSender extends EventTarget {
  get toneBuffer() { return this._tm.line; }
  get canInsertDTMF() { const t = this._tm.t; return !t.stopping && !t.stopped && !t.r.closed && rtcSends(t.cur ?? 'inactive') && t.r.dtls?._dt.state === 'connected' && t.sender._sn.ways[0].active && t.says.some(c => c.name === rtcTones.name); }
  insertDTMF(tones, ms = 100, gap = 70) {
    need('RTCDTMFSender', 'insertDTMF', arguments, 1); const s = this._tm, t = s.t, where = "Failed to execute 'insertDTMF' on 'RTCDTMFSender'"; tones = String(tones).toUpperCase(); ms = +ms >>> 0; gap = +gap >>> 0;
    if (t.stopping || t.stopped) throw rtcFail('InvalidStateError', where + ': The transceiver is stopped.'); if (!rtcSends(t.cur ?? 'inactive') || !this.canInsertDTMF) throw rtcFail('InvalidStateError', where + ": The 'canInsertDTMF' attribute is false: this sender cannot send DTMF.");
    if (/[^0-9A-D#*,]/.test(tones)) throw rtcFail('InvalidCharacterError', where + ': The tones contain a character that is none.'); s.line = tones; s.ms = Math.min(6000, Math.max(40, ms)); s.gap = Math.max(30, gap); if (!tones || s.on) return; s.on = true; soon(() => rtcDial(this));
  }
}
addHandlers(RTCDTMFSender.prototype, ['tonechange']);
class RTCDTMFToneChangeEvent extends Event { constructor(type, o = undefined) { need2('RTCDTMFToneChangeEvent', arguments, 1); super(type, o); hide(this, '_tone', o?.tone === undefined ? '' : String(o.tone)); } get tone() { return this._tone; } }
const rtcDial = d => {
  const s = d._tm, t = s.t; s.on = false; if (t.stopped || t.r.closed || !rtcSends(t.cur ?? 'inactive')) return; const tone = s.line[0] ?? ''; s.line = s.line.slice(1);
  if (tone) { s.on = true; if (tone !== ',') N.rtcTone(t.r.id, t.mid, '0123456789*#ABCD'.indexOf(tone), s.ms); setTimeout(() => rtcDial(d), tone === ',' ? 2000 : s.ms + s.gap); }
  deliver(d, new RTCDTMFToneChangeEvent('tonechange', { tone }));
};
// The codec that is taken for sending.
const rtcSaying = t => { const way = t.sender._sn.ways[0], can = t.says.filter(c => c.out && c.name !== rtcTones.name); return way.codec && can.find(c => rtcMeans(way.codec, c)) || can[0]; };
// Tells the native side what to do with it, once everything that belongs together has been done.
const rtcSay = ({ r }) => { if (r.saying) return; r.saying = true; queueMicrotask(() => { r.saying = false; if (r.id && !r.closed) N.rtcPlan(r.id, JSON.stringify(rtcPlan(r))); }); };
const rtcPlan = r => ({ name: r.cname, parts: r.trans.filter(t => t.mid !== null && t.cur && !t.stopped).map(t => {
  const s = t.sender._sn, say = t.kind === 'audio' && rtcSends(t.cur) && s.ways[0].active && !t.stopping ? rtcSaying(t) : undefined, ext = u => t.exts.find(e => e[1] === u)?.[0] ?? 0;
  return { mid: t.mid, kinds: t.hears.filter(c => c.name !== rtcTones.name).map(c => ({ pt: c.pt, name: c.name })), mid_ext: ext(rtcMid), all_ext: ext(rtcAll2), look_ext: ext(rtcLook), level_ext: ext(rtcLoud), tones: say && t.says.find(c => c.name === rtcTones.name)?.pt || 0, hear: rtcHears(t.cur) && t.src.users.size ? strFeed(t.src) : 0, from: t.m?.ssrcs ?? [], nack: t.codecs.some(c => c.fb.includes('nack')), pli: t.codecs.some(c => c.fb.includes('nack pli')), say: say?.name ?? '', say_pt: say?.pt ?? 0, ssrc: t.ssrc, tap: say && s.track ? strTap(s.track) : 0 };
}) });
// How it goes with sound and pictures. `only` is one side of one of them.
const rtcMediaNumbers = (r, put, only) => {
  const used = new Set(), codec = (t, pt) => { const c = [...t.codecs, ...t.hears].find(c => c.pt === pt); if (!c) return {}; const id = `CT01${t.mid}_${pt}`; used.add(id); put(id, 'codec', { transportId: 'T01', payloadType: pt, mimeType: `${t.kind}/${c.name}`, clockRate: c.clock, ...t.kind === 'audio' ? { channels: c.ch } : {}, ...c.fmtp ? { sdpFmtpLine: c.fmtp } : {} }); return { codecId: id }; };
  for (const n of r.numbers ?? []) {
    const t = r.trans.find(t => t.mid === n.mid); if (!t || only && (only.t !== t || only.sends !== !n.in)) continue; const base = { ssrc: n.ssrc, kind: t.kind, transportId: 'T01', ...codec(t, n.pt) };
    if (n.in) put(`IT01${t.kind[0].toUpperCase()}${n.ssrc}`, 'inbound-rtp', { ...base, trackIdentifier: t.receiver._rc.track._mt.id, mid: t.mid, packetsReceived: n.got, bytesReceived: n.bytes, packetsLost: n.lost, jitter: n.jitter, ...t.kind === 'video' ? { framesReceived: n.frames, keyFramesDecoded: n.keys, nackCount: n.nacks, pliCount: n.plis, firCount: 0 } : {} });
    else {
      const id = `OT01${t.kind[0].toUpperCase()}${n.ssrc}`, src = `S${t.kind[0].toUpperCase()}${t.no}`, k = t.sender._sn.track; if (k) put(src, 'media-source', { trackIdentifier: k._mt.id, kind: t.kind });
      put(id, 'outbound-rtp', { ...base, ...k ? { mediaSourceId: src } : {}, mid: t.mid, ...t.kind === 'video' ? { encodingIndex: 0 } : {}, packetsSent: n.sent, bytesSent: n.bytes, active: t.sender._sn.ways[0].active, ...n.trip < 0 ? {} : { remoteId: 'R' + id } });
      if (n.trip >= 0) put('R' + id, 'remote-inbound-rtp', { ...base, localId: id, packetsLost: n.lost, fractionLost: n.part, jitter: n.jitter, roundTripTime: n.trip });
    }
  }
  // Those that have been agreed on, but have not sent anything yet.
  for (const t of r.trans) if (rtcSends(t.cur ?? 'inactive') && !t.stopped && !(r.numbers ?? []).some(n => !n.in && n.mid === t.mid) && (!only || only.t === t && only.sends)) put(`OT01${t.kind[0].toUpperCase()}${t.ssrc}`, 'outbound-rtp', { ssrc: t.ssrc, kind: t.kind, transportId: 'T01', ...codec(t, rtcSaying(t)?.pt), mid: t.mid, ...t.kind === 'video' ? { encodingIndex: 0 } : {}, packetsSent: 0, bytesSent: 0, active: t.sender._sn.ways[0].active });
};
