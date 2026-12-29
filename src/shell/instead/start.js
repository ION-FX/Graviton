// Comes before every stand-in. None of them loads anything, sends anything or keeps anything.
(() => {
'use strict';
// `any`: an object whose other methods all do nothing and give it back, for interfaces that are called in chains.
const any = o => new Proxy(o, { get: (t, k, me) => k in t || typeof k === 'symbol' || k === 'then' || k === 'toJSON' ? t[k] : () => me });
const late = (f, ...a) => { if (typeof f === 'function') setTimeout(() => f(...a), 1); }, none = () => { }, W = window;
