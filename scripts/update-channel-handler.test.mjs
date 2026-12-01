import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer, request } from 'node:http';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';
import test from 'node:test';
import { createChannelHandler } from './update-channel-handler.mjs';

async function fixture(t) {
  const parent = mkdtempSync(path.join(os.tmpdir(), 'kodework-update-'));
  const root = path.join(parent, 'channel');
  const outside = path.join(parent, 'outside');
  mkdirSync(path.join(root, 'stable'), { recursive: true });
  mkdirSync(outside);
  writeFileSync(path.join(root, 'stable', 'latest.json'), '{"version":"0.2.4"}');
  writeFileSync(path.join(root, 'stable', 'test.msi'), 'synthetic bytes');
  writeFileSync(path.join(outside, 'secret.txt'), 'synthetic outside file');
  symlinkSync(outside, path.join(root, 'escape'), process.platform === 'win32' ? 'junction' : 'dir');
  const server = createServer(createChannelHandler(root));
  t.after(async () => {
    await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
    rmSync(parent, { recursive: true, force: true });
  });
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const port = server.address().port;
  return (url, method = 'GET') => new Promise((resolve, reject) => {
    const req = request({ hostname: '127.0.0.1', port, path: url, method, headers: { connection: 'close' } }, (res) => {
      const chunks = [];
      res.on('data', (chunk) => chunks.push(chunk));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks).toString() }));
      res.on('error', reject);
    });
    req.on('error', reject);
    req.end();
  });
}

test('serves a manifest and artifact with the expected metadata', async (t) => {
  const get = await fixture(t);
  const manifest = await get('/stable/latest.json?probe=1');
  assert.equal(manifest.status, 200);
  assert.equal(manifest.headers['content-type'], 'application/json');
  assert.equal(manifest.headers['cache-control'], 'no-store');
  assert.equal(JSON.parse(manifest.body).version, '0.2.4');
  const artifact = await get('/stable/test.msi');
  assert.equal(artifact.status, 200);
  assert.equal(artifact.body, 'synthetic bytes');
});

test('rejects malformed paths without killing the server', async (t) => {
  const get = await fixture(t);
  assert.equal((await get('/%zz')).status, 400);
  assert.equal((await get('/%00')).status, 400);
  assert.equal((await get('/%5coutside')).status, 400);
  assert.equal((await get('/stable/latest.json')).status, 200);
});

test('rejects encoded traversal and an outside filesystem link', async (t) => {
  const get = await fixture(t);
  assert.equal((await get('/%2e%2e/outside/secret.txt')).status, 403);
  assert.equal((await get('/escape/secret.txt')).status, 403);
  assert.equal((await get('/not-found')).status, 404);
});

test('supports HEAD and rejects writes', async (t) => {
  const get = await fixture(t);
  const head = await get('/stable/test.msi', 'HEAD');
  assert.equal(head.status, 200);
  assert.equal(head.body, '');
  assert.equal(Number(head.headers['content-length']), Buffer.byteLength('synthetic bytes'));
  const post = await get('/stable/latest.json', 'POST');
  assert.equal(post.status, 405);
  assert.equal(post.headers.allow, 'GET, HEAD');
});
