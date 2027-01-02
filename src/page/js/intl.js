// `Intl` with the words and patterns of the languages in locales.txt (from the Unicode CLDR, made by
// tests/locales.js), and real time zones from the system database.
(function (N, G) {
'use strict';
const def = (o, p) => { for (const k of Reflect.ownKeys(p)) Object.defineProperty(o, k, { ...Object.getOwnPropertyDescriptor(p, k), enumerable: false }); };
const canon = t => { t = String(t); if (!/^[A-Za-z]{2,8}([-_][A-Za-z0-9]{1,8})*$/.test(t)) throw new RangeError('Incorrect locale information provided'); return t.replace(/_/g, '-').split('-').map((p, i) => i === 0 ? p.toLowerCase() : p.length === 4 && /^[a-z]+$/i.test(p) ? p[0].toUpperCase() + p.slice(1).toLowerCase() : p.length === 2 ? p.toUpperCase() : p.toLowerCase()).join('-'); };
const list = l => l == null ? [] : (typeof l === 'string' ? [l] : l instanceof Locale ? [l.toString()] : [...l].map(x => { if (typeof x !== 'string' && !(x instanceof Locale)) throw new TypeError('Incorrect locale information provided'); return String(x); })).map(canon);

// ---- Words and patterns
const own = l => { const g = l.split('-')[0]; return g === 'no' || g === 'nn' ? 'nb' : g === 'tl' ? 'fil' : g; };
// The texts for a locale, the nearest that there are; `i` is 1 for the names of regions and languages.
const kept = [new Map(), new Map()], read = (l, i) => { const t = N.locale(l, i); return t == null ? undefined : JSON.parse(t); };
const words = (l, i = 0) => {
  let d = kept[i].get(l); if (d) return d;
  const p = l.replace(/-u-.*$/, '').split('-'), g = own(l), r = p.find((x, i) => i && /^([A-Z]{2}|\d{3})$/.test(x)), hant = p.includes('Hant') || !p.includes('Hans') && /^(TW|HK|MO)$/.test(r);
  const near = g === 'zh' ? hant && (/^(HK|MO)$/.test(r) ? 'zh-HK' : 'zh-TW') : g === 'en' ? r && !/^(US|PH|PR|AS|GU|MH|MP|UM|VI)$/.test(r) && 'en-GB' : g === 'es' ? r && r !== 'ES' && 'es-419' : g === 'pt' ? r && r !== 'BR' && 'pt-PT' : false;
  d = read(g, i) || read('en', i); const more = r && g !== 'zh' && read(g + '-' + r, i) || near && read(near, i);
  // Only what differs is there for a region.
  for (const k in more) d[k] = k.length < 3 && k !== 'k' && k !== 'l' && d[k] && typeof more[k] === 'object' && !Array.isArray(more[k]) ? { ...d[k], ...more[k] } : more[k];
  if (kept[i].size > 40) kept[i].clear(); kept[i].set(l, d); return d;
};
const spoken = l => N.locale(own(l), 0) != null, pick = l => list(l).find(spoken) || N.langs().find(spoken) || 'en-US';
// A choice among words that an option has.
const opt = (o, k, l, or) => { let v = o[k]; if (v === undefined) return or; v = String(v); if (!l.includes(v)) throw new RangeError(`Value ${v} out of range for Intl options property ${k}`); return v; };
const need = (x, C) => { if (!(x instanceof C)) throw new TypeError(`Method called on incompatible receiver ${String(x)}`); return x; };
const text = p => { let s = ''; for (const x of p) s += x.value; return s; };
// [group, decimal, digits before a group]
const sep = l => words(l).n;
const names = { USD: 'US Dollar', EUR: 'Euro', GBP: 'British Pound', JPY: 'Japanese Yen', CNY: 'Chinese Yuan', KRW: 'South Korean Won', INR: 'Indian Rupee', BRL: 'Brazilian Real', SEK: 'Swedish Krona', IDR: 'Indonesian Rupiah', MYR: 'Malaysian Ringgit', SGD: 'Singapore Dollar', THB: 'Thai Baht', PHP: 'Philippine Peso', VND: 'Vietnamese Dong', AUD: 'Australian Dollar', CAD: 'Canadian Dollar' };

// ---- Plural forms, by the digits that are shown
const cardinal = (l, s) => {
  const g = own(l), [a, b = ''] = s.split('.'), i = +a, n = +s, v = b.length, f = +b, t = +b.replace(/0+$/, ''), i1 = i % 10, i2 = i % 100, f1 = f % 10, f2 = f % 100, few = (x, y) => x >= 2 && x <= 4 && !(y >= 12 && y <= 14), big = !v && i && i % 1e6 === 0 ? 'many' : 'other';
  switch (g) {
    case 'id': case 'ms': case 'vi': case 'ja': case 'ko': case 'zh': return 'other';
    case 'fr': return i < 2 ? 'one' : big;
    case 'pt': return (/^pt-(?!BR)[A-Z]{2}/.test(l) ? i === 1 && !v : i < 2) ? 'one' : big;
    case 'es': return n === 1 ? 'one' : big;
    case 'it': case 'ca': return i === 1 && !v ? 'one' : big;
    case 'en': case 'sv': case 'de': case 'nl': case 'et': case 'fi': return i === 1 && !v ? 'one' : 'other';
    case 'da': return n === 1 || t && i < 2 ? 'one' : 'other';
    case 'is': return !t && i1 === 1 && i2 !== 11 || t % 10 === 1 && t % 100 !== 11 ? 'one' : 'other';
    case 'hi': return i === 0 || n === 1 ? 'one' : 'other';
    case 'cs': case 'sk': return v ? 'many' : i === 1 ? 'one' : i >= 2 && i <= 4 ? 'few' : 'other';
    case 'pl': return v ? 'other' : i === 1 ? 'one' : few(i1, i2) ? 'few' : 'many';
    case 'ru': case 'uk': return v ? 'other' : i1 === 1 && i2 !== 11 ? 'one' : few(i1, i2) ? 'few' : 'many';
    case 'hr': case 'sr': return !v && i1 === 1 && i2 !== 11 || f1 === 1 && f2 !== 11 ? 'one' : !v && few(i1, i2) || few(f1, f2) ? 'few' : 'other';
    case 'sl': return v ? 'few' : i2 === 1 ? 'one' : i2 === 2 ? 'two' : i2 === 3 || i2 === 4 ? 'few' : 'other';
    case 'lt': return f ? 'many' : i2 > 10 && i2 < 20 || !i1 ? 'other' : i1 === 1 ? 'one' : 'few';
    case 'lv': return !t && (!i1 || i2 > 10 && i2 < 20) || v === 2 && f2 > 10 && f2 < 20 ? 'zero' : !t && i1 === 1 || v === 2 && f1 === 1 && f2 !== 11 || v !== 2 && f1 === 1 ? 'one' : 'other';
    case 'ro': return i === 1 && !v ? 'one' : v || !n || i2 > 0 && i2 < 20 ? 'few' : 'other';
    case 'he': return i === 1 && !v || !i && v ? 'one' : i === 2 && !v ? 'two' : 'other';
    case 'ar': return t ? 'other' : i < 3 ? ['zero', 'one', 'two'][i] : i2 > 2 && i2 < 11 ? 'few' : i2 > 10 ? 'many' : 'other';
    default: return n === 1 ? 'one' : 'other';
  }
};
const ordinal = (l, s) => {
  const n = +s, a = n % 10, b = n % 100; if (n % 1) return 'other';
  switch (own(l)) {
    case 'en': return a === 1 && b !== 11 ? 'one' : a === 2 && b !== 12 ? 'two' : a === 3 && b !== 13 ? 'few' : 'other';
    case 'sv': return (a === 1 || a === 2) && b !== 11 && b !== 12 ? 'one' : 'other';
    case 'fr': case 'ms': case 'vi': case 'ro': return n === 1 ? 'one' : 'other';
    case 'it': return n === 11 || n === 8 || n === 80 || n === 800 ? 'many' : 'other';
    case 'ca': return n === 1 || n === 3 ? 'one' : n === 2 ? 'two' : n === 4 ? 'few' : 'other';
    case 'hu': return n === 1 || n === 5 ? 'one' : 'other';
    case 'uk': return a === 3 && b !== 13 ? 'few' : 'other';
    case 'hi': return n === 1 ? 'one' : n === 2 || n === 3 ? 'two' : n === 4 ? 'few' : n === 6 ? 'many' : 'other';
    default: return 'other';
  }
};
// The text among `f` for a number with the digits `s`.
const form = (f, l, s) => typeof f === 'string' ? f : f[cardinal(l, s)] ?? f.other ?? Object.values(f)[0];

// ---- Numbers
// `whole` has the digits of a BigInt. Large numbers have no more digits than String() shows, and zeros after them.
const round = (v, d, mode, whole) => { if (d > 20) d = 20; if (!whole && Math.abs(v) >= 2 ** 53) { const [m, e] = Math.abs(v).toExponential().split('e'); whole = m.replace('.', '').padEnd(+e + 1, '0'); } if (whole) return whole + (d ? '.' + '0'.repeat(d) : ''); let s = Math.abs(v).toFixed(d); const k = Math.pow(10, d), e = Math.abs(v) * k; if (mode === 'trunc' || mode === 'floor') s = (Math.floor(e + 1e-9) / k).toFixed(d); else if (mode === 'ceil') s = (Math.ceil(e - 1e-9) / k).toFixed(d); else if (Math.abs(e % 1 - 0.5) < 1e-9) s = (Math.ceil(e - 1e-9) / k).toFixed(d); return s; };
class NumberFormat {
  constructor(l, o = {}) {
    if (o === null) throw new TypeError('Cannot convert undefined or null to object'); const style = opt(o, 'style', ['decimal', 'percent', 'currency', 'unit'], 'decimal'), cur = o.currency !== undefined ? String(o.currency).toUpperCase() : undefined;
    if (cur !== undefined && !/^[A-Z]{3}$/.test(cur)) throw new RangeError('Invalid currency code : ' + o.currency); if (style === 'currency' && !cur) throw new TypeError('Currency code is required with currency style.'); if (style === 'unit' && o.unit === undefined) throw new TypeError('Required option "unit" must not be undefined');
    const cd = /^(BIF|CLP|DJF|GNF|ISK|JPY|KMF|KRW|PYG|RWF|UGX|UYI|VND|VUV|XAF|XOF|XPF)$/.test(cur) ? 0 : /^(BHD|IQD|JOD|KWD|LYD|OMR|TND)$/.test(cur) ? 3 : 2, notation = opt(o, 'notation', ['standard', 'scientific', 'engineering', 'compact'], 'standard'), compact = notation === 'compact';
    const dmin = style === 'currency' && !compact ? cd : 0, dmax = style === 'currency' && !compact ? cd : style === 'percent' || compact ? 0 : 3;
    let lo = o.minimumFractionDigits, hi = o.maximumFractionDigits;
    for (const x of [lo, hi]) if (x !== undefined && !(x >= 0 && x <= 100)) throw new RangeError('maximumFractionDigits value is out of range.');
    if (lo !== undefined && hi !== undefined && +lo > +hi) throw new RangeError('maximumFractionDigits value is out of range.');
    for (const x of [o.minimumSignificantDigits, o.maximumSignificantDigits, o.minimumIntegerDigits]) if (x !== undefined && !(x >= 1 && x <= 21)) throw new RangeError('minimumIntegerDigits value is out of range.');
    if (lo === undefined) lo = hi === undefined ? dmin : Math.min(dmin, hi); if (hi === undefined) hi = Math.max(dmax, lo);
    const group = o.useGrouping;
    this._o = { locale: pick(l), numberingSystem: 'latn', style, ...(style === 'currency' ? { currency: cur, currencyDisplay: opt(o, 'currencyDisplay', ['code', 'symbol', 'narrowSymbol', 'name'], 'symbol'), currencySign: opt(o, 'currencySign', ['standard', 'accounting'], 'standard') } : {}), ...(style === 'unit' ? { unit: String(o.unit), unitDisplay: opt(o, 'unitDisplay', ['short', 'narrow', 'long'], 'short') } : {}), minimumIntegerDigits: Math.floor(o.minimumIntegerDigits || 1), minimumFractionDigits: Math.floor(lo), maximumFractionDigits: Math.floor(hi), minimumSignificantDigits: o.minimumSignificantDigits ?? (o.maximumSignificantDigits !== undefined ? 1 : undefined), maximumSignificantDigits: o.maximumSignificantDigits ?? (o.minimumSignificantDigits !== undefined ? 21 : undefined), useGrouping: group === undefined || group === 'auto' || group === 'true' || group === 'false' ? compact ? 'min2' : 'auto' : group === true || group === 'always' ? 'always' : group === 'min2' ? 'min2' : false, notation, ...(compact ? { compactDisplay: opt(o, 'compactDisplay', ['short', 'long'], 'short') } : {}), signDisplay: opt(o, 'signDisplay', ['auto', 'never', 'always', 'exceptZero', 'negative'], 'auto'), roundingIncrement: 1, roundingMode: o.roundingMode || 'halfExpand', roundingPriority: o.roundingPriority || 'auto', trailingZeroDisplay: o.trailingZeroDisplay || 'auto' };
    this._auto = compact && o.maximumFractionDigits === undefined && o.minimumFractionDigits === undefined && o.maximumSignificantDigits === undefined; this._d = words(this._o.locale);
  }
  get format() { if (this._o === undefined) throw new TypeError('Illegal invocation'); return this._fn ??= v => text(this.formatToParts(v)); }
  _digits(v, whole) {
    const o = this._o;
    // Such a number is whole, and has more digits than fit into it.
    if (o.maximumSignificantDigits !== undefined && Math.abs(v) >= 1e21) return String(BigInt(Math.abs(v)));
    if (o.maximumSignificantDigits === 21) { const s = String(Math.abs(v)), n = s.replace('.', '').replace(/^0+/, '').length || 1; if (!s.includes('e')) return n < o.minimumSignificantDigits ? (s.includes('.') ? s : s + '.') + '0'.repeat(o.minimumSignificantDigits - n) : s; }
    if (o.maximumSignificantDigits !== undefined) { if (v === 0) return o.minimumSignificantDigits > 1 ? '0.' + '0'.repeat(o.minimumSignificantDigits - 1) : '0'; let s = Number(Math.abs(v).toPrecision(Math.min(21, o.maximumSignificantDigits))); const e = Math.floor(Math.log10(Math.abs(s))); let t = s.toFixed(Math.max(0, Math.min(20, o.maximumSignificantDigits - 1 - e))); if (t.includes('.')) { const min = Math.max(0, o.minimumSignificantDigits - 1 - e); while (t.endsWith('0') && t.length - t.indexOf('.') - 1 > min) t = t.slice(0, -1); if (t.endsWith('.')) t = t.slice(0, -1); } return t; }
    if (this._auto && Math.abs(v) < 100) return String(+Number(Math.abs(v).toPrecision(2)));
    let s = round(v, o.maximumFractionDigits, o.roundingMode, whole); if (s.includes('.')) { while (s.endsWith('0') && s.length - s.indexOf('.') - 1 > o.minimumFractionDigits) s = s.slice(0, -1); if (s.endsWith('.')) s = s.slice(0, -1); } return s;
  }
  // The digits of `v` and the words for its size, as in `1.2 million`.
  _short(v) {
    const table = this._d.k[this._o.compactDisplay[0]]; let a = Math.abs(v);
    for (let e = Math.floor(Math.log10(a) + 1e-12); e > 2; e++) { const [wide, f] = table[Math.min(e, 14) - 3], w = wide + Math.max(0, e - 14), s = this._digits(a / 10 ** (e + 1 - w)); if (+s >= 10 ** w) { a = 10 ** (e + 1); continue; } return [s, form(f, this._o.locale, s)]; }
    const s = this._digits(a); return +s >= 1000 ? this._short(1000) : [s, '{}'];
  }
  formatToParts(v) {
    const o = this._o, D = this._d, whole = typeof v === 'bigint' && o.style !== 'percent' && o.notation !== 'compact' ? String(v).replace('-', '') : ''; v = Number(v);
    const [g, d, min, minus] = D.n; let neg = v < 0 || Object.is(v, -0), num = [], shown = ''; if (o.style === 'percent') v *= 100;
    if (isNaN(v)) { num.push({ type: 'nan', value: D.n[4] }); neg = false; } else if (!isFinite(v)) num.push({ type: 'infinity', value: '∞' });
    else {
      let around = '{}', exp = ''; if (o.notation === 'compact') [shown, around] = this._short(v);
      else if (/^(sci|eng)/.test(o.notation) && v) { let e = Math.floor(Math.log10(Math.abs(v))); if (o.notation === 'engineering') e = Math.floor(e / 3) * 3; shown = this._digits(v / 10 ** e); exp = e; } else { shown = this._digits(v, whole); if (o.notation !== 'standard') exp = 0; }
      let [i, f] = shown.split('.'); if (o.trailingZeroDisplay === 'stripIfInteger' && !+f) f = ''; i = i.padStart(o.minimumIntegerDigits, '0');
      if (o.useGrouping && i.length > 3 && (o.useGrouping === 'always' || i.length > (o.useGrouping === 'min2' || min === 2 ? 4 : 3))) { const c = [], by = +D.g.at(-2) || 3; for (let k = i.length, n = 3; k > 0; k -= n, n = by) c.unshift(i.slice(Math.max(0, k - (c.length ? by : 3)), k)); c.forEach((x, k) => { if (k) num.push({ type: 'group', value: g }); num.push({ type: 'integer', value: x }); }); } else num.push({ type: 'integer', value: i });
      if (f) num.push({ type: 'decimal', value: d }, { type: 'fraction', value: f }); if (exp !== '') { num.push({ type: 'exponentSeparator', value: 'E' }); if (exp < 0) num.push({ type: 'exponentMinusSign', value: minus }); num.push({ type: 'exponentInteger', value: String(Math.abs(exp)) }); }
      num = around2(around, num, 'compact');
    }
    const zero = !/[1-9]/.test(shown) && isFinite(v), sd = o.signDisplay, sign = sd === 'never' || (sd === 'exceptZero' || sd === 'negative') && zero || isNaN(v) ? '' : neg ? '-' : sd === 'always' || sd === 'exceptZero' ? '+' : '';
    const mark = sign && { type: sign === '-' ? 'minusSign' : 'plusSign', value: sign === '-' ? minus : '+' }, fill = (p, more = {}) => { const out = []; if (mark && !/\{-\}|^\(/.test(p)) p = '{-}' + p; for (const m of p.match(/\{.\}|[^{]+/g)) if (m === '{n}') out.push(...num); else if (m === '{-}') mark && out.push(mark); else if (m === '{c}') out.push({ type: 'currency', value: more.c }); else if (m === '%' || m === '٪') out.push({ type: 'percentSign', value: m }); else { const [, a, b] = /^([^%٪]*)([%٪]?)$/.exec(m) || [, m, '']; if (a) out.push({ type: 'literal', value: a }); if (b) out.push({ type: 'percentSign', value: b }); } return out; };
    if (o.style === 'percent') return fill(D.P);
    if (o.style === 'currency') {
      const c = o.currency, [sym, narrow = sym] = (D.C[c] || c).split('|');
      if (o.currencyDisplay === 'name') return fill(form(D.c[5], o.locale, shown), { c: D.Cn[c] ? form(D.Cn[c][1], o.locale, shown) : names[c] || c });
      const s = o.currencyDisplay === 'code' ? c : o.currencyDisplay === 'symbol' ? sym : narrow, word = /\p{L}$/u.test(s) ? 1 : 0;
      return fill(!mark ? D.c[word] : sign === '-' && o.currencySign === 'accounting' ? D.c[word ? 6 : 4] : D.c[2 + word], { c: s });
    }
    if (o.style === 'unit') { const u = D.u[o.unit], at = { short: 0, long: 1, narrow: 2 }[o.unitDisplay]; return [...(mark ? [mark] : []), ...around2(u ? form(u[at] ?? u[0], o.locale, shown) : '{} ' + o.unit.replace('-per-', '/'), num, 'unit')]; }
    return mark ? [mark, ...num] : num;
  }
  formatRange(a, b) { return text(this.formatRangeToParts(a, b)); }
  formatRangeToParts(a, b) { if (a === undefined || b === undefined) throw new TypeError('Invalid argument'); const x = this.formatToParts(a), y = this.formatToParts(b); if (text(x) === text(y)) return [{ type: 'approximatelySign', value: '~', source: 'shared' }, ...x.map(p => ({ ...p, source: 'shared' }))]; return [...x.map(p => ({ ...p, source: 'startRange' })), { type: 'literal', value: x.length > 1 && /currency|unit/.test(x[0].type + x.at(-1).type) ? ' – ' : '–', source: 'shared' }, ...y.map(p => ({ ...p, source: 'endRange' }))]; }
  resolvedOptions() { return JSON.parse(JSON.stringify(need(this, NumberFormat)._o)); }
}
// The parts `num` in a text like `{} km`, whose words are of the kind `type`.
const around2 = (t, num, type) => { if (t === '{}') return num; const [a, b] = t.split('{}'), out = [], put = s => { const [, x, w, y] = /^(\s*)(.*?)(\s*)$/s.exec(s); if (x) out.push({ type: 'literal', value: x }); if (w) out.push({ type, value: w }); if (y) out.push({ type: 'literal', value: y }); }; if (a) put(a); if (b !== undefined) { out.push(...num); if (b) put(b); } return out; };

// ---- Dates
// The zones that have a name in American English.
const american = {}; for (const [n, l] of Object.entries({ Eastern: 'New_York Detroit Toronto Montreal Indiana/Indianapolis Kentucky/Louisville', Central: 'Chicago Winnipeg Menominee', Mountain: 'Denver Boise Edmonton Phoenix', Pacific: 'Los_Angeles Vancouver Tijuana', Alaska: 'Anchorage Juneau' })) for (const z of l.split(' ')) american['America/' + z] = n;
const areas = { Eastern: 'E', Central: 'C', Mountain: 'M', Pacific: 'P', Alaska: 'AK', 'Hawaii-Aleutian': 'H', Atlantic: 'A' };
// Those of Europe, which its own languages have a name for: the zones, the short names and the long ones.
const europe = {}; for (const [n, l] of Object.entries({ 1: 'Amsterdam Andorra Belgrade Berlin Bratislava Brussels Budapest Copenhagen Gibraltar Ljubljana Luxembourg Madrid Malta Monaco Oslo Paris Podgorica Prague Rome San_Marino Sarajevo Skopje Stockholm Tirane Vaduz Vatican Vienna Warsaw Zagreb Zurich', 2: 'Athens Bucharest Chisinau Helsinki Kiev Kyiv Mariehamn Riga Sofia Tallinn Vilnius', 0: 'Lisbon' })) for (const z of l.split(' ')) europe['Europe/' + z] = +n;
const shortly = { en: 'WE|CE|EE', de: 'WE|ME|OE' }, middle = { sv: 'centraleuropeisk normaltid|centraleuropeisk sommartid', nb: 'sentraleuropeisk normaltid|sentraleuropeisk sommertid', da: 'Centraleuropæisk normaltid|Centraleuropæisk sommertid', de: 'Mitteleuropäische Normalzeit|Mitteleuropäische Sommerzeit', fi: 'Keski-Euroopan normaaliaika|Keski-Euroopan kesäaika', fr: 'heure normale d’Europe centrale|heure d’été d’Europe centrale', es: 'hora estándar de Europa central|hora de verano de Europa central', it: 'Ora standard dell’Europa centrale|Ora legale dell’Europa centrale', nl: 'Midden-Europese standaardtijd|Midden-Europese zomertijd', pl: 'czas środkowoeuropejski standardowy|czas środkowoeuropejski letni' };
// The engine knows the name of the zone that the computer is in.
const zoneName = (z, t, long, l) => {
  const u = american[z]; if (u && /^en(-(US|CA))?$/.test(l)) { const s = N.tzOffset(z, t) === { Eastern: -240, Central: -300, Mountain: -360, Pacific: -420, Alaska: -480 }[u]; return long ? `${u} ${s ? 'Daylight' : 'Standard'} Time` : (u === 'Alaska' ? 'AK' : u[0]) + (s ? 'DT' : 'ST'); } if (z === 'Pacific/Honolulu' && l === 'en-US') return long ? 'Hawaii-Aleutian Standard Time' : 'HST';
  const g = own(l), at = europe[z]; if (at !== undefined) { const m = N.tzOffset(z, t), s = m > at * 60; if (long && at === 1 && middle[g]) return middle[g].split('|')[+s]; if (!long && (g === 'de' || /^(sv|nb|da|es|it|nl|pl|en-(GB|IE|MT|BE|DE|SE|DK|FI|NL|AT|CH))$/.test(l.startsWith('en-') ? l : g)) && !/^es-(?!ES|IC|EA)/.test(l)) return (shortly[g] || shortly.en).split('|')[at] + (g === 'de' ? s ? 'SZ' : 'Z' : s ? 'ST' : 'T'); }
  const mine = z === N.tz() && /\((?!GMT[+-])(.*)\)$/.exec(new Date(t))?.[1], [, area, s] = /^(\S+) ([SD])\w+ Time$/.exec(mine) || []; if (mine && long) return mine; if (areas[area] && /^en(-US|-CA)?$/.test(l)) return areas[area] + s + 'T'; const m = N.tzOffset(z, t), a = Math.abs(m); if (z === 'UTC') return long ? 'Coordinated Universal Time' : 'UTC'; return (g === 'fr' || g === 'fi' ? 'UTC' : 'GMT') + (m ? (m < 0 ? '-' : '+') + (long ? String(a / 60 | 0).padStart(2, '0') : a / 60 | 0) + (a % 60 || long ? ':' + String(a % 60).padStart(2, '0') : '') : ''); };
const units = { y: 'year', M: 'month', L: 'month', N: 'month', d: 'day', E: 'weekday', c: 'weekday', e: 'weekday', h: 'hour', m: 'minute', s: 'second', S: 'fractionalSecond', a: 'dayPeriod', z: 'timeZoneName' }, dates = ['weekday', 'year', 'month', 'day'], clock = ['hour', 'minute', 'second', 'fractionalSecondDigits'], two = v => String(v).padStart(2, '0');
class DateTimeFormat {
  constructor(l, o = {}) {
    if (o === null) throw new TypeError('Cannot convert undefined or null to object'); o = { ...o }; const L = list(l), loc = pick(l), x = /-u-(?:.*-)?hc-(h\d\d)/.exec(L.find(spoken) || ''); let tz = o.timeZone === undefined ? N.tz() : String(o.timeZone); if (/^(utc|gmt|etc\/utc|etc\/gmt)$/i.test(tz)) tz = 'UTC'; if (N.tzOffset(tz, 0) === undefined) throw new RangeError('Invalid time zone specified: ' + tz);
    const words2 = ['narrow', 'short', 'long'], digits = ['numeric', '2-digit'], styles = ['full', 'long', 'medium', 'short'];
    for (const [k, v] of Object.entries({ weekday: words2, era: words2, year: digits, month: [...digits, ...words2], day: digits, dayPeriod: words2, hour: digits, minute: digits, second: digits, timeZoneName: ['short', 'long', 'shortOffset', 'longOffset', 'shortGeneric', 'longGeneric'], dateStyle: styles, timeStyle: styles })) opt(o, k, v);
    if (o.fractionalSecondDigits !== undefined && !(o.fractionalSecondDigits >= 1 && o.fractionalSecondDigits <= 3)) throw new RangeError('fractionalSecondDigits value is out of range.');
    if (o.dateStyle !== undefined || o.timeStyle !== undefined) { const k = [...dates, ...clock, 'era', 'dayPeriod', 'timeZoneName'].find(k => o[k] !== undefined); if (k) throw new TypeError(`Can't set option ${k} when ${o.dateStyle !== undefined ? 'dateStyle' : 'timeStyle'} is used`); }
    else if (![...dates, ...clock, 'dayPeriod'].some(k => o[k] !== undefined)) o.year = o.month = o.day = 'numeric';
    this._d = words(loc); this._o = o; this._l = loc; this._z = tz; this._h = o.hour12 !== undefined ? !!o.hour12 : o.hourCycle || x ? /h1[12]/.test(o.hourCycle || x[1]) : !!this._d.h;
    [this._a, this._b] = [this._date(), this._time()];
    const t = this._b, a = this._a; this._p = a && t ? this._join(a, t) : a || t;
  }
  // Which of the patterns for dates it is, by the parts that it has.
  _index() { const o = this._o, w = o.weekday === undefined ? 0 : o.weekday === 'long' ? 2 : 1, m = o.month === undefined ? 0 : o.month === 'long' ? 3 : /short|narrow/.test(o.month) ? 2 : 1; return w * 16 + (o.year === undefined ? 0 : 8) + m * 2 + (o.day === undefined ? 0 : 1); }
  // With as many digits as were asked for.
  _wide(p) {
    const o = this._o; if (o.dateStyle) return p;
    if (o.year === '2-digit') p = p.replace(/\{y(?=>?\})/g, '{yy'); if (o.month === '2-digit') p = p.replace(/\{M(?=>?\})/g, '{MM'); if (o.day === '2-digit') p = p.replace(/\{d(?=>?\})/g, '{dd'); if (o.month === 'narrow') p = p.replace(/\{([MLN])\1\1(?=>?\})/g, '{MMMMM'); if (o.weekday === 'narrow') p = p.replace(/\{([Ece])\1\1(?=>?\})/g, '{EEEEE'); return p;
  }
  _date() { const o = this._o, D = this._d; if (o.dateStyle) return D.D.split('|')[['full', 'long', 'medium', 'short'].indexOf(o.dateStyle)]; const i = this._index(); return i ? this._wide(D.p.split('|')[i]) : ''; }
  _time() {
    const o = this._o, D = this._d, t = D.t[+this._h].split('|'); if (o.timeStyle) return /full|long/.test(o.timeStyle) ? this._h === !!D.h ? D.T.split('|')[o.timeStyle === 'full' ? 0 : 1] : t[2] + ' {z}' : t[o.timeStyle === 'short' ? 1 : 2];
    const h = o.hour !== undefined, m = o.minute !== undefined, s = o.second !== undefined; let p = h ? t[s ? 2 : m ? 1 : 0] : m && s ? t[3] : m ? '{m}' : s ? '{s}' : '';
    if (o.hour === '2-digit') p = p.replace('{h}', '{hh}'); if (o.fractionalSecondDigits) p = s ? p.replace(/\{ss?\}/, x => x + D.n[1] + '{S}') : p + '{S}'; if (o.timeZoneName && p) p += ' {z}'; return p;
  }
  _join(a, b) { const o = this._o, i = this._index(); return (i === 16 || i === 32 ? '{D} {T}' : this._d.j[o.dateStyle ? ['full', 'long', 'medium', 'short'].indexOf(o.dateStyle) : o.month === 'long' ? o.weekday === undefined ? 5 : 4 : /short|narrow/.test(o.month) ? 6 : 7]).replace('{D}', () => a).replace('{T}', () => b); }
  get format() { if (this._o === undefined) throw new TypeError('Illegal invocation'); return this._fn ??= d => text(this.formatToParts(d)); }
  _when(d) { const t = d === undefined ? Date.now() : +(typeof d === 'string' ? NaN : d); if (isNaN(t) || Math.abs(t) > 864e13) throw new RangeError('Invalid time value'); return t; }
  // The parts of the pattern `p` for a time, or for two where the names end with `>`.
  _parts(p, t, t2) {
    const D = this._d, o = this._o, day = t => new Date(t + N.tzOffset(this._z, t) * 60000), x = day(t), x2 = t2 === undefined ? x : day(t2), out = [], word = (l, i) => l.split('|')[i];
    for (const [, k, end, lit] of p.matchAll(/\{([A-Za-z]+)(>?)\}|([^{]+)/g)) {
      if (lit !== undefined) { out.push({ type: 'literal', value: lit }); continue; }
      const v = end ? x2 : x, n = k.length, c = k[0], h = v.getUTCHours(), num = i => n === 2 ? two(i) : String(i);
      const value = c === 'y' ? n === 2 ? two(Math.abs(v.getUTCFullYear()) % 100) : String(v.getUTCFullYear()) : /[MLN]/.test(c) ? n < 3 ? num(v.getUTCMonth() + 1) : word(D.M[k], v.getUTCMonth()) : c === 'd' ? num(v.getUTCDate()) : /[Ece]/.test(c) ? word(D.W[k], v.getUTCDay())
        : c === 'h' ? num(this._h ? h % 12 || 12 : h) : c === 'm' ? num(v.getUTCMinutes()) : c === 's' ? num(v.getUTCSeconds()) : c === 'S' ? String(v.getUTCMilliseconds()).padStart(3, '0').slice(0, o.fractionalSecondDigits) : c === 'a' ? D.a[h < 12 ? 0 : 1] : zoneName(this._z, end ? t2 : t, o.timeStyle ? o.timeStyle === 'full' : /long/i.test(o.timeZoneName), /Offset/.test(o.timeZoneName) ? '' : this._l);
      out.push({ type: units[c], value, ...(end ? { source: 'endRange' } : {}) });
    }
    return out;
  }
  formatToParts(d) { const t = this._when(d); return this._parts(this._o.timeZoneName && !this._b ? this._d.z.replace('{D}', () => this._a) : this._p, t); }
  formatRange(a, b) { return text(this.formatRangeToParts(a, b)); }
  formatRangeToParts(a, b) {
    if (a === undefined || b === undefined) throw new TypeError('startDate or endDate cannot be undefined'); a = this._when(a); b = this._when(b);
    const x = this.formatToParts(a), y = this.formatToParts(b), all = (l, source) => l.map(p => ({ ...p, source })); if (text(x) === text(y)) return all(x, 'shared');
    const at = t => new Date(t + N.tzOffset(this._z, t) * 60000), u = at(a), v = at(b), o = this._o, D = this._d, far = u.getUTCFullYear() !== v.getUTCFullYear() ? 2 : u.getUTCMonth() !== v.getUTCMonth() ? 1 : u.getUTCDate() !== v.getUTCDate() ? 0 : -1; let p;
    if (!this._b && far >= 0) p = D.r[o.dateStyle || this._index()]?.split('|')[far];
    else if (far < 0 && this._h === !!D.h && (o.timeStyle === 'short' || o.hour !== undefined && o.minute !== undefined && o.second === undefined && !o.fractionalSecondDigits && !o.timeZoneName)) { p = D.r.t.split('|')[u.getUTCHours() === v.getUTCHours() ? 0 : (u.getUTCHours() < 12) === (v.getUTCHours() < 12) ? 1 : 2]; if (p && this._a) p = this._join(this._a, p); }
    if (!p) return [...all(x, 'startRange'), { type: 'literal', value: D.r[''], source: 'shared' }, ...all(y, 'endRange')];
    const l = this._parts(this._wide(p), a, b), twice = new Set(l.filter(p => p.source).map(p => p.type)); for (const p of l) if (!p.source && p.type !== 'literal') p.source = twice.has(p.type) ? 'startRange' : 'shared';
    return l.map((p, i) => p.source ? p : { ...p, source: l[i - 1]?.source === l[i + 1]?.source ? l[i + 1]?.source || 'shared' : 'shared' });
  }
  resolvedOptions() { need(this, DateTimeFormat); const p = this._p, o = this._o, has = k => p.includes('{' + k); return { locale: this._l, calendar: 'gregory', numberingSystem: 'latn', timeZone: this._z, ...(has('h') ? { hourCycle: this._h ? 'h12' : 'h23', hour12: this._h } : {}), ...(o.dateStyle || o.timeStyle ? {} : Object.fromEntries([['weekday', o.weekday], ['year', o.year], ['month', has('MM}') ? '2-digit' : o.month], ['day', has('dd') ? '2-digit' : o.day], ['hour', o.hour], ['minute', has('mm') ? '2-digit' : o.minute], ['second', has('ss') ? '2-digit' : o.second], ['fractionalSecondDigits', o.fractionalSecondDigits], ['timeZoneName', o.timeZoneName]].filter(([k, v]) => o[k] !== undefined && v !== undefined))), ...(o.dateStyle ? { dateStyle: o.dateStyle } : {}), ...(o.timeStyle ? { timeStyle: o.timeStyle } : {}) }; }
}

// ---- Words
class PluralRules {
  constructor(l, o = {}) { this._t = opt(o, 'type', ['cardinal', 'ordinal'], 'cardinal'); this._n = new NumberFormat(l, { minimumIntegerDigits: o.minimumIntegerDigits, minimumFractionDigits: o.minimumFractionDigits, maximumFractionDigits: o.maximumFractionDigits, minimumSignificantDigits: o.minimumSignificantDigits, maximumSignificantDigits: o.maximumSignificantDigits }); this._l = this._n._o.locale; }
  select(n) { n = Number(n); return isFinite(n) ? (this._t === 'ordinal' ? ordinal : cardinal)(this._l, this._n._digits(n)) : 'other'; }
  selectRange(a, b) { if (a === undefined || b === undefined || isNaN(a) || isNaN(b)) throw new RangeError('Invalid number value'); return this.select(b); }
  resolvedOptions() { const { minimumIntegerDigits, minimumFractionDigits, maximumFractionDigits } = this._n._o, has = new Set([...Array(201).keys(), .5, 1.5, 800, 1e6].map(n => this.select(n))); return { locale: this._l, type: this._t, minimumIntegerDigits, minimumFractionDigits, maximumFractionDigits, pluralCategories: ['zero', 'one', 'two', 'few', 'many', 'other'].filter(k => has.has(k)) }; }
}
class RelativeTimeFormat {
  constructor(l, o = {}) { this._s = opt(o, 'style', ['long', 'short', 'narrow'], 'long'); this._u = opt(o, 'numeric', ['always', 'auto'], 'always'); this._n = new NumberFormat(l); this._l = this._n._o.locale; }
  format(v, u) { return text(this.formatToParts(v, u)); }
  formatToParts(v, u) {
    v = Number(v); const m = /^(second|minute|hour|day|week|month|quarter|year)s?$/.exec(String(u)); if (!m) throw new RangeError(`Invalid unit argument for format() '${u}'`); if (!isFinite(v)) throw new RangeError('Invalid number value');
    const r = words(this._l).rel, k = m[1], [past, next, auto] = this._s === 'narrow' && r.narrow[k] || this._s !== 'long' && r.short[k] || r.long[k], back = v < 0 || Object.is(v, -0);
    if (this._u === 'auto' && auto[v] !== undefined) return [{ type: 'literal', value: auto[v] }];
    const num = this._n.formatToParts(Math.abs(v)), [a, b] = form(back ? past : next, this._l, this._n._digits(v)).split('{}'); return [...(a ? [{ type: 'literal', value: a }] : []), ...(b === undefined ? [] : num.map(p => ({ ...p, unit: k }))), ...(b ? [{ type: 'literal', value: b }] : [])];
  }
  resolvedOptions() { return { locale: this._l, style: this._s, numeric: this._u, numberingSystem: 'latn' }; }
}
class ListFormat {
  constructor(l, o = {}) { this._l = pick(l); this._t = opt(o, 'type', ['conjunction', 'disjunction', 'unit'], 'conjunction'); this._s = opt(o, 'style', ['long', 'short', 'narrow'], 'long'); }
  format(x) { return text(this.formatToParts(x)); }
  formatToParts(x) {
    const l = x === undefined ? [] : [...x]; for (const s of l) if (typeof s !== 'string') throw new TypeError('Iterable yielded a non-String value');
    const L = words(this._l).l, [pair, first, mid, last] = (L[this._t[0] + this._s[0]] || L[this._t[0] + 'l']).split('|'), out = [], g = own(this._l);
    l.forEach((s, i) => {
      if (i) { let w = l.length === 2 ? pair : i === l.length - 1 ? last : i === 1 ? first : mid; if (g === 'es' && i === l.length - 1) { if (/^h?i(?![aeu])|^y$/i.test(s)) w = w.replace(' y ', ' e '); if (/^(h?o|8|11(\D|$))/i.test(s)) w = w.replace(' o ', ' u '); } out.push({ type: 'literal', value: w }); }
      out.push({ type: 'element', value: s });
    }); return out;
  }
  resolvedOptions() { return { locale: this._l, type: this._t, style: this._s }; }
}
class Collator {
  constructor(l, o = {}) { this._l = pick(l); const u = /-u-(.*)$/.exec(list(l)[0] || '')?.[1] || ''; this._o = { usage: opt(o, 'usage', ['sort', 'search'], 'sort'), sensitivity: opt(o, 'sensitivity', ['base', 'accent', 'case', 'variant'], 'variant'), ignorePunctuation: !!o.ignorePunctuation, collation: 'default', numeric: o.numeric === undefined ? /(^|-)kn(-true)?(-[a-z]{2}(-|$)|$)/.test(u) : !!o.numeric, caseFirst: opt(o, 'caseFirst', ['upper', 'lower', 'false'], own(this._l) === 'da' ? 'upper' : 'false') }; const c = this._o; this._how = { base: 0, accent: 1, case: 2, variant: 3 }[c.sensitivity] | (c.numeric ? 4 : 0) | (c.ignorePunctuation ? 8 : 0) | (c.caseFirst === 'upper' ? 16 : 0); }
  get compare() { const g = own(this._l), how = this._how, plain = how === 3 && N.isPlain(g); return this._fn ??= (a, b) => { a = String(a); b = String(b); let r = plain ? N.plainOrder(a, b) : undefined; if (r !== undefined) return r; r = a === b ? 0 : N.collate(a, b, g, how); return r === null ? N.collate(a.normalize('NFD'), b.normalize('NFD'), g, how | 32) : r; }; }
  resolvedOptions() { return { locale: this._l, ...this._o }; }
}
class Locale {
  constructor(t, o = {}) {
    if (typeof t !== 'string' && typeof t !== 'object' || t === null) throw new TypeError('First argument to Intl.Locale constructor can\'t be empty or missing'); const [a, u] = canon(t).split(/-u-/), p = a.split('-'), get = (k, v) => o[k] !== undefined ? String(o[k]) : v; this._u = new Map();
    if (u) { let k = ''; for (const x of u.split('-')) if (x.length === 2) this._u.set(k = x.toLowerCase(), ''); else if (k) this._u.set(k, (this._u.get(k) ? this._u.get(k) + '-' : '') + x); }
    for (const [k, n] of Object.entries({ ca: 'calendar', co: 'collation', hc: 'hourCycle', kf: 'caseFirst', kn: 'numeric', nu: 'numberingSystem' })) if (o[n] !== undefined) this._u.set(k, o[n] === true ? '' : String(o[n]));
    this._p = [get('language', p[0]), get('script', p.find((x, i) => i && /^[A-Z][a-z]{3}$/.test(x))), get('region', p.find((x, i) => i && /^([A-Z]{2}|\d{3})$/.test(x)))];
  }
  get language() { return this._p[0]; } get script() { return this._p[1]; } get region() { return this._p[2]; } get baseName() { return this._p.filter(Boolean).join('-'); }
  get calendar() { return this._u.get('ca'); } get collation() { return this._u.get('co'); } get hourCycle() { return this._u.get('hc'); } get caseFirst() { return this._u.get('kf'); } get numberingSystem() { return this._u.get('nu'); } get numeric() { return this._u.has('kn') && this._u.get('kn') !== 'false'; }
  toString() { const u = [...this._u].sort((a, b) => a[0] < b[0] ? -1 : 1).map(([k, v]) => '-' + k + (v && v !== 'true' ? '-' + v : '')).join(''); return this.baseName + (u && '-u' + u); }
  _with(p) { const l = new Locale(p.filter(Boolean).join('-')); l._u = new Map(this._u); return l; }
  maximize() { const [g, s, r] = this._p; if (!spoken(g)) return this._with(this._p); const [, s2, r2] = words(r && s === undefined ? g + '-' + r : g).x.split('-'); return this._with([g, s || s2, r || r2]); }
  minimize() { const m = this.maximize(), [g, s, r] = m._p, full = m.baseName; for (const p of [[g], [g, undefined, r], [g, s]]) if (new Locale(p.filter(Boolean).join('-')).maximize().baseName === full) return this._with(p); return m; }
  getTextInfo() { return { direction: /^(ar|he|fa|ur|ps|sd|ug|yi|dv|ckb)$/.test(this.language) ? 'rtl' : 'ltr' }; }
  getWeekInfo() { const r = this.maximize().region; return { firstDay: /^(US|CA|MX|JP|KR|TW|HK|IN|IL|BR|ID|PH|ZA|SA|PT|CO|PE|VE|TH|SG)$/.test(r) ? 7 : /^(EG|AE|DZ|IQ|JO|KW|QA|SY)$/.test(r) ? 6 : 1, weekend: /^(AE)$/.test(r) || !/^(IL|EG|SA|DZ|IQ|JO|KW|QA|SY)$/.test(r) ? [6, 7] : [5, 6] }; }
  getHourCycles() { return [words(this.toString()).h ? 'h12' : 'h23']; } getCalendars() { return ['gregory']; } getNumberingSystems() { return ['latn']; } getCollations() { return ['emoji', 'eor']; }
}
class Segmenter {
  constructor(l, o = {}) { this._l = pick(l); this._g = opt(o, 'granularity', ['grapheme', 'word', 'sentence'], 'grapheme'); }
  segment(s) {
    s = String(s); const g = this._g, r = () => g === 'grapheme' ? /\r\n|\p{RI}\p{RI}|\P{M}(?:\p{M}|\u200d\P{M}|[\u{1f3fb}-\u{1f3ff}\ufe0f])*|\p{M}+/gsu : g === 'word' ? /(?:[\p{L}\p{M}\p{N}_]|(?<=\p{L})['’.](?=\p{L})|(?<=\p{N})['’.,;](?=\p{N}))+|\s+|[^\p{L}\p{N}_\s]/gu : /[^.!?]+[.!?]*\s*/gu, seg = m => ({ segment: m[0], index: m.index, input: s, ...(g === 'word' ? { isWordLike: /[\p{L}\p{N}]/u.test(m[0]) } : {}) });
    return { containing(i = 0) { i = Math.trunc(i) || 0; if (i < 0 || i >= s.length) return undefined; for (const m of s.matchAll(r())) if (i < m.index + m[0].length) return seg(m); }, *[Symbol.iterator]() { for (const m of s.matchAll(r())) yield seg(m); } };
  }
  resolvedOptions() { return { locale: this._l, granularity: this._g }; }
}
class DisplayNames {
  constructor(l, o) { if (o === undefined) throw new TypeError('Cannot convert undefined or null to object'); this._l = pick(l); this._t = opt(o, 'type', ['language', 'region', 'script', 'currency', 'calendar', 'dateTimeField']); if (!this._t) throw new TypeError('Required option "type" must not be undefined'); this._s = opt(o, 'style', ['narrow', 'short', 'long'], 'long'); this._f = opt(o, 'fallback', ['code', 'none'], 'code'); this._g = opt(o, 'languageDisplay', ['dialect', 'standard'], 'dialect'); }
  of(c) {
    c = String(c); let v; const bad = () => { throw new RangeError('Invalid argument to Intl.DisplayNames.prototype.of'); };
    if (this._t === 'region') { if (!/^([a-z]{2}|\d{3})$/i.test(c)) bad(); c = c.toUpperCase(); v = words(this._l, 1).R[c]; }
    else if (this._t === 'currency') { if (!/^[a-z]{3}$/i.test(c)) bad(); c = c.toUpperCase(); v = words(this._l).Cn[c]?.[0] || names[c]; }
    else if (this._t === 'language') { if (!/^[a-z]{2,8}(-[a-z0-9]{2,8})*$/i.test(c)) bad(); c = canon(c); const { L, R } = words(this._l, 1); v = this._g === 'dialect' && L[c]; if (!v) { const p = c.split('-'), r = p.find((x, i) => i && /^([A-Z]{2}|\d{3})$/.test(x)); v = L[p[0]] && p.length === (r ? 2 : 1) ? L[p[0]] + (r ? ` (${R[r] || r})` : '') : L[c]; } }
    return v || (this._f === 'none' ? undefined : c);
  }
  resolvedOptions() { return { locale: this._l, style: this._s, type: this._t, fallback: this._f, ...(this._t === 'language' ? { languageDisplay: this._g } : {}) }; }
}
// Duration unit words for common locales, from CLDR; other locales fall back to English.
const dunits = ['years', 'months', 'weeks', 'days', 'hours', 'minutes', 'seconds', 'milliseconds', 'microseconds', 'nanoseconds'];
const dsing = { years: 'year', months: 'month', weeks: 'week', days: 'day', hours: 'hour', minutes: 'minute', seconds: 'second', milliseconds: 'millisecond', microseconds: 'microsecond', nanoseconds: 'nanosecond' };
const dcode = { years: 'y', months: 'mo', weeks: 'w', days: 'd', hours: 'h', minutes: 'n', seconds: 's', milliseconds: 'ms', microseconds: 'us', nanoseconds: 'ns' };
const dloc = {"en":{"l":{"y":[[[" ","year"],[" ","years"]],[0,1,1]],"mo":[[[" ","month"],[" ","months"]],[0,1,1]],"w":[[[" ","week"],[" ","weeks"]],[0,1,1]],"d":[[[" ","day"],[" ","days"]],[0,1,1]],"h":[[[" ","hour"],[" ","hours"]],[0,1,1]],"n":[[[" ","minute"],[" ","minutes"]],[0,1,1]],"s":[[[" ","second"],[" ","seconds"]],[0,1,1]],"ms":[[[" ","millisecond"],[" ","milliseconds"]],[0,1,1]],"us":[[[" ","microsecond"],[" ","microseconds"]],[0,1,1]],"ns":[[[" ","nanosecond"],[" ","nanoseconds"]],[0,1,1]]},"s":{"y":[[[" ","yr"],[" ","yrs"]],[0,1,1]],"mo":[[[" ","mth"],[" ","mths"]],[0,1,1]],"w":[[[" ","wk"],[" ","wks"]],[0,1,1]],"d":[[[" ","day"],[" ","days"]],[0,1,1]],"h":[[[" ","hr"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","sec"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","y"]],[0,0,0]],"mo":[[["","m"]],[0,0,0]],"w":[[["","w"]],[0,0,0]],"d":[[["","d"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[["","m"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[", ",", ",", "],[", ",", ",", "],[" "," "," "]]},"en-GB":{"l":{"y":[[[" ","year"],[" ","years"]],[0,1,1]],"mo":[[[" ","month"],[" ","months"]],[0,1,1]],"w":[[[" ","week"],[" ","weeks"]],[0,1,1]],"d":[[[" ","day"],[" ","days"]],[0,1,1]],"h":[[[" ","hour"],[" ","hours"]],[0,1,1]],"n":[[[" ","minute"],[" ","minutes"]],[0,1,1]],"s":[[[" ","second"],[" ","seconds"]],[0,1,1]],"ms":[[[" ","millisecond"],[" ","milliseconds"]],[0,1,1]],"us":[[[" ","microsecond"],[" ","microseconds"]],[0,1,1]],"ns":[[[" ","nanosecond"],[" ","nanoseconds"]],[0,1,1]]},"s":{"y":[[[" ","yr"],[" ","yrs"]],[0,1,1]],"mo":[[[" ","mth"],[" ","mths"]],[0,1,1]],"w":[[[" ","wk"],[" ","wks"]],[0,1,1]],"d":[[[" ","day"],[" ","days"]],[0,1,1]],"h":[[[" ","hr"],[" ","hrs"]],[0,1,1]],"n":[[[" ","min"],[" ","mins"]],[0,1,1]],"s":[[[" ","sec"],[" ","secs"]],[0,1,1]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","y"]],[0,0,0]],"mo":[[["","m"]],[0,0,0]],"w":[[["","w"]],[0,0,0]],"d":[[["","d"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[["","m"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[", ",", ",", "],[", ",", ",", "],[" "," "," "]]},"de":{"l":{"y":[[[" ","Jahr"],[" ","Jahre"]],[0,1,1]],"mo":[[[" ","Monat"],[" ","Monate"]],[0,1,1]],"w":[[[" ","Woche"],[" ","Wochen"]],[0,1,1]],"d":[[[" ","Tag"],[" ","Tage"]],[0,1,1]],"h":[[[" ","Stunde"],[" ","Stunden"]],[0,1,1]],"n":[[[" ","Minute"],[" ","Minuten"]],[0,1,1]],"s":[[[" ","Sekunde"],[" ","Sekunden"]],[0,1,1]],"ms":[[[" ","Millisekunde"],[" ","Millisekunden"]],[0,1,1]],"us":[[[" ","Mikrosekunde"],[" ","Mikrosekunden"]],[0,1,1]],"ns":[[[" ","Nanosekunde"],[" ","Nanosekunden"]],[0,1,1]]},"s":{"y":[[[" ","J"]],[0,0,0]],"mo":[[[" ","Mon."]],[0,0,0]],"w":[[[" ","Wo."]],[0,0,0]],"d":[[[" ","Tg."]],[0,0,0]],"h":[[[" ","Std."]],[0,0,0]],"n":[[[" ","Min."]],[0,0,0]],"s":[[[" ","Sek."]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[[" ","J"]],[0,0,0]],"mo":[[[" ","M"]],[0,0,0]],"w":[[[" ","W"]],[0,0,0]],"d":[[[" ","T"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[[" ","Min."]],[0,0,0]],"s":[[[" ","Sek."]],[0,0,0]],"ms":[[["","ms"],[" ","ms"]],[0,1,1]],"us":[[["","μs"],[" ","μs"]],[0,1,1]],"ns":[[[" ","ns"]],[0,0,0]]},"sp":[[", ",", "," und "],[", ",", "," und "],[", ",", "," und "]]},"fr":{"l":{"y":[[[" ","an"],[" ","ans"]],[0,1,1]],"mo":[[[" ","mois"]],[0,0,0]],"w":[[[" ","semaine"],[" ","semaines"]],[0,1,1]],"d":[[[" ","jour"],[" ","jours"]],[0,1,1]],"h":[[[" ","heure"],[" ","heures"]],[0,1,1]],"n":[[[" ","minute"],[" ","minutes"]],[0,1,1]],"s":[[[" ","seconde"],[" ","secondes"]],[0,1,1]],"ms":[[[" ","milliseconde"],[" ","millisecondes"]],[0,1,1]],"us":[[[" ","microseconde"],[" ","microsecondes"]],[0,1,1]],"ns":[[[" ","nanoseconde"],[" ","nanosecondes"]],[0,1,1]]},"s":{"y":[[[" ","an"],[" ","ans"]],[0,1,1]],"mo":[[[" ","m."]],[0,0,0]],"w":[[[" ","sem."]],[0,0,0]],"d":[[[" ","j"]],[0,0,0]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","a"]],[0,0,0]],"mo":[[["","m."]],[0,0,0]],"w":[[["","sem."]],[0,0,0]],"d":[[["","j"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[["","min"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[" et ",", "," et "],[" et ",", "," et "],[" "," "," "]]},"sv":{"l":{"y":[[[" ","år"]],[0,0,0]],"mo":[[[" ","månad"],[" ","månader"]],[0,1,1]],"w":[[[" ","vecka"],[" ","veckor"]],[0,1,1]],"d":[[[" ","dygn"]],[0,0,0]],"h":[[[" ","timme"],[" ","timmar"]],[0,1,1]],"n":[[[" ","minut"],[" ","minuter"]],[0,1,1]],"s":[[[" ","sekund"],[" ","sekunder"]],[0,1,1]],"ms":[[[" ","millisekund"],[" ","millisekunder"]],[0,1,1]],"us":[[[" ","mikrosekund"],[" ","mikrosekunder"]],[0,1,1]],"ns":[[[" ","nanosekund"],[" ","nanosekunder"]],[0,1,1]]},"s":{"y":[[[" ","år"]],[0,0,0]],"mo":[[[" ","mån"]],[0,0,0]],"w":[[[" ","v"]],[0,0,0]],"d":[[[" ","d"]],[0,0,0]],"h":[[[" ","tim"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","å"]],[0,0,0]],"mo":[[["","m"]],[0,0,0]],"w":[[["","v"]],[0,0,0]],"d":[[["","d"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[["","m"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[", ",", ",", "],[", ",", ",", "],[" "," "," "]]},"es":{"l":{"y":[[[" ","año"],[" ","años"]],[0,1,1]],"mo":[[[" ","mes"],[" ","meses"]],[0,1,1]],"w":[[[" ","semana"],[" ","semanas"]],[0,1,1]],"d":[[[" ","día"],[" ","días"]],[0,1,1]],"h":[[[" ","hora"],[" ","horas"]],[0,1,1]],"n":[[[" ","minuto"],[" ","minutos"]],[0,1,1]],"s":[[[" ","segundo"],[" ","segundos"]],[0,1,1]],"ms":[[[" ","milisegundo"],[" ","milisegundos"]],[0,1,1]],"us":[[[" ","microsegundo"],[" ","microsegundos"]],[0,1,1]],"ns":[[[" ","nanosegundo"],[" ","nanosegundos"]],[0,1,1]]},"s":{"y":[[[" ","a"]],[0,0,0]],"mo":[[[" ","m."]],[0,0,0]],"w":[[[" ","sem."]],[0,0,0]],"d":[[[" ","d"]],[0,0,0]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","a"]],[0,0,0]],"mo":[[["","m"]],[0,0,0]],"w":[[["","sem"]],[0,0,0]],"d":[[["","d"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[["","min"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[" y ",", "," y "],[" y ",", ",", "],[" "," "," "]]},"pt":{"l":{"y":[[[" ","ano"],[" ","anos"]],[0,1,1]],"mo":[[[" ","mês"],[" ","meses"]],[0,1,1]],"w":[[[" ","semana"],[" ","semanas"]],[0,1,1]],"d":[[[" ","dia"],[" ","dias"]],[0,1,1]],"h":[[[" ","hora"],[" ","horas"]],[0,1,1]],"n":[[[" ","minuto"],[" ","minutos"]],[0,1,1]],"s":[[[" ","segundo"],[" ","segundos"]],[0,1,1]],"ms":[[[" ","milissegundo"],[" ","milissegundos"]],[0,1,1]],"us":[[[" ","microssegundo"],[" ","microssegundos"]],[0,1,1]],"ns":[[[" ","nanossegundo"],[" ","nanossegundos"]],[0,1,1]]},"s":{"y":[[[" ","ano"],[" ","anos"]],[0,1,1]],"mo":[[[" ","mês"],[" ","meses"]],[0,1,1]],"w":[[[" ","sem."]],[0,0,0]],"d":[[[" ","dia"],[" ","dias"]],[0,1,1]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[[" ","ano"],[" ","anos"]],[0,1,1]],"mo":[[[" ","mês"],[" ","meses"]],[0,1,1]],"w":[[[" ","sem."]],[0,0,0]],"d":[[[" ","dia"],[" ","dias"]],[0,1,1]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"sp":[[" e ",", "," e "],[" e ",", "," e "],[" "," "," "]]},"ru":{"l":{"y":[[[" ","год"],[" ","года"],[" ","лет"]],[0,1,2]],"mo":[[[" ","месяц"],[" ","месяца"],[" ","месяцев"]],[0,1,2]],"w":[[[" ","неделя"],[" ","недели"],[" ","недель"]],[0,1,2]],"d":[[[" ","день"],[" ","дня"],[" ","дней"]],[0,1,2]],"h":[[[" ","час"],[" ","часа"],[" ","часов"]],[0,1,2]],"n":[[[" ","минута"],[" ","минуты"],[" ","минут"]],[0,1,2]],"s":[[[" ","секунда"],[" ","секунды"],[" ","секунд"]],[0,1,2]],"ms":[[[" ","миллисекунда"],[" ","миллисекунды"],[" ","миллисекунд"]],[0,1,2]],"us":[[[" ","микросекунда"],[" ","микросекунды"],[" ","микросекунд"]],[0,1,2]],"ns":[[[" ","наносекунда"],[" ","наносекунды"],[" ","наносекунд"]],[0,1,2]]},"s":{"y":[[[" ","г."],[" ","л."]],[0,0,1]],"mo":[[[" ","мес."]],[0,0,0]],"w":[[[" ","нед."]],[0,0,0]],"d":[[[" ","дн."]],[0,0,0]],"h":[[[" ","ч"]],[0,0,0]],"n":[[[" ","мин"]],[0,0,0]],"s":[[[" ","с"]],[0,0,0]],"ms":[[[" ","мс"]],[0,0,0]],"us":[[[" ","мкс"]],[0,0,0]],"ns":[[[" ","нс"]],[0,0,0]]},"n":{"y":[[[" ","г."],[" ","л."]],[0,0,1]],"mo":[[[" ","м."]],[0,0,0]],"w":[[[" ","н."]],[0,0,0]],"d":[[[" ","д."]],[0,0,0]],"h":[[[" ","ч"]],[0,0,0]],"n":[[[" ","мин"]],[0,0,0]],"s":[[[" ","с"]],[0,0,0]],"ms":[[[" ","мс"]],[0,0,0]],"us":[[[" ","мкс"]],[0,0,0]],"ns":[[[" ","нс"]],[0,0,0]]},"sp":[[" "," "," "],[" "," "," "],[" "," "," "]]},"it":{"l":{"y":[[[" ","anno"],[" ","anni"]],[0,1,1]],"mo":[[[" ","mese"],[" ","mesi"]],[0,1,1]],"w":[[[" ","settimana"],[" ","settimane"]],[0,1,1]],"d":[[[" ","giorno"],[" ","giorni"]],[0,1,1]],"h":[[[" ","ora"],[" ","ore"]],[0,1,1]],"n":[[[" ","minuto"],[" ","minuti"]],[0,1,1]],"s":[[[" ","secondo"],[" ","secondi"]],[0,1,1]],"ms":[[[" ","millisecondo"],[" ","millisecondi"]],[0,1,1]],"us":[[[" ","microsecondo"],[" ","microsecondi"]],[0,1,1]],"ns":[[[" ","nanosecondo"],[" ","nanosecondi"]],[0,1,1]]},"s":{"y":[[[" ","anno"],[" ","anni"]],[0,1,1]],"mo":[[[" ","mese"],[" ","mesi"]],[0,1,1]],"w":[[[" ","sett."]],[0,0,0]],"d":[[[" ","giorno"],[" ","giorni"]],[0,1,1]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","anno"],["","anni"]],[0,1,1]],"mo":[[[" ","mese"],[" ","mesi"]],[0,1,1]],"w":[[["","sett."]],[0,0,0]],"d":[[["","g"],["","gg"]],[0,1,1]],"h":[[["","h"]],[0,0,0]],"n":[[["","min"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[" e ",", "," e "],[" e ",", "," e "],[" "," "," "]]},"nl":{"l":{"y":[[[" ","jaar"]],[0,0,0]],"mo":[[[" ","maand"],[" ","maanden"]],[0,1,1]],"w":[[[" ","week"],[" ","weken"]],[0,1,1]],"d":[[[" ","dag"],[" ","dagen"]],[0,1,1]],"h":[[[" ","uur"]],[0,0,0]],"n":[[[" ","minuut"],[" ","minuten"]],[0,1,1]],"s":[[[" ","seconde"],[" ","seconden"]],[0,1,1]],"ms":[[[" ","milliseconde"],[" ","milliseconden"]],[0,1,1]],"us":[[[" ","microseconde"],[" ","microseconden"]],[0,1,1]],"ns":[[[" ","nanoseconde"],[" ","nanoseconden"]],[0,1,1]]},"s":{"y":[[[" ","jr"]],[0,0,0]],"mo":[[[" ","mnd"]],[0,0,0]],"w":[[[" ","wk"],[" ","wkn"]],[0,1,1]],"d":[[[" ","dag"],[" ","dagen"]],[0,1,1]],"h":[[[" ","uur"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","sec"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[[" ","jr"]],[0,0,0]],"mo":[[[" ","m"]],[0,0,0]],"w":[[[" ","w"]],[0,0,0]],"d":[[[" ","d"]],[0,0,0]],"h":[[[" ","u"]],[0,0,0]],"n":[[[" ","m"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"sp":[[" en ",", "," en "],[", ",", ",", "],[", ",", ",", "]]},"pl":{"l":{"y":[[[" ","rok"],[" ","lata"],[" ","lat"]],[0,1,2]],"mo":[[[" ","miesiąc"],[" ","miesiące"],[" ","miesięcy"]],[0,1,2]],"w":[[[" ","tydzień"],[" ","tygodnie"],[" ","tygodni"]],[0,1,2]],"d":[[[" ","dzień"],[" ","dni"]],[0,1,1]],"h":[[[" ","godzina"],[" ","godziny"],[" ","godzin"]],[0,1,2]],"n":[[[" ","minuta"],[" ","minuty"],[" ","minut"]],[0,1,2]],"s":[[[" ","sekunda"],[" ","sekundy"],[" ","sekund"]],[0,1,2]],"ms":[[[" ","milisekunda"],[" ","milisekundy"],[" ","milisekund"]],[0,1,2]],"us":[[[" ","mikrosekunda"],[" ","mikrosekundy"],[" ","mikrosekund"]],[0,1,2]],"ns":[[[" ","nanosekunda"],[" ","nanosekundy"],[" ","nanosekund"]],[0,1,2]]},"s":{"y":[[[" ","rok"],[" ","lata"],[" ","lat"]],[0,1,2]],"mo":[[[" ","mies."]],[0,0,0]],"w":[[[" ","tydz."],[" ","tyg."]],[0,1,1]],"d":[[[" ","dzień"],[" ","dni"]],[0,1,1]],"h":[[[" ","godz."]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","sek."]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[[" ","r."],[" ","l."]],[0,1,1]],"mo":[[[" ","m-c"],[" ","m-ce"],[" ","m-cy"]],[0,1,2]],"w":[[[" ","t."]],[0,0,0]],"d":[[[" ","d."]],[0,0,0]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"sp":[[" i ",", "," i "],[" i ",", "," i "],[" i ",", "," i "]]},"ja":{"l":{"y":[[[" ","年"]],[0,0,0]],"mo":[[[" ","か月"]],[0,0,0]],"w":[[[" ","週間"]],[0,0,0]],"d":[[[" ","日"]],[0,0,0]],"h":[[[" ","時間"]],[0,0,0]],"n":[[[" ","分"]],[0,0,0]],"s":[[[" ","秒"]],[0,0,0]],"ms":[[[" ","ミリ秒"]],[0,0,0]],"us":[[[" ","マイクロ秒"]],[0,0,0]],"ns":[[[" ","ナノ秒"]],[0,0,0]]},"s":{"y":[[[" ","年"]],[0,0,0]],"mo":[[[" ","か月"]],[0,0,0]],"w":[[[" ","週間"]],[0,0,0]],"d":[[[" ","日"]],[0,0,0]],"h":[[[" ","時間"]],[0,0,0]],"n":[[[" ","分"]],[0,0,0]],"s":[[[" ","秒"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[["","y"]],[0,0,0]],"mo":[[["","m"]],[0,0,0]],"w":[[["","w"]],[0,0,0]],"d":[[["","d"]],[0,0,0]],"h":[[["","h"]],[0,0,0]],"n":[[["","m"]],[0,0,0]],"s":[[["","s"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[" "," "," "],[" "," "," "],["","",""]]},"ko":{"l":{"y":[[["","년"]],[0,0,0]],"mo":[[["","개월"]],[0,0,0]],"w":[[["","주"]],[0,0,0]],"d":[[["","일"]],[0,0,0]],"h":[[["","시간"]],[0,0,0]],"n":[[["","분"]],[0,0,0]],"s":[[["","초"]],[0,0,0]],"ms":[[["","밀리초"]],[0,0,0]],"us":[[["","마이크로초"]],[0,0,0]],"ns":[[["","나노초"]],[0,0,0]]},"s":{"y":[[["","년"]],[0,0,0]],"mo":[[["","개월"]],[0,0,0]],"w":[[["","주"]],[0,0,0]],"d":[[["","일"]],[0,0,0]],"h":[[["","시간"]],[0,0,0]],"n":[[["","분"]],[0,0,0]],"s":[[["","초"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"n":{"y":[[["","년"]],[0,0,0]],"mo":[[["","개월"]],[0,0,0]],"w":[[["","주"]],[0,0,0]],"d":[[["","일"]],[0,0,0]],"h":[[["","시간"]],[0,0,0]],"n":[[["","분"]],[0,0,0]],"s":[[["","초"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[[" "," "," "],[" "," "," "],[" "," "," "]]},"zh":{"l":{"y":[[["","年"]],[0,0,0]],"mo":[[["","个月"]],[0,0,0]],"w":[[["","周"]],[0,0,0]],"d":[[["","天"]],[0,0,0]],"h":[[["","小时"]],[0,0,0]],"n":[[["","分钟"]],[0,0,0]],"s":[[["","秒钟"]],[0,0,0]],"ms":[[["","毫秒"]],[0,0,0]],"us":[[["","微秒"]],[0,0,0]],"ns":[[["","纳秒"]],[0,0,0]]},"s":{"y":[[["","年"]],[0,0,0]],"mo":[[["","个月"]],[0,0,0]],"w":[[["","周"]],[0,0,0]],"d":[[["","天"]],[0,0,0]],"h":[[["","小时"]],[0,0,0]],"n":[[["","分钟"]],[0,0,0]],"s":[[["","秒"]],[0,0,0]],"ms":[[["","毫秒"]],[0,0,0]],"us":[[["","微秒"]],[0,0,0]],"ns":[[["","纳秒"]],[0,0,0]]},"n":{"y":[[["","年"]],[0,0,0]],"mo":[[["","个月"]],[0,0,0]],"w":[[["","周"]],[0,0,0]],"d":[[["","天"]],[0,0,0]],"h":[[["","小时"]],[0,0,0]],"n":[[["","分钟"]],[0,0,0]],"s":[[["","秒"]],[0,0,0]],"ms":[[["","ms"]],[0,0,0]],"us":[[["","μs"]],[0,0,0]],"ns":[[["","ns"]],[0,0,0]]},"sp":[["","",""],["","",""],["","",""]]},"cs":{"l":{"y":[[[" ","rok"],[" ","roky"],[" ","let"]],[0,1,2]],"mo":[[[" ","měsíc"],[" ","měsíce"],[" ","měsíců"]],[0,1,2]],"w":[[[" ","týden"],[" ","týdny"],[" ","týdnů"]],[0,1,2]],"d":[[[" ","den"],[" ","dny"],[" ","dnů"]],[0,1,2]],"h":[[[" ","hodina"],[" ","hodiny"],[" ","hodin"]],[0,1,2]],"n":[[[" ","minuta"],[" ","minuty"],[" ","minut"]],[0,1,2]],"s":[[[" ","sekunda"],[" ","sekundy"],[" ","sekund"]],[0,1,2]],"ms":[[[" ","milisekunda"],[" ","milisekundy"],[" ","milisekund"]],[0,1,2]],"us":[[[" ","mikrosekunda"],[" ","mikrosekundy"],[" ","mikrosekund"]],[0,1,2]],"ns":[[[" ","nanosekunda"],[" ","nanosekundy"],[" ","nanosekund"]],[0,1,2]]},"s":{"y":[[[" ","rok"],[" ","roky"],[" ","let"]],[0,1,2]],"mo":[[[" ","měs."]],[0,0,0]],"w":[[[" ","týd."]],[0,0,0]],"d":[[[" ","den"],[" ","dny"],[" ","dnů"]],[0,1,2]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","min"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"n":{"y":[[[" ","r."],[" ","l."]],[0,0,1]],"mo":[[[" ","m."]],[0,0,0]],"w":[[[" ","t."]],[0,0,0]],"d":[[[" ","d."]],[0,0,0]],"h":[[[" ","h"]],[0,0,0]],"n":[[[" ","m"]],[0,0,0]],"s":[[[" ","s"]],[0,0,0]],"ms":[[[" ","ms"]],[0,0,0]],"us":[[[" ","μs"]],[0,0,0]],"ns":[[[" ","ns"]],[0,0,0]]},"sp":[[" a ",", "," a "],[", ",", "," a "],[" "," "," "]]}};
const dtab = l => { const g = l.split('-')[0], k = /^en-(GB|AU|NZ|IE)/.test(l) ? 'en-GB' : g === 'en' ? 'en' : dloc[l] ? l : dloc[g] ? g : 'en'; return { L: dloc[k], lang: k === 'en-GB' ? 'en' : k.split('-')[0] }; };
const dform = (L, code, st, v, lang) => {
  const e = L[st === 'long' ? 'l' : st === 'narrow' ? 'n' : 's'][code], n = e[1]; let k = 0;
  if (n[0] !== n[1] || n[1] !== n[2]) {
    const a = Math.abs(v), m10 = a % 10, m100 = a % 100;
    if (/^(ru|uk|be)$/.test(lang)) k = m10 === 1 && m100 !== 11 ? 0 : m10 >= 2 && m10 <= 4 && !(m100 >= 12 && m100 <= 14) ? 1 : 2;
    else if (lang === 'cs') k = a === 1 ? 0 : m10 >= 2 && m10 <= 4 && !(m100 >= 12 && m100 <= 14) ? 1 : 2;
    else if (lang === 'pl') k = a === 1 ? 0 : m10 >= 2 && m10 <= 4 && !(m100 >= 12 && m100 <= 14) ? 1 : 2;
    else if (lang === 'fr' || lang === 'pt') k = a < 2 ? 0 : 2;
    else k = a === 1 ? 0 : 2;
  }
  return e[0][n[k]];
};
const dkeys = ['days', 'hours', 'microseconds', 'milliseconds', 'minutes', 'months', 'nanoseconds', 'seconds', 'weeks', 'years'];
const diso = s => {
  const m = /^([+-])?P(?:(\d+(?:[.,]\d+)?)Y)?(?:(\d+(?:[.,]\d+)?)M)?(?:(\d+(?:[.,]\d+)?)W)?(?:(\d+(?:[.,]\d+)?)D)?(?:T(?:(\d+(?:[.,]\d+)?)H)?(?:(\d+(?:[.,]\d+)?)M)?(?:(\d+(?:[.,]\d+)?)S)?)?$/i.exec(s);
  if (!m) return null;
  const names = ['years', 'months', 'weeks', 'days', 'hours', 'minutes', 'seconds'], have = names.map((_, i) => m[i + 2] !== undefined);
  if (!have.some(Boolean)) return null;
  const r = Object.fromEntries(dunits.map(u => [u, 0])), last = have.map((v, i) => v ? i : -1).filter(i => i >= 0).pop(), sg = m[1] === '-' ? -1 : 1;
  for (let i = 0; i < 7; i++) if (have[i]) { const parts = m[i + 2].split(/[.,]/); if (i < last && parts.length > 1) return null; if (i === last && parts.length > 1 && i < 4) return null; r[names[i]] = +parts[0]; }
  const tail = m[last + 2].split(/[.,]/);
  if (tail.length > 1) { const ns = +(tail[1] + '000000000').slice(0, 9) * (last === 4 ? 3600 : last === 5 ? 60 : 1), s = Math.floor(ns / 1e9), rem = ns % 1e9; r.seconds += s; r.milliseconds += Math.floor(rem / 1e6); r.microseconds += Math.floor(rem % 1e6 / 1e3); r.nanoseconds += rem % 1e3; }
  for (const u of dunits) r[u] *= sg;
  return r;
};
const dsign = r => { for (const u of dunits) { if (r[u] < 0) return -1; if (r[u] > 0) return 1; } return 0; };
const dvalid = r => {
  let sign = 0;
  for (const u of dunits) { const v = r[u]; if (v < 0) { if (sign > 0) throw new RangeError('Duration was not valid'); sign = -1; } else if (v > 0) { if (sign < 0) throw new RangeError('Duration was not valid'); sign = 1; } }
  if (Math.abs(r.years) >= 2 ** 32 || Math.abs(r.months) >= 2 ** 32 || Math.abs(r.weeks) >= 2 ** 32 || Math.abs(r.days * 86400 + r.hours * 3600 + r.minutes * 60 + r.seconds + r.milliseconds / 1000 + r.microseconds / 1e6 + r.nanoseconds / 1e9) >= 2 ** 53) throw new RangeError('Duration was not valid');
  return r;
};
const toDur = input => {
  const r = Object.fromEntries(dunits.map(u => [u, 0]));
  if (input === null || typeof input !== 'object') {
    if (typeof input !== 'string') throw new TypeError('Duration must be an object');
    const p = diso(input); if (!p) throw new RangeError('Invalid duration string'); return dvalid(Object.assign(r, p));
  }
  let any = false;
  for (const k of dkeys) { const v = input[k]; if (v !== undefined) { any = true; const n = +v; if (!Number.isFinite(n) || !Number.isInteger(n)) throw new RangeError('Expected finite integer'); r[k] = Object.is(n, -0) ? 0 : n; } }
  if (!any) throw new TypeError('Did not provide any valid Duration fields.');
  return dvalid(r);
};
const dstyles = ['long', 'short', 'narrow', 'digital'], dls = ['long', 'short', 'narrow'], dnum = ['long', 'short', 'narrow', 'numeric', '2-digit'], dsub = ['long', 'short', 'narrow', 'numeric'];
const dopt = (o, k, vals, dflt) => { const v = o[k]; if (v === undefined) return dflt; if (typeof v !== 'string' || !vals.includes(v)) throw new RangeError('Value ' + v + ' out of range for Intl.DurationFormat options property ' + k); return v; };
const dnums = { arab: '٠١٢٣٤٥٦٧٨٩', arabext: '۰۱۲۳۴۵۶۷۸۹', fullwide: '０１２３４５６７８９', deva: '०१२३४५६७८९' };
const dmapNums = (ps, nu) => { const d = dnums[nu]; return d ? ps.map(p => p.type === 'decimal' ? { ...p, value: nu === 'arab' || nu === 'arabext' ? '٫' : nu === 'fullwide' ? '．' : p.value } : /^(integer|fraction)$/.test(p.type) ? { ...p, value: p.value.replace(/\d/g, c => d[+c]) } : p) : ps; };
const dstate = new WeakMap(), dcheck = self => { const d = dstate.get(self); if (!d) throw new TypeError('Not an Intl.DurationFormat'); return d; };
// Exact decimal parts from a scaled integer numerator T / 10^eDigits (no binary rounding drift).
const dfmtDec = (d, T, eDigits, maxF, minF, signShow, negZero, grouped, minI, uName) => {
  const neg = T < 0n || negZero, a = T < 0n ? -T : T, den = 10n ** BigInt(eDigits), intV = Number(a / den); let fr = eDigits ? String(a % den).padStart(eDigits, '0').slice(0, maxF) : '';
  while (fr.length > minF && fr.endsWith('0')) fr = fr.slice(0, -1);
  fr = fr.padEnd(minF, '0');
  const iv = neg ? (intV === 0 ? -0 : -intV) : intV, out = new NumberFormat(d.loc, { minimumIntegerDigits: minI, useGrouping: grouped, maximumFractionDigits: 0, signDisplay: signShow ? 'auto' : 'never' }).formatToParts(iv).map(q => ({ type: q.type, value: q.value, unit: uName }));
  if (fr) out.push({ type: 'decimal', value: sep(d.loc)[1], unit: uName }, { type: 'fraction', value: fr, unit: uName });
  return dmapNums(out, d.nu);
};
const dnumRun = (d, rec, first, sign) => {
  const st = d.st, dp = d.dp, maxF = d.fd === undefined ? 9 : d.fd, minF = d.fd === undefined ? 0 : d.fd, sg = dsign(rec);
  let hv = rec.hours, mv = rec.minutes;
  const T = BigInt(rec.seconds) * 1000000000n + BigInt(rec.milliseconds) * 1000000n + BigInt(rec.microseconds) * 1000n + BigInt(rec.nanoseconds);
  const np = (v, u, minI) => dmapNums(new NumberFormat(d.loc, { minimumIntegerDigits: minI, useGrouping: false, maximumFractionDigits: 0, signDisplay: sign ? 'auto' : 'never' }).formatToParts(v), d.nu).map(q => ({ type: q.type, value: q.value, unit: u }));
  let hf = false, sf = T !== 0n || dp.seconds === 'always', mf = false;
  if (first === 'hours' && (hv !== 0 || dp.hours === 'always')) hf = true;
  if (first === 'hours' || first === 'minutes') { if (hf && sf || mv !== 0 || dp.minutes === 'always') mf = true; }
  const out = [];
  if (hf) { if (sign && hv === 0 && sg < 0) hv = -0; out.push(...np(hv, 'hour', st.hours === '2-digit' ? 2 : 1)); sign = false; }
  if (mf) { if (hf) out.push({ type: 'literal', value: ':' }); if (sign && mv === 0 && sg < 0) mv = -0; out.push(...np(mv, 'minute', st.minutes === '2-digit' ? 2 : 1)); sign = false; }
  if (sf) { if (mf) out.push({ type: 'literal', value: ':' }); out.push(...dfmtDec(d, T, 9, maxF, minF, sign, T === 0n && sg < 0, false, st.seconds === '2-digit' ? 2 : 1, 'second')); }
  return { list: out, colon: !(hf || mf && first === 'minutes') };
};
const dpartition = (d, rec) => {
  const st = d.st, dp = d.dp, sg = dsign(rec), groups = [];
  let sign = true, found = false;
  const hasFracNext = u => u === 'seconds' ? st.milliseconds === 'fractional' : u === 'milliseconds' ? st.microseconds === 'fractional' : st.nanoseconds === 'fractional';
  for (const u of dunits) {
    const s = st[u];
    if (s === 'numeric' || s === '2-digit') { const r = dnumRun(d, rec, u, sign); if (r.list.length) { if (r.colon && groups.length) groups[groups.length - 1].list.push({ type: 'literal', value: ':' }, ...r.list); else groups.push({ list: r.list, colon: false }); } break; }
    let frac = false, T = 0n, E = 0, lv = rec[u];
    if ((u === 'seconds' || u === 'milliseconds' || u === 'microseconds') && hasFracNext(u)) {
      frac = true; found = true;
      const fu = ['milliseconds', 'microseconds', 'nanoseconds'].filter(x => st[x] === 'fractional'), den = 10n ** BigInt(3 * fu.length);
      E = 3 * fu.length; T = BigInt(rec[u]) * den; fu.forEach((x, j) => { T += BigInt(rec[x]) * 10n ** BigInt(E - 3 * (j + 1)); });
      lv = Number(T) / Math.pow(10, E);
    }
    if (T !== 0n || lv !== 0 || dp[u] === 'always') {
      const u1 = dsing[u], g = [];
      if (frac) g.push(...dfmtDec(d, T, E, d.fd === undefined ? 9 : d.fd, d.fd === undefined ? 0 : d.fd, sign, T === 0n && sg < 0, true, 1, u1));
      else g.push(...dmapNums(new NumberFormat(d.loc, { maximumFractionDigits: 0, signDisplay: sign ? 'auto' : 'never' }).formatToParts(sign && lv === 0 && sg < 0 ? -0 : lv), d.nu).map(p => ({ type: p.type, value: p.value, unit: u1 })));
      const [pre, label] = dform(d.L, dcode[u], s, lv, d.lang);
      if (pre) g.push({ type: 'literal', value: pre, unit: u1 });
      g.push({ type: 'unit', value: label, unit: u1 });
      groups.push({ list: g, colon: false }); sign = false;
    }
    if (found) break;
  }
  const n = groups.length, out = [], sp = d.L.sp[d.style === 'long' ? 0 : d.style === 'short' || d.style === 'digital' ? 1 : 2];
  for (let i = 0; i < n; i++) {
    if (i) { const s = n === 2 ? sp[0] : i === n - 1 ? sp[2] : sp[1]; if (s) out.push({ type: 'literal', value: s }); }
    out.push(...groups[i].list);
  }
  return out;
};
class DurationFormat {
  constructor(l, o) {
    if (!new.target) throw new TypeError('Intl.DurationFormat must be called with new');
    const loc = pick(l).replace(/-u(?:-[A-Za-z0-9]+)+/, s => s.toLowerCase());
    if (o === undefined) o = {}; else if (o === null || typeof o !== 'object' && typeof o !== 'function') throw new TypeError('Options must be an object');
    dopt(o, 'localeMatcher', ['lookup', 'best fit'], 'best fit');
    let nu = o.numberingSystem;
    if (nu !== undefined) { if (typeof nu !== 'string' || !/^[a-zA-Z0-9]{3,8}(-[a-zA-Z0-9]{3,8})*$/.test(nu)) throw new RangeError('Invalid numbering system'); nu = nu.toLowerCase(); }
    else { const m = typeof l === 'string' && /(?:^|-)u(?:-[^-]+)*?-nu-([a-z0-9]{3,8})/i.exec(l); nu = m ? m[1].toLowerCase() : 'latn'; }
    const style = dopt(o, 'style', dstyles, 'short'), st = {}, dp = {};
    let prev = '';
    for (let i = 0; i < dunits.length; i++) {
      const u = dunits[i], vals = i < 4 ? dls : i < 7 ? dnum : dsub, digBase = i < 4 ? 'short' : 'numeric';
      let s = dopt(o, u, vals, undefined), dd = 'always';
      if (s === undefined) {
        if (style === 'digital') { if (u !== 'hours' && u !== 'minutes' && u !== 'seconds') dd = 'auto'; s = digBase; }
        else if (prev === 'fractional' || prev === 'numeric' || prev === '2-digit') { if (u !== 'minutes' && u !== 'seconds') dd = 'auto'; s = 'numeric'; }
        else { dd = 'auto'; s = style; }
      }
      if (s === 'numeric' && i >= 7) { s = 'fractional'; dd = 'auto'; }
      const dis = dopt(o, u + 'Display', ['auto', 'always'], dd);
      if (dis === 'always' && s === 'fractional') throw new RangeError('fractional unit cannot have display always');
      if (prev === 'fractional' && s !== 'fractional') throw new RangeError('Invalid unit style after fractional unit');
      if (prev === 'numeric' || prev === '2-digit') { if (s !== 'fractional' && s !== 'numeric' && s !== '2-digit') throw new RangeError('Invalid unit style after numeric unit'); if (u === 'minutes' || u === 'seconds') s = '2-digit'; }
      st[u] = s; dp[u] = dis;
      if (i >= 4 && i <= 8) prev = s;
    }
    let fd;
    if (o.fractionalDigits !== undefined) { const n = +o.fractionalDigits; if (!Number.isFinite(n) || n < 0 || n > 9) throw new RangeError('fractionalDigits value is out of range.'); fd = Math.floor(n); }
    const t = dtab(loc);
    dstate.set(this, { loc, nu, style, st, dp, fd, L: t.L, lang: t.lang });
  }
  resolvedOptions() {
    const d = dcheck(this), r = { locale: d.loc, numberingSystem: d.nu, style: d.style };
    for (const u of dunits) { r[u] = d.st[u] === 'fractional' ? 'numeric' : d.st[u]; r[u + 'Display'] = d.dp[u]; }
    if (d.fd !== undefined) r.fractionalDigits = d.fd;
    return r;
  }
  format(x) { return dpartition(dcheck(this), toDur(x)).map(p => p.value).join(''); }
  formatToParts(x) { return dpartition(dcheck(this), toDur(x)); }
}
const Intl = {};
for (const C of [NumberFormat, DateTimeFormat, PluralRules, RelativeTimeFormat, ListFormat, Collator, Locale, Segmenter, DisplayNames, DurationFormat]) {
  if (C !== Locale) def(C, { supportedLocalesOf(l) { return list(l).filter(spoken); } });
  Object.defineProperty(C.prototype, Symbol.toStringTag, { value: 'Intl.' + C.name, configurable: true });
  if (C !== Locale && C !== DisplayNames) Object.defineProperty(C, 'length', { value: 0, configurable: true });
  // `Intl.NumberFormat()` works without `new`.
  const F = /Number|DateTime|Collator/.test(C.name) ? new Proxy(C, { apply: (t, _, a) => new C(...a) }) : C;
  def(Intl, { [C.name]: F }); if (F !== C) C.prototype.constructor = F;
}
def(Intl, { getCanonicalLocales: l => [...new Set(list(l))], supportedValuesOf: k => { const D = words('en'); switch (String(k)) { case 'currency': return Object.keys({ ...D.C, ...names }).sort(); case 'timeZone': return N.tzList(); case 'calendar': return ['gregory']; case 'numberingSystem': return ['latn']; case 'unit': return Object.keys(D.u).filter(u => !u.includes('-per-')).sort(); case 'collation': return ['emoji', 'eor']; default: throw new RangeError('Invalid key : ' + k); } } });
Object.defineProperty(Intl, Symbol.toStringTag, { value: 'Intl', configurable: true });
def(G, { Intl });
// The same few formats are asked for again and again.
const made = new Map(), keep = (C, l, o) => { let k; try { k = C.name + JSON.stringify([l, o, C === DateTimeFormat && N.tz()]); } catch { return new C(l, o); } let f = made.get(k); if (!f) { f = new C(l, o); if (made.size > 60) made.clear(); made.set(k, f); } return f; };
// What a date shows without options that say something else.
const plain = (o, a, b) => { o = o === undefined ? {} : { ...o }; const has = ks => ks.some(k => o[k] !== undefined); if (o.dateStyle !== undefined || o.timeStyle !== undefined) { if (!b && o.timeStyle !== undefined || !a && o.dateStyle !== undefined) throw new TypeError(`Invalid option : ${b ? 'dateStyle' : 'timeStyle'}`); } else if (!has([...a ? ['weekday', 'year', 'month', 'day'] : [], ...b ? ['dayPeriod', 'hour', 'minute', 'second', 'fractionalSecondDigits'] : []])) { if (a) o.year = o.month = o.day = 'numeric'; if (b) o.hour = o.minute = o.second = 'numeric'; } return o; };
def(Number.prototype, { toLocaleString(l, o) { return keep(NumberFormat, l, o).format(+this); } }); def(BigInt.prototype, { toLocaleString(l, o) { return keep(NumberFormat, l, o).format(this); } });
const shown = (d, l, o, a, b) => { const t = Date.prototype.getTime.call(d); return isNaN(t) ? 'Invalid Date' : keep(DateTimeFormat, l, plain(o, a, b)).format(t); };
def(Date.prototype, { toLocaleString(l, o) { return shown(this, l, o, 1, 1); }, toLocaleDateString(l, o) { return shown(this, l, o, 1, 0); }, toLocaleTimeString(l, o) { return shown(this, l, o, 0, 1); } });
let lang, last; // Those of the last comparison: one list is sorted at a time.
def(String.prototype, { localeCompare(b, l, o) { if (o !== undefined || typeof l === 'object') return keep(Collator, l, o).compare(this, b); if (!last || l !== lang) { last = keep(Collator, l).compare; lang = l; } return last(this, b); } });
def(Array.prototype, { toLocaleString(l, o) { return this.map(x => x == null ? '' : x.toLocaleString(l, o)).join(','); } });
})
