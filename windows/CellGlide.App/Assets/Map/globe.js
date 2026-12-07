// The destination map's globe in WebGL2: ported from CellProxy 2ef3edc (移植自 CellProxy 2ef3edc),
// Sources/SharedMap/Globe/Globe.metal and GlobeRenderer.swift, which port COBE 2.0.1 (MIT, Shu Ding;
// see cobe-LICENSE.txt next to this file). The dotted earth and its arcs follow COBE's shaders line
// for line; markers and the flowing dots are plain discs placed here. Every number is the Mac's.
//
// Only the phone's exit is drawn on Windows (blue, solid arcs); the Mac's Wi-Fi branch (green,
// dashed) is kept so the port stays line for line, but no place has path "wifi" here.
//
// It runs at 30 frames a second (60 while dragged); with reduced motion, or while paused, it draws
// only when something changed (new data, highlight, theme, drag, size), as the Mac's Reduce Motion.
//
// The host (MapPage) talks to it only through chrome.webview messages:
//   host -> page  {"type":"data","exits":[…],"places":[…]}   (cg-ffi's GlobeData, snake_case)
//                 {"type":"highlight","id":string|null}   (row hovered: emphasis only)
//                 {"type":"focus","id":string}            (row clicked: the globe turns to it)
//                 {"type":"theme","dark":bool}            (a later change; the first comes in the address,
//                                                          globe.html?dark=0|1, read by theme.js)
//                 {"type":"motion","reduced":bool}
//                 {"type":"pause","paused":bool}
//   page -> host  {"type":"ready"}
// Nothing is loaded from anywhere but this folder; nothing is stored.
'use strict';

