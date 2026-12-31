// ---------------------------------------------------------------- connections between pages
// Two pages say in descriptions (SDP, RFC 8829) what they want of each other, which this here writes and reads. The way
// through the network, the encryption and the channels are in `src/rtc/`: all that a connection has goes one way.
const rtcAll = new Map(), rtcLost = new FinalizationRegistry(no => N.rtcCertDrop(no)); let rtcId = BASE;
const rtcFail = (n, m) => new DOMException(m, n);
const rtcBag = (v, type, where) => { if (v === undefined || v === null) return {}; if (typeof v !== 'object' && typeof v !== 'function') throw new TypeError(`${where}: The provided value is not of type '${type}'.`); return v; };
const rtcPick = (v, l, type, where) => { v = String(v); if (!l.includes(v)) throw new TypeError(`${where}: The provided value '${v}' is not a valid enum value of type ${type}.`); return v; };
const rtcWhole = (v, most, k, where) => { v = +v; if (!Number.isFinite(v)) throw new TypeError(`${where}: Failed to read the '${k}' property: The provided value is not a number.`); v = Math.trunc(v); if (v < 0 || v > most) throw new TypeError(`${where}: Failed to read the '${k}' property: Value is outside the range.`); return v + 0; };
const rtcNew = (C, k, v) => { const o = Object.create(C.prototype); hide(o, k, v); return o; };
const rtcSoon = (r, f) => soon(() => { if (!r.closed) f(); });
// Random letters as ICE has them, 24 bits for every four.
const rtcLetters = n => { let s = ''; for (const b of new Uint8Array(N.random(n))) s += 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'[b & 63]; return s; };

const rtcDetails = ['data-channel-failure', 'dtls-failure', 'fingerprint-failure', 'sctp-failure', 'sdp-syntax-error', 'hardware-encoder-not-available', 'hardware-encoder-error'];
class RTCError extends DOMException {
  constructor(init, message = '') {
    if (!arguments.length) throw new TypeError("Failed to construct 'RTCError': 1 argument required, but only 0 present."); init = rtcBag(init, 'RTCErrorInit', "Failed to construct 'RTCError'"); if (init.errorDetail === undefined) throw new TypeError("Failed to construct 'RTCError': Failed to read the 'errorDetail' property from 'RTCErrorInit': Required member is undefined.");
    const n = (k, f) => init[k] === undefined ? null : f(init[k]), errorDetail = rtcPick(init.errorDetail, rtcDetails, 'RTCErrorDetailType', "Failed to construct 'RTCError'");
    super(message, 'OperationError'); hide(this, '_re', { errorDetail, sdpLineNumber: n('sdpLineNumber', v => v | 0), sctpCauseCode: n('sctpCauseCode', v => v | 0), receivedAlert: n('receivedAlert', v => v >>> 0), sentAlert: n('sentAlert', v => v >>> 0) });
  }
  get errorDetail() { return this._re.errorDetail; } get sdpLineNumber() { return this._re.sdpLineNumber; } get sctpCauseCode() { return this._re.sctpCauseCode; } get receivedAlert() { return this._re.receivedAlert; } get sentAlert() { return this._re.sentAlert; }
}

// ---- what is told
// `must` are those that have to be given, with what they have to be.
const rtcEvent = (name, fields, must) => ({ [name]: class extends Event {
  constructor(type, o = undefined) {
    if (arguments.length < (must ? 2 : 1)) throw new TypeError(`Failed to construct '${name}': ${must ? 2 : 1} argument${must ? 's' : ''} required, but only ${arguments.length} present.`);
    super(type, o); o = o || {}; for (const k of must ? Object.keys(must) : []) { const v = o[k]; if (v === undefined) throw new TypeError(`Failed to construct '${name}': Failed to read the '${k}' property from '${name}Init': Required member is undefined.`); if (!(v instanceof must[k])) throw new TypeError(`Failed to construct '${name}': Failed to read the '${k}' property from '${name}Init': Failed to convert value to '${must[k].name}'.`); }
    const s = {}; for (const k of Object.keys(fields)) s[k] = o[k] === undefined ? fields[k][0] : fields[k][1](o[k], k); hide(this, '_rv', s);
  }
} })[name];
const rtcShows = (C, k, l) => { for (const n of l.split(' ')) prop(C.prototype, n, Object.getOwnPropertyDescriptor({ get [n]() { return this[k][n]; } }, n).get); };
const rtcSame = v => v, rtcText = v => v === null ? null : usv(v);
const RTCPeerConnectionIceEvent = rtcEvent('RTCPeerConnectionIceEvent', { candidate: [null, v => { if (v !== null && !(v instanceof RTCIceCandidate)) throw new TypeError("Failed to construct 'RTCPeerConnectionIceEvent': Failed to read the 'candidate' property from 'RTCPeerConnectionIceEventInit': Failed to convert value to 'RTCIceCandidate'."); return v; }], url: [null, rtcText] });
class RTCPeerConnectionIceErrorEvent extends Event {
  constructor(type, o) {
    need2('RTCPeerConnectionIceErrorEvent', arguments, 2); super(type, o); o = o || {}; if (o.errorCode === undefined) throw new TypeError("Failed to construct 'RTCPeerConnectionIceErrorEvent': Failed to read the 'errorCode' property from 'RTCPeerConnectionIceErrorEventInit': Required member is undefined.");
    hide(this, '_rv', { address: o.address === undefined || o.address === null ? null : String(o.address), port: o.port === undefined || o.port === null ? null : o.port & 65535, url: o.url === undefined ? '' : String(o.url), errorCode: o.errorCode & 65535, errorText: o.errorText === undefined ? '' : usv(o.errorText) });
  }
}
rtcShows(RTCPeerConnectionIceEvent, '_rv', 'candidate url'); rtcShows(RTCPeerConnectionIceErrorEvent, '_rv', 'address port url errorCode errorText');

// ---- what is said to the other side
class RTCSessionDescription {
  constructor(d) {
    if (!arguments.length) throw new TypeError("Failed to construct 'RTCSessionDescription': 1 argument required, but only 0 present."); d = rtcBag(d, 'RTCSessionDescriptionInit', "Failed to construct 'RTCSessionDescription'"); if (d.type === undefined) throw new TypeError("Failed to construct 'RTCSessionDescription': Failed to read the 'type' property from 'RTCSessionDescriptionInit': Required member is undefined.");
    hide(this, '_sd', { type: rtcPick(d.type, rtcTypes, 'RTCSdpType', "Failed to construct 'RTCSessionDescription'"), sdp: d.sdp === undefined ? '' : String(d.sdp) });
  }
  get type() { return this._sd.type; } set type(v) { v = String(v); if (rtcTypes.includes(v)) this._sd.type = v; }
  get sdp() { return this._sd.sdp; } set sdp(v) { this._sd.sdp = String(v); }
  toJSON() { return { type: this._sd.type, sdp: this._sd.sdp }; }
}
const rtcTypes = ['offer', 'pranswer', 'answer', 'rollback'], rtcKinds = ['host', 'srflx', 'prflx', 'relay'];
// The parts of a candidate, or null if it is none. Whoever is `strict` goes by each word of RFC 8839.
const rtcCand = (t, strict = false) => {
  const m = /^(?:a=)?candidate:(\S+) (\d+) (\S+) (\d+) (\S+) (\d+) typ (\S+)((?: \S+)*)\s*$/i.exec(t); if (!m || +m[6] > 65535 || +m[4] > 0xffffffff || !rtcKinds.includes(low(m[7])) || !/^(udp|tcp|ssltcp)$/i.test(m[3])) return null;
  const w = m[8].trim().split(' '), more = {}; for (let i = 0; i + 1 < w.length; i += 2) more['$' + low(w[i])] = w[i + 1]; if (more.$rport !== undefined && !/^\d+$/.test(more.$rport) || more.$tcptype !== undefined && !['active', 'passive', 'so'].includes(low(more.$tcptype))) return null;
  if (strict && (/^a=/i.test(t) || !/^[a-z\d+/]{1,32}$/i.test(m[1]) || +m[2] < 1 || +m[2] > 256 || +m[4] < 1 || +m[4] > 0x7fffffff || more.$raddr === undefined !== (more.$rport === undefined) || low(m[7]) !== 'host' && more.$raddr === undefined || low(m[3]) === 'tcp' && low(m[7]) !== 'relay' && more.$tcptype === undefined)) return null;
  return { foundation: m[1], component: m[2] === '1' ? 'rtp' : m[2] === '2' ? 'rtcp' : null, priority: +m[4], address: m[5], protocol: low(m[3]), port: +m[6], type: low(m[7]), tcpType: more.$tcptype === undefined ? null : low(more.$tcptype), relatedAddress: more.$raddr ?? null, relatedPort: more.$rport === undefined ? null : +more.$rport & 65535, ufrag: more.$ufrag ?? null };
};
class RTCIceCandidate {
  constructor(o = undefined) {
    const where = "Failed to construct 'RTCIceCandidate'"; o = rtcBag(o, 'RTCIceCandidateInit', where); const { candidate = '', sdpMid = null, sdpMLineIndex = null, usernameFragment = null, relayProtocol = null, url = null } = o;
    const mid = sdpMid === null ? null : String(sdpMid), line = sdpMLineIndex === null ? null : +sdpMLineIndex & 65535; if (mid === null && line === null) throw new TypeError(where + ': sdpMid and sdpMLineIndex are both null.');
    const text = String(candidate), c = rtcCand(text, true) || {};
    hide(this, '_ic', { candidate: text, sdpMid: mid, sdpMLineIndex: line, foundation: null, component: null, priority: null, address: null, protocol: null, port: null, type: null, tcpType: null, relatedAddress: null, relatedPort: null, ...c, usernameFragment: usernameFragment === null ? null : String(usernameFragment), relayProtocol: relayProtocol === null ? null : rtcPick(relayProtocol, ['udp', 'tcp', 'tls'], 'RTCIceServerTransportProtocol', where), url: url === null ? null : usv(url) });
  }
  toJSON() { const { candidate, sdpMid, sdpMLineIndex, usernameFragment } = this._ic; return { candidate, sdpMid, sdpMLineIndex, usernameFragment }; }
}
rtcShows(RTCIceCandidate, '_ic', 'candidate sdpMid sdpMLineIndex foundation component priority address protocol port type tcpType relatedAddress relatedPort usernameFragment relayProtocol url');
class RTCIceCandidatePair { get local() { return this._ip.local; } get remote() { return this._ip.remote; } }

const rtcSyntax = (l, i, why) => new RTCError({ errorDetail: 'sdp-syntax-error', sdpLineNumber: i + 1 }, `Failed to parse SessionDescription. ${l[i] ?? ''} ${why}`);
const rtcWays = ['sendrecv', 'sendonly', 'recvonly', 'inactive'], rtcTurned = { sendrecv: 'sendrecv', sendonly: 'recvonly', recvonly: 'sendonly', inactive: 'inactive' };
const rtcSends = d => d === 'sendrecv' || d === 'sendonly', rtcHears = d => d === 'sendrecv' || d === 'recvonly', rtcWay = (s, h) => s ? h ? 'sendrecv' : 'sendonly' : h ? 'recvonly' : 'inactive';
// What a description says. Lines that nobody knows are passed over, as they have to be.
const rtcRead = text => {
  const l = text.split(/\r\n|\n|\r/), all = { attrs: [], media: [] }; let m = null; while (l.length && !l[l.length - 1]) l.pop();
  for (let i = 0; i < Math.max(4, l.length); i++) {
    const s = l[i] ?? '', k = s[0], v = s.slice(2); if (i < 3 && (k !== 'vos'[i] || s[1] !== '=')) throw rtcSyntax(l, i, `Expect line: ${'vos'[i]}=`); if (!/^[a-z]=/.test(s)) throw rtcSyntax(l, i, 'Invalid SDP line.');
    if (i === 0 && v !== '0') throw rtcSyntax(l, i, 'Expect line: v=0'); if (i === 1 && !/^\S+ \d+ \d+ \S+ \S+ \S+$/.test(v)) throw rtcSyntax(l, i, 'Expects 6 fields.');
    if (k === 'm') {
      const x = /^(\S+) (\d+)(?:\/\d+)? (\S+)((?: \S+)+)$/.exec(v); if (!x || +x[2] > 65535) throw rtcSyntax(l, i, 'Expects 4 fields at least.');
      m = { kind: x[1], port: +x[2], proto: x[3], fmts: x[4].slice(1).split(' '), attrs: [], at: i }; all.media.push(m); if (all.media.length > 1024) throw rtcSyntax(l, i, 'Too many sections.');
    } else if (k === 'a') { const j = v.indexOf(':'); (m || all).attrs.push([j < 0 ? v : v.slice(0, j), j < 0 ? '' : v.slice(j + 1), i]); }
  }
  const one = (a, n) => a.attrs.find(x => x[0] === n)?.[1], every = (a, n) => a.attrs.filter(x => x[0] === n), either = (m, n) => one(m, n) ?? one(all, n), mids = new Set();
  all.lite = one(all, 'ice-lite') !== undefined; all.bundle = every(all, 'group').map(x => x[1].split(' ').filter(Boolean)).filter(x => x[0] === 'BUNDLE').map(x => x.slice(1));
  all.media.forEach((m, i) => {
    m.mid = one(m, 'mid') ?? null; if (m.mid !== null) { if (mids.has(m.mid)) throw rtcSyntax(l, m.at, 'Two sections have the same mid.'); mids.add(m.mid); }
    m.dir = [...m.attrs, ...all.attrs].find(x => rtcWays.includes(x[0]))?.[0] ?? 'sendrecv'; m.ufrag = either(m, 'ice-ufrag') ?? null; m.pwd = either(m, 'ice-pwd') ?? null; m.setup = either(m, 'setup') ?? null; if (m.setup !== null && !['active', 'passive', 'actpass', 'holdconn'].includes(m.setup)) throw rtcSyntax(l, m.at, 'Invalid setup.');
    const prints = every(m, 'fingerprint'); m.prints = (prints.length ? prints : every(all, 'fingerprint')).map(x => { const p = /^(\S+) ((?:[0-9a-f]{2}:)*[0-9a-f]{2})\s*$/i.exec(x[1]); if (!p) throw rtcSyntax(l, x[2], 'Invalid fingerprint.'); return [low(p[1]), p[2].toUpperCase()]; });
    m.cands = every(m, 'candidate').map(x => 'candidate:' + x[1]); m.ended = one(m, 'end-of-candidates') !== undefined; m.mux = one(m, 'rtcp-mux') !== undefined; m.off = m.port === 0 && one(m, 'bundle-only') === undefined;
    m.data = m.kind === 'application' && /\bSCTP$/.test(m.proto);
    if (m.data) {
      const map = one(m, 'sctpmap'), old = map === undefined ? null : map.split(' '), port = one(m, 'sctp-port') ?? old?.[0] ?? '5000', most = one(m, 'max-message-size'); if (!/^\d+$/.test(port) || +port > 65535 || most !== undefined && !/^\d+$/.test(most)) throw rtcSyntax(l, m.at, 'Invalid channel.');
      m.sctp = +port; m.most = most === undefined ? 65536 : +most; return;
    }
    const of = (n, pt) => every(m, n).filter(x => x[1].startsWith(pt + ' ')).map(x => x[1].slice(pt.length + 1).trim()), any = every(m, 'rtcp-fb').filter(x => x[1].startsWith('* ')).map(x => x[1].slice(2));
    m.codecs = m.kind !== 'audio' && m.kind !== 'video' ? [] : m.fmts.map(pt => { const map = of('rtpmap', pt)[0] ?? { 0: 'PCMU/8000', 8: 'PCMA/8000', 9: 'G722/8000' }[pt]; if (!map || !/^\d+$/.test(pt) || +pt > 127) return null; const [name, clock, ch] = map.split('/'); return { pt: +pt, name, clock: +clock, ch: +(ch ?? 1), fmtp: of('fmtp', pt).join(';'), fb: [...of('rtcp-fb', pt), ...any] }; }).filter(c => c);
    m.exts = every(m, 'extmap').map(x => { const [id, uri] = x[1].split(' '); return [parseInt(id), uri]; });
    m.msids = every(m, 'msid').map(x => x[1].split(' ')); m.ssrcs = [...new Set(every(m, 'ssrc').map(x => parseInt(x[1]) >>> 0))]; m.repairs = every(m, 'ssrc-group').filter(x => x[1].startsWith('FID ')).map(x => x[1].split(' ').slice(1).map(Number));
    // Older ones say it with each source.
    m.bare = !m.msids.length; if (m.bare) { const s = every(m, 'ssrc').map(x => / msid:(\S+) (\S+)/.exec(x[1])).find(x => x); if (s) { m.msids.push([s[1], s[2]]); m.bare = false; } }
  });
  return all;
};

// ---- the ways
class RTCIceTransport extends EventTarget {
  get role() { return this._it.role; } get component() { return 'rtp'; } get state() { return this._it.state; } get gatheringState() { return this._it.gath; }
  getLocalCandidates() { return this._it.own.slice(); } getRemoteCandidates() { return this._it.far.slice(); } getSelectedCandidatePair() { return this._it.pair; }
  getLocalParameters() { const p = this._it.ownWord; return p && { usernameFragment: p[0], password: p[1] }; } getRemoteParameters() { const p = this._it.farWord; return p && { usernameFragment: p[0], password: p[1] }; }
}
addHandlers(RTCIceTransport.prototype, ['statechange', 'gatheringstatechange', 'selectedcandidatepairchange']);
class RTCDtlsTransport extends EventTarget { get iceTransport() { return this._dt.ice; } get state() { return this._dt.state; } getRemoteCertificates() { return this._dt.certs.map(copyBuf); } }
addHandlers(RTCDtlsTransport.prototype, ['statechange', 'error']);
class RTCSctpTransport extends EventTarget { get transport() { return this._st.dtls; } get state() { return this._st.state; } get maxMessageSize() { return this._st.most; } get maxChannels() { return this._st.count; } }
addHandlers(RTCSctpTransport.prototype, ['statechange']);
const rtcErrorEvent = rtcEvent('RTCErrorEvent', { error: [null, rtcSame] }, { error: RTCError }), RTCErrorEvent = rtcErrorEvent; rtcShows(RTCErrorEvent, '_rv', 'error');
const rtcOne = (C, k, v) => { const o = Object.setPrototypeOf(new EventTarget(), C.prototype); hide(o, k, v); return o; };

class RTCCertificate { get expires() { return this._ct.until; } getFingerprints() { return [{ algorithm: 'sha-256', value: low(this._ct.print) }]; } }
// The keys stay with the browser; this only has the number of one.
const rtcCertOf = t => { const [a, b, print] = t.split(' '), no = +a, until = +b, c = rtcNew(RTCCertificate, '_ct', { no, until, print }); rtcLost.register(c, no); return c; };

// ---- channels
const rtcChanStates = ['connecting', 'open', 'closing', 'closed'];
class RTCDataChannel extends EventTarget {
  get label() { return this._dc.label; } get ordered() { return this._dc.ordered; } get maxPacketLifeTime() { return this._dc.life; } get maxRetransmits() { return this._dc.tries; } get protocol() { return this._dc.protocol; } get negotiated() { return this._dc.negotiated; }
  get id() { return this._dc.id; } get readyState() { return rtcChanStates[this._dc.st]; } get bufferedAmount() { return this._dc.buf; }
  get bufferedAmountLowThreshold() { return this._dc.low; } set bufferedAmountLowThreshold(v) { this._dc.low = +v >>> 0; }
  get binaryType() { return this._dc.bin; } set binaryType(v) { v = String(v); if (v === 'blob' || v === 'arraybuffer') this._dc.bin = v; }
  close() {
    const c = this._dc; if (c.st > 1) return; c.st = 2;
    if (c.r.id && !c.r.closed) N.rtcShut(c.r.id, c.no); else rtcSoon(c.r, () => rtcChanOver(this, null));
  }
  send(data) {
    need('RTCDataChannel', 'send', arguments, 1); const c = this._dc, no = m => `Failed to execute 'send' on 'RTCDataChannel': ${m}`; if (c.st !== 1) throw rtcFail('InvalidStateError', no("RTCDataChannel.readyState is not 'open'"));
    const b = data instanceof Blob ? blobNow(data) : data instanceof ArrayBuffer || ArrayBuffer.isView(data) ? data : null, t = b ? '' : usv(data), n = b ? b.byteLength : N.utf8Length(t);
    if (n > c.r.sctp._st.most) throw new TypeError(no('Message size exceeds the limit of the other side.')); if (c.buf + n > 16 << 20) throw rtcFail('OperationError', no('RTCDataChannel send queue is full'));
    c.buf += n; c.sent[0]++; c.sent[1] += n; if (b) N.rtcData(c.r.id, c.no, copyBuf(b)); else N.rtcText(c.r.id, c.no, t);
  }
}
addHandlers(RTCDataChannel.prototype, ['open', 'bufferedamountlow', 'error', 'closing', 'close', 'message']);
const RTCDataChannelEvent = rtcEvent('RTCDataChannelEvent', { channel: [null, rtcSame] }, { channel: RTCDataChannel }); rtcShows(RTCDataChannelEvent, '_rv', 'channel');
const rtcChan = (r, no, o) => { const c = rtcOne(RTCDataChannel, '_dc', { r, no, id: null, st: 0, buf: 0, low: 0, bin: 'arraybuffer', sent: [0, 0], got: [0, 0], ...o }); r.chans.set(no, c); r.made[0]++; return c; };
const rtcChanOver = (ch, why) => {
  const c = ch._dc; c.r.chans.delete(c.no); if (c.st === 3) return; if (c.opened) c.r.made[2]++; c.st = 3; c.buf = 0;
  if (why !== null) deliver(ch, new RTCErrorEvent('error', { error: why })); deliver(ch, new Event('close'));
};
// Who has begun the encryption takes the even numbers.
const rtcChanNo = r => { const used = new Set([...r.chans.values()].map(c => c._dc.id)); let n = r.client ? 0 : 1; while (used.has(n)) n += 2; return n < (r.sctp._st.count ?? 65535) ? n : null; };
const rtcChanNos = r => { if (r.client !== null && r.sctp) for (const c of r.chans.values()) if (c._dc.id === null) c._dc.id = rtcChanNo(r); };
const rtcChanTell = (r, no) => { const c = r.chans.get(no)._dc; N.rtcChannel(r.id, no, c.id ?? -1, c.label, c.protocol, c.ordered, c.tries ?? -1, c.life ?? -1, c.negotiated); };

// ---- the settings
const rtcServerOf = (s, where) => {
  s = rtcBag(s, 'RTCIceServer', where); if (s.urls === undefined) throw new TypeError(`${where}: Failed to read the 'urls' property from 'RTCIceServer': Required member is undefined.`);
  const l = typeof s.urls === 'object' && s.urls !== null && typeof s.urls[Symbol.iterator] === 'function' ? [...s.urls].map(usv) : [usv(s.urls)], out = { urls: l }, ways = []; if (!l.length) throw rtcFail('SyntaxError', `${where}: ICE server parsing failed: Empty uri.`);
  for (const k of ['username', 'credential']) if (s[k] !== undefined) out[k] = usv(s[k]);
  for (const url of l) {
    const m = /^(stuns?|turns?):(\[[0-9a-f:.]+\]|[^\s:/?#@[\]\\]+)(?::(\d{1,5}))?(\?transport=(udp|tcp))?$/i.exec(url); if (!m || m[4] && low(m[1])[0] === 's' || +(m[3] ?? 1) > 65535) throw rtcFail('SyntaxError', `${where}: '${url}' is not a valid stun or turn URL.`);
    const way = low(m[1]), safe = way.endsWith('s'), turn = way[0] === 't';
    if (turn) { if (out.username === undefined || !out.credential) throw rtcFail('InvalidAccessError', `${where}: Both username and credential are required when the URL scheme is "turn" or "turns".`); if (enc(out.username).length > 509) throw rtcFail('InvalidAccessError', `${where}: The username is too long.`); }
    ways.push({ url, host: m[2].replace(/^\[|\]$/g, ''), port: +(m[3] ?? (safe ? 5349 : 3478)), user: turn ? out.username : '', pass: turn ? out.credential : '', other: safe || low(m[5] ?? 'udp') === 'tcp' });
  }
  return [out, ways];
};
const rtcSettings = (o, where) => {
  o = rtcBag(o, 'RTCConfiguration', where); const pick = (k, l, type) => o[k] === undefined ? l[0] : rtcPick(o[k], l, type, where), servers = o.iceServers === undefined ? [] : [...o.iceServers].map(s => rtcServerOf(s, where));
  const c = { iceServers: servers.map(s => s[0]), iceTransportPolicy: pick('iceTransportPolicy', ['all', 'relay'], 'RTCIceTransportPolicy'), bundlePolicy: pick('bundlePolicy', ['balanced', 'max-compat', 'max-bundle'], 'RTCBundlePolicy'), rtcpMuxPolicy: pick('rtcpMuxPolicy', ['require'], 'RTCRtcpMuxPolicy'), certificates: o.certificates === undefined ? [] : [...o.certificates], iceCandidatePoolSize: o.iceCandidatePoolSize === undefined ? 0 : rtcWhole(o.iceCandidatePoolSize, 255, 'iceCandidatePoolSize', where), alwaysNegotiateDataChannels: !!o.alwaysNegotiateDataChannels };
  for (const x of c.certificates) { if (!(x instanceof RTCCertificate)) throw new TypeError(`${where}: Failed to read the 'certificates' property from 'RTCConfiguration': Failed to convert value to 'RTCCertificate'.`); if (x._ct.until <= Date.now()) throw rtcFail('InvalidAccessError', `${where}: Expired certificate(s).`); }
  return [c, servers.flatMap(s => s[1])];
};
const rtcSet = (r, k, v, ev, to = r.pc) => { if (r[k] === v) return; r[k] = v; deliver(to, new Event(ev)); };

// ---- one after the other
// What is asked for while something is being done waits for its turn.
const rtcChain = (r, f) => {
  if (r.closed) return Promise.reject(rtcFail('InvalidStateError', "The RTCPeerConnection's signalingState is 'closed'."));
  return new Promise((ok, no) => {
    const go = () => {
      let p; try { p = Promise.resolve(f()); } catch (e) { p = Promise.reject(e); }
      const next = () => { if (r.late.length) rtcSoon(r, () => { for (const f of r.late.splice(0)) if (!r.closed) f(); }); r.line.shift(); if (r.line.length) r.line[0](); else if (r.lateAsk) { r.lateAsk = false; rtcWant(r); } };
      // Of what was asked of one that is closed by now, nothing is ever heard.
      p.then(v => { if (r.closed) return; ok(v); next(); }, e => { if (r.closed) return; no(e); next(); });
    };
    r.line.push(go); if (r.line.length === 1) go();
  });
};
const rtcTask = (r, f) => new Promise((ok, no) => rtcSoon(r, () => { try { ok(f()); } catch (e) { no(e); } }));
// What is still done with functions instead of promises.
const rtcOld = (p, ok, no) => { p.then(v => { if (ok) ok.call(G, v); }, e => { if (no) no.call(G, e); }); return Promise.resolve(); };
// Tells the page that it is time to talk to the other side again, once for each time that something is new.
const rtcWant = r => {
  if (r.line.length) { r.lateAsk = true; return; }
  rtcSoon(r, () => { if (r.line.length) { r.lateAsk = true; return; } if (r.sig !== 'stable') return; if (!rtcNews(r)) { r.asks = false; return; } if (r.asks) return; r.asks = true; deliver(r.pc, new Event('negotiationneeded')); });
};
const rtcNews = r => {
  if (r.again) return true; const own = r.curL?.p, far = r.curR?.p; if (r.wantsData && !own?.media.some(m => m.data)) return true;
  for (const t of r.trans) {
    const m = t.mid === null ? null : own?.media.find(m => m.mid === t.mid), f = t.mid === null ? null : far?.media.find(m => m.mid === t.mid); if (t.stopping && !t.stopped) return true;
    if (t.stopped) { if (m && f && !m.off && !f.off) return true; continue; } if (!m) return true;
    const dir = rtcAble(t), said = m.msids.map(x => x[0]).filter(x => x !== '-').sort().join(' '); if (rtcSends(dir) && said !== t.streams.slice().sort().join(' ')) return true;
    if (r.curL.type === 'offer' ? m.dir !== dir && f?.dir !== rtcTurned[dir] : m.dir !== rtcBoth(dir, rtcTurned[f?.dir ?? 'inactive'])) return true;
  }
  return false;
};
const rtcBoth = (a, b) => rtcWay(rtcSends(a) && rtcSends(b), rtcHears(a) && rtcHears(b));

// ---- writing descriptions
const rtcCertNow = r => { if (!r.cert) r.cert = r.cfg.certificates[0] || rtcCertOf(N.rtcCert(-1)); return r.cert; };
const rtcWord = () => [rtcLetters(4), rtcLetters(24)];
const rtcSection = (r, s, word, setup, lone) => {
  const l = [`m=${s.kind} ${s.off ? 0 : 9} ${s.proto} ${s.fmts.join(' ')}`, 'c=IN IP4 0.0.0.0']; if (s.off) { if (s.mid !== null && !s.bare) l.push(`a=mid:${s.mid}`); if (s.data) l.push('a=sctp-port:5000'); else l.push('a=inactive', ...s.lines ?? []); return l; }
  if (!s.data) l.push('a=rtcp:9 IN IP4 0.0.0.0'); l.push(`a=ice-ufrag:${word[0]}`, `a=ice-pwd:${word[1]}`, 'a=ice-options:trickle', `a=fingerprint:sha-256 ${rtcCertNow(r)._ct.print}`, `a=setup:${setup}`); if (!s.bare) l.push(`a=mid:${s.mid}`);
  if (s.data) l.push('a=sctp-port:5000', 'a=max-message-size:262144'); else l.push(...s.lines); return l;
};
const rtcWrite = (r, list, word, setup, bundle) => {
  const on = bundle.filter(m => list.some(s => s.mid === m && !s.off && !s.bare)), l = []; if (on.length) l.push('a=group:BUNDLE ' + on.join(' ')); l.push('a=extmap-allow-mixed', 'a=msid-semantic: WMS');
  for (const s of list) l.push(...rtcSection(r, s, word, setup)); const body = l.join('\r\n') + '\r\n';
  // The number is another one whenever something has changed.
  if (body !== r.body) { r.body = body; r.version++; } return `v=0\r\no=- ${r.session} ${r.version} IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n${body}`;
};
const rtcDataSection = (mid, off = false) => ({ kind: 'application', data: true, proto: 'UDP/DTLS/SCTP', fmts: ['webrtc-datachannel'], mid, off });
// The sections that both know of, in the order that they have to keep.
const rtcSlots = r => (r.pendL || r.pendR || r.curL)?.p.media ?? [];
const rtcOffer = (r, anew) => {
  const last = rtcSlots(r), used = new Set([r.curL, r.curR, r.pendL, r.pendR].flatMap(d => d ? d.p.media.map(m => m.mid) : [])); let n = 0; const free = () => { while (used.has(String(n))) n++; used.add(String(n)); return String(n); };
  const fresh = r.trans.filter(t => t.mid === null && !t.stopping && !t.stopped), list = [], plan = []; let data = false;
  const put = (t, i) => { const mid = free(); list[i] = rtcMedia(t, mid, rtcAble(t)); plan[i] = t; };
  last.forEach((m, i) => {
    const dead = r.sig === 'stable' && r.curL && r.curL.p.media[i]?.off || r.sig === 'stable' && r.curR?.p.media[i]?.off;
    if (m.data) { data = data || !dead; list[i] = rtcDataSection(m.mid, dead); plan[i] = null; if (dead && fresh.length) put(fresh.shift(), i); return; }
    const t = r.trans.find(t => t.mid === m.mid && t.mid !== null); if (t && !t.stopping && !t.stopped && !m.off) { list[i] = rtcMedia(t, m.mid, rtcAble(t), m); plan[i] = t; return; }
    if (dead && fresh.length) { put(fresh.shift(), i); return; } if (dead && r.wantsData && !data) { data = true; list[i] = rtcDataSection(free()); plan[i] = null; return; }
    list[i] = { kind: m.kind, proto: m.proto, fmts: m.fmts.slice(0, 1), mid: m.mid, off: true }; plan[i] = null;
  });
  if (r.cfg.alwaysNegotiateDataChannels && !data) { data = true; list.push(rtcDataSection(free())); plan.push(null); }
  for (const t of fresh) put(t, list.length); if (r.wantsData && !data) { list.push(rtcDataSection(free())); plan.push(null); }
  let word = r.word; if (!word || (anew || r.again) && r.curL) { r.nextWord = r.nextWord || rtcWord(); word = r.nextWord; if (!r.word) { r.word = word; r.nextWord = null; } }
  return { sdp: rtcWrite(r, list, word, 'actpass', list.filter(s => !s.off).map(s => s.mid)), plan };
};
const rtcAnswer = r => {
  const far = (r.pendR || r.curR).p, plan = [], old = r.curR?.p.media.find(m => !m.off)?.ufrag, now = far.media.find(m => !m.off), list = far.media.map((m, i) => {
    plan[i] = null; const off = { kind: m.kind, proto: m.proto, fmts: m.fmts.slice(0, 1), mid: m.mid, off: true }; if (m.off || !rtcIn(far, m)) return m.data ? { ...off, data: true } : off; if (m.data) return { ...rtcDataSection(m.mid), proto: m.proto, fmts: m.fmts };
    const t = r.trans.find(t => t.mid === m.mid && t.mid !== null); if (!t || t.stopped) return off; plan[i] = t; const s = rtcMedia(t, m.mid, rtcBoth(rtcAble(t), rtcTurned[m.dir]), m, true); return s || off;
  });
  // If they have begun anew, so do we.
  // Who gives no names hears none.
  far.media.forEach((m, i) => { if (m.lone) list[i].bare = true; });
  let word = r.word; if (!word || r.curL && now && old !== undefined && now.ufrag !== old) { r.nextWord = r.nextWord || rtcWord(); word = r.nextWord; if (!r.word) { r.word = word; r.nextWord = null; } }
  const setup = r.client !== null && r.curL ? r.client ? 'active' : 'passive' : now?.setup === 'active' ? 'passive' : 'active';
  return { sdp: rtcWrite(r, list, word, setup, far.bundle[0] ?? list.filter(s => !s.off).slice(0, 1).map(s => s.mid)), plan };
};
// There is only one way, so what is not to go along with the first section cannot be had.
const rtcIn = (p, m) => { const b = p.bundle[0]; return b ? b.includes(m.mid) : p.media.find(x => !x.off) === m; };

// ---- making them count
const rtcShown = (r, d, own) => {
  if (!d) return null; const l = own ? r.cands.filter(c => c.ufrag === d.word) : d.cands, over = own && r.over.has(d.word), key = l.length + (over ? '+' : '') + (own ? '' : d.over.length); if (d.shown?.key === key) return d.shown.v;
  let t = d.sdp; if (l.length || over || !own && d.over.length) {
    const s = t.split(/(?=^m=)/m), first = d.p.media.findIndex(m => !m.off); if (s.length === d.p.media.length) s.unshift('');
    const add = (i, more) => { if (!more.length || s[i + 1] === undefined) return; const x = s[i + 1]; s[i + 1] = own ? x.replace(/^(m=.*\r?\n(?:c=.*\r?\n)?(?:a=rtcp:.*\r?\n)?)/, (_, a) => a + more.join('')) : (x.endsWith('\n') ? x : x + '\r\n') + more.join(''); };
    if (own) {
      add(first, [...l.map(c => `a=${c.text}\r\n`), ...over ? ['a=end-of-candidates\r\n'] : []]);
      // Who does not wait for more goes by this one.
      const best = l.filter(c => c.kind === 3)[0] || l.filter(c => c.kind === 1)[0]; if (best && s[first + 1]) s[first + 1] = s[first + 1].replace(/^(m=\S+) \d+/, (_, a) => `${a} ${best.port}`).replace(/^c=.*$/m, `c=IN IP${best.host.includes(':') ? 6 : 4} ${best.host}`);
    } else d.p.media.forEach((m, i) => add(i, [...l.filter(c => c.at === i).map(c => `a=${c.text}\r\n`), ...d.over.includes(i) ? ['a=end-of-candidates\r\n'] : []]));
    t = s.join('');
  }
  d.shown = { key, v: new RTCSessionDescription({ type: d.type, sdp: t }) }; return d.shown.v;
};
const rtcTransports = r => { if (!r.dtls) { r.ice = rtcOne(RTCIceTransport, '_it', { role: null, state: 'new', gath: 'new', own: [], far: [], pair: null, ownWord: null, farWord: null }); r.dtls = rtcOne(RTCDtlsTransport, '_dt', { ice: r.ice, state: 'new', certs: [] }); } return r.dtls; };
const rtcRight = { local: { offer: ['stable', 'have-local-offer'], answer: ['have-remote-offer', 'have-local-pranswer'], rollback: ['have-local-offer', 'have-local-pranswer', 'have-remote-offer'] }, remote: { offer: ['stable', 'have-remote-offer'], answer: ['have-local-offer', 'have-remote-pranswer'], rollback: ['have-local-offer', 'have-remote-offer', 'have-remote-pranswer'] } };
const rtcApply = (r, own, type, sdp, plan) => {
  const side = own ? 'local' : 'remote', asked = type === 'pranswer' ? 'answer' : type; if (!rtcRight[side][asked].includes(r.sig)) throw rtcFail('InvalidStateError', `Failed to set ${side} ${type} sdp: Called in wrong state: ${r.sig}`);
  if (type === 'rollback') return rtcUndo(r);
  const p = rtcRead(sdp), was = rtcSlots(r), on = p.media.find(m => !m.off), wrong = t => new RTCError({ errorDetail: 'sdp-syntax-error' }, `Failed to set ${side} ${type} sdp: ${t}`), bad = t => rtcFail('InvalidAccessError', `Failed to set ${side} ${type} sdp: ${t}`);
  p.media.forEach((m, i) => { if (m.mid === null) m.lone = true; if (m.mid === null) m.mid = type === 'offer' ? was[i]?.mid ?? `m${i}` : was[i]?.mid ?? null; });
  if (type === 'offer' ? p.media.length < was.length : p.media.length !== was.length) throw bad('The number of m-lines does not match the one before.');
  p.media.forEach((m, i) => { const w = was[i]; if (!w) return; if (type !== 'offer' ? m.kind !== w.kind || m.mid !== w.mid || w.off && !m.off : m.mid !== w.mid && !w.off && !r.curR?.p.media[i]?.off && !r.curL?.p.media[i]?.off || m.mid === w.mid && m.kind !== w.kind) throw bad("The order of m-lines doesn't match the one before."); });
  if (own && plan && (plan.length !== p.media.length || p.media.some((m, i) => plan[i] ? plan[i].kind !== m.kind : !m.off && !m.data))) throw rtcFail('InvalidModificationError', `Failed to set ${side} ${type} sdp: The SDP does not match the previously generated SDP for this type`);
  // An answer can only take up what was offered.
  if (type !== 'offer') p.media.forEach((m, i) => { const w = (own ? r.pendR : r.pendL).p.media[i]; if (m.off || m.data || !w || w.off) return; if (rtcSends(m.dir) && !rtcHears(w.dir) || rtcHears(m.dir) && !rtcSends(w.dir)) throw bad('Incompatible send direction'); });
  if (!own) {
    const ids = new Set(); for (const m of p.media) for (const [s, t] of m.msids ?? []) if (t && !m.off) { const k = JSON.stringify([s, t, m.mid]), same = [...ids].some(x => { const y = JSON.parse(x); return y[0] === s && y[1] === t && y[2] !== m.mid; }); if (same) throw rtcFail('OperationError', `Failed to set ${side} ${type} sdp: Duplicate a=msid lines detected`); ids.add(k); }
    // Those would look like reports of how it goes (RFC 5761).
    for (const m of p.media) if (!m.off && m.codecs?.some(c => c.pt >= 64 && c.pt <= 95)) throw bad('The payload type numbers from 64 to 95 cannot be used.');
    // What a number stands for stays that.
    for (const m of p.media) { const w = (type === 'offer' ? r.curR : r.pendL || r.curL)?.p.media.find(x => x.mid === m.mid && !x.off); if (w && !m.off) for (const [id, uri] of m.exts ?? []) if (w.exts?.some(e => e[0] === id && e[1] !== uri) && w.exts.some(e => e[1] === uri)) throw bad(`RTP extension ID reassignment from ${id}`); }
  }
  for (const b of p.bundle) for (const x of b) if (!p.media.some(m => m.mid === x)) throw wrong(`A BUNDLE group contains a MID='${x}' matching no m= section.`);
  if (on) {
    if (!on.ufrag || !on.pwd) throw wrong('Called with SDP without ice-ufrag and ice-pwd.'); if (!/^[\w+/=-]{4,256}$/.test(on.ufrag) || !/^[\w+/=-]{22,256}$/.test(on.pwd)) throw bad('Invalid ICE parameters.'); if (!on.prints.length) throw bad('Called with SDP without DTLS fingerprint.');
    if (type !== 'offer' && !['active', 'passive'].includes(on.setup)) throw wrong('Failed to apply the DTLS setup: the answer must say who is active.'); if (type === 'offer' && !own && on.setup === null) on.setup = 'actpass';
    if (!own) for (const m of p.media) if (!m.off && !m.data && !m.mux && (m.kind === 'audio' || m.kind === 'video')) throw rtcFail('InvalidAccessError', `Failed to set ${side} ${type} sdp: rtcp-mux must be enabled when BUNDLE is enabled.`);
  }
  const d = { type, sdp, p, word: on?.ufrag ?? null, cands: [], over: [], shown: null };
  // How it was, in case of a step back.
  if (type === 'offer' && !r.saved) r.saved = { trans: r.trans.map(t => [t, rtcKeep(t)]), sctp: r.sctp, chans: null, word: r.word, had: !!r.dtls };
  const news = { gone: [], came: [], quiet: [], left: [], over: [], ended: [] }; if (type === 'offer') { rtcMatch(r, own, p, plan, was); } else if (type === 'answer') { r.nextWord = null; }
  if (on) rtcTransports(r);
  const dataOn = p.media.find(m => m.data), dataFar = own ? r.pendR?.p.media.find(m => m.data) : dataOn;
  if (dataOn && !dataOn.off && !r.sctp) r.sctp = rtcOne(RTCSctpTransport, '_st', { dtls: r.dtls, state: 'connecting', most: 65536, count: null });
  if (own || type !== 'offer') for (const m of p.media) { const t = m.data ? null : rtcOf(r, m); if (t) t.linked = !m.off; }
  if (type !== 'offer') {
    if (r.sctp && dataFar && !dataFar.off) r.sctp._st.most = dataFar.most === 0 ? 262144 : Math.min(262144, dataFar.most);
    if (dataOn?.off) news.over.push(...[...r.chans.values()].filter(c => c._dc.st < 2));
  }
  if (type === 'offer') { if (own) r.pendL = d; else r.pendR = d; r.sig = own ? 'have-local-offer' : 'have-remote-offer'; }
  else if (type === 'pranswer') { if (own) r.pendL = d; else r.pendR = d; r.sig = own ? 'have-local-pranswer' : 'have-remote-pranswer'; }
  else { if (own) { r.curL = d; r.curR = r.pendR; } else { r.curR = d; r.curL = r.pendL; } r.pendL = r.pendR = null; r.sig = 'stable'; r.saved = null; }
  if (type === 'answer') r.offer = r.answer = null; if (type !== 'offer' || !own) rtcTracks(r, own, type, news);
  rtcGo(r, own, type, d, on);
  if (type === 'answer') { r.asks = false; if (r.again && r.againWord !== r.word?.[0]) r.again = false; }
  return news;
};
// Back to how it was when nothing was offered yet.
const rtcUndo = (r, came) => {
  const news = { gone: [], came: [], quiet: [], left: [], over: [], ended: [] }, s = r.saved; r.pendL = r.pendR = null; r.sig = 'stable'; r.saved = null; if (!s) return news;
  for (const t of r.trans.slice()) { const k = s.trans.find(x => x[0] === t); if (k) rtcPutBack(r, t, k[1], news); else if (t.byFar && !t.used) { r.trans.splice(r.trans.indexOf(t), 1); rtcEnds(r, t, news); } else rtcPutBack(r, t, { mid: null, dir: t.dir, cur: null, msids: [], fired: null }, news); }
  r.sctp = s.sctp; if (r.word !== s.word || !r.curL) { r.word = r.curL ? s.word : null; r.nextWord = null; r.cands = r.cands.filter(c => c.ufrag === r.word?.[0]); if (r.curL) r.again = true; }
  if (!r.curL && r.ice) { r.ice._it.own = []; rtcSet(r.ice._it, 'gath', 'new', 'gatheringstatechange', r.ice); r.gathering = false; if (!s.had) r.ice = r.dtls = null; rtcSet(r, 'gath', 'new', 'icegatheringstatechange'); }
  return news;
};
// Looks for the way, and for who is at the other end of it.
const rtcGo = (r, own, type, d, on) => {
  if (!on) { if (type === 'answer' && r.dtls) rtcAlone(r); return; } const it = r.ice._it, mine = own ? on : type === 'offer' ? null : (r.pendL || r.curL).p.media.find(m => !m.off), offered = own === (type === 'offer');
  if (own && on.ufrag !== r.gathered) {
    r.gathered = on.ufrag; r.word = [on.ufrag, on.pwd]; r.nextWord = null; r.againWord = null; it.ownWord = r.word; it.own = []; const lead = it.role === 'controlling' || it.role === null ? type === 'offer' : it.role === 'controlling' || type === 'offer';
    it.role = r.curR?.p.lite || (r.pendR && r.pendR.p.lite) ? 'controlling' : lead ? 'controlling' : 'controlled'; rtcOpen(r); rtcSoon(r, () => { if (r.gathered !== on.ufrag) return; rtcSet(it, 'gath', 'gathering', 'gatheringstatechange', r.ice); rtcSet(r, 'gath', 'gathering', 'icegatheringstatechange'); });
    if (r.id) N.rtcGather(r.id, r.word[0], r.word[1], it.role === 'controlling', r.cfg.iceTransportPolicy === 'relay', JSON.stringify(r.servers)); else rtcHeard.gathered(r);
  }
  if (type === 'offer') return;
  const fd = own ? r.pendR || r.curR : d, f = fd.p.media.find(m => !m.off); if (!f) return;
  // Where there may be none, it is as if nobody could be reached.
  if (!r.id) { rtcSoon(r, () => rtcHeard.state(r, rtcIceStates.indexOf('failed'))); return; }
  if (f.ufrag !== r.farWord) { r.farWord = f.ufrag; it.farWord = [f.ufrag, f.pwd]; it.far = []; N.rtcFar(r.id, f.ufrag, f.pwd, fd.p.lite); if (it.state === 'disconnected' || it.state === 'failed') rtcSoon(r, () => { if (it.state === 'disconnected' || it.state === 'failed') rtcHeard.state(r, 1); }); }
  for (const m of fd.p.media) if (!m.off) for (const c of m.cands) rtcAdd(r, c, fd.p.media.indexOf(m), m.mid);
  const l = r.lateCands; r.lateCands = []; for (const [c, w] of l) if (w === null || w === f.ufrag) rtcAdd(r, ...c); else r.lateCands.push([c, w]);
  if (fd.p.media.some(m => m.ended) || fd.over.length) N.rtcEnd(r.id);
  const setup = own ? on.setup : on.setup === 'active' ? 'passive' : 'active', key = JSON.stringify(f.prints);
  if (r.prints !== key) { r.prints = key; r.client = setup === 'active'; N.rtcSecure(r.id, r.client, rtcCertNow(r)._ct.no, f.prints.flat()); }
  const own2 = (r.pendL || r.curL).p.media.find(m => m.data && !m.off), far2 = fd.p.media.find(m => m.data && !m.off); if (own2 && far2 && !r.ports) { r.ports = true; rtcChanNos(r); N.rtcSctp(r.id, own2.sctp, far2.sctp); }
};
// Nothing is left that would need a way, so it is as if there had never been one.
const rtcAlone = r => {
  if (r.id) { rtcAll.delete(r.id); N.rtcClose(r.id); r.id = 0; } const { ice, dtls, sctp } = r; assignTo(r, { ice: null, dtls: null, sctp: null, word: null, nextWord: null, gathered: null, farWord: null, prints: null, client: null, ports: false, lateCands: [] });
  ice._it.state = 'closed'; ice._it.pair = null; dtls._dt.state = 'closed'; if (sctp && sctp._st.state !== 'closed') { sctp._st.state = 'closed'; deliver(sctp, new Event('statechange')); } deliver(dtls, new Event('statechange')); deliver(ice, new Event('statechange'));
  if (!r.closed) rtcSet(r, 'gath', 'new', 'icegatheringstatechange');
};
const rtcOpen = r => { if (r.id) return; const id = rtcId = after(rtcId); if (!N.rtcOpen(id)) return; r.id = id; rtcAll.set(id, r); for (const no of r.chans.keys()) rtcChanTell(r, no); };
const rtcAdd = (r, text, at, mid) => {
  const c = rtcCand(text); if (!c || c.component !== 'rtp') return; const l = r.ice._it.far; if (l.some(x => x._ic.address === c.address && x._ic.port === c.port && x._ic.protocol === c.protocol && x._ic.type === c.type) || l.length >= 200) return;
  l.push(new RTCIceCandidate({ candidate: text, sdpMid: mid, sdpMLineIndex: at, usernameFragment: r.farWord })); if (c.protocol === 'udp') N.rtcAdd(r.id, rtcKinds.indexOf(c.type), c.address, c.port, c.priority);
};
// What the page hears of a new description, in the order that the standard has.
const rtcTell = (r, before, news) => {
  if (r.sig !== before) deliver(r.pc, new Event('signalingstatechange'));
  for (const c of news.over) rtcChanOver(c, new RTCError({ errorDetail: 'data-channel-failure' }, 'The other side does not want channels.'));
  rtcTracksTell(r, news);
};

class RTCPeerConnection extends EventTarget {
  constructor(o = undefined) {
    const where = "Failed to construct 'RTCPeerConnection'", [cfg, servers] = rtcSettings(o, where); if (rtcOpenOnes.size >= 500) for (const w of rtcOpenOnes) if (!w.deref()) rtcOpenOnes.delete(w); if (rtcOpenOnes.size >= 500) throw rtcFail('UnknownError', where + ': Cannot create so many PeerConnections'); super();
    const r = { pc: this, id: 0, late: [], cfg, servers, cert: null, sig: 'stable', gath: 'new', iceState: 'new', conn: 'new', curL: null, curR: null, pendL: null, pendR: null, offer: null, answer: null, line: [], lateAsk: false, asks: false, closed: false, again: false, againWord: null, trans: [], streams: new Map(), chans: new Map(), chanNo: 0, made: [0, 0, 0], wantsData: false, sctp: null, dtls: null, ice: null, word: null, nextWord: null, gathered: null, gathering: false, farWord: null, prints: null, client: null, ports: false, cands: [], over: new Set(), lateCands: [], saved: null, body: '', version: 1, session: String(BigInt.asUintN(62, new BigUint64Array(N.random(8))[0])), counts: [], cname: rtcLetters(16) };
    hide(this, '_pc', r); r.ref = new WeakRef(this); rtcOpenOnes.add(r.ref);
  }
  static generateCertificate(how) {
    const where = "Failed to execute 'generateCertificate' on 'RTCPeerConnection'", no = (n, m) => Promise.reject(n ? rtcFail(n, m) : new TypeError(m)); if (!arguments.length) return no('', where + ': 1 argument required, but only 0 present.');
    const o = typeof how === 'object' && how !== null ? how : { name: String(how) }, name = String(o.name).toUpperCase(); let until = 30 * 864e5; if (o.expires !== undefined) { until = +o.expires; if (!(until >= 0)) return no('', where + ': Failed to read the \'expires\' property.'); } until = Date.now() + Math.min(until, 365 * 864e5);
    if (name === 'ECDSA') return String(o.namedCurve).toUpperCase() === 'P-256' ? Promise.resolve(rtcCertOf(N.rtcCert(until))) : no('NotSupportedError', where + ': The elliptic curve is not supported.');
    if (name !== 'RSASSA-PKCS1-V1_5') return no('NotSupportedError', where + ': Algorithm: Unrecognized name'); const e = o.publicExponent instanceof Uint8Array ? [...o.publicExponent].reduce((a, b) => a * 256 + b, 0) : 0, h = String(typeof o.hash === 'object' && o.hash !== null ? o.hash.name : o.hash).toUpperCase();
    if (e !== 65537 || ![2048, 3072, 4096].includes(+o.modulusLength) || h !== 'SHA-256') return no('NotSupportedError', where + ': The algorithm is not supported.');
    return new Promise((ok, bad) => { const id = rtcId = after(rtcId); rtcAsks.set(id, l => l ? ok(rtcCertOf(l)) : bad(rtcFail('OperationError', where + ': No key could be made.'))); N.rtcCertRsa(id, +o.modulusLength, until); });
  }
  get localDescription() { const r = this._pc; return rtcShown(r, r.pendL || r.curL, true); } get currentLocalDescription() { return rtcShown(this._pc, this._pc.curL, true); } get pendingLocalDescription() { return rtcShown(this._pc, this._pc.pendL, true); }
  get remoteDescription() { const r = this._pc; return rtcShown(r, r.pendR || r.curR, false); } get currentRemoteDescription() { return rtcShown(this._pc, this._pc.curR, false); } get pendingRemoteDescription() { return rtcShown(this._pc, this._pc.pendR, false); }
  get signalingState() { return this._pc.sig; } get iceGatheringState() { return this._pc.gath; } get iceConnectionState() { return this._pc.iceState; } get connectionState() { return this._pc.conn; }
  get canTrickleIceCandidates() { const d = this._pc.pendR || this._pc.curR; return d ? /^a=ice-options:.*\btrickle\b/m.test(d.sdp) : null; } get sctp() { return this._pc.sctp; }
  getConfiguration() { const c = this._pc.cfg; return { ...c, iceServers: c.iceServers.map(s => ({ ...s, urls: s.urls.slice() })), certificates: c.certificates.slice() }; }
  setConfiguration(o = undefined) {
    const r = this._pc, where = "Failed to execute 'setConfiguration' on 'RTCPeerConnection'"; if (r.closed) throw rtcFail('InvalidStateError', where + ": The RTCPeerConnection's signalingState is 'closed'."); const [c, servers] = rtcSettings(o, where), no = k => { throw rtcFail('InvalidModificationError', `${where}: Attempted to modify the PeerConnection's configuration in an unsupported way: ${k}`); };
    if (o && o.certificates !== undefined && (c.certificates.length !== r.cfg.certificates.length || c.certificates.some((x, i) => x !== r.cfg.certificates[i]))) no('certificates'); if (c.bundlePolicy !== r.cfg.bundlePolicy) no('bundlePolicy'); if (c.alwaysNegotiateDataChannels !== r.cfg.alwaysNegotiateDataChannels) no('alwaysNegotiateDataChannels'); if (r.curL || r.pendL) { if (c.iceCandidatePoolSize !== r.cfg.iceCandidatePoolSize) no('iceCandidatePoolSize'); }
    // Other servers count from the next search on.
    if (c.iceTransportPolicy !== r.cfg.iceTransportPolicy && r.word) { r.again = true; r.againWord = r.word[0]; } c.certificates = r.cfg.certificates; r.cfg = c; r.servers = servers;
  }
  createOffer(a = undefined, b = undefined, c = undefined) {
    const r = this._pc, old = typeof a === 'function', o = rtcBag(old ? c : a, 'RTCOfferOptions', "Failed to execute 'createOffer' on 'RTCPeerConnection'");
    const p = rtcChain(r, () => { if (r.sig !== 'stable' && r.sig !== 'have-local-offer') throw rtcFail('InvalidStateError', `Failed to execute 'createOffer' on 'RTCPeerConnection': Called in wrong state: ${r.sig}`); rtcOldWants(r, o); return rtcTask(r, () => { r.offer = rtcOffer(r, !!o.iceRestart); return { type: 'offer', sdp: r.offer.sdp }; }); });
    return old ? rtcOld(p, a, b) : p;
  }
  createAnswer(a = undefined, b = undefined) {
    const r = this._pc, old = typeof a === 'function', p = rtcChain(r, () => { if (r.sig !== 'have-remote-offer' && r.sig !== 'have-local-pranswer') throw rtcFail('InvalidStateError', "Failed to execute 'createAnswer' on 'RTCPeerConnection': PeerConnection cannot create an answer in a state other than have-remote-offer or have-local-pranswer."); return rtcTask(r, () => { r.answer = rtcAnswer(r); return { type: 'answer', sdp: r.answer.sdp }; }); });
    return old ? rtcOld(p, a, b) : p;
  }
  setLocalDescription(d = undefined, a = undefined, b = undefined) {
    const r = this._pc, where = "Failed to execute 'setLocalDescription' on 'RTCPeerConnection'"; d = rtcBag(d, 'RTCLocalSessionDescriptionInit', where); const type0 = d.type === undefined ? null : rtcPick(d.type, rtcTypes, 'RTCSdpType', where), sdp0 = d.sdp === undefined ? '' : String(d.sdp);
    const p = rtcChain(r, () => {
      const type = type0 ?? (['stable', 'have-local-offer', 'have-remote-pranswer'].includes(r.sig) ? 'offer' : 'answer'); let sdp = sdp0, plan = null;
      if (type === 'offer') { if (!rtcRight.local.offer.includes(r.sig)) throw rtcFail('InvalidStateError', `${where}: Called in wrong state: ${r.sig}`); if (!sdp) { r.offer = rtcOffer(r, r.offer?.sdp.includes(`a=ice-ufrag:${r.nextWord?.[0]}\r`)); sdp = r.offer.sdp; } else if (!r.offer) throw rtcFail('InvalidModificationError', where + ': The SDP does not match the previously generated SDP for this type'); plan = r.offer.plan; }
      else if (type !== 'rollback') { if (!rtcRight.local.answer.includes(r.sig)) throw rtcFail('InvalidStateError', `${where}: Called in wrong state: ${r.sig}`); if (!sdp && !(type0 && r.answer)) r.answer = rtcAnswer(r); if (!sdp) sdp = r.answer.sdp; else if (!r.answer) throw rtcFail('InvalidModificationError', where + ': The SDP does not match the previously generated SDP for this type'); plan = r.answer.plan; }
      return rtcStep(r, true, type, sdp, plan, where);
    });
    return typeof a === 'function' ? rtcOld(p, a, b) : p;
  }
  setRemoteDescription(d, a = undefined, b = undefined) {
    const r = this._pc, where = "Failed to execute 'setRemoteDescription' on 'RTCPeerConnection'"; if (!arguments.length) throw new TypeError(where + ': 1 argument required, but only 0 present.'); d = rtcBag(d, 'RTCSessionDescriptionInit', where); if (d.type === undefined) throw new TypeError(where + ": Failed to read the 'type' property from 'RTCSessionDescriptionInit': Required member is undefined.");
    const type = rtcPick(d.type, rtcTypes, 'RTCSdpType', where), sdp = d.sdp === undefined ? '' : String(d.sdp);
    const p = rtcChain(r, () => rtcStep(r, false, type, sdp, null, where)); return typeof a === 'function' ? rtcOld(p, a, b) : p;
  }
  addIceCandidate(c = undefined, a = undefined, b = undefined) {
    const r = this._pc, where = "Failed to execute 'addIceCandidate' on 'RTCPeerConnection'"; const { candidate = '', sdpMid = null, sdpMLineIndex = null, usernameFragment = null } = rtcBag(c, 'RTCIceCandidateInit', where), text = String(candidate), mid = sdpMid === null ? null : String(sdpMid), line = sdpMLineIndex === null ? null : +sdpMLineIndex & 65535, word = usernameFragment === null ? null : String(usernameFragment);
    if (text && mid === null && line === null) return Promise.reject(new TypeError(where + ': Candidate missing values for both sdpMid and sdpMLineIndex'));
    const p = rtcChain(r, () => {
      const d = r.pendR || r.curR; if (!d) throw rtcFail('InvalidStateError', where + ': The remote description was null'); const l = d.p.media, all = mid === null && line === null, i = all ? -1 : mid !== null ? l.findIndex(m => m.mid === mid) : line < l.length ? line : -1;
      if (!all && i < 0) throw rtcFail('OperationError', where + ': Error processing ICE candidate'); if (!all && l[i].off) return; const at = all ? l.findIndex(m => !m.off) : i, ds = [r.pendR, r.curR].filter(x => x), to = word === null ? d : ds.find(x => x.word === word || x.p.media[at]?.ufrag === word); if (!to) throw rtcFail('OperationError', where + ': Error processing ICE candidate');
      if (text && !rtcCand(text)) throw rtcFail('OperationError', where + ': Error processing ICE candidate');
      return new Promise((ok, no) => rtcSoon(r, () => {
        if (!text) { for (const k of all ? l.map((m, k) => k).filter(k => !l[k].off) : [at]) if (!to.over.includes(k)) to.over.push(k); if (r.id && r.farWord === to.word) N.rtcEnd(r.id); return ok(); }
        const bare = text.replace(/^a=/, ''); if (!to.cands.some(x => x.at === at && x.text === bare)) to.cands.push({ at, text: bare }); if (word !== null && word !== to.word) return ok(); if (r.id && r.farWord === to.word) rtcAdd(r, bare, at, l[at].mid); else r.lateCands.push([[bare, at, l[at].mid], to.word]); ok();
      }));
    });
    return typeof a === 'function' ? rtcOld(p, a, b) : p;
  }
  restartIce() { const r = this._pc; if (r.closed) return; r.again = true; r.againWord = r.word?.[0] ?? null; rtcWant(r); }
  createDataChannel(label, o = undefined) {
    need('RTCPeerConnection', 'createDataChannel', arguments, 1); const r = this._pc, where = "Failed to execute 'createDataChannel' on 'RTCPeerConnection'"; label = usv(label); o = rtcBag(o, 'RTCDataChannelInit', where); const whole = k => o[k] === undefined ? null : rtcWhole(o[k], 65535, k, where), no = m => { throw new TypeError(`${where}: ${m}`); };
    const id = whole('id'), life = whole('maxPacketLifeTime'), tries = whole('maxRetransmits'), negotiated = !!o.negotiated, ordered = o.ordered === undefined ? true : !!o.ordered, protocol = o.protocol === undefined ? '' : usv(o.protocol); if (r.closed) throw rtcFail('InvalidStateError', where + ": The RTCPeerConnection's signalingState is 'closed'.");
    if (enc(label).length > 65535) no('RTCDataChannel label is too long'); if (enc(protocol).length > 65535) no('RTCDataChannel protocol is too long'); if (life !== null && tries !== null) no('RTCDataChannel cannot have both max retransmits and max lifetime'); if (negotiated && id === null) no('RTCDataChannel must have id set if negotiated is true'); if (negotiated && id > 65534) no('RTCDataChannel cannot have id > 65534');
    if (negotiated && [...r.chans.values()].some(c => c._dc.id === id) || negotiated && r.sctp?._st.count !== null && id >= r.sctp?._st.count || r.sctp?._st.state === 'closed') throw rtcFail('OperationError', where + ': RTCDataChannel creation failed'); if (r.chans.size >= 65535) throw rtcFail('OperationError', where + ': Too many channels.');
    const mine = negotiated ? id : r.sctp && r.client !== null ? rtcChanNo(r) : null; if (mine === null && r.sctp && r.client !== null) throw rtcFail('OperationError', where + ': RTCDataChannel creation failed');
    const no2 = ++r.chanNo, c = rtcChan(r, no2, { label, protocol, ordered, life, tries, negotiated, id: mine }); if (r.id) rtcChanTell(r, no2); if (!r.wantsData) { r.wantsData = true; if (!r.cfg.alwaysNegotiateDataChannels || !(r.pendL || r.curL)?.p.media.some(m => m.data && !m.off)) rtcWant(r); } return c;
  }
  getStats(which = null) { return rtcStats(this._pc, which); }
  close() {
    const r = this._pc; if (r.closed) return; r.closed = true; r.sig = 'closed'; rtcOpenOnes.delete(r.ref); for (const t of r.trans) rtcStops(r, t);
    if (r.id) { rtcAll.delete(r.id); N.rtcClose(r.id); r.id = 0; }
    const l = [...r.chans.values()]; r.chans.clear(); for (const c of l) { const was = c._dc.st; c._dc.st = 3; if (was < 3) soon(() => deliver(c, new Event('close'))); }
    if (r.sctp) r.sctp._st.state = 'closed'; if (r.dtls) r.dtls._dt.state = 'closed'; if (r.ice) { r.ice._it.state = 'closed'; r.ice._it.pair = null; } r.iceState = r.conn = 'closed'; for (const f of r.counts.splice(0)) f(null);
  }
}
const rtcOpenOnes = new Set(), rtcAsks = new Map();
addHandlers(RTCPeerConnection.prototype, ['negotiationneeded', 'icecandidate', 'icecandidateerror', 'signalingstatechange', 'iceconnectionstatechange', 'icegatheringstatechange', 'connectionstatechange', 'datachannel', 'track']);
const rtcStep = (r, own, type, sdp, plan, where) => new Promise((ok, no) => {
  const side = own ? 'local' : 'remote'; if (!rtcRight[side][type === 'pranswer' ? 'answer' : type].includes(r.sig) && !(!own && type === 'offer' && r.sig === 'have-local-offer')) throw rtcFail('InvalidStateError', `${where}: Failed to set ${side} ${type} sdp: Called in wrong signalingState: ${r.sig}`);
  let bad = null; if (type !== 'rollback') try { rtcRead(sdp); } catch (e) { bad = e; }
  rtcSoon(r, () => {
    const back = !own && type === 'offer' && r.sig === 'have-local-offer'; if (bad && !back) return no(bad); const before = r.sig;
    try {
      // Who has offered something and is offered something instead takes it back.
      if (back) { const news = rtcUndo(r); rtcTell(r, before, news); return rtcSoon(r, () => { if (bad) return no(bad); try { const mid = r.sig, more = rtcApply(r, false, type, sdp, null); rtcTell(r, mid, more); } catch (e) { return no(e); } done(); }); }
      else { const news = rtcApply(r, own, type, sdp, plan); rtcTell(r, before, news); }
    } catch (e) { return no(e); }
    done();
  });
  const done = () => { if (r.closed) return; ok(); if (r.sig === 'stable') { r.asks = false; rtcWant(r); } rtcStates(r); };
});

// ---- what comes from below
// The states of the connection follow from those of its one way.
const rtcStates = r => {
  if (r.closed) return; const it = r.ice?._it.state ?? 'new', dt = r.dtls?._dt.state ?? 'new'; rtcSet(r, 'iceState', it, 'iceconnectionstatechange');
  const c = it === 'failed' || dt === 'failed' ? 'failed' : it === 'disconnected' ? 'disconnected' : it === 'new' && (dt === 'new' || dt === 'closed') ? 'new' : (it === 'connected' || it === 'completed') && (dt === 'connected' || dt === 'closed') ? 'connected' : 'connecting'; if (!r.closed) rtcSet(r, 'conn', c, 'connectionstatechange');
};
const rtcIceStates = ['new', 'checking', 'connected', 'completed', 'disconnected', 'failed'];
const rtcHeard = {
  own(r, [kind, port, prio, start], [host, url]) {
    const foundation = start >>> 0, word = r.word?.[0], d = r.pendL || r.curL; if (!d) return; const at = Math.max(0, d.p.media.findIndex(m => !m.off)), mid = d.p.media[at]?.mid ?? null, text = `candidate:${foundation} 1 udp ${prio} ${host} ${port} typ ${rtcKinds[kind]}${kind ? ` raddr ${host.includes(':') ? '::' : '0.0.0.0'} rport 0` : ''} generation 0 ufrag ${word}`;
    r.cands.push({ text, kind, host, port, ufrag: word, url: url || null }); const c = new RTCIceCandidate({ candidate: text, sdpMid: mid, sdpMLineIndex: at, usernameFragment: word, ...kind ? { url } : {}, ...kind === 3 ? { relayProtocol: 'udp' } : {} }); r.ice._it.own.push(c); deliver(r.pc, new RTCPeerConnectionIceEvent('icecandidate', { candidate: c, url: url || null }));
  },
  trouble(r, url, code, text) { deliver(r.pc, new RTCPeerConnectionIceErrorEvent('icecandidateerror', { url, errorCode: code, errorText: text, address: null, port: null })); },
  gathered(r) {
    const word = r.word?.[0], d = r.pendL || r.curL; if (!d || r.over.has(word)) return; r.over.add(word); const at = Math.max(0, d.p.media.findIndex(m => !m.off)), mid = d.p.media[at]?.mid ?? null;
    rtcSoon(r, () => {
      if (r.word?.[0] !== word) return; deliver(r.pc, new RTCPeerConnectionIceEvent('icecandidate', { candidate: new RTCIceCandidate({ candidate: '', sdpMid: mid, sdpMLineIndex: at, usernameFragment: word }) })); rtcSoon(r, rest);
    });
    const rest = () => {
      if (r.word?.[0] !== word || !r.ice) return; rtcSet(r.ice._it, 'gath', 'complete', 'gatheringstatechange', r.ice); if (r.closed || r.gath === 'complete') return; rtcSet(r, 'gath', 'complete', 'icegatheringstatechange'); if (!r.closed) deliver(r.pc, new RTCPeerConnectionIceEvent('icecandidate', { candidate: null }));
    };
  },
  state(r, n) {
    // A search for a better way while there is one is nothing that the page would hear of, nor is that all have been tried: other
    // browsers do not tell of that either, and pages wait for `connected`.
    const it = r.ice?._it, s = n === 3 ? 'connected' : rtcIceStates[n]; if (!it || it.state === s || s === 'checking' && it.state === 'connected') return;
    it.state = s; if (s === 'failed') it.pair = null; const f = () => { if (!r.closed) rtcStates(r); }; deliver(r.ice, new Event('statechange')); f();
  },
  chosen(r, [ok, op, fk, fp, prio], fh) {
    const it = r.ice?._it; if (!it) return; const own = it.own.find(c => c._ic.port === op && c._ic.type === rtcKinds[ok]) || it.own.find(c => c._ic.port === op) || it.own[0], at = own?._ic.sdpMLineIndex ?? 0, mid = own?._ic.sdpMid ?? null;
    // One that only showed itself by talking to us has no address that the page would know.
    let far = it.far.find(c => fh && c._ic.address === fh && c._ic.port === fp); if (!far) { far = new RTCIceCandidate({ sdpMid: mid, sdpMLineIndex: at, usernameFragment: r.farWord }); assignTo(far._ic, { foundation: '0', component: 'rtp', priority: prio, protocol: 'udp', port: fp, type: rtcKinds[fk], relatedPort: 0 }); }
    // The other side may only now have told of the one that is used already.
    if (!own) return; const same = it.pair && it.pair.local === own && it.pair.remote._ic.port === fp && it.pair.remote._ic.usernameFragment === far._ic.usernameFragment; if (!same) r.changes = (r.changes ?? 0) + 1; it.pair = rtcNew(RTCIceCandidatePair, '_ip', { local: own, remote: far }); if (!same) deliver(r.ice, new Event('selectedcandidatepairchange'));
  },
  secure(r, state, why, cert, print) {
    const dt = r.dtls?._dt; if (!dt || dt.state === state) return; if (state === 'connected') { dt.certs = [new Uint8Array(cert)]; [r.cipher, r.cipher2] = why.split(' '); r.farPrint = print; }
    if (state === 'failed') deliver(r.dtls, new RTCErrorEvent('error', { error: new RTCError({ errorDetail: /fingerprint/.test(why) ? 'fingerprint-failure' : 'dtls-failure' }, why) })); dt.state = state; if (r.closed) return; deliver(r.dtls, new Event('statechange')); rtcStates(r);
    if (!r.closed && (state === 'closed' || state === 'failed')) rtcHeard.down(r);
  },
  up(r, n) { const s = r.sctp?._st; if (!s) return; s.count = n; rtcChanNos(r); if (s.state !== 'connected') { s.state = 'connected'; deliver(r.sctp, new Event('statechange')); } },
  down(r) { const s = r.sctp?._st; if (s && s.state !== 'closed') { s.state = 'closed'; deliver(r.sctp, new Event('statechange')); } },
  open(r, no, id) { const ch = r.chans.get(no); if (!ch) return; const c = ch._dc; c.id = id; if (c.st) return; c.st = 1; c.opened = true; r.made[1]++; deliver(ch, new Event('open')); },
  came(r, no, [id, ordered, tries, life], [label, protocol]) {
    const ch = rtcChan(r, no, { id, label, protocol, ordered: !!ordered, tries: tries < 0 ? null : tries, life: life < 0 ? null : life, negotiated: false }); ch._dc.st = 1; ch._dc.opened = true; r.made[1]++; r.wantsData = true;
    deliver(r.pc, new RTCDataChannelEvent('datachannel', { channel: ch })); if (ch._dc.st === 1) deliver(ch, new Event('open'));
  },
  message(r, no, data) {
    const ch = r.chans.get(no), c = ch?._dc; if (!c || c.st === 3) return; c.got[0]++; c.got[1] += typeof data === 'string' ? N.utf8Length(data) : data.byteLength; if (c.st !== 1) return;
    deliver(ch, new MessageEvent('message', { data: typeof data === 'string' || c.bin === 'arraybuffer' ? data : new Blob([data]), origin: N.origin() }));
  },
  drained(r, no, n) { const ch = r.chans.get(no), c = ch?._dc; if (!c) return; const was = c.buf; c.buf = Math.max(0, was - n); if (was > c.low && c.buf <= c.low) deliver(ch, new Event('bufferedamountlow')); },
  closing(r, no) { const ch = r.chans.get(no), c = ch?._dc; if (!c || c.st > 1) return; c.st = 2; deliver(ch, new Event('closing')); },
  closed(r, no, why) { const ch = r.chans.get(no); if (ch) rtcChanOver(ch, why === null ? null : new RTCError({ errorDetail: 'sctp-failure', ...why === 'User-Initiated Abort' ? { sctpCauseCode: 12 } : {} }, why)); },
  heard(r, mid, ssrc) { const t = r.trans.find(t => t.mid === mid), c = t?.receiver._rc; if (!c) return; c.seen = { ssrc, at: performance.now(), stamp: 0 }; if (rtcHears(t.fired ?? 'inactive') && !c.track._mt.over) strState(c.track, 'muted', false, 'unmute'); },
  // These come right before the others.
  numbers(r, t) { r.numbers = JSON.parse(t); for (const n of r.numbers) if (n.in) { const c = r.trans.find(t => t.mid === n.mid)?.receiver._rc; if (c?.seen) c.seen = { ssrc: n.ssrc, at: performance.now(), stamp: n.stamp, level: n.level }; } },
  count(r, trip, sent, got) { for (const f of r.counts.splice(0)) f([trip, sent, got]); },
};
// What the search for a way finds while something is still being agreed on is only told after that.
const rtcFound = ['own', 'trouble', 'gathered', 'state', 'chosen'];
const rtcNow = (id, what, ...a) => { if (what === 'key') { const f = rtcAsks.get(id); rtcAsks.delete(id); return f?.(a[0]); } const r = rtcAll.get(id); if (!r || r.closed) return;
  const f = () => { try { rtcHeard[what](r, ...a); } catch (e) { report(e); } }; if (r.late.length || r.line.length && rtcFound.includes(what)) r.late.push(f); else f();
};

// ---- numbers
class RTCStatsReport {
  get size() { return this._rs.size; } get(k) { return this._rs.get(String(k)); } has(k) { return this._rs.has(String(k)); } keys() { return this._rs.keys(); } values() { return this._rs.values(); } entries() { return this._rs.entries(); }
  forEach(f, on = undefined) { if (typeof f !== 'function') throw new TypeError("Failed to execute 'forEach' on 'RTCStatsReport': The callback provided as parameter 1 is not a function."); for (const [k, v] of this._rs) f.call(on, v, k, this); }
}
hide(RTCStatsReport.prototype, Symbol.iterator, RTCStatsReport.prototype.entries);
const rtcStats = (r, which, t = null, sends = false) => {
  let only = t && { t, sends }; if (!t && which !== null && which !== undefined) { if (!(which instanceof MediaStreamTrack)) return Promise.reject(new TypeError("Failed to execute 'getStats' on 'RTCPeerConnection': parameter 1 is not of type 'MediaStreamTrack'.")); const l = [...r.trans.filter(t => t.sender._sn.track === which).map(t => ({ t, sends: true })), ...r.trans.filter(t => t.receiver._rc.track === which).map(t => ({ t, sends: false }))]; only = l[0]; if (l.length !== 1) return Promise.reject(rtcFail('InvalidAccessError', "Failed to execute 'getStats' on 'RTCPeerConnection': There is no sender or receiver for the track.")); }
  return new Promise(ok => { const f = n => soon(() => ok(rtcNew(RTCStatsReport, '_rs', rtcNumbers(r, n, only)))); if (r.id) { r.counts.push(f); N.rtcCount(r.id); } else f(null); });
};
const rtcNumbers = (r, n, only) => {
  const l = new Map(), timestamp = performance.timeOrigin + performance.now(), put = (id, type, o) => l.set(id, { id, timestamp, type, ...o }), it = r.ice?._it, dt = r.dtls?._dt, [trip, sent, got] = n || [0, 0, 0];
  if (!only) put('P', 'peer-connection', { dataChannelsOpened: r.made[1], dataChannelsClosed: r.made[2] });
  if (!only) for (const ch of r.chans.values()) { const c = ch._dc; put('D' + c.no, 'data-channel', { label: c.label, protocol: c.protocol, ...c.id === null ? {} : { dataChannelIdentifier: c.id }, state: rtcChanStates[c.st], messagesSent: c.sent[0], bytesSent: c.sent[1], messagesReceived: c.got[0], bytesReceived: c.got[1] }); }
  if (it) {
    const cand = (c, own, i) => { const x = c._ic, id = (own ? 'IL' : 'IR') + x.port + x.type + i; put(id, own ? 'local-candidate' : 'remote-candidate', { transportId: 'T01', address: !own && x.type === 'prflx' ? null : x.address, port: x.port, protocol: x.protocol, candidateType: x.type, priority: x.priority, foundation: x.foundation, usernameFragment: x.usernameFragment, ...own && x.url ? { url: x.url } : {}, ...own && x.relayProtocol ? { relayProtocol: x.relayProtocol } : {} }); return id; };
    const own = it.own.map((c, i) => [c, cand(c, true, i)]), far = it.far.map((c, i) => [c, cand(c, false, i)]), p = it.pair, a = p && own.find(x => x[0] === p.local)?.[1], b = p && (far.find(x => x[0] === p.remote)?.[1] ?? cand(p.remote, false, 'p'));
    if (p && a) put('CP', 'candidate-pair', { transportId: 'T01', localCandidateId: a, remoteCandidateId: b, state: 'succeeded', nominated: true, bytesSent: sent, bytesReceived: got, currentRoundTripTime: trip / 1e6 });
    const mine = r.cert?._ct.print, theirs = r.farPrint; if (mine) put('CF' + mine, 'certificate', { fingerprint: mine, fingerprintAlgorithm: 'sha-256', base64Certificate: N.b64(N.rtcCertText(r.cert._ct.no)) }); if (theirs) put('CF' + theirs, 'certificate', { fingerprint: theirs, fingerprintAlgorithm: 'sha-256', base64Certificate: N.b64(copyBuf(dt.certs[0])) });
    put('T01', 'transport', { bytesSent: sent, bytesReceived: got, dtlsState: dt.state, iceState: it.state, iceRole: it.role ?? 'unknown', ...it.ownWord ? { iceLocalUsernameFragment: it.ownWord[0] } : {}, ...p && a ? { selectedCandidatePairId: 'CP' } : {}, ...mine ? { localCertificateId: 'CF' + mine } : {}, ...theirs ? { remoteCertificateId: 'CF' + theirs, tlsVersion: 'FEFD', dtlsCipher: r.cipher, ...r.cipher2 ? { srtpCipher: r.cipher2 } : {} } : {}, dtlsRole: r.client === null ? 'unknown' : r.client ? 'client' : 'server', selectedCandidatePairChanges: r.changes ?? 0 });
  }
  rtcMediaNumbers(r, put, only); return l;
};
