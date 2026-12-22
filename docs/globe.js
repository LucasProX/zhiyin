// Made with Natural Earth, public domain — https://www.naturalearthdata.com/
// ne_110m_land sampled on staggered equal-distance latitude rings. Each row
// stores pairs [first land dot, first sea dot) so the page needs no map API.
(() => {
  'use strict';
  const canvas = document.getElementById('earth');
  if (!canvas) return;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  const land = [
    [0,3],
    [0,9],
    [0,16],
    [2,22],
    [2,9,10,26],
    [3,10,11,13,15,32],
    [2,11,16,39],
    [5,15,20,45],
    [6,10,11,17,24,51],
    [19,20,27,58],
    [19,21,33,63],
    [22,23,42,43,44,49,51,67],
    [49,51,56,69],
    [26,27],
    [29,30],
    [],
    [],
    [],
    [],
    [35,37],
    [35,37],
    [37,39,42,43],
    [37,40],
    [40,43],
    [40,43,134,135],
    [43,46,140,141],
    [43,48,134,135,144,145],
    [45,50,150,151],
    [46,52,153,155],
    [48,55,142,147],
    [49,56,145,150],
    [50,59,92,96,137,141,146,154],
    [51,61,94,99,140,158],
    [53,63,95,102,143,161],
    [53,64,96,104,144,164],
    [55,66,98,107,147,167],
    [55,67,98,109,113,115,148,168],
    [57,71,100,111,115,117,151,170],
    [57,72,100,111,116,118,154,171],
    [58,74,101,114,118,121,159,172],
    [57,74,101,116,119,122,160,169,170,173],
    [56,76,103,118,122,124,164,170,173,175],
    [56,76,104,119,123,124,167,170,173,174],
    [56,78,106,120,170,171],
    [55,79,105,120,179,180],
    [56,80,106,121,160,163,175,178,180,181],
    [54,80,106,121,158,159,173,174,176,181],
    [55,79,106,122,157,158,167,168,175,180],
    [55,76,105,122,156,159,161,164,166,168,173,174,175,178,183,184],
    [55,74,105,124,156,158,161,165,168,169,173,175],
    [55,72,105,124,155,157,160,166,167,169],
    [57,72,106,126,154,156,157,158,162,166],
    [56,71,102,126,152,154,155,156,162,165],
    [57,68,94,127,144,145,155,156,164,165,168,169],
    [56,66,92,126,141,142,143,144,153,154,166,168],
    [52,53,57,59,60,65,91,127,140,142,156,157],
    [51,52,58,59,89,121,125,126,139,141,151,152,154,157],
    [49,52,88,120,121,123,138,140,150,156],
    [46,51,87,118,119,124,136,139,149,155],
    [42,49,87,116,118,125,135,139,146,153,160,161],
    [40,44,46,48,56,58,86,114,116,124,133,139,144,150,151,152],
    [12,13,39,43,47,49,53,55,85,113,114,124,132,139,142,149],
    [38,42,49,51,84,111,112,123,128,151],
    [37,42,83,109,110,117,119,120,125,151,152,153],
    [35,41,49,50,82,107,108,115,118,150],
    [32,33,34,41,48,49,82,113,114,148],
    [31,41,42,44,46,48,82,110,111,146],
    [30,31,32,47,81,93,95,98,100,101,102,144],
    [29,47,79,88,100,139,143,144,145,146],
    [27,48,79,87,93,94,97,98,99,137,140,141,143,146],
    [25,46,77,79,82,85,86,87,89,90,92,102,104,134,136,137,140,142],
    [25,46,74,78,87,88,90,99,102,129,133,134,139,140],
    [23,44,72,76,79,80,82,83,84,86,88,97,98,130,135,136],
    [23,45,71,75,79,80,82,86,91,94,96,128],
    [22,44,45,46,71,75,76,77,78,83,87,91,92,126,128,129],
    [22,45,46,47,69,81,84,89,90,123],
    [21,43,45,47,66,119],
    [19,41,42,43,44,45,65,116],
    [18,34,35,42,61,111],
    [17,33,34,42,57,58,59,60,62,108,112,113],
    [16,31,32,39,56,57,64,101,107,109],
    [15,28,32,36,53,55,59,60,62,98,103,105],
    [6,7,12,25,29,34,50,51,53,54,55,57,59,93,98,99],
    [4,9,10,24,28,31,37,38,51,55,56,57,58,92,94,97],
    [3,22,26,28,34,36,48,51,52,89,90,93],
    [5,22,23,25,27,28,32,34,39,40,47,49,50,88],
    [0,21,24,25,29,32,35,37,44,49,50,82],
    [0,1,4,15,16,21,22,25,27,32,42,48,49,54,55,77],
    [3,15,18,19,20,22,25,30,39,42,47,48,49,68,69,71],
    [0,1,4,5,10,11,12,14,15,16,17,20,23,29,42,43,45,56,57,60],
    [9,11,15,17,20,26,42,50],
    [13,15,18,24,35,36,39,43],
    [7,8,12,13,14,20,36,38],
    [10,19,22,23,32,33],
    [9,15,18,19,25,26],
    [7,13],
    [],
    [],
    [],
    []
  ];

  const { PI, sin, cos, acos, sqrt, round, min, max } = Math;
  const rad = PI / 180, tau = 2 * PI, radius = 171;
  const pitch = 17 * rad, sp = sin(pitch), cp = cos(pitch);
  const accent = '#ca5936', paper = '#f3efe6';
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const point = (lon, lat) => [
    sin(lon * rad) * cos(lat * rad), sin(lat * rad), cos(lon * rad) * cos(lat * rad)
  ];

  const dots = [];
  land.forEach((ranges, row) => {
    const lat = (row + 0.5) * 1.8 - 90;
    const count = round(200 * cos(lat * rad));
    for (let j = 0; j < ranges.length; j += 2) {
      for (let x = ranges[j]; x < ranges[j + 1]; x++) {
        dots.push(point((x + (row % 2 ? 0.25 : 0.75)) * 360 / count - 180, lat));
      }
    }
  });

  const lines = [];
  for (let lon = 0; lon < 360; lon += 30) {
    lines.push(Array.from({ length: 91 }, (_, i) => point(lon, 2 * i - 90)));
  }
  for (let lat = -60; lat <= 60; lat += 30) {
    lines.push(Array.from({ length: 181 }, (_, i) => point(2 * i, lat)));
  }

  // Flights use great-circle interpolation with a sinusoidal lift. The far
  // side of a route is visible only where it clears the horizon.
  const routes = [
    [2, 49, 116, 40], [116, 40, 104, 1], [104, 1, 151, -34],
    [37, -1, 77, 28], [37, -1, 18, -34], [-3, 40, 3, 6],
    [3, 6, -43, -23], [-74, 41, 2, 49], [-122, 38, -74, 41],
    [-99, 19, -77, -12], [-77, -12, -43, -23], [-122, 38, 140, 36],
    [140, 36, 151, -34], [175, -37, -157, 21], [-157, 21, -122, 38]
  ].map(([lon, lat, endLon, endLat], index) => {
    const a = point(lon, lat), b = point(endLon, endLat);
    const angle = acos(a[0] * b[0] + a[1] * b[1] + a[2] * b[2]);
    const height = min(0.22, 0.08 + angle * 0.11);
    const at = t => {
      const k = (1 + height * sin(PI * t)) / sin(angle);
      const s = k * sin(angle * (1 - t)), e = k * sin(angle * t);
      return [s * a[0] + e * b[0], s * a[1] + e * b[1], s * a[2] + e * b[2]];
    };
    return {
      path: Array.from({length: 97}, (_, i) => at(i / 96)),
      at, period: 3.8 + angle, phase: (0.19 + index * 0.618) % 1
    };
  });

  let longitude = 46 * rad, clock = 0, velocity = 0;
  let yawSin, yawCos;
  function project([x, y, z]) {
    const front = z * yawCos + x * yawSin;
    return [radius * (x * yawCos - z * yawSin), radius * (front * sp - y * cp), y * sp + front * cp];
  }
  function visible([x, y, z], high) {
    return z >= 0 || (high && x*x + y*y > radius*radius);
  }
  function trace(path, high = false) {
    let pen = false;
    for (const xyz of path) {
      const p = project(xyz);
      if (!visible(p, high)) { pen = false; continue; }
      if (pen) ctx.lineTo(p[0], p[1]);
      else ctx.moveTo(p[0], p[1]);
      pen = true;
    }
  }
  function disc(x, y, size) {
    ctx.moveTo(x + size, y);
    ctx.arc(x, y, size, 0, tau);
  }
  function draw() {
    yawSin = sin(longitude);
    yawCos = cos(longitude);
    const scale = min(canvas.width, canvas.height) / 430;
    ctx.setTransform(scale, 0, 0, scale, canvas.width/2, canvas.height/2);
    ctx.clearRect(-canvas.width/scale, -canvas.height/scale, 2*canvas.width/scale, 2*canvas.height/scale);
    ctx.rotate(-0.13);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.beginPath();
    for (const line of lines) trace(line);
    ctx.strokeStyle = 'rgba(96,74,46,.22)';
    ctx.lineWidth = 0.75;
    ctx.stroke();
    ctx.beginPath();
    disc(0, 0, radius);
    ctx.lineWidth = 1;
    ctx.strokeStyle = 'rgba(68,53,33,.53)';
    ctx.stroke();

    ctx.beginPath();
    for (const xyz of dots) {
      const [x, y, z] = project(xyz);
      if (z > 0.025) disc(x, y, 0.25 + 1.32 * sqrt(z));
    }
    ctx.fillStyle = '#37332c';
    ctx.fill();

    // Fade out flights with both cities behind the globe. Otherwise only
    // disconnected parts of their arcs would be seen above the horizon.
    for (const route of routes) {
      const path = route.path;
      route.alpha = min(1, max(0, project(path[0])[2], project(path[path.length-1])[2]) * 6);
      if (!route.alpha) continue;
      ctx.globalAlpha = route.alpha;
      ctx.beginPath();
      trace(path, true);
      ctx.strokeStyle = paper;
      ctx.lineWidth = 3.4;
      ctx.stroke();
      ctx.strokeStyle = accent;
      ctx.lineWidth = 1.6;
      ctx.stroke();
    }

    ctx.fillStyle = accent;
    ctx.strokeStyle = paper;
    ctx.lineWidth = 1.7;
    for (const {path, at, period, phase, alpha} of routes) {
      if (!alpha) continue;
      ctx.globalAlpha = alpha;
      ctx.beginPath();
      for (const p of [path[0], path[path.length-1]]) {
        const [x, y, z] = project(p);
        if (z > 0.02) disc(x, y, 3.3 + min(1, z * 3));
      }
      const t = (clock / period + phase) % 1;
      const p = project(at(t));
      if (visible(p, true)) disc(p[0], p[1], 3);
      ctx.fill();
      ctx.stroke();
    }
    ctx.globalAlpha = 1;
  }

  let onscreen = false, frame = 0, last = 0;
  let pointer = null, startX = 0, startTime = 0;
  function tick(time) {
    frame = 0;
    if (last && time - last < 1000 / 32) { frame = requestAnimationFrame(tick); return; }
    const dt = last ? min((time - last)/1000, 0.075) : 0;
    last = time;
    if (pointer === null) {
      longitude += (0.051 + velocity) * dt;
      velocity *= Math.exp(-3.2 * dt);
    }
    clock += dt;
    draw();
    frame = requestAnimationFrame(tick);
  }
  function sync() {
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    last = 0;
    if (!onscreen || document.hidden) return;
    draw();
    if (!reduce.matches) frame = requestAnimationFrame(tick);
  }
  function resize() {
    const dpr = min(window.devicePixelRatio || 1, 2.5);
    const w = round(canvas.clientWidth * dpr), h = round(canvas.clientHeight * dpr);
    if (w && h && (w !== canvas.width || h !== canvas.height)) {
      canvas.width = w;
      canvas.height = h;
      sync();
    }
  }
  canvas.style.touchAction = 'pan-y pinch-zoom';
  canvas.style.cursor = 'grab';
  canvas.addEventListener('pointerdown', e => {
    if (!e.isPrimary || e.button !== 0 || pointer !== null) return;
    pointer = e.pointerId;
    startX = e.clientX;
    startTime = e.timeStamp;
    velocity = 0;
    canvas.setPointerCapture(pointer);
    canvas.style.cursor = 'grabbing';
  });
  canvas.addEventListener('pointermove', e => {
    if (e.pointerId !== pointer) return;
    const change = (startX - e.clientX) * 3.4 / max(1, canvas.clientWidth);
    longitude += change;
    velocity = max(-2, min(2, change * 1000 / max(12, e.timeStamp - startTime)));
    startTime = e.timeStamp;
    startX = e.clientX;
    if (reduce.matches) draw();
  });
  function release(e) {
    if (e.pointerId !== pointer) return;
    if (reduce.matches || e.timeStamp - startTime > 90 || e.type === 'pointercancel') velocity = 0;
    pointer = null;
    canvas.style.cursor = 'grab';
  }
  for (const event of ['pointerup', 'pointercancel', 'lostpointercapture']) {
    canvas.addEventListener(event, release);
  }
  new ResizeObserver(resize).observe(canvas);
  new IntersectionObserver(([entry]) => {
    onscreen = entry.isIntersecting;
    sync();
  }).observe(canvas);
  document.addEventListener('visibilitychange', sync);
  reduce.addEventListener('change', sync);
  window.addEventListener('resize', resize);
  resize();
})();
