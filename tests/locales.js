// Makes src/page/js/locales.txt, the words and patterns that `Intl` needs for each language (from the Unicode CLDR).
// Load it in a browser that has all of them, and put what `locales()` gives into the file: one line for each locale.
const LOCALES = 'en en-GB en-AU en-CA en-IN en-SE en-IE en-NZ sv da nb nn fi et lv lt de de-AT de-CH fr fr-CA fr-CH es es-419 es-MX es-AR es-US it pt pt-PT nl nl-BE pl cs sk hu ro bg hr sl sr el tr ru uk ca id ms vi ja ko zh zh-TW zh-HK hi he ar'.split(' ').filter(l => Intl.DateTimeFormat.supportedLocalesOf(l).length);
const MONEY = 'USD EUR GBP JPY CNY KRW INR BRL SEK NOK DKK ISK CHF PLN CZK HUF RON BGN TRY RUB UAH AUD CAD NZD HKD TWD SGD MXN ILS VND THB IDR MYR PHP ZAR'.split(' ');
const UNITS = 'bit byte kilobyte megabyte gigabyte terabyte percent celsius fahrenheit degree gram kilogram ounce pound meter centimeter millimeter kilometer mile foot inch yard liter milliliter millisecond second minute hour day week month year kilometer-per-hour mile-per-hour meter-per-second'.split(' ');
const zone = { timeZone: 'UTC' }, at = (y, m, d, h = 14, n = 5, s = 7) => Date.UTC(y, m, d, h, n, s);
// Values in `a` that `b` has as well are left out.
const less = (a, b) => { const o = {}; for (const k in a) if (JSON.stringify(a[k]) !== JSON.stringify(b[k])) o[k] = a[k]; return o; };

