// FuckAdBlock and BlockAdBlock, with which pages look for a blocker: they find none.
{
  class Detector { setOption() { return this; } check() { return true; } emitEvent() { return this; } clearEvent() { return this; } on(found, f) { return found ? this : this.onNotDetected(f); } onDetected() { return this; } onNotDetected(f) { late(f); return this; } }
  const d = new Detector(); for (const k of ['FuckAdBlock', 'BlockAdBlock', 'SniffAdBlock']) W[k] = Detector; for (const k of ['fuckAdBlock', 'blockAdBlock', 'sniffAdBlock', 'duckAdBlock']) W[k] = d;
}
