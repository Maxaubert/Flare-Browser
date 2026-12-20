// A stand-in for the app's side of the new tab page, for headless pictures and frame-rate runs (never shipped).
// Serves crates/fb/ntp/* over http on 127.0.0.1 with a stub that plays the isolated-world relay: it answers the
// page's #fb-tx messages the way the app does. Run: node tools/ntp/serve.mjs [port]. Query: ?theme=light|dark|...
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const ntp = path.join(here, '..', '..', 'crates', 'fb', 'ntp');
const media = process.env.NTP_MEDIA || path.join(here, 'media');
const port = Number(process.argv[2] || 8765);
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8', '.mp4': 'video/mp4', '.webm': 'video/webm', '.jpg': 'image/jpeg', '.png': 'image/png' };

const STUB = fs.readFileSync(path.join(here, 'stub.js'), 'utf8');

function serveFile(req, res, file) {
  fs.stat(file, (err, st) => {
    if (err || !st.isFile()) { res.writeHead(404); res.end('no'); return; }
    const type = types[path.extname(file)] || 'application/octet-stream';
    const range = /bytes=(\d*)-(\d*)/.exec(req.headers.range || '');
    if (range) {
      const a = range[1] ? Number(range[1]) : 0, b = range[2] ? Number(range[2]) : st.size - 1;
      res.writeHead(206, { 'Content-Type': type, 'Accept-Ranges': 'bytes', 'Content-Range': `bytes ${a}-${b}/${st.size}`, 'Content-Length': b - a + 1 });
      fs.createReadStream(file, { start: a, end: b }).pipe(res);
    } else {
      res.writeHead(200, { 'Content-Type': type, 'Accept-Ranges': 'bytes', 'Content-Length': st.size, 'Cache-Control': 'no-store' });
      fs.createReadStream(file).pipe(res);
    }
  });
}

http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  let p = decodeURIComponent(u.pathname);
  if (p === '/') p = '/index.html';
  if (p === '/stub.js') { res.writeHead(200, { 'Content-Type': types['.js'] }); res.end(STUB); return; }
  if (p.startsWith('/media/')) return serveFile(req, res, path.join(media, path.basename(p)));
  if (p === '/index.html') {
    let html = fs.readFileSync(path.join(ntp, 'index.html'), 'utf8');
    const hostile = u.searchParams.get('hostile') ? '<script>window.__HOSTILE = ' + JSON.stringify(fs.readFileSync(path.join(here, 'hostile.js'), 'utf8')).replace(/</g, '\\u003c') + ';</script>\n' : '';
    html = html.replace('<script src="app.js"></script>', hostile + '<script src="stub.js"></script>\n<script src="app.js"></script>');
    res.writeHead(200, { 'Content-Type': types['.html'] }); res.end(html); return;
  }
  const f = path.join(ntp, path.basename(p));
  if (!f.startsWith(ntp)) { res.writeHead(403); res.end(); return; }
  serveFile(req, res, f);
}).listen(port, '127.0.0.1', () => console.log('ntp stand-in on http://127.0.0.1:' + port));
