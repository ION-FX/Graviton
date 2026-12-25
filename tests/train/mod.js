import * as util from './util.js'; import def, { count } from './util.js';
export const ready = (async () => { const { words = [] } = await util.json('data.json?mod'); for (const w of words) def(w); document.documentElement.dataset.words = count; return count; })();
