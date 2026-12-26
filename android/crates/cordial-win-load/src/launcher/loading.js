// The loading animation, from the design: the mark pops in, turns a quarter
// with a sweep of light while Roblox starts, and leaves once the game is up.
// The line under the name is the real progress when the program knows it.
function splash(canvas, still, done) {
  const OUTER_D = "M-52 -112H52C92 -112 112 -92 112 -52V52C112 92 92 112 52 112H-52C-92 112 -112 92 -112 52V-52C-112 -92 -92 -112 -52 -112Z";
  const HOLE_D = "M-29.6 -35.9C-44.1 -32.3 -49.2 -23.8 -45.6 -9.2L-35.9 29.6C-32.3 44.1 -23.8 49.2 -9.2 45.6L29.6 35.9C44.1 32.3 49.2 23.8 45.6 9.2L35.9 -29.6C32.3 -44.1 23.8 -49.2 9.2 -45.6Z";
  const LETTERS_D = [[0, "M83 1265V1490H1269V1265H810V0H543V1265Z"], [1065, "M623 -23Q460 -23 340.0 49.5Q220 122 154.5 251.5Q89 381 89 553Q89 727 154.5 857.5Q220 988 340.0 1060.0Q460 1132 623 1132Q787 1132 907.0 1060.0Q1027 988 1092.5 857.5Q1158 727 1158 553Q1158 381 1092.5 251.5Q1027 122 907.0 49.5Q787 -23 623 -23ZM623 188Q714 188 774.5 237.0Q835 286 864.5 369.0Q894 452 894 554Q894 657 864.5 740.0Q835 823 774.5 872.0Q714 921 623 921Q532 921 472.5 872.0Q413 823 383.5 740.5Q354 658 354 554Q354 452 383.5 369.0Q413 286 472.5 237.0Q532 188 623 188Z"], [2210, "M398 655V0H138V1118H384L388 842H367Q414 987 505.0 1059.5Q596 1132 733 1132Q848 1132 934.0 1083.0Q1020 1034 1067.5 940.0Q1115 846 1115 711V0H855V671Q855 783 797.0 847.0Q739 911 637 911Q568 911 514.0 881.0Q460 851 429.0 793.5Q398 736 398 655Z"], [3360, "M138 0V1118H398V0ZM268 1276Q206 1276 161.5 1318.0Q117 1360 117 1418Q117 1478 161.5 1519.5Q206 1561 268 1561Q331 1561 375.5 1519.5Q420 1478 420 1419Q420 1360 375.5 1318.0Q331 1276 268 1276Z"], [3794, "M623 -23Q460 -23 340.0 49.5Q220 122 154.5 251.5Q89 381 89 553Q89 727 154.5 857.5Q220 988 340.0 1060.0Q460 1132 623 1132Q716 1132 796.0 1108.0Q876 1084 939.0 1038.5Q1002 993 1044.5 928.0Q1087 863 1105 781L862 730Q851 773 830.5 808.5Q810 844 780.0 869.0Q750 894 711.0 907.5Q672 921 625 921Q534 921 474.0 872.5Q414 824 384.0 741.5Q354 659 354 554Q354 451 384.0 368.0Q414 285 474.0 236.5Q534 188 625 188Q673 188 712.5 202.0Q752 216 782.5 242.0Q813 268 834.0 305.0Q855 342 865 387L1108 336Q1090 252 1047.5 186.0Q1005 120 941.5 73.5Q878 27 797.5 2.0Q717 -23 623 -23Z"]];

  // Seconds.
  const INTRO = 1, LOOP = 1.4, OUTRO = 0.4;
  const VIEW = { x: -300, y: -210, w: 600, h: 630 };
  const BOX = 190; // half the mark's own layer
  const ctx = canvas.getContext("2d");
  // Nothing to draw on: still say when it may close.
  if (!ctx) return { progress() {}, ready: done };

  const OUTER = new Path2D(OUTER_D), HOLE = new Path2D(HOLE_D);
  const LETTERS = LETTERS_D.map(([x, d]) => [x, new Path2D(d)]);

  function bez(x1, y1, x2, y2) {
    return (x) => {
      if (x <= 0) return 0;
      if (x >= 1) return 1;
      let lo = 0, hi = 1, u = x;
      for (let i = 0; i < 24; i++) {
        u = (lo + hi) / 2;
        if (3 * (1 - u) * (1 - u) * u * x1 + 3 * (1 - u) * u * u * x2 + u * u * u < x) lo = u;
        else hi = u;
      }
      return 3 * (1 - u) * (1 - u) * u * y1 + 3 * (1 - u) * u * u * y2 + u * u * u;
    };
  }
  const E = { expo: bez(.16, 1, .3, 1), over: bez(.34, 1.7, .64, 1), inn: bez(.55, 0, 1, .45),
    easy: bez(.33, 0, .67, 1), inout: bez(.65, 0, .35, 1), out: bez(0, .55, .45, 1) };
  const seg = (t, a, b) => Math.max(0, Math.min(1, (t - a) / (b - a)));

  // The square dips back, snaps a quarter turn and settles.
  function turn(t) {
    if (t < INTRO) return { a: 0, s: 1 };
    const u = (t - INTRO) % LOOP;
    if (u < .2) { const p = E.easy(seg(u, 0, .2)); return { a: -8 * p, s: 1 - .05 * p }; }
    if (u < .75) { const p = E.expo(seg(u, .2, .75)); return { a: -8 + 100.5 * p, s: .95 + .05 * p }; }
    return { a: 92.5 - 2.5 * E.easy(seg(u, .75, 1.05)), s: 1 };
  }

  const layer = document.createElement("canvas"), lx = layer.getContext("2d");
  const acc = document.createElement("canvas"), ax = acc.getContext("2d");
  let px = 1;
  function resize() {
    const w = Math.round(canvas.clientWidth * Math.min(devicePixelRatio || 1, 2));
    if (!w || canvas.width === w) return;
    canvas.width = w;
    canvas.height = Math.round(w * VIEW.h / VIEW.w);
    px = w / VIEW.w;
    layer.width = layer.height = acc.width = acc.height = Math.ceil(BOX * 2 * px);
  }

  const R = 14 * Math.PI / 180;
  const rot = (x, y) => [x * Math.cos(R) - y * Math.sin(R), x * Math.sin(R) + y * Math.cos(R)];
  const G0 = rot(-112, -112), G1 = rot(112, 112); // the gradient stays put, as in the logo

  function shape(t) {
    const { a, s } = turn(t), p = new Path2D();
    p.addPath(OUTER, new DOMMatrix().rotate(14 + a).scale(s));
    p.addPath(HOLE, new DOMMatrix().rotate(14));
    return p;
  }

  function paintMark(t) {
    const k = layer.width / (BOX * 2);
    // Motion blur on the fast part of the turn. It looks the same every 90 degrees.
    const d = still ? 0 : Math.abs(((turn(t).a - turn(t - 1 / 120).a) % 90 + 135) % 90 - 45), n = d > 1.5 ? 10 : 1;
    ax.setTransform(1, 0, 0, 1, 0, 0);
    ax.clearRect(0, 0, acc.width, acc.height);
    ax.globalCompositeOperation = "lighter";
    for (let i = 0; i < n; i++) {
      ax.setTransform(k, 0, 0, k, BOX * k, BOX * k);
      ax.globalAlpha = 1 / n;
      const g = ax.createLinearGradient(G0[0], G0[1], G1[0], G1[1]);
      g.addColorStop(0, "#FFFFFF");
      g.addColorStop(1, "#737373");
      ax.fillStyle = g;
      ax.fill(shape(t - (n > 1 ? i / (n - 1) / 120 : 0)), "evenodd");
    }
    ax.globalAlpha = 1;
    ax.globalCompositeOperation = "source-over";
    lx.setTransform(1, 0, 0, 1, 0, 0);
    lx.clearRect(0, 0, layer.width, layer.height);
    lx.drawImage(acc, 0, 0);
    lx.setTransform(k, 0, 0, k, BOX * k, BOX * k);
    // A thin bright rim, which eases off while the edge moves fast.
    const rim = 1 - Math.min(1, d / 3);
    if (rim > 0) {
      const path = shape(t);
      lx.save();
      lx.globalAlpha = rim;
      lx.clip(path, "evenodd");
      const r = lx.createLinearGradient(-110, -130, 60, 80);
      r.addColorStop(0, "rgba(255,255,255,.9)");
      r.addColorStop(1, "rgba(255,255,255,0)");
      lx.strokeStyle = r;
      lx.lineWidth = 4;
      lx.stroke(path);
      lx.restore();
    }
    // The light sweep.
    const p = t >= INTRO ? seg((t - INTRO) % LOOP, .72, 1.32) : 0;
    if (p > 0 && p < 1) {
      const c = -230 + 460 * E.inout(p);
      lx.globalCompositeOperation = "source-atop";
      lx.save();
      lx.rotate(Math.PI / 4);
      const g = lx.createLinearGradient(c - 60, 0, c + 60, 0);
      g.addColorStop(0, "rgba(255,255,255,0)");
      g.addColorStop(.5, "rgba(255,255,255,.85)");
      g.addColorStop(1, "rgba(255,255,255,0)");
      lx.fillStyle = g;
      lx.fillRect(c - 60, -300, 120, 600);
      lx.restore();
      lx.globalCompositeOperation = "source-over";
    }
  }

  let known = null, filled = 0, leaving = null;

  // t is the animation's clock, clock the time shown, which also runs when t is held.
  function draw(t, clock) {
    const q = leaving === null ? 0 : seg(t, leaving, leaving + OUTRO);
    const ex = E.inn(q), side = 1 - E.inn(seg(q, 0, .75));
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    if (q >= 1) return;
    ctx.setTransform(px, 0, 0, px, -VIEW.x * px, -VIEW.y * px);

    const alpha = E.out(seg(t, 0, .2)) * (1 - ex);
    const scale = (.8 + .2 * E.over(seg(t, 0, .5))) * (1 + .14 * ex);

    const halo = ctx.createRadialGradient(0, 0, 0, 0, 0, 200);
    halo.addColorStop(0, "rgba(255,255,255,.085)");
    halo.addColorStop(.55, "rgba(255,255,255,.035)");
    halo.addColorStop(1, "rgba(255,255,255,0)");
    ctx.globalAlpha = alpha;
    ctx.fillStyle = halo;
    ctx.fillRect(-200, -200, 400, 400);

    paintMark(t);
    ctx.save();
    ctx.scale(scale, scale);
    ctx.shadowColor = "rgba(225,225,225,.28)";
    ctx.shadowBlur = 34 * px * scale;
    ctx.drawImage(layer, -BOX, -BOX, BOX * 2, BOX * 2);
    ctx.restore();

    // The letters rise one by one from behind the baseline.
    ctx.save();
    ctx.beginPath();
    ctx.rect(-320, 150, 640, 196);
    ctx.clip();
    ctx.globalAlpha = side;
    ctx.fillStyle = "#FFFFFF";
    LETTERS.forEach(([x, p], i) => {
      const e = E.expo(seg(t, .4 + i * .05, .8 + i * .05));
      if (e <= 0) return;
      ctx.save();
      ctx.translate(-267.86, 340 + (1 - e) * 200);
      ctx.scale(.10742, -.10742);
      ctx.translate(x, 0);
      ctx.fill(p);
      ctx.restore();
    });
    ctx.restore();

    // The progress line: filled as far as known, else a passing glint.
    const shown = E.out(seg(t, .75, 1)) * side;
    if (shown > 0) {
      const W = 300, S = 110, H = 5, y = 397;
      ctx.save();
      ctx.globalAlpha = shown;
      ctx.beginPath();
      if (ctx.roundRect) ctx.roundRect(-W / 2, y, W, H, H / 2);
      else ctx.rect(-W / 2, y, W, H);
      ctx.fillStyle = "rgba(255,255,255,.12)";
      ctx.fill();
      ctx.clip();
      if (known !== null) {
        ctx.fillStyle = "#e8e8e8";
        ctx.fillRect(-W / 2, y, W * filled / 100, H);
      } else {
        const x = -W / 2 - S + (W + S) * E.inout((clock % LOOP) / LOOP);
        const g = ctx.createLinearGradient(x, 0, x + S, 0);
        g.addColorStop(0, "rgba(189,189,189,0)");
        g.addColorStop(.6, "#e8e8e8");
        g.addColorStop(1, "rgba(189,189,189,0)");
        ctx.fillStyle = g;
        ctx.fillRect(x, y, S, H);
      }
      ctx.restore();
    }
    ctx.globalAlpha = 1;
  }

  // With animations off the finished picture is held and only the line moves.
  let t = still ? INTRO : 0, clock = 0, last = null, over = false;
  function frame(now) {
    if (over) return;
    requestAnimationFrame(frame);
    // Sixty a second is enough: Roblox is starting on the same machine.
    if (last !== null && now - last < 15) return;
    const step = last === null ? 0 : Math.min(.05, (now - last) / 1000);
    last = now;
    clock += step;
    if (!still) t += step;
    if (known !== null) filled += (known - filled) * Math.min(1, step * 10);
    resize();
    draw(t, clock);
    if (leaving !== null && t >= leaving + OUTRO) finish();
  }
  function finish() {
    if (over) return;
    over = true;
    done();
  }
  requestAnimationFrame(frame);

  return {
    progress(percent) {
      if (percent === null) { known = null; filled = 0; }
      else { if (known === null) filled = 0; known = percent; }
    },
    // The game is up: fill the line and leave.
    ready() {
      if (leaving !== null) return;
      if (still) return finish();
      known = 100;
      leaving = Math.max(t, INTRO);
    },
  };
}
