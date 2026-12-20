/* Flare new tab: wallpapers.
 *
 * Every animated wallpaper is one WebGL2 fragment shader on a full-screen triangle, drawn inside the live page
 * (GPU composited, requestAnimationFrame, real time). Nothing here reads the network. Pure maths (palettes, the
 * kind list, the options clean-up) is at the top so node can test it.
 *
 * Pause rules (Engine.pausedBecause): the page is hidden, Windows animation effects are off (reduced motion), the
 * host says battery saver, the edit panel asks for calm, or the person chose Still. A paused engine keeps its last
 * frame on the canvas (a poster).
 */
(function (root) {
  'use strict';

  var KINDS = [
    { id: 'plain', name: 'Plain', group: 'Quiet', anim: false },
    { id: 'soft', name: 'Soft glow', group: 'Quiet', anim: false },
    { id: 'theme', name: 'Theme', group: 'Quiet', anim: false },
    { id: 'picture', name: 'Picture', group: 'Yours', anim: false, needsMedia: true },
    { id: 'video', name: 'Video', group: 'Yours', anim: true, needsMedia: true },
    { id: 'aurora', name: 'Aurora', group: 'Drawn', anim: true, shader: true },
    { id: 'stars', name: 'Stars', group: 'Drawn', anim: true, shader: true },
    { id: 'waves', name: 'Waves', group: 'Drawn', anim: true, shader: true },
    { id: 'dots', name: 'Dots', group: 'Drawn', anim: true, shader: true },
    { id: 'mesh', name: 'Mesh gradient', group: 'Premium', anim: true, shader: true },
    { id: 'blobs', name: 'Liquid blobs', group: 'Premium', anim: true, shader: true },
    { id: 'grain', name: 'Grain gradient', group: 'Premium', anim: true, shader: true },
    { id: 'rain', name: 'Rain on glass', group: 'Premium', anim: true, shader: true },
    { id: 'night', name: 'Night sky', group: 'Premium', anim: true, shader: true },
    { id: 'topo', name: 'Topographic', group: 'Premium', anim: true, shader: true }
  ];
  var KIND_IDS = KINDS.map(function (k) { return k.id; });

  var PALETTES = {
    theme: null, // filled from the host's tokens
    dusk: [[0.07, 0.04, 0.16], [0.45, 0.25, 0.85], [0.98, 0.45, 0.55], [0.99, 0.75, 0.45]],
    ocean: [[0.02, 0.07, 0.14], [0.05, 0.40, 0.65], [0.15, 0.78, 0.82], [0.70, 0.95, 0.90]],
    ember: [[0.10, 0.03, 0.03], [0.65, 0.12, 0.10], [0.98, 0.45, 0.12], [1.00, 0.80, 0.40]],
    forest: [[0.02, 0.07, 0.05], [0.07, 0.38, 0.28], [0.35, 0.78, 0.45], [0.85, 0.95, 0.60]],
    mono: [[0.03, 0.03, 0.04], [0.20, 0.21, 0.24], [0.55, 0.57, 0.62], [0.92, 0.93, 0.96]]
  };
  var PALETTE_IDS = Object.keys(PALETTES);

  function clamp(v, lo, hi) { return v < lo ? lo : v > hi ? hi : v; }
  function num(v, lo, hi, d) { v = Number(v); return isFinite(v) ? clamp(v, lo, hi) : d; }

  var MEDIA_RE = /^media\/[a-z0-9][a-z0-9-]{0,47}\.(mp4|webm|jpg|jpeg|png|webp)$/;

  /* Saved data is untrusted when read back: only known fields, clamped, strings checked. */
  function cleanWall(raw) {
    var w = raw && typeof raw === 'object' ? raw : {};
    var kind = KIND_IDS.indexOf(w.kind) >= 0 ? w.kind : 'aurora';
    var out = {
      kind: kind,
      palette: PALETTE_IDS.indexOf(w.palette) >= 0 ? w.palette : 'theme',
      speed: num(w.speed, 0.1, 3, 1),
      dim: num(w.dim, 0, 0.85, 0.18),
      blur: num(w.blur, 0, 24, 0),
      still: w.still === true,
      media: typeof w.media === 'string' && MEDIA_RE.test(w.media) ? w.media : '',
      poster: ''
    };
    if (typeof w.poster === 'string' && /^data:image\/jpeg;base64,[A-Za-z0-9+/=]{16,}$/.test(w.poster) && w.poster.length < 150000) {
      out.poster = w.poster;
    }
    return out;
  }

  function kindOf(id) { return KINDS.filter(function (k) { return k.id === id; })[0] || KINDS[0]; }

  /* "#rrggbb" or "rgb(...)" or "#rrggbbaa" to [r,g,b] in 0..1 (alpha ignored); null when not a colour. */
  function parseColor(s) {
    if (typeof s !== 'string') return null;
    var m = /^#([0-9a-f]{6})([0-9a-f]{2})?$/i.exec(s.trim());
    if (m) { var n = parseInt(m[1], 16); return [(n >> 16 & 255) / 255, (n >> 8 & 255) / 255, (n & 255) / 255]; }
    m = /^#([0-9a-f])([0-9a-f])([0-9a-f])$/i.exec(s.trim());
    if (m) return [parseInt(m[1] + m[1], 16) / 255, parseInt(m[2] + m[2], 16) / 255, parseInt(m[3] + m[3], 16) / 255];
    m = /^rgba?\(\s*(\d+)[,\s]+(\d+)[,\s]+(\d+)/i.exec(s.trim());
    if (m) return [clamp(+m[1], 0, 255) / 255, clamp(+m[2], 0, 255) / 255, clamp(+m[3], 0, 255) / 255];
    return null;
  }

  function mix3(a, b, t) { return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]; }
  function luma(c) { return 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]; }

  function rgb2hsl(c) {
    var r = c[0], g = c[1], b = c[2], mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2, h = 0, s = 0, d = mx - mn;
    if (d > 1e-9) {
      s = l > 0.5 ? d / (2 - mx - mn) : d / (mx + mn);
      h = mx === r ? (g - b) / d + (g < b ? 6 : 0) : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
      h *= 60;
    }
    return [h, s, l];
  }
  function hsl2rgb(h, s, l) {
    h = ((h % 360) + 360) % 360 / 360;
    if (s <= 0) return [l, l, l];
    var q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q;
    function f(t) { t = (t + 1) % 1; return t < 1 / 6 ? p + (q - p) * 6 * t : t < 0.5 ? q : t < 2 / 3 ? p + (q - p) * (2 / 3 - t) * 6 : p; }
    return [f(h + 1 / 3), f(h), f(h - 1 / 3)];
  }
  function hex(c) {
    return '#' + c.map(function (v) { var n = Math.round(clamp(v, 0, 1) * 255); return (n < 16 ? '0' : '') + n.toString(16); }).join('');
  }

  /* The frosted look's colours, made from the accent (2026-12-17: one fixed violet did not suit most accents).
   * `a` is the accent glow, `b` its companion: the hue turned about 25 degrees (warm hues toward rose, cool ones toward
   * the next cool hue), so orange glows with rose, blue with indigo, green with teal, and a grey accent with a cool
   * slate. `edge` is the light on a card's top edge. All are [r,g,b] in 0..1 and kept in a lightness band where a glow
   * over the dark ground stays dim enough for the ink to read on it. */
  function frostTones(accent, dark) {
    var c = parseColor(accent) || [0.99, 0.56, 0.2];
    var hsl = rgb2hsl(c), h = hsl[0], sat = hsl[1];
    var neutral = sat < 0.14;
    var ha = neutral ? 222 : h, sa = neutral ? 0.1 : clamp(sat, 0.5, 0.9), la = dark ? clamp(hsl[2], 0.46, 0.56) : clamp(hsl[2], 0.42, 0.58);
    var hb = neutral ? 222 : (h < 70 || h >= 330) ? h - 24 : h + 26;
    var sb = neutral ? 0.22 : clamp(sat * 0.9, 0.45, 0.8), lb = dark ? 0.5 : 0.52;
    /* a bright hue (green, yellow, teal) is lowered until its light output is no more than the cap, so the glow never
     * takes the contrast from the ink on a dark page */
    function capped(h2, s2, l2) { var c2 = hsl2rgb(h2, s2, l2); for (var i = 0; i < 20 && dark && relLum(c2) > 0.2; i++) { l2 -= 0.02; c2 = hsl2rgb(h2, s2, l2); } return c2; }
    var a = capped(ha, sa, la), b = capped(hb, sb, lb);
    var edge = mix3(c, [1, 1, 1], 0.6);
    return { a: a, b: b, edge: edge, hexA: hex(a), hexB: hex(b), hexEdge: hex(edge) };
  }

  /* WCAG relative luminance, contrast ratio of two [r,g,b] colours (for the tests and for checking a glow). */
  function relLum(c) {
    function f(v) { return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  }
  function contrast(x, y) { var a = relLum(x), b = relLum(y); return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05); }

  /* Four colours for a shader: deepest, mid, bright, highlight. "theme" is made from the host's ground and accent,
   * the middle and the highlight from the accent's companion hue (frostTones), so the sky shades between two hues
   * that suit each other. */
  function paletteColors(id, tokens) {
    if (id !== 'theme' && PALETTES[id]) return PALETTES[id];
    var g = parseColor(tokens && tokens.groundSolid) || parseColor(tokens && tokens.ground) || [0.09, 0.09, 0.09];
    var a = parseColor(tokens && tokens.accent) || [0.99, 0.56, 0.2];
    var dark = luma(g) < 0.5;
    var ft = frostTones(tokens && tokens.accent, dark);
    var deep = dark ? mix3(g, [0, 0, 0], 0.55) : mix3(g, [1, 1, 1], 0.0);
    var mid = mix3(deep, ft.b, dark ? 0.3 : 0.25);
    return [deep, mid, a, mix3(ft.b, [1, 1, 1], dark ? 0.45 : 0.3)];
  }

  /* ---------------------------------------------------------------- shaders ---------------------------------- */

  var VERT = '#version 300 es\nin vec2 p;void main(){gl_Position=vec4(p,0.,1.);}';

  var HEAD = '#version 300 es\nprecision highp float;\n' +
    'uniform vec2 R;uniform float T;uniform vec3 P0,P1,P2,P3;uniform float DARK;uniform vec2 M;\n' +
    'out vec4 O;\n' +
    'float h11(float n){return fract(sin(n*127.1)*43758.5453);}\n' +
    'float h21(vec2 p){p=fract(p*vec2(123.34,456.21));p+=dot(p,p+45.32);return fract(p.x*p.y);}\n' +
    'vec2 h22(vec2 p){float n=h21(p);return vec2(n,h21(p+n+17.3));}\n' +
    'float vn(vec2 p){vec2 i=floor(p),f=fract(p);f=f*f*(3.-2.*f);' +
    'return mix(mix(h21(i),h21(i+vec2(1,0)),f.x),mix(h21(i+vec2(0,1)),h21(i+vec2(1,1)),f.x),f.y);}\n' +
    'float fbm(vec2 p){float s=0.,a=.5;mat2 r=mat2(.8,.6,-.6,.8);for(int i=0;i<5;i++){s+=a*vn(p);p=r*p*2.03+7.1;a*=.5;}return s;}\n' +
    'mat2 rot(float a){float c=cos(a),s=sin(a);return mat2(c,-s,s,c);}\n' +
    'vec3 ramp(float t){t=clamp(t,0.,1.)*3.;return t<1.?mix(P0,P1,t):t<2.?mix(P1,P2,t-1.):mix(P2,P3,t-2.);}\n' +
    'float grain(vec2 fc){return fract(sin(dot(fc+T*7.,vec2(12.9898,78.233)))*43758.5453)-.5;}\n' +
    'vec2 aspect(vec2 fc){return (fc-.5*R)/min(R.x,R.y);}\n';

  var SHADERS = {};

  /* Aurora: drifting curtains of light over a deep sky, with a faint horizon glow. */
  SHADERS.aurora = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 uv=fc/R;vec2 q=aspect(fc);\n' +
    'vec3 col=mix(P0*.5,P0*1.1+P1*.12,pow(uv.y,1.3));\n' +
    'float t=T*.06;\n' +
    'for(int i=0;i<4;i++){float fi=float(i);\n' +
    ' float yy=uv.y-(.40+fi*.055);\n' +
    ' float w=fbm(vec2(q.x*1.1+fi*3.1,t+fi*1.7))*1.1+sin(q.x*1.9+t*3.+fi*2.)*.12;\n' +
    ' float sh=(yy-(w-.5)*.30);\n' +
    ' float band=exp(-pow(sh*(7.+fi*1.2),2.))*smoothstep(-.35,.05,sh*-1.+.06);\n' +
    ' float curtain=exp(-pow(max(sh,0.)*3.2,2.))*step(0.,sh)*.5+band;\n' +
    ' float ray=.45+.55*pow(fbm(vec2(q.x*14.+fi*4.,t*2.+yy*1.5)),1.4)*1.6;\n' +
    ' vec3 c=mix(P1*1.3,P2,clamp(fi/3.,0.,1.));c=mix(c,P3,pow(band,2.)*.5);\n' +
    ' col+=c*curtain*ray*(.8-fi*.1);}\n' +
    'col+=P1*.16*exp(-pow(uv.y*2.4,2.));\n' +
    'vec2 sid=floor(fc/1.5);float st=step(.9975,h21(sid))*smoothstep(.5,.95,uv.y)*(.5+.5*sin(T*2.+h21(sid)*40.));col+=st*.6;\n' +
    'col=col/(1.+col*.35);col+=grain(fc)*.01;O=vec4(col,1.);}';

  /* Stars: parallax star layers streaming outward from the middle, over a soft nebula. */
  SHADERS.stars = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 q=aspect(fc);\n' +
    'vec3 col=mix(P0*.6,P0*.25,length(q));\n' +
    'float neb=fbm(q*1.5+T*.01)*fbm(q*2.6-T*.015+4.);col+=mix(P1,P2,neb)*neb*.34;\n' +
    'for(int l=0;l<4;l++){float fl=float(l);float z=fract(T*.018*(1.+fl*.6)+fl*.27);\n' +
    ' float sc=mix(18.,3.,z)*(1.+fl*.35);vec2 g=q*sc+fl*13.7;vec2 id=floor(g);vec2 f=fract(g)-.5;\n' +
    ' vec2 o=(h22(id)-.5)*.7;float d=length(f-o);float size=(.035+.05*h21(id+3.))*mix(.5,1.6,z);\n' +
    ' float tw=.65+.35*sin(T*(1.+h21(id)*3.)+h21(id)*30.);\n' +
    ' float s=smoothstep(size,0.,d)*tw*step(.55,h21(id+9.))*smoothstep(0.,.18,z)*(1.-smoothstep(.85,1.,z));\n' +
    ' vec3 sc3=mix(vec3(1.),mix(P2,P3,h21(id)),.55);col+=sc3*s*(1.2-fl*.15);\n' +
    ' col+=sc3*exp(-d*9.)*size*.9*tw*step(.8,h21(id+9.))*(1.-smoothstep(.85,1.,z));}\n' +
    'col+=grain(fc)*.01;O=vec4(col,1.);}';

  /* Waves: thin lines that roll like water, each one a little behind the one above. */
  SHADERS.waves = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 uv=fc/R;vec2 q=aspect(fc);float px=1./min(R.x,R.y);\n' +
    'vec3 col=mix(P0*.7,P0*1.5+P1*.25,uv.y);\n' +
    'for(int i=0;i<22;i++){float fi=float(i);float f=fi/21.;\n' +
    ' float y=.12+f*.76;float amp=.045+.05*f;\n' +
    ' float w=y+amp*sin(q.x*(2.2+f*1.3)+T*.28*(.6+f)+fi*.55)+amp*.55*sin(q.x*5.1-T*.19+fi*1.3)+(vn(vec2(q.x*1.2+fi,T*.05))-.5)*.05;\n' +
    ' float d=abs(uv.y-w);float line=smoothstep(2.2*px,0.,d);float glow=exp(-d*70.)*.22;\n' +
    ' vec3 c=mix(P1*1.4,P3,f);float below=smoothstep(0.,-.03,uv.y-w);\n' +
    ' col=mix(col,col*.93,below*.12);col+=c*(line*.55+glow)*(.35+.65*f);}\n' +
    'col+=grain(fc)*.008;O=vec4(col,1.);}';

  /* Dots: a halftone grid whose dots swell under slow light, with the pointer pushing a soft ring. */
  SHADERS.dots = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 q=aspect(fc);\n' +
    'float cell=26.*(min(R.x,R.y)/800.);cell=max(cell,14.);vec2 g=fc/cell;vec2 id=floor(g);vec2 f=fract(g)-.5;\n' +
    'vec2 c=(id+.5)*cell;vec2 cq=aspect(c);\n' +
    'float fld=fbm(cq*1.6+vec2(T*.05,-T*.03))+.35*sin(length(cq-vec2(sin(T*.11),cos(T*.09))*.5)*5.-T*.5);\n' +
    'vec2 mp=(M-.5*R)/min(R.x,R.y);float md=length(cq-mp);float push=exp(-md*md*14.)*.5*step(0.,M.x);\n' +
    'float r=clamp(.06+.42*fld*fld*1.6+push,0.,.5);\n' +
    'float px=1./cell;float d=length(f);float dot_=smoothstep(r+px,r-px,d);\n' +
    'vec3 bg=mix(P0*.7,P0*1.25+P1*.2,smoothstep(1.2,0.,length(q)));\n' +
    'vec3 dc=mix(P1*1.6,P3,clamp(fld*1.3,0.,1.));vec3 col=mix(bg,dc,dot_*(.35+fld*.8));\n' +
    'col+=P2*.06*exp(-length(q-vec2(.25*sin(T*.07),.18*cos(T*.05)))*2.5);col+=grain(fc)*.01;O=vec4(col,1.);}';

  /* Mesh gradient: five soft colour pools that wander, warped so the edges swirl. */
  SHADERS.mesh = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 q=aspect(fc);float t=T*.12;\n' +
    'q+=.18*vec2(fbm(q*1.4+t),fbm(q*1.4-t+5.))-.09;\n' +
    'vec3 acc=vec3(0.);float ws=0.;\n' +
    'for(int i=0;i<5;i++){float fi=float(i);vec2 c=vec2(sin(t*(.7+fi*.23)+fi*2.3)*.62,cos(t*(.6+fi*.19)+fi*1.7)*.42);\n' +
    ' float d=length(q-c);float w=1./(.04+d*d*3.2);vec3 col=ramp(.12+.2*fi);ws+=w;acc+=col*w;}\n' +
    'vec3 col=acc/ws;col=mix(col,col*col*1.7,.28);col=mix(col,P0,.18);\n' +
    'col+=grain(fc)*.018;O=vec4(col,1.);}';

  /* Liquid blobs: metaballs with a glossy rim light. */
  SHADERS.blobs = 'float field(vec2 q,float t){float s=0.;for(int i=0;i<6;i++){float fi=float(i);\n' +
    ' vec2 c=vec2(sin(t*(.31+fi*.07)+fi*1.9)*.62,cos(t*(.27+fi*.05)+fi*2.7)*.36);float r=.17+.06*sin(fi*3.1+t*.4);\n' +
    ' float d=length(q-c);s+=r*r/(d*d+.012);}return s;}\n' +
    'void main(){vec2 fc=gl_FragCoord.xy;vec2 q=aspect(fc);float t=T*.3;\n' +
    'float f=field(q,t);vec2 e=vec2(.006,0.);\n' +
    'vec2 n=vec2(field(q+e,t)-field(q-e,t),field(q+e.yx,t)-field(q-e.yx,t));\n' +
    'float inside=smoothstep(1.55,1.7,f);vec3 bg=mix(P0*.85,P0*1.5+P1*.22,smoothstep(1.3,-.3,q.y+.3));\n' +
    'float depth=clamp((f-1.6)*.9,0.,1.);vec3 nn=normalize(vec3(-n*.9,.9+depth*.5));vec3 L=normalize(vec3(-.45,.6,.65));\n' +
    'float dif=clamp(dot(nn,L),0.,1.);vec3 H=normalize(L+vec3(0,0,1));float spec=pow(clamp(dot(nn,H),0.,1.),48.);\n' +
    'float rim=pow(1.-clamp(nn.z,0.,1.),1.6);vec3 base=mix(P1*1.4,P2,clamp(f*.28,0.,1.));\n' +
    'vec3 body=base*(.35+.8*dif)+P3*spec*.8+P3*rim*.5;\n' +
    'vec3 glow=P2*.4*exp(-max(1.62-f,0.)*3.2)*(1.-inside);\n' +
    'vec3 col=mix(bg+glow,body,inside);col+=grain(fc)*.012;O=vec4(col,1.);}';

/* Grain gradient: a big slow flow of colour with coarse film grain, the way posters are printed. */
  SHADERS.grain = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 q=aspect(fc);float t=T*.06;\n' +
    'vec2 w=q;for(int i=0;i<3;i++){float fi=float(i)+1.;w+=.35/fi*vec2(sin(w.y*2.2*fi+t*2.+fi),cos(w.x*2.2*fi-t*1.6+fi*2.));}\n' +
    'float v=fbm(w*.9+t)*1.25+.5*w.y-.15;\n' +
    'vec3 col=ramp(v);float vig=smoothstep(1.5,.2,length(q));col*=.55+.6*vig;\n' +
    'float g=(h21(floor(fc/1.0)+floor(T*14.))-.5);col+=g*.085*(1.-abs(v-.5)*.8);col+=grain(fc)*.02;O=vec4(col,1.);}';

  /* Rain on glass: a blurred city of lights seen through drops that gather and slide. */
  SHADERS.rain = 'vec3 city(vec2 uv,float blur){vec3 col=mix(P0*.5,P1*.45+P0*.4,uv.y);\n' +
    'for(int l=0;l<3;l++){float fl=float(l);float sc=4.+fl*4.5;vec2 g=uv*vec2(sc*1.78,sc)+vec2(fl*7.1,fl*3.3);vec2 id=floor(g);vec2 f=fract(g)-.5;\n' +
    ' vec2 o=(h22(id+fl)-.5)*.3;float r=.1+.1*h21(id+2.)+blur*.1;float d=length(f-o);\n' +
    ' float lit=step(.4,h21(id+5.+fl))*(.55+.45*sin(T*.4+h21(id)*30.));\n' +
    ' vec3 lc=mix(P2,P3,h21(id+11.));col+=lc*smoothstep(r,r*(.25+blur*.4),d)*lit*(.7-fl*.12)*(1.-blur*.35);}\n' +
    'return col;}\n' +
    'void drops(vec2 uv,out vec2 off,out float mask){float asp=R.x/R.y;off=vec2(0.);mask=0.;\n' +
    ' for(int l=0;l<2;l++){float fl=float(l);float cols=9.+fl*8.;float xx=uv.x*asp*cols;float cid=floor(xx);\n' +
    '  float rn=h21(vec2(cid,fl+3.));float sp=.035+.05*rn;float ph=fract(T*sp+rn*7.);float y=1.12-ph*1.3;\n' +
    '  float xc=(h21(vec2(cid,5.+fl))-.5)*.45+sin(uv.y*16.+rn*30.)*.04*(1.-ph);float xw=(cid+.5+xc)/(asp*cols);\n' +
    '  float rh=(.016+.012*rn)*(1.-fl*.25);vec2 dv=vec2((uv.x-xw)*asp,uv.y-y);\n' +
    '  float head=smoothstep(rh,rh*.4,length(dv*vec2(1.,.8)));\n' +
    '  float tr=smoothstep(rh*.45,0.,abs(dv.x))*step(0.,dv.y)*smoothstep(.28,0.,dv.y)*.55*step(.3,rn);\n' +
    '  float m=clamp(head+tr,0.,1.);off+=vec2(dv.x,dv.y)/rh*head*.022;mask=max(mask,m);}\n' +
    ' for(int l=0;l<2;l++){float fl=float(l);vec2 p=uv*vec2(asp,1.)*(13.+fl*9.);vec2 id=floor(p);vec2 f=fract(p)-.5;float rn=h21(id+fl*5.);\n' +
    '  vec2 c=(h22(id+fl*9.)-.5)*.4;float r=.1+.12*h21(id+fl*3.);float d=length((f-c)*vec2(1.,.9));\n' +
    '  float m=smoothstep(r,r*.6,d)*step(.58,rn);off+=(f-c)/max(r,.01)*m*.03;mask=max(mask,m*.85);}}\n' +
    'void main(){vec2 fc=gl_FragCoord.xy;vec2 uv=fc/R;vec2 off;float mask;drops(uv,off,mask);\n' +
    'vec3 sharp=city(uv-off,0.);vec3 soft=city(uv,1.);vec3 col=mix(soft,sharp*1.1,mask);\n' +
    'col+=P3*mask*.05;col*=1.-.2*smoothstep(.5,1.3,length(uv-.5)*1.5);col+=grain(fc)*.012;O=vec4(col,1.);}';

  /* Night sky: stars, a moon, a shooting star now and then, and layered hills. */
  SHADERS.night = 'float hills(float x,float s,float seed){return .22+.1*s+.1*fbm(vec2(x*s*1.7+seed,seed))+.03*sin(x*3.+seed);}\n' +
    'void main(){vec2 fc=gl_FragCoord.xy;vec2 uv=fc/R;vec2 q=aspect(fc);float asp=R.x/R.y;\n' +
    'vec3 col=mix(P1*.75+P0*.5,P0*.5,pow(uv.y,.55));col+=P2*.28*exp(-pow(uv.y*3.0,2.));\n' +
    'vec2 g=fc/(min(R.x,R.y)/90.);vec2 id=floor(g);vec2 f=fract(g)-.5;float sr=h21(id);\n' +
    'float star=step(.965,sr)*smoothstep(.22,.0,length(f-(h22(id)-.5)*.5))*(.55+.45*sin(T*(.8+sr*3.)+sr*50.));col+=star*vec3(1.)*smoothstep(.15,.7,uv.y)*1.2;\n' +
    'vec2 mq=q-vec2(.42*asp*.5+.3,.28);float md=length(mq);col+=P3*smoothstep(.062,.055,md)*.9+P3*exp(-md*5.)*.12+P2*exp(-md*2.4)*.05;\n' +
    'float cr=fbm(mq*22.)*smoothstep(.06,.0,md);col-=cr*.18*smoothstep(.062,.055,md);\n' +
    'for(int s=0;s<2;s++){float fs=float(s);float per=7.+fs*4.3;float ph=fract((T+fs*3.1)/per);float act=smoothstep(0.,.03,ph)*step(ph,.1);\n' +
    ' float k=floor((T+fs*3.1)/per);vec2 a=vec2(h11(k+fs)*.8+.1,.62+h11(k*1.7+fs)*.3);vec2 dir=normalize(vec2(-1.,-.45-.3*h11(k*2.3)));\n' +
    ' vec2 pos=a+dir*(ph/.1)*.28;vec2 d=uv-pos;float al=dot(d,dir);float pe=length(d-dir*al);\n' +
    ' float tail=smoothstep(.0,.0025*(1.+al*-8.),.0025-pe*1.)*step(al,0.)*smoothstep(-.18,0.,al);col+=vec3(1.)*tail*act*1.2;}\n' +
    'for(int i=0;i<3;i++){float fi=float(i);float hy=.16+fi*.045+(fbm(vec2(uv.x*asp*(1.1+fi*.7)+fi*7.,fi*3.))-.3)*(.26-fi*.05);\n' +
    ' float m=smoothstep(.003,-.003,uv.y-hy);vec3 hc=mix(P1*.5+P0*.2,P0*.12,fi/2.)*(1.-fi*.12);hc+=P2*.22*smoothstep(.025,.0,abs(uv.y-hy))*(1.-fi*.35);hc+=P1*.18*smoothstep(0.,.3,hy-uv.y)*(1.-fi*.5);col=mix(col,hc,m);}\n' +
    'col+=grain(fc)*.01;O=vec4(col,1.);}';

  /* Topographic: contour lines of a slowly changing landscape, with every fifth line stronger. */
  SHADERS.topo = 'void main(){vec2 fc=gl_FragCoord.xy;vec2 q=aspect(fc);float t=T*.03;\n' +
    'float h=fbm(q*1.5+vec2(t,t*.6))*.75+fbm(q*3.+vec2(-t*1.2,t))*.25;\n' +
    'float lv=h*22.;float fw=fwidth(lv);float fl=abs(fract(lv)-.5);float line=1.-smoothstep(0.,fw*1.4+.0001,fl);\n' +
    'float idx=floor(lv);float major=step(abs(fract(idx/5.)),.01);\n' +
    'vec3 bg=mix(P0*.8,P0*1.6+P1*.25,smoothstep(1.2,-.3,q.y));bg+=P1*.2*smoothstep(.3,.8,h);\n' +
    'vec3 lc=mix(P2,P3,smoothstep(.3,.8,h));float a=line*(.28+.5*major);\n' +
    'vec3 col=mix(bg,lc,a);col+=P1*.06*smoothstep(.55,.7,h);col+=grain(fc)*.01;O=vec4(col,1.);}';

  /* --------------------------------------------------------------- engine ---------------------------------- */

  function Engine(canvas, opts) {
    opts = opts || {};
    this.canvas = canvas;
    this.gl = null;
    this.progs = {};
    this.kind = null;
    this.running = false;
    this.raf = 0;
    this.t0 = 0;
    this.tAccum = 0;
    this.last = 0;
    this.speed = 1;
    this.scale = opts.scale || 1;
    this.maxScale = this.scale;
    this.colors = PALETTES.dusk;
    this.dark = 1;
    this.mouse = [-1, -1];
    this.reasons = {};
    this.stats = { frames: 0, deltas: [], slow: 0, lastDraw: 0, backend: 'none' };
    this.lost = false;
    this.onLost = opts.onLost || function () {};
    this.fps = opts.fps || 60;
    this._tick = this._tick.bind(this);
    this._init();
  }

  Engine.prototype._init = function () {
    var self = this;
    var gl = null;
    try {
      gl = this.canvas.getContext('webgl2', { alpha: false, antialias: false, depth: false, stencil: false, powerPreference: 'default', preserveDrawingBuffer: false });
    } catch (e) { gl = null; }
    this.gl = gl;
    if (!gl) { this.stats.backend = 'none'; return; }
    this.stats.backend = 'webgl2';
    this.canvas.addEventListener('webglcontextlost', function (e) { e.preventDefault(); self.lost = true; self.progs = {}; self._stop(); self.onLost(); }, false);
    this.canvas.addEventListener('webglcontextrestored', function () { self.lost = false; self.progs = {}; self.buf = null; self._init2();
      /* The programs went with the context: without this one built again, nothing is drawn ever after. */
      if (self.kind && SHADERS[self.kind]) { try { self._program(self.kind); } catch (err) { self.kind = null; } }
      self._sync(); }, false);
    this._init2();
  };

  Engine.prototype._init2 = function () {
    var gl = this.gl;
    this.buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  };

  Engine.prototype._program = function (id) {
    var gl = this.gl;
    if (this.progs[id]) return this.progs[id];
    var src = SHADERS[id];
    if (!src) return null;
    function sh(type, text) {
      var s = gl.createShader(type);
      gl.shaderSource(s, text);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) { var log = gl.getShaderInfoLog(s); gl.deleteShader(s); throw new Error('shader ' + id + ': ' + log); }
      return s;
    }
    var p = gl.createProgram();
    var v = sh(gl.VERTEX_SHADER, VERT);
    var f = sh(gl.FRAGMENT_SHADER, HEAD + src);
    gl.attachShader(p, v); gl.attachShader(p, f);
    gl.bindAttribLocation(p, 0, 'p');
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error('link ' + id + ': ' + gl.getProgramInfoLog(p));
    var u = {};
    ['R', 'T', 'P0', 'P1', 'P2', 'P3', 'DARK', 'M'].forEach(function (n) { u[n] = gl.getUniformLocation(p, n); });
    var rec = { p: p, u: u };
    this.progs[id] = rec;
    return rec;
  };

  Engine.prototype.setKind = function (id) {
    if (this.kind === id) return true;
    this.kind = id;
    if (!this.gl || !SHADERS[id]) { this._stop(); return false; }
    try { this._program(id); } catch (e) { if (root.console) console.warn(String(e.message || e).slice(0, 400)); this.kind = null; this._stop(); return false; }
    this.tAccum = this.tAccum || 0;
    this._sync();
    return true;
  };

  Engine.prototype.setColors = function (c, dark) { this.colors = c; this.dark = dark ? 1 : 0; this._drawOnce(); };
  Engine.prototype.setSpeed = function (s) { this.speed = clamp(s, 0.1, 3); };
  Engine.prototype.setReason = function (name, on) { var was = this.pausedBecause(); if (on) this.reasons[name] = true; else delete this.reasons[name]; if (was !== this.pausedBecause()) this._sync(); };
  Engine.prototype.pausedBecause = function () { var k = Object.keys(this.reasons); return k.length ? k.join(',') : ''; };

  Engine.prototype.resize = function () {
    var dpr = Math.min(root.devicePixelRatio || 1, 2);
    var w = Math.max(2, Math.round(this.canvas.clientWidth * dpr * this.scale));
    var h = Math.max(2, Math.round(this.canvas.clientHeight * dpr * this.scale));
    if (this.canvas.width !== w || this.canvas.height !== h) { this.canvas.width = w; this.canvas.height = h; return true; }
    return false;
  };

  Engine.prototype._sync = function () {
    var want = this.kind && SHADERS[this.kind] && this.gl && !this.lost && !this.pausedBecause();
    if (want) this._start(); else { this._stop(); if (this.kind && this.gl && !this.lost && SHADERS[this.kind]) this._drawOnce(); }
  };

  Engine.prototype._start = function () {
    if (this.running) return;
    this.running = true;
    this.last = 0;
    this.raf = requestAnimationFrame(this._tick);
  };
  Engine.prototype._stop = function () { this.running = false; if (this.raf) cancelAnimationFrame(this.raf); this.raf = 0; };

  Engine.prototype._draw = function (t) {
    var gl = this.gl;
    if (!gl || this.lost) return;
    var rec = this.progs[this.kind];
    if (!rec) return;
    this.resize();
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.useProgram(rec.p);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    var c = this.colors;
    gl.uniform2f(rec.u.R, this.canvas.width, this.canvas.height);
    gl.uniform1f(rec.u.T, t);
    gl.uniform3fv(rec.u.P0, c[0]); gl.uniform3fv(rec.u.P1, c[1]); gl.uniform3fv(rec.u.P2, c[2]); gl.uniform3fv(rec.u.P3, c[3]);
    gl.uniform1f(rec.u.DARK, this.dark);
    gl.uniform2f(rec.u.M, this.mouse[0] < 0 ? -1 : this.mouse[0] * this.canvas.width, this.mouse[1] < 0 ? -1 : (1 - this.mouse[1]) * this.canvas.height);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  };

  Engine.prototype._drawOnce = function () { if (this.kind && SHADERS[this.kind] && this.gl && !this.lost) this._draw(this.tAccum + 8); };

  Engine.prototype._tick = function (now) {
    if (!this.running) return;
    this.raf = requestAnimationFrame(this._tick);
    var s = this.stats;
    // A cap of about 60 frames a second: on a 144 Hz screen every second frame is drawn (72), on 60 Hz all of them.
    if (this.last && now - this.last < 1000 / this.fps - 4) return;
    if (this.last) {
      var dt = now - this.last;
      s.deltas.push(dt); if (s.deltas.length > 240) s.deltas.shift();
      this.tAccum += Math.min(dt, 100) / 1000 * this.speed;
      // Too slow for a while: draw at a smaller size (down to half), the page never stalls.
      if (dt > 28) s.slow++; else if (s.slow > 0) s.slow--;
      if (s.slow > 40 && this.scale > 0.5) { this.scale = Math.max(0.5, this.scale - 0.25); s.slow = 0; this.resize(); }
    }
    this.last = now;
    s.frames++;
    var t0 = performance.now();
    this._draw(this.tAccum + 8);
    s.lastDraw = performance.now() - t0;
  };

  Engine.prototype.report = function () {
    var d = this.stats.deltas.slice(); var n = d.length;
    if (!n) return { frames: this.stats.frames, fps: 0, backend: this.stats.backend, scale: this.scale, running: this.running, paused: this.pausedBecause() };
    var sum = 0; for (var i = 0; i < n; i++) sum += d[i];
    var sorted = d.slice().sort(function (a, b) { return a - b; });
    return { frames: this.stats.frames, fps: +(1000 / (sum / n)).toFixed(1), p95ms: +sorted[Math.floor(n * 0.95)].toFixed(1), maxms: +sorted[n - 1].toFixed(1), backend: this.stats.backend, scale: this.scale, running: this.running, paused: this.pausedBecause() };
  };

  var api = { KINDS: KINDS, KIND_IDS: KIND_IDS, PALETTES: PALETTES, PALETTE_IDS: PALETTE_IDS, MEDIA_RE: MEDIA_RE, cleanWall: cleanWall, kindOf: kindOf, parseColor: parseColor, paletteColors: paletteColors, frostTones: frostTones, contrast: contrast, relLum: relLum, mix3: mix3, SHADER_IDS: Object.keys(SHADERS), Engine: Engine, SHADERS: SHADERS, HEAD: HEAD, VERT: VERT };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else { root.FBWalls = api; }
})(typeof window !== 'undefined' ? window : globalThis);
