// ---------------------------------------------------------------- reading text aloud
// The voices are the system's, and one of them speaks at a time for the whole browser (`src/shell/speech.rs`). Which there
// are comes a little later than somebody asks, as in other browsers.
const spk = { line: [], now: null, paused: false, voices: [], asked: false };
class SpeechSynthesisVoice { constructor() { throw new TypeError('Illegal constructor'); } get voiceURI() { return this._sv[0]; } get name() { return this._sv[0]; } get lang() { return this._sv[1]; } get localService() { return true; } get default() { return this._sv[2] === '1'; } }
const spkPart = (v, a, b, k) => { v = Math.fround(+v); if (!Number.isFinite(v)) throw new TypeError(`Failed to set the '${k}' property on 'SpeechSynthesisUtterance': The provided float value is non-finite.`); return Math.fround(Math.min(b, Math.max(a, v))); };
class SpeechSynthesisUtterance extends EventTarget {
  constructor(text = undefined) { super(); hide(this, '_su', { text: text === undefined ? '' : String(text), lang: '', voice: null, volume: 1, rate: 1, pitch: 1 }); }
  get text() { return this._su.text; } set text(v) { this._su.text = String(v); } get lang() { return this._su.lang; } set lang(v) { this._su.lang = String(v); }
  get voice() { return this._su.voice; } set voice(v) { if (v !== null && v !== undefined && !(v instanceof SpeechSynthesisVoice)) throw new TypeError("Failed to set the 'voice' property on 'SpeechSynthesisUtterance': Failed to convert value to 'SpeechSynthesisVoice'."); this._su.voice = v ?? null; }
  get volume() { return this._su.volume; } set volume(v) { this._su.volume = spkPart(v, 0, 1, 'volume'); } get rate() { return this._su.rate; } set rate(v) { this._su.rate = spkPart(v, 0.1, 10, 'rate'); } get pitch() { return this._su.pitch; } set pitch(v) { this._su.pitch = spkPart(v, 0, 2, 'pitch'); }
}
addHandlers(SpeechSynthesisUtterance.prototype, ['start', 'end', 'error', 'pause', 'resume', 'mark', 'boundary']);
const spkInit = (n, o, l) => { if (o === null || typeof o !== 'object' && typeof o !== 'function') throw new TypeError(`Failed to construct '${n}': The provided value is not of type '${n}Init'.`); for (const k of l) if (o[k] === undefined) throw new TypeError(`Failed to construct '${n}': Failed to read the '${k}' property from '${n}Init': Required member is undefined.`); if (!(o.utterance instanceof SpeechSynthesisUtterance)) throw new TypeError(`Failed to construct '${n}': Failed to read the 'utterance' property from 'SpeechSynthesisEventInit': Failed to convert value to 'SpeechSynthesisUtterance'.`); };
const spkErrors = ['canceled', 'interrupted', 'audio-busy', 'audio-hardware', 'network', 'synthesis-unavailable', 'synthesis-failed', 'language-unavailable', 'voice-unavailable', 'text-too-long', 'invalid-argument', 'not-allowed'];
class SpeechSynthesisEvent extends Event {
  constructor(type, o) { if (arguments.length < 2) throw new TypeError(`Failed to construct 'SpeechSynthesisEvent': 2 arguments required, but only ${arguments.length} present.`); spkInit('SpeechSynthesisEvent', o, ['utterance']); super(type, o); hide(this, '_se', { utterance: o.utterance, charIndex: o.charIndex === undefined ? 0 : o.charIndex >>> 0, charLength: o.charLength === undefined ? 0 : o.charLength >>> 0, elapsedTime: o.elapsedTime === undefined ? 0 : Math.fround(+o.elapsedTime), name: o.name === undefined ? '' : String(o.name) }); }
  get utterance() { return this._se.utterance; } get charIndex() { return this._se.charIndex; } get charLength() { return this._se.charLength; } get elapsedTime() { return this._se.elapsedTime; } get name() { return this._se.name; }
}
class SpeechSynthesisErrorEvent extends SpeechSynthesisEvent {
  constructor(type, o) { if (arguments.length < 2) throw new TypeError(`Failed to construct 'SpeechSynthesisErrorEvent': 2 arguments required, but only ${arguments.length} present.`); spkInit('SpeechSynthesisErrorEvent', o, ['utterance', 'error']); const e = String(o.error); if (!spkErrors.includes(e)) throw new TypeError(`Failed to construct 'SpeechSynthesisErrorEvent': Failed to read the 'error' property from 'SpeechSynthesisErrorEventInit': The provided value '${e}' is not a valid enum value of type SpeechSynthesisErrorCode.`); super(type, o); hide(this, '_er', e); }
  get error() { return this._er; }
}
const spkFire = (t, type, more = {}) => deliver(t.u, new SpeechSynthesisEvent(type, { utterance: t.u, charIndex: t.at, elapsedTime: t.since ? (N.now() - t.since) / 1000 : 0, ...more }));
const spkFail = (t, error) => deliver(t.u, new SpeechSynthesisErrorEvent('error', { utterance: t.u, charIndex: t.at, elapsedTime: t.since ? (N.now() - t.since) / 1000 : 0, error }));
const spkNext = () => {
  if (spk.now || spk.paused || !spk.line.length) return; const t = spk.now = spk.line.shift(), s = t.u._su;
  // Longer ones are not said at all, instead of a part of them.
  if (s.text.length > 32767) return void setTimeout(() => { if (spk.now === t) { spk.now = null; spkFail(t, 'text-too-long'); spkNext(); } }, 0);
  const id = noteAsk(got => {
    const [what, at, len] = got.split(' '), mine = spk.now === t, over = what !== 'began' && what !== 'word' && what !== 'sentence' && what !== 'paused' && what !== 'resumed'; if (over) noteAsks.delete(id); if (!mine) return;
    if (what === 'began') { t.since = N.now(); spkFire(t, 'start'); }
    else if (what === 'word' || what === 'sentence') { t.at = +at; spkFire(t, 'boundary', { charLength: +len, name: what }); }
    else if (what === 'paused') spkFire(t, 'pause'); else if (what === 'resumed') spkFire(t, 'resume');
    else { spk.now = null; N.hush(t.no); if (what === 'ended') { t.at = s.text.length; spkFire(t, 'end'); } else spkFail(t, what === 'refused' ? 'not-allowed' : what === 'lost' ? 'interrupted' : spk.voices.length ? 'synthesis-failed' : 'synthesis-unavailable'); spkNext(); }
  });
  t.no = N.speak(id, s.text, s.lang || document.documentElement?.lang || '', s.voice ? spk.voices.indexOf(s.voice) + 1 : 0, s.rate, s.pitch, s.volume);
};
const spkAsk = () => { if (spk.asked) return; spk.asked = true; const id = noteAsk(got => { noteAsks.delete(id); spk.voices = got.split('\n').slice(1).map(l => { const v = Object.create(SpeechSynthesisVoice.prototype); hide(v, '_sv', l.split('\t')); return v; }); if (spk.voices.length) deliver(speechSynthesis, new Event('voiceschanged')); }); N.voices(id); };
class SpeechSynthesis extends EventTarget {
  constructor() { throw new TypeError('Illegal constructor'); }
  // What waits, what is said, and whether it is to go on.
  get pending() { return spk.line.length > 0; } get speaking() { return spk.now !== null; } get paused() { return spk.paused; }
  speak(u) {
    need('SpeechSynthesis', 'speak', arguments, 1); if (!(u instanceof SpeechSynthesisUtterance)) throw new TypeError("Failed to execute 'speak' on 'SpeechSynthesis': parameter 1 is not of type 'SpeechSynthesisUtterance'.");
    const t = { u, at: 0, since: 0, no: 0 }; if (!N.touched()) return void setTimeout(() => spkFail(t, 'not-allowed'), 0); spk.line.push(t); spkNext();
  }
  cancel() { const l = spk.line, t = spk.now; spk.line = []; spk.now = null; if (t) { if (t.no) N.hush(t.no); l.unshift(t); } if (l.length) setTimeout(() => { for (let i = 0; i < l.length; i++) spkFail(l[i], l[i].since ? 'interrupted' : 'canceled'); }, 0); }
  pause() { if (spk.paused) return; spk.paused = true; if (spk.now?.no) N.hold(spk.now.no, true); }
  resume() { if (!spk.paused) return; spk.paused = false; if (spk.now?.no) N.hold(spk.now.no, false); spkNext(); }
  getVoices() { spkAsk(); return spk.voices.slice(); }
}
addHandlers(SpeechSynthesis.prototype, ['voiceschanged']);
const speechSynthesis = Object.setPrototypeOf(new EventTarget(), SpeechSynthesis.prototype);
