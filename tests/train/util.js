export let count = 0;
export default function add(w) { if (/^[a-z]/.test(w)) count++; }
export const json = async u => (await fetch(u, { headers: { accept: 'application/json' } })).json();
