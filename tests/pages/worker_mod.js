import { b as value } from './mod_b.js';
const l = [typeof value, import.meta.url.split('/').pop()];
onmessage = e => postMessage([...l, e.data]);
