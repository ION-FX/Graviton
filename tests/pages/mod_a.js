import { b, who } from './mod_b.js';
export const a = 'a' + b;
export { who };
export default () => import.meta.url.split('/').pop();
