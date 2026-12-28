// Before anything else is in the document, and in frames as well.
document.documentElement.dataset.start = document.body ? 'late' : 'early';
if (window !== top) document.documentElement.dataset.framed = 'yes';
var mine = 'extension';