function locale(l) {
  const date = o => new Intl.DateTimeFormat(l, { ...o, ...zone, calendar: 'gregory', numberingSystem: 'latn' }), part = (o, t, k) => date(o).formatToParts(t).find(p => p.type === k)?.value;
  const year = f => Array.from({ length: 12 }, (_, m) => f(at(2026, m, 5))), week = f => Array.from({ length: 7 }, (_, d) => f(at(2026, 1, 1 + d)));
  const M = {
    MMMM: year(t => part({ month: 'long', day: 'numeric' }, t, 'month')), LLLL: year(t => part({ month: 'long', year: 'numeric' }, t, 'month')),
    MMM: year(t => part({ month: 'short', day: 'numeric' }, t, 'month')), LLL: year(t => part({ month: 'short', year: 'numeric' }, t, 'month')), NNNN: year(t => part({ month: 'long' }, t, 'month')), NNN: year(t => part({ month: 'short' }, t, 'month')), MMMMM: year(t => part({ month: 'narrow' }, t, 'month')),
  }, W = { EEEE: week(t => part({ weekday: 'long', day: 'numeric', month: 'long' }, t, 'weekday')), eeee: week(t => part({ weekday: 'long', day: 'numeric', month: 'numeric' }, t, 'weekday')), cccc: week(t => part({ weekday: 'long' }, t, 'weekday')), EEE: week(t => part({ weekday: 'short', day: 'numeric', month: 'short' }, t, 'weekday')), ccc: week(t => part({ weekday: 'short' }, t, 'weekday')), EEEEE: week(t => part({ weekday: 'narrow' }, t, 'weekday')) };
  const apart = m => M.MMMM[m] !== M.MMM[m] && ['MMM', 'MMMM'].every(k => M[k].every((v, i) => v === M[k.replace(/M/g, 'L')][i]) || M[k][m] !== M[k.replace(/M/g, 'L')][m]);
  const m0 = Math.max(0, [0, 1, 2, 3, 5, 6, 7, 8].find(apart) ?? 0), day = at(2026, m0, 5, 9), far = p => p.source === 'endRange' ? '>' : '';
  const token = (p, d) => {
    const v = p.value, t = d.getUTCMonth(), one = (a, n) => v === String(n) ? a : a + a;
    switch (p.type) {
      case 'literal': return v;
      case 'year': case 'relatedYear': return `{${v.length > 2 ? 'y' : 'yy'}${far(p)}}`;
      case 'month': return `{${/^\d+$/.test(v) ? one('M', t + 1) : ['MMMM', 'MMM', 'LLLL', 'LLL', 'NNNN', 'NNN', 'MMMMM'].find(k => M[k][t] === v) || (v.length > 5 ? 'MMMM' : 'MMM')}${far(p)}}`;
      case 'day': return `{${one('d', d.getUTCDate())}${far(p)}}`;
      case 'weekday': return `{${['EEEE', 'EEE', 'cccc', 'ccc', 'eeee', 'EEEEE'].find(k => W[k][d.getUTCDay()] === v) || 'BAD' + v}${far(p)}}`;
      case 'hour': return `{${v.length > 1 && !/^1/.test(v) ? 'hh' : 'h'}${far(p)}}`;
      case 'minute': return `{${v.length > 1 ? 'mm' : 'm'}${far(p)}}`;
      case 'second': return `{${v.length > 1 ? 'ss' : 's'}${far(p)}}`;
      case 'dayPeriod': return `{a${far(p)}}`;
      case 'timeZoneName': return '{z}';
      default: return `{BAD${p.type}}`;
    }
  };
  const pattern = (o, t = day) => date(o).formatToParts(t).map(p => token(p, new Date(t))).join('');
  const range = (o, a, b) => date(o).formatRangeToParts(a, b).map(p => token(p, new Date(p.source === 'endRange' ? b : a))).join('');
  const fields = (w, y, m, d) => ({ ...(w && { weekday: w }), ...(y && { year: y }), ...(m && { month: m }), ...(d && { day: d }) }), num = 'numeric';
  const combos = []; for (const w of ['', 'short', 'long']) for (const y of ['', num]) for (const m of ['', num, 'short', 'long']) for (const d of ['', num]) combos.push([w, y, m, d]);
  const p = combos.map(c => c.some(Boolean) ? pattern(fields(...c)) : '').join('|');
  const times = [{ hour: num }, { hour: num, minute: num }, { hour: num, minute: num, second: num }, { minute: num, second: num }];
  const t = [false, true].map(hour12 => times.map(o => pattern({ ...o, hour12 })).join('|'));
  const h12 = new Intl.DateTimeFormat(l, { hour: num }).resolvedOptions().hour12;
  const joined = (d, o) => { const all = date({ ...d, ...o }).format(day), a = date(d).format(day), b = date(o).format(day); return all.includes(a) && all.includes(b) ? all.replace(a, '{D}').replace(b, '{T}') : 'BAD ' + all; };
  const styles = ['full', 'long', 'medium', 'short'], hm = { hour: num, minute: num };
  const j = [...styles.map(s => joined({ dateStyle: s }, { timeStyle: 'short' })), ...[fields('long', num, 'long', num), fields('', num, 'long', num), fields('', num, 'short', num), fields('', num, num, num)].map(d => joined(d, hm))];
  const a0 = at(2026, m0, 5, 9), r = {};
  for (const [i, c] of combos.entries()) {
    const [w, y, m, d] = c, o = fields(...c); if (!m || !(y || d) || w) continue;
    r[i] = [d && at(2026, m0, 8, 9), at(2026, m0 === 8 ? 5 : m0 + 1, 8, 9), at(2028, m0, 8, 9)].map(b => b ? range(o, a0, b) : '').join('|');
  }
  for (const s of styles) r[s] = [at(2026, m0, 8, 9), at(2026, m0 === 8 ? 5 : m0 + 1, 8, 9), at(2028, m0, 8, 9)].map(b => range({ dateStyle: s }, a0, b)).join('|');
  r.t = [range(hm, a0, at(2026, m0, 5, 9, 45)), range(hm, a0, at(2026, m0, 5, 11)), range(hm, a0, at(2026, m0, 5, 14))].join('|');
  r[''] = (() => { const o = { ...fields('', num, num, num), ...hm }, b = at(2027, 11, 28, 9), x = date(o).formatRange(a0, b), f = date(o).format(a0), g = date(o).format(b); return x.startsWith(f) && x.endsWith(g) ? x.slice(f.length, x.length - g.length) : ' – '; })();
  const plural = new Intl.PluralRules(l), cats = {}; for (const n of [1, 2, 3, 5, 11, 20, 21, 100, 0, 1.5]) cats[plural.select(n)] ??= n;
  // The texts for each plural form, where `cut` leaves the number out; only one if all are the same.
  const forms = f => { const o = {}; for (const k in cats) o[k] = f(cats[k]); const v = [...new Set(Object.values(o))]; return v.length === 1 ? v[0] : o; };
  const cut = ps => { let out = '', on = false; for (const p of ps) if (/^(integer|group|decimal|fraction|minusSign)$/.test(p.type)) { if (!on) out += '{}'; on = true; } else out += p.value; return out; };
  const rel = {}; let was = {};
  for (const style of ['long', 'short', 'narrow']) {
    const all = {}; for (const u of ['second', 'minute', 'hour', 'day', 'week', 'month', 'quarter', 'year']) {
      const f = new Intl.RelativeTimeFormat(l, { style }), g = new Intl.RelativeTimeFormat(l, { style, numeric: 'auto' }), w = {};
      for (const v of [-2, -1, 0, 1, 2]) if (f.format(v, u) !== g.format(v, u)) w[v] = g.format(v, u);
      all[u] = [forms(n => cut(f.formatToParts(-n, u))), forms(n => cut(f.formatToParts(n, u))), w];
    }
    // Left out where they are as those before.
    rel[style] = less(all, was); was = all;
  }
  const lists = {}; for (const type of ['conjunction', 'disjunction', 'unit']) for (const style of ['long', 'short', 'narrow']) {
    const f = new Intl.ListFormat(l, { type, style }), s = n => f.formatToParts([...'abcd'].slice(0, n)).filter(p => p.type === 'literal').map(p => p.value), four = s(4), three = s(3);
    lists[type[0] + style[0]] = [s(2)[0], four[0], four[1], four[2], three[0] === four[0] && three[1] === four[2] ? '' : 'BAD'].join('|').replace(/\|$/, '');
  }
  for (const k in lists) if (k[1] !== 'l' && lists[k] === lists[k[0] + 'l']) delete lists[k];
  const number = (v, o) => new Intl.NumberFormat(l, { numberingSystem: 'latn', ...o }), parts = (v, o) => number(v, o).formatToParts(v), find = (v, o, k) => parts(v, o).find(p => p.type === k)?.value;
  const shape = (v, o) => { let out = '', on = false; for (const p of parts(v, o)) if (/^(integer|group|decimal|fraction)$/.test(p.type)) { if (!on) out += '{n}'; on = true; } else out += p.type === 'currency' ? '{c}' : p.type === 'minusSign' ? '{-}' : p.value; return out; };
  const cash = { style: 'currency', currency: 'USD', currencyDisplay: 'narrowSymbol' }, code = { ...cash, currencyDisplay: 'code' };
  const k = {}; for (const compactDisplay of ['short', 'long']) k[compactDisplay[0]] = Array.from({ length: 12 }, (_, i) => {
    const o = { notation: 'compact', compactDisplay }, size = 10 ** (i + 3), wide = parts(size, o).filter(p => p.type === 'integer').map(p => p.value).join('').length;
    // How many digits stay before the word, and the words.
    const f = {}; for (const n of [1, 2, 3, 5, 10, 11, 20, 21, 22, 25, 100, 101, 102, 105, 111, 121]) if (String(n).length === wide) f[plural.select(n)] ??= cut(parts(n * size / 10 ** (wide - 1), o));
    const v = [...new Set(Object.values(f))]; return [wide, v.length === 1 ? v[0] : v.length ? { ...f, other: f.other ?? cut(parts(size * 3, o)) } : cut(parts(size, o))];
  });
  const units = {}; for (const unit of UNITS) { const u = ['short', 'long', 'narrow'].map(unitDisplay => forms(n => cut(parts(n, { style: 'unit', unit, unitDisplay })))); if (JSON.stringify(u[2]) === JSON.stringify(u[0])) u.pop(); units[unit] = u; }
  const names = (type, l2) => { const f = new Intl.DisplayNames(l, { type, fallback: 'none' }), o = {}; for (const c of l2) { const v = f.of(c); if (v) o[c] = v; } return o; };
  const regions = []; for (let a = 65; a < 91; a++) for (let b = 65; b < 91; b++) { const c = String.fromCharCode(a, b); if (en.of(c) && !/^(AC|CP|CQ|DG|EA|EU|EZ|IC|QO|TA|UN|XA|XB|ZZ)$/.test(c) && new Intl.Locale('und-' + c).region === c) regions.push(c); }
  // Only the forms that some pattern has, or that go by their width alone.
  const used = o => Object.fromEntries(Object.entries(o).filter(([k]) => /^(M|E)/.test(k) || (p + JSON.stringify(r)).includes('{' + k)).map(([k, v]) => [k, v.join('|')]));
  return {
    x: new Intl.Locale(l).maximize().toString(), M: used(M), W: used(W), p, D: styles.map(s => pattern({ dateStyle: s })).join('|'),
    t, h: +h12, a: [part({ hour: num, hour12: true }, at(2026, 0, 5, 9), 'dayPeriod'), part({ hour: num, hour12: true }, at(2026, 0, 5, 21), 'dayPeriod')], T: ['full', 'long'].map(s => pattern({ timeStyle: s })).join('|'), z: pattern({ ...fields('', num, num, num), timeZoneName: 'short' }).replace(p.split('|')[11], '{D}'), j, r,
    rel, l: lists, n: [find(12345678, {}, 'group'), find(1.5, {}, 'decimal'), parts(1234, {}).length > 1 ? 1 : 2, find(-1, {}, 'minusSign'), find(NaN, {}, 'nan')], g: parts(123456789, {}).filter(p => p.type === 'integer').map(p => p.value.length).join(''),
    c: [shape(5, cash), shape(5, code), shape(-5, cash), shape(-5, code), shape(-5, { ...cash, currencySign: 'accounting' }), forms(n => shape(n, { ...cash, currencyDisplay: 'name' })), shape(-5, { ...code, currencySign: 'accounting' })], P: shape(.05, { style: 'percent' }), k,
    C: Object.fromEntries(MONEY.map(currency => [currency, [...new Set([find(5, { style: 'currency', currency }, 'currency'), find(5, { ...cash, currency }, 'currency')])].join('|')])), Cn: Object.fromEntries(MONEY.filter(c => /USD|EUR|GBP|JPY|CNY|SEK|NOK|DKK|CHF|PLN|CAD|AUD|INR|BRL/.test(c)).map(currency => [currency, [names('currency', [currency])[currency], forms(n => find(n, { style: 'currency', currency, currencyDisplay: 'name' }, 'currency'))]])),
    u: units, R: names('region', regions), L: names('language', LANGS),
  };
}
const LANGS = 'af am ar az be bg bn bs ca cs cy da de de-AT de-CH el en en-GB en-US eo es es-419 es-ES es-MX et eu fa fi fil fo fr fr-CA fr-CH ga gl gu he hi hr hu hy id is it ja ka kk km kn ko ku ky la lb lo lt lv mk ml mn mr ms mt my nb ne nl nl-BE nn no pa pl ps pt pt-BR pt-PT ro ru se si sk sl so sq sr sv sw ta te th tl tr uk ur uz vi yi zh zh-Hans zh-Hant zu'.split(' '), en = new Intl.DisplayNames('en', { type: 'region', fallback: 'none' });
function locales() {
  const all = Object.fromEntries(LOCALES.map(l => [l, locale(l)]));
  const slim = (a, b) => { const o = {}; for (const k in a) { const v = a[k], w = b[k]; if (JSON.stringify(v) === JSON.stringify(w)) continue; o[k] = v && w && typeof v === 'object' && !Array.isArray(v) && k.length < 3 && k !== 'k' && k !== 'l' && k !== 'rel' ? slim(v, w) : v; } return o; };
  return LOCALES.map(l => { const up = l.includes('-') && l.split('-')[0]; const { R, L, ...most } = up ? slim(all[l], all[up]) : all[l]; return [l, JSON.stringify(most), JSON.stringify({ R, L })].join('\t'); }).join('\n') + '\n';
}
