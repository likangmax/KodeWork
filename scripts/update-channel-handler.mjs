import { createReadStream, realpathSync, statSync } from 'node:fs';
import path from 'node:path';

const TYPES = {
  '.json': 'application/json',
  '.msi': 'application/octet-stream',
  '.sig': 'text/plain; charset=utf-8',
};

function isInside(root, target) {
  const relative = path.relative(root, target);
  return relative !== '..' && !relative.startsWith('..' + path.sep) && !path.isAbsolute(relative);
}

// A local rehearsal must not die on malformed URL encoding or serve a file
// outside its configured root through an encoded path or a filesystem link.
export function createChannelHandler(directory) {
  const root = realpathSync(directory);
  if (!statSync(root).isDirectory()) throw new Error('Update channel root is not a directory.');

  return (request, response) => {
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      response.writeHead(405, { allow: 'GET, HEAD' }).end();
      return;
    }
    let requested;
    try {
      requested = decodeURIComponent((request.url ?? '/').split('?', 1)[0]);
    } catch {
      response.writeHead(400).end('invalid URL encoding');
      return;
    }
    if (!requested.startsWith('/') || requested.startsWith('//') || requested.includes('\0') || requested.includes('\\')) {
      response.writeHead(400).end('invalid path');
      return;
    }
    if (requested.split('/').includes('..')) {
      response.writeHead(403).end('forbidden');
      return;
    }
    const candidate = path.resolve(root, '.' + requested);
    if (!isInside(root, candidate)) {
      response.writeHead(403).end('forbidden');
      return;
    }
    let target;
    let stats;
    try {
      target = realpathSync(candidate);
      if (!isInside(root, target)) {
        response.writeHead(403).end('forbidden');
        return;
      }
      if (statSync(target).isDirectory()) target = realpathSync(path.join(target, 'index.html'));
      if (!isInside(root, target)) {
        response.writeHead(403).end('forbidden');
        return;
      }
      stats = statSync(target);
      if (!stats.isFile()) throw new Error('not a file');
    } catch {
      response.writeHead(404).end('not found');
      return;
    }
    response.writeHead(200, {
      'content-type': TYPES[path.extname(target).toLowerCase()] ?? 'application/octet-stream',
      'content-length': stats.size,
      'cache-control': 'no-store',
    });
    if (request.method === 'HEAD') {
      response.end();
      return;
    }
    const stream = createReadStream(target);
    stream.on('error', () => response.destroy());
    response.on('error', () => stream.destroy());
    response.on('close', () => stream.destroy());
    stream.pipe(response);
  };
}
