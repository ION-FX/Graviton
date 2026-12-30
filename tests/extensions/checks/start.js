// Before anything else is in the document, and in frames as well.
document.documentElement.dataset.start = document.body ? 'late' : 'early';
if (window !== top) {
  document.documentElement.dataset.framed = 'yes';
  // A script of the page could do this from here, but the page must not get anything from this world.
  parent.fromFrame = 1; Reflect.set(top, 'fromFrame', () => 1);
}
var mine = 'extension';