(function () {
  // ---- Constants (GlobeRenderer.swift) ----

  const ARC_HEIGHT = 0.28, ELEVATION = 0.02;
  // How large the globe is drawn: COBE's 1 leaves a wide margin for the glow.
  const SCALE = 1.1;
  const BLUE = [0.25, 0.55, 1], GREEN = [0.3, 0.85, 0.5];
  const DARK_BACKGROUND = [0.035, 0.035, 0.045];
  const LIGHT_BACKGROUND = [0.961, 0.961, 0.969];
  // While a row is highlighted: its arc this much wider, everything else this faint.
  const HIGHLIGHT_WIDTH = 1.6, DIMMED = 0.35;
  const FPS = 30, DRAG_FPS = 60;
  // A rAF tick this close to the frame interval counts as due (display refresh jitter).
  const FRAME_SLACK_MS = 4;

  // ---- Shaders (Globe.metal, in GLSL ES 3.00) ----

  // COBE's rotation, mat3(d, f*e, -f*c, 0, c, e, f, -d*e, d*c), column-major.
  const ROTATION = `
mat3 rotation(float theta, float phi) {
    float c = cos(theta), d = cos(phi), e = sin(theta), f = sin(phi);
    return mat3(vec3(d, f * e, -f * c), vec3(0.0, c, e), vec3(f, -d * e, d * c));
}`;

  // One triangle covering the drawable.
  const GLOBE_VERTEX = `#version 300 es
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2)) * 2.0 - 1.0;
    gl_Position = vec4(p, 0.0, 1.0);
}`;

  const GLOBE_FRAGMENT = `#version 300 es
precision highp float;
uniform vec2 size;        // drawable, pixels
uniform vec2 angles;      // phi, theta
uniform float samples;    // dots on the sphere
uniform vec3 baseColor;
uniform vec3 glowColor;
uniform vec4 shading;     // map brightness, diffuse, dark, opacity
uniform float baseBrightness;
uniform float scale;      // COBE's scale: 1 draws the globe at 0.8 of the half-size
uniform float light;      // 1 on a light background: the glow outside is a plain soft edge
uniform sampler2D map;
out vec4 color;
${ROTATION}

// The nearest of count Fibonacci-lattice points to p, and its distance (named so as not to hide
// GLSL's own distance()).
vec3 nearestDot(vec3 p, float count, out float gap) {
    float k = count, u = 1.0 / k;
    vec3 c = p.xzy;
    float q = max(2.0, floor(log2(2.236068 * k * 3.141593 * (1.0 - c.z * c.z)) * 0.72021));
    vec2 g = floor(pow(1.618034, q) / 2.236068 * vec2(1.0, 1.618034) + 0.5);
    vec2 d = fract((g + 1.0) * 0.618034) * 6.283185 - 3.883222;
    vec2 e = -2.0 * g;
    vec2 f = vec2(atan(c.y, c.x), c.z - 1.0);
    vec2 r = floor(vec2(e.y * f.x - d.y * (f.y * k + 1.0), -e.x * f.x + d.x * (f.y * k + 1.0)) / (d.x * e.y - e.x * d.y));
    float best = 3.141593;
    vec3 nearest = vec3(0.0);
    for (float h = 0.0; h < 4.0; h += 1.0) {
        vec2 D = vec2(mod(h, 2.0), floor(h * 0.5));
        float j = dot(g, r + D);
        if (j > k) continue;
        // fract(j * golden ratio) without losing precision on large j, bit by bit as COBE does.
        float a = j, b = 0.0;
        if (a >= 16384.0) { a -= 16384.0; b += 0.868872; }
        if (a >= 8192.0) { a -= 8192.0; b += 0.934436; }
        if (a >= 4096.0) { a -= 4096.0; b += 0.467218; }
        if (a >= 2048.0) { a -= 2048.0; b += 0.733609; }
        if (a >= 1024.0) { a -= 1024.0; b += 0.866804; }
        if (a >= 512.0) { a -= 512.0; b += 0.433402; }
        if (a >= 256.0) { a -= 256.0; b += 0.216701; }
        if (a >= 128.0) { a -= 128.0; b += 0.108351; }
        if (a >= 64.0) { a -= 64.0; b += 0.554175; }
        if (a >= 32.0) { a -= 32.0; b += 0.777088; }
        if (a >= 16.0) { a -= 16.0; b += 0.888544; }
        if (a >= 8.0) { a -= 8.0; b += 0.944272; }
        if (a >= 4.0) { a -= 4.0; b += 0.472136; }
        if (a >= 2.0) { a -= 2.0; b += 0.236068; }
        if (a >= 1.0) { a -= 1.0; b += 0.618034; }
        float l = fract(b) * 6.283185, i = 1.0 - 2.0 * j * u, m = sqrt(1.0 - i * i);
        vec3 point = vec3(cos(l) * m, sin(l) * m, i);
        float E = length(c - point);
        if (E < best) { best = E; nearest = point; }
    }
    gap = best;
    return nearest.xzy;
}

void main() {
    // gl_FragCoord's origin is the bottom left, as COBE's.
    vec2 coord = gl_FragCoord.xy;
    vec2 c = 1.0 / size;
    vec2 b = (coord * c * 2.0 - 1.0) / scale;
    b.x *= size.x * c.y;
    float a = dot(b, b), f = 0.0;
    vec4 l = vec4(0.0);
    if (a <= 0.64) {
        float g;
        vec3 h = normalize(vec3(b, sqrt(0.64 - a)));
        mat3 o = rotation(angles.y, angles.x);
        float i = h.z;
        vec3 d = nearestDot(h * o, samples, g);
        float j = asin(d.y), e = acos(clamp(-d.x / cos(j), -1.0, 1.0));
        e = d.z < 0.0 ? -e : e;
        float p = max(texture(map, vec2(e * 0.5 / 3.141593, -(j / 3.141593 + 0.5))).x, baseBrightness);
        float q = p * smoothstep(8e-3, 0.0, g) * pow(i, shading.y) * shading.x;
        vec4 m = vec4(baseColor * (mix((1.0 - q) * pow(i, 0.4), q, shading.z) + 0.1) + pow(1.0 - i, 4.0) * glowColor, 1.0);
        l = m * (1.0 + shading.w) * 0.5;
        f = (1.0 - a) * (1.0 - a) * smoothstep(0.0, 1.0, 0.2 / (a - 0.64));
    } else {
        float r = sqrt(0.2 / (a - 0.64));
        f = smoothstep(0.5, 1.0, r / (r + 1.0));
        // COBE's glow is premultiplied, which darkens a light background into a grey ring.
        if (light > 0.5) { color = vec4(glowColor, f * 0.5); return; }
    }
    color = l + vec4(f * glowColor, f);
}`;

  // 33 steps along the curve, each with a vertex on either side: a triangle strip of 66.
  const ARC_VERTEX = `#version 300 es
precision highp float;
in float corner;          // 0…65: the vertex in the strip
in vec3 from;             // per arc
in vec3 to;
in vec3 style;            // dashed (1 for Wi-Fi's arcs), width (times arc width), alpha
uniform vec2 size;
uniform vec2 angles;
uniform float elevation;  // marker elevation
uniform float height;     // arc height + elevation
uniform float width;
uniform float scale;
out float depth;
out float reach;
out float along;          // 0…1 from the exit
out float dashed;
out float alpha;
${ROTATION}

vec3 bezier(vec3 c, vec3 d, vec3 e, float a) { float b = 1.0 - a; return b * b * c + 2.0 * b * a * d + a * a * e; }
vec3 tangent(vec3 c, vec3 b, vec3 d, float a) { float e = 1.0 - a; return 2.0 * e * (b - c) + 2.0 * a * (d - b); }

void main() {
    int id = int(corner + 0.5);
    vec2 k = vec2(float(id / 2) / 32.0, (id & 1) == 1 ? 1.0 : -1.0);
    mat3 b = rotation(angles.y, angles.x);
    float c = 0.8 + elevation;
    vec3 d = from * c, e = to * c, f = from + to;
    float n = length(f);
    vec3 o = (n > 1e-3 ? f / n : vec3(0.0, 1.0, 0.0)) * (0.8 + height);
    vec3 q = b * bezier(d, o, e, k.x), H = b * tangent(d, o, e, k.x);
    float r = length(H.xy);
    vec2 side = r > 1e-3 ? vec2(-H.y, H.x) / r : vec2(1.0, 0.0);
    float aspect = size.x / size.y;
    vec2 P = q.xy * vec2(1.0 / aspect, 1.0) * scale + side * width * style.y * k.y * scale;
    gl_Position = vec4(P, 0.0, 1.0);
    depth = q.z;
    reach = length(q.xy);
    along = k.x;
    dashed = style.x;
    alpha = style.z;
}`;

  const ARC_FRAGMENT = `#version 300 es
precision highp float;
uniform vec3 arcColor;
in float depth;
in float reach;
in float along;
in float dashed;
in float alpha;
out vec4 color;
void main() {
    if (depth < 0.0 && reach < 0.8) discard;   // behind the globe
    if (dashed > 0.5 && fract(along * 24.0) > 0.55) discard;
    color = vec4(arcColor, alpha);
}`;

  const DISC_VERTEX = `#version 300 es
precision highp float;
in vec2 corner;           // -1…1: one of the quad's six
in vec2 center;           // per disc, clip space
in float radius;          // clip space, vertical
in vec4 discColor;        // premultiplied
uniform vec2 size;
out vec2 local;           // -1…1 across the disc
out vec4 tint;
out float pixels;         // radius in pixels, for a one-pixel soft edge
void main() {
    vec2 offset = corner * radius * vec2(size.y / size.x, 1.0);
    gl_Position = vec4(center + offset, 0.0, 1.0);
    local = corner;
    tint = discColor;
    pixels = radius * size.y * 0.5;
}`;

  const DISC_FRAGMENT = `#version 300 es
precision highp float;
in vec2 local;
in vec4 tint;
in float pixels;
out vec4 color;
void main() {
    vec2 p = local;
    float edge = 1.0 - smoothstep(1.0 - 1.5 / max(pixels, 1.0), 1.0, length(p));
    if (edge <= 0.0) discard;
    color = tint * edge;
}`;

  // ---- State (GlobeRenderer's) ----

  let exits = [], places = [];
  let exitsKey = '[]', placesKey = '[]';
  let highlighted = null;
  // From the address (theme.js), so the first frame is drawn in the right colours; then theme messages.
  let dark = !document.documentElement.classList.contains('light'), reduced = false, paused = false;
  let phi = 0, theta = 0.25;
  // The globe sways around base from started, so the exit and its arcs stay in front.
  let base = 0, started = nowSeconds();
  let drag = null;
  // What the globe last turned to on its own: 'place', 'wifiExit', 'phoneExit', or 'user' once
  // the user drags it or picks a place.
  let facing = null;

  const canvas = document.getElementById('globe');
  let gl = null, gpu = null;

  function nowSeconds() { return performance.now() / 1000; }

  // ---- WebGL setup ----

  function compile(type, source) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader));
    return shader;
  }

  // A linked program and the locations of its uniforms (null for one the compiler left out,
  // which gl.uniform* ignores).
  function program(vertex, fragment, names) {
    const p = gl.createProgram();
    gl.attachShader(p, compile(gl.VERTEX_SHADER, vertex));
    gl.attachShader(p, compile(gl.FRAGMENT_SHADER, fragment));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
    const uniforms = {};
    for (const name of names) uniforms[name] = gl.getUniformLocation(p, name);
    return { program: p, uniforms, attribute: (name) => gl.getAttribLocation(p, name) };
  }

  // A VAO with one per-vertex attribute (the strip's or quad's corners, divisor 0, so instanced
  // drawing always has one) and the per-instance attributes, all from one dynamic buffer.
  function instanced(shader, cornerName, cornerData, cornerSize, layout) {
    const vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    const corners = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, corners);
    gl.bufferData(gl.ARRAY_BUFFER, cornerData, gl.STATIC_DRAW);
    const at = shader.attribute(cornerName);
    gl.enableVertexAttribArray(at);
    gl.vertexAttribPointer(at, cornerSize, gl.FLOAT, false, 0, 0);
    const instances = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, instances);
    const stride = layout.reduce((sum, [, n]) => sum + n, 0);
    let offset = 0;
    for (const [name, n] of layout) {
      const loc = shader.attribute(name);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, n, gl.FLOAT, false, stride * 4, offset * 4);
      gl.vertexAttribDivisor(loc, 1);
      offset += n;
    }
    gl.bindVertexArray(null);
    return { vao, instances, stride };
  }

  function setup() {
    gl = canvas.getContext('webgl2', { alpha: false, antialias: true, depth: false, stencil: false, premultipliedAlpha: true, preserveDrawingBuffer: false });
    if (!gl) return false;
    const globe = program(GLOBE_VERTEX, GLOBE_FRAGMENT,
      ['size', 'angles', 'samples', 'baseColor', 'glowColor', 'shading', 'baseBrightness', 'scale', 'light', 'map']);
    const arc = program(ARC_VERTEX, ARC_FRAGMENT, ['size', 'angles', 'arcColor', 'elevation', 'height', 'width', 'scale']);
    const disc = program(DISC_VERTEX, DISC_FRAGMENT, ['size']);
    const strip = new Float32Array(66);
    for (let i = 0; i < 66; i++) strip[i] = i;
    const quad = new Float32Array([-1, -1, 1, -1, -1, 1, -1, 1, 1, -1, 1, 1]);
    gpu = {
      globe,
      globeVao: gl.createVertexArray(),
      arc,
      arcs: instanced(arc, 'corner', strip, 1, [['from', 3], ['to', 3], ['style', 3]]),
      disc,
      discs: instanced(disc, 'corner', quad, 2, [['center', 2], ['radius', 1], ['discColor', 4]]),
      map: gl.createTexture(),
    };
    // COBE's land map (256 × 128, 1-bit): nearest, repeating; black until the PNG has loaded.
    gl.bindTexture(gl.TEXTURE_2D, gpu.map);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([0, 0, 0, 255]));
    const image = new Image();
    image.onload = () => {
      if (!gl || gl.isContextLost()) return;
      gl.bindTexture(gl.TEXTURE_2D, gpu.map);
      gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
      redraw();
    };
    image.src = 'globe-map.png';
    return true;
  }

  canvas.addEventListener('webglcontextlost', (e) => { e.preventDefault(); gpu = null; });
  canvas.addEventListener('webglcontextrestored', () => { if (setup()) redraw(); });

  // ---- Data, highlight, appearance (GlobeRenderer's update, highlight, setAppearance) ----

  // The phone's exit; each place's arc leaves from the exit of its path.
  function update(newExits, newPlaces) {
    const ek = JSON.stringify(newExits), pk = JSON.stringify(newPlaces);
    if (ek === exitsKey && pk === placesKey) return;
    exitsKey = ek; placesKey = pk;
    exits = newExits.map((e) => ({ lat: +e.lat, lon: +e.lon, kind: String(e.kind || 'phone') }));
    places = newPlaces.map((p) => ({
      id: String(p.id), lat: +p.lat, lon: +p.lon, weight: +p.weight || 0,
      uploadRate: +p.upload_rate || 0, downloadRate: +p.download_rate || 0,
      active: !!p.active, path: String(p.path || 'phone'), hash: fnv1a(String(p.id)),
    }));
    // Face the phone's exit once it is known, else Wi-Fi's; until then, the busiest place.
    if (facing !== 'user') {
      const phone = exits.find((e) => e.kind === 'phone');
      if (phone) {
        if (facing !== 'phoneExit') { facing = 'phoneExit'; turn(phone.lat, phone.lon); }
      } else if (exits.length > 0 && (facing === null || facing === 'place')) {
        facing = 'wifiExit'; turn(exits[0].lat, exits[0].lon);
      } else if (exits.length === 0 && facing === null && places.length > 0) {
        facing = 'place'; turn(places[0].lat, places[0].lon);
      }
    }
    redraw();
  }

  // Brings one place's arc forward and dims the rest while its row is hovered (null for none).
  // The globe does not turn: that is a click's (focusPlace), as on the Mac.
  function highlight(id) {
    if (id === highlighted) return;
    highlighted = id;
    redraw();
  }

  // A row was clicked: the globe turns to that place (GlobeRenderer.focus with its lat and lon).
  function focusPlace(id) {
    const place = places.find((p) => p.id === id);
    if (place) focus(place.lat, place.lon);
  }

  function setAppearance(isDark) {
    if (isDark === dark) return;
    dark = isDark;
    applyBackground();
    redraw();
  }

  function applyBackground() {
    const [r, g, b] = dark ? DARK_BACKGROUND : LIGHT_BACKGROUND;
    document.documentElement.className = dark ? 'dark' : 'light';
    document.body.style.background = `rgb(${r * 255}, ${g * 255}, ${b * 255})`;
  }

  function focus(lat, lon) {
    facing = 'user';
    turn(lat, lon);
  }

  function turn(lat, lon) {
    base = -lon * Math.PI / 180 - Math.PI / 2; phi = base;
    theta = lat * Math.PI / 180 * 0.6;
    started = nowSeconds();
    redraw();
  }

  // ---- Dragging (GlobeRenderer's pan) ----

  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    drag = { phi, theta, x: e.clientX, y: e.clientY, pointer: e.pointerId };
    facing = 'user';
    canvas.classList.add('dragging');
    schedule();
  });
  canvas.addEventListener('pointermove', (e) => {
    if (!drag || e.pointerId !== drag.pointer) return;
    // Screen y grows downward; the globe follows the pointer.
    phi = drag.phi + (e.clientX - drag.x) / 180;
    theta = Math.max(-1, Math.min(1, drag.theta + (e.clientY - drag.y) / 260));
    redraw();
  });
  function endDrag(e) {
    if (!drag || e.pointerId !== drag.pointer) return;
    drag = null; base = phi; started = nowSeconds();
    canvas.classList.remove('dragging');
    redraw();
  }
  canvas.addEventListener('pointerup', endDrag);
  canvas.addEventListener('pointercancel', endDrag);
  canvas.addEventListener('lostpointercapture', endDrag);

  // ---- Frames: 30 a second, 60 while dragged; on change only with reduced motion or paused ----

  let loop = 0, last = -Infinity, once = 0;

  function animating() { return !reduced && !paused; }

  // Starts the frame loop when it should run; otherwise draws once.
  function schedule() {
    if (animating()) {
      if (!loop) loop = requestAnimationFrame(tick);
    } else {
      if (loop) { cancelAnimationFrame(loop); loop = 0; }
      redraw();
    }
  }

  function tick(t) {
    loop = 0;
    if (!animating()) return;
    const interval = 1000 / (drag ? DRAG_FPS : FPS);
    if (t - last >= interval - FRAME_SLACK_MS) { last = t; draw(); }
    loop = requestAnimationFrame(tick);
  }

  // Something changed: the running loop picks it up; otherwise one frame is drawn for it.
  function redraw() {
    if (animating()) { if (!loop) loop = requestAnimationFrame(tick); return; }
    if (!once) once = requestAnimationFrame(() => { once = 0; draw(); });
  }

  // True when the canvas's size changed, which also cleared it.
  function resize() {
    const ratio = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(canvas.clientWidth * ratio));
    const height = Math.max(1, Math.round(canvas.clientHeight * ratio));
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width; canvas.height = height;
      return true;
    }
    return false;
  }
  // A cleared (opaque) canvas shows black until drawn, so a new size is drawn here, before the frame is shown,
  // not a frame later: otherwise dragging the window's edge flashes a black square.
  new ResizeObserver(() => { if (resize()) draw(); else redraw(); }).observe(canvas);

  // ---- Drawing (GlobeRenderer's draw) ----

  function draw() {
    if (!gl || !gpu || gl.isContextLost()) return;
    resize();
    const now = nowSeconds();
    if (drag === null && !reduced) phi = base + 0.32 * Math.sin((now - started) / 4.2);
    const size = [canvas.width, canvas.height];
    gl.viewport(0, 0, size[0], size[1]);
    const bg = dark ? DARK_BACKGROUND : LIGHT_BACKGROUND;
    gl.clearColor(bg[0], bg[1], bg[2], 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);

    // Light dots on a dark sphere, or (COBE's light mode) grey dots on a pale one.
    const g = dark
      ? { baseColor: [0.22, 0.22, 0.26], glowColor: [0.14, 0.16, 0.22], shading: [5, 1.2, 1, 1], light: 0 }
      : { baseColor: [1, 1, 1], glowColor: [0.8, 0.8, 0.83], shading: [0.6, 1.2, 0, 1], light: 1 };
    // COBE blends with SRC_ALPHA, ONE_MINUS_SRC_ALPHA; the discs are premultiplied.
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    let u = gpu.globe.uniforms;
    gl.useProgram(gpu.globe.program);
    gl.uniform2f(u.size, size[0], size[1]);
    gl.uniform2f(u.angles, phi, theta);
    gl.uniform1f(u.samples, 16000);
    gl.uniform3fv(u.baseColor, g.baseColor);
    gl.uniform3fv(u.glowColor, g.glowColor);
    gl.uniform4fv(u.shading, g.shading);
    gl.uniform1f(u.baseBrightness, 0.02);
    gl.uniform1f(u.scale, SCALE);
    gl.uniform1f(u.light, g.light);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, gpu.map);
    gl.uniform1i(u.map, 0);
    gl.bindVertexArray(gpu.globeVao);
    gl.drawArrays(gl.TRIANGLES, 0, 3);

    // Only places exchanging data right now get an arc; idle ones keep just a dim marker.
    // The phone's arcs are blue and solid, Wi-Fi's green and dashed: one draw for each colour.
    for (const wifi of [false, true]) {
      const arcs = [];
      for (const place of places) {
        if (!place.active || (place.path === 'wifi') !== wifi) continue;
        const exit = exitOf(place);
        if (!exit) continue;
        const spot = shown(place);
        const from = point(exit.lat, exit.lon), to = point(spot.lat, spot.lon);
        const hot = highlighted === place.id;
        arcs.push(from[0], from[1], from[2], to[0], to[1], to[2],
          wifi ? 1 : 0, hot ? HIGHLIGHT_WIDTH : 1, highlighted === null || hot ? 1 : DIMMED);
      }
      if (arcs.length === 0) continue;
      u = gpu.arc.uniforms;
      gl.useProgram(gpu.arc.program);
      gl.uniform2f(u.size, size[0], size[1]);
      gl.uniform2f(u.angles, phi, theta);
      gl.uniform3fv(u.arcColor, wifi ? GREEN : BLUE);
      gl.uniform1f(u.elevation, ELEVATION);
      gl.uniform1f(u.height, ARC_HEIGHT + ELEVATION);
      gl.uniform1f(u.width, 0.005 * 0.6);
      gl.uniform1f(u.scale, SCALE);
      gl.bindVertexArray(gpu.arcs.vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, gpu.arcs.instances);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(arcs), gl.DYNAMIC_DRAW);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 66, arcs.length / gpu.arcs.stride);
    }

    const discs = markers(size).concat(flow(size, now, window.devicePixelRatio || 1));
    if (discs.length > 0) {
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      u = gpu.disc.uniforms;
      gl.useProgram(gpu.disc.program);
      gl.uniform2f(u.size, size[0], size[1]);
      gl.bindVertexArray(gpu.discs.vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, gpu.discs.instances);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(discs), gl.DYNAMIC_DRAW);
      gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, discs.length / gpu.discs.stride);
    }
    gl.bindVertexArray(null);
  }

  // Where a place's traffic leaves: the exit of its way out, if that exit is known.
  function exitOf(place) { return exits.find((e) => e.kind === place.path); }

  // Where a place is drawn. Locations are only as fine as a state or province, so a place in its
  // exit's own region would sit right under the exit with an arc of no length; it's drawn a short
  // way off instead, each such place in its own direction, so its arc and data show.
  function shown(place) {
    const exit = exitOf(place) || exits[0];
    if (!exit || !(Math.abs(place.lat - exit.lat) < 1.5) || !(Math.abs(place.lon - exit.lon) < 1.5)) {
      return { lat: place.lat, lon: place.lon };
    }
    // A direction that stays put from frame to frame: FNV-1a of the place's id (place.hash).
    const angle = (place.hash % 360) * Math.PI / 180, distance = 7.0;
    const lat = Math.max(-85, Math.min(85, exit.lat + distance * Math.sin(angle)));
    const lon = exit.lon + distance * Math.cos(angle) / Math.max(Math.cos(lat * Math.PI / 180), 0.2);
    return { lat, lon };
  }

  // FNV-1a (32-bit) of a string's UTF-8 bytes, as the Mac hashes place.id.utf8.
  function fnv1a(text) {
    let hash = 2166136261;
    for (const byte of new TextEncoder().encode(text)) hash = Math.imul(hash ^ byte, 16777619) >>> 0;
    return hash;
  }

  // 1, or faint while another place is highlighted.
  function emphasis(place) { return highlighted === null || highlighted === place.id ? 1 : DIMMED; }

  // ---- Geometry, as COBE computes it ----

  function point(lat, lon) {
    const r = lat * Math.PI / 180, a = lon * Math.PI / 180 - Math.PI, o = Math.cos(r);
    return [-o * Math.cos(a), Math.sin(r), o * Math.sin(a)];
  }

  // The point on the arc from `from` to `to` at t, lifted like COBE's arcs.
  function arcPoint(from, to, t) {
    const sum = [from[0] + to[0], from[1] + to[1], from[2] + to[2]];
    const length = Math.hypot(sum[0], sum[1], sum[2]);
    const lift = 0.8 + ARC_HEIGHT + ELEVATION;
    const middle = length > 1e-3 ? sum.map((v) => v / length * lift) : [0, lift, 0];
    const b = 1 - t, ground = 0.8 + ELEVATION;
    return [0, 1, 2].map((i) => b * b * from[i] * ground + 2 * b * t * middle[i] + t * t * to[i] * ground);
  }

  // Rotated into view: clip-space position, and whether the globe hides it.
  function project(p, size) {
    const c = Math.cos(theta), d = Math.cos(phi), e = Math.sin(theta), f = Math.sin(phi);
    const x = d * p[0] + f * p[2];
    const y = f * e * p[0] + c * p[1] - d * e * p[2];
    const z = -f * c * p[0] + e * p[1] + d * c * p[2];
    return { center: [x * size[1] / size[0] * SCALE, y * SCALE], hidden: z < 0 && Math.sqrt(x * x + y * y) < 0.8 };
  }

  // Disc instances, flat: center x, y, radius, premultiplied r, g, b, a.
  function markers(size) {
    const discs = [];
    function add(lat, lon, markerSize, color) {
      const ground = 0.8 + ELEVATION;
      const { center, hidden } = project(point(lat, lon).map((v) => v * ground), size);
      if (!hidden) discs.push(center[0], center[1], markerSize * 0.5 * SCALE, color[0], color[1], color[2], color[3]);
    }
    for (const place of places) {
      // Idle: a darker blue on the dark sphere, a fainter one on the light.
      const color = place.active ? [...BLUE, 1] : dark ? [...BLUE.map((v) => v * 0.4), 1] : [...BLUE, 1].map((v) => v * 0.4);
      const spot = shown(place);
      const k = emphasis(place);
      add(spot.lat, spot.lon, 0.025 + 0.06 * place.weight, color.map((v) => v * k));
    }
    const sorted = exits.slice().sort((a, b) => (a.kind === 'wifi' && b.kind !== 'wifi' ? -1 : b.kind === 'wifi' && a.kind !== 'wifi' ? 1 : 0));
    for (const exit of sorted) add(exit.lat, exit.lon, 0.07, [...GREEN, 1]);
    return discs;
  }

  // How busy a direction is, 0…1, on an absolute scale: a few hundred bytes a second
  // (keep-alives) barely moves, a megabyte a second or more runs at full speed.
  function intensity(rate) {
    if (!(rate > 0)) return 0;
    return Math.max(0, Math.min(1, (Math.log10(rate) - 2.5) / 3.5));
  }

  // The data moving now, both ways along each active arc; on a desktop both directions take their
  // arc's colour (the Mac's branch). Each direction's speed, count and brightness follow its own
  // current rate, and a direction with nothing moving draws nothing.
  function flow(size, now, scale) {
    if (reduced) return [];
    // Pale on the dark sphere; on the light one the system blue and green, as in the design.
    const down = dark ? [150 / 255, 200 / 255, 1] : [0, 122 / 255, 1];
    const up = dark ? [120 / 255, 230 / 255, 160 / 255] : [40 / 255, 205 / 255, 65 / 255];
    // Points to clip space, vertically.
    const perPoint = 2 * scale / size[1];
    const discs = [];
    function stream(from, to, rate, phase, rgb, radius, weight) {
      if (!(rate > 0)) return;
      const busy = intensity(rate);
      const period = 3600 - 2200 * busy;     // ms for one trip
      const packets = 1 + Math.round(2 * busy), brightness = 0.45 + 0.55 * busy;
      for (let packet = 0; packet < packets; packet++) {
        const head = (now * 1000 / period + packet / packets + phase) % 1;
        for (let tail = 0; tail < 7; tail++) {
          const t = head - tail * 0.018;
          if (t < 0) break;
          const { center, hidden } = project(arcPoint(from, to, t), size);
          if (hidden) continue;
          const alpha = (0.95 - tail * 0.13) * brightness * weight;
          discs.push(center[0], center[1], (radius - tail * radius * 0.11) * perPoint,
            rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha);
        }
      }
    }
    for (const place of places) {
      if (!place.active) continue;
      const exit = exitOf(place);
      if (!exit) continue;
      const spot = shown(place);
      const exitPoint = point(exit.lat, exit.lon), target = point(spot.lat, spot.lon);
      const k = emphasis(place);
      const colour = place.path === 'wifi' ? up : down;
      stream(target, exitPoint, place.downloadRate, place.weight * 0.37, colour, 2.6, k);
      stream(exitPoint, target, place.uploadRate, place.weight * 0.61 + 0.5, colour, 2.2, k);
    }
    return discs;
  }

  // ---- The host ----

  function receive(message) {
    if (!message || typeof message !== 'object') return;
    switch (message.type) {
      case 'data':
        update(Array.isArray(message.exits) ? message.exits : [], Array.isArray(message.places) ? message.places : []);
        break;
      case 'highlight':
        highlight(typeof message.id === 'string' ? message.id : null);
        break;
      case 'focus':
        if (typeof message.id === 'string') focusPlace(message.id);
        break;
      case 'theme':
        setAppearance(!!message.dark);
        break;
      case 'motion':
        reduced = !!message.reduced;
        schedule();
        break;
      case 'pause':
        paused = !!message.paused;
        schedule();
        break;
    }
  }

  applyBackground();
  resize();
  try {
    setup();
  } catch (error) {
    // No globe (the background stays), but the page still answers the host.
    gl = null; gpu = null;
    console.error('globe: WebGL2 setup failed', error);
  }
  schedule();
  const host = window.chrome && window.chrome.webview;
  if (host) {
    host.addEventListener('message', (e) => receive(e.data));
    host.postMessage({ type: 'ready' });
  }
})();
