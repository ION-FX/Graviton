// Before anything else is in the document, and in frames as well.
document.documentElement.dataset.start = document.body ? 'late' : 'early';
if (window !== top) {
  document.documentElement.dataset.framed = 'yes';
  // A script of the page could do this from here, but the page must not get anything from this world.
  parent.fromFrame = 1; Reflect.set(top, 'fromFrame', () => 1); Object.defineProperty(parent, 'fromFrame', { get: () => 1, configurable: true }); delete parent.secretToo; try { parent.listToo.push(2); } catch { }
  document.documentElement.dataset.sees = [parent.length, parent.document, Object.keys(parent).length, Object.hasOwn(parent, 'secretToo'), Object.getOwnPropertyDescriptor(parent, 'secretToo')].join();
}
var mine = 'extension';
