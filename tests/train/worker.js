importScripts('work.js');
onmessage = ({ data }) => { const n = Work.run(data.times); Work.later(3).then(m => postMessage({ n: n + m, list: data.list.map(x => x * 2) })); };
