// Serves a generated release channel over loopback so the whole update path
// (manifest fetch -> artifact download -> signature and version verification) can
// be rehearsed without public DNS or the production bucket. With --pfx it serves
// over TLS, which is what the production channel uses; the certificate can come
// from a local CA trusted for the current user.
//
// Layout produced by scripts/publish-update.ps1:
//   <root>/stable/latest.json
//   <root>/stable/kodework-windows-<version>-x86_64.msi
//
// Usage: node scripts/serve-update-channel.mjs [--root <dir>] [--port 8787]
//                                             [--pfx <file.pfx>] [--pfx-passphrase <secret>]
import { createServer as createHttpServer } from 'node:http';
import { createServer as createHttpsServer } from 'node:https';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { createChannelHandler } from './update-channel-handler.mjs';

const args = process.argv.slice(2);
function option(name, fallback) {
  const index = args.indexOf(name);
  return index === -1 ? fallback : args[index + 1];
}

const root = resolve(option('--root', 'release-channel'));
const port = Number(option('--port', '8787'));
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  console.error(`invalid --port: ${option('--port', '')}`);
  process.exit(2);
}

const pfxPath = option('--pfx', '');
let tls = null;
if (pfxPath) {
  try {
    tls = {
      pfx: readFileSync(resolve(pfxPath)),
      passphrase: option('--pfx-passphrase', process.env.KODEWORK_UPDATE_TLS_PASSPHRASE ?? ''),
    };
  } catch (error) {
    console.error(`cannot read --pfx ${pfxPath}: ${error.message}`);
    process.exit(2);
  }
}

let handler;
try {
  handler = createChannelHandler(root);
} catch {
  console.error('Update channel root must be an existing directory.');
  process.exit(2);
}
const server = tls ? createHttpsServer(tls, handler) : createHttpServer(handler);

server.on('clientError', (_error, socket) => {
  if (socket.writable) socket.end('HTTP/1.1 400 Bad Request\r\n\r\n');
  socket.destroy();
});

server.listen(port, '127.0.0.1', () => {
  const scheme = tls ? 'https' : 'http';
  console.log(`update channel root : ${root}`);
  console.log(`manifest            : ${scheme}://127.0.0.1:${port}/stable/latest.json`);
  if (tls) console.log(`tls                 : ${pfxPath}`);
});
