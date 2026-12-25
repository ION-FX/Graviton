'use strict';
// Galaxy starfield — canvas backdrop shared by the browser chrome and the
// new-tab page: stars and nebulae. It is a still picture on purpose: moving
// it would keep a processor busy for as long as the window is open.
(function () {
  function initGalaxy(canvas) {
    if (!canvas) return () => {};
    const ctx = canvas.getContext('2d');

    function draw() {
      const r = canvas.parentElement.getBoundingClientRect();
      const W = Math.max(1, Math.round(r.width)), H = Math.max(1, Math.round(r.height));
      if (canvas.width === W && canvas.height === H) return;
      canvas.width = W;
      canvas.height = H;

      const nebula = (x, y, R, color, a) => {
        const g = ctx.createRadialGradient(x, y, 0, x, y, R);
        g.addColorStop(0, `rgba(${color},${a})`);
        g.addColorStop(1, 'rgba(0,0,0,0)');
        ctx.fillStyle = g;
        ctx.fillRect(x - R, y - R, R * 2, R * 2);
      };
      nebula(W * 0.22, H * 0.33, Math.max(W, H) * 0.58, '67,56,158', 0.24);
      nebula(W * 0.89, H * 0.75, Math.max(W, H) * 0.52, '124,58,237', 0.2);
      nebula(W * 0.55, H * 0.08, Math.max(W, H) * 0.42, '13,148,180', 0.14);

      for (let n = Math.round(W * H / 5200); n > 0; n--) {
        const hue = Math.random() < 0.18 ? 255 + Math.random() * 45 : (Math.random() < 0.5 ? 215 : 48);
        ctx.globalAlpha = 0.4 + Math.random() * 0.6;
        ctx.fillStyle = `hsl(${hue} 75% 88%)`;
        ctx.beginPath();
        ctx.arc(Math.random() * W, Math.random() * H, Math.random() * 1.5 + 0.35, 0, 7);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
    }

    draw();
    const ro = new ResizeObserver(draw);
    ro.observe(canvas.parentElement);
    return function destroy() {
      ro.disconnect();
      canvas.width = canvas.height = 1;
    };
  }

  window.NTGALAXY = { init: initGalaxy };
})();
