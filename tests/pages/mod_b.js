export const b = 'b';
export const who = () => 'mod_b';
globalThis.evalOrder = (globalThis.evalOrder || []).concat('b');
