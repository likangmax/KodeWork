import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const checker = fileURLToPath(new URL('./check-doc-links.mjs', import.meta.url));

function run(t, markdown) {
  const fixture = mkdtempSync(path.join(os.tmpdir(), 'kodework-doc-links-'));
  t.after(() => rmSync(fixture, { recursive: true, force: true }));
  const root = path.join(fixture, 'repo');
  mkdirSync(path.join(root, 'docs'), { recursive: true });
  writeFileSync(path.join(root, 'README.md'), markdown);
  writeFileSync(path.join(root, 'docs', 'guide.md'), '# Guide\n');
  writeFileSync(path.join(root, 'docs', 'with space.md'), '# Guide\n');
  writeFileSync(path.join(fixture, 'outside.md'), '# Not in checkout\n');
  const result = spawnSync(process.execPath, [checker], { cwd: root, encoding: 'utf8' });
  assert.ifError(result.error);
  return result;
}

test('accepts existing inline, HTML and reference-definition destinations', (t) => {
  const result = run(t, '[inline](docs/guide.md#guide)\n<img src="docs/guide.md">\n[guide][ref]\n\n[ref]: <docs/with space.md> "Guide"\n[short]: docs/guide.md\n');
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Checked 4 local link\(s\)/);
});

test('rejects missing reference-definition targets', (t) => {
  const result = run(t, '[guide][ref]\n\n[ref]: docs/missing.md "Guide"\n');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /docs\/missing\.md/);
  assert.match(result.stderr, /missing target/);
});

test('rejects links outside the repository even when the file exists', (t) => {
  const result = run(t, '[outside](../outside.md)\n[ref]: ../outside.md\n');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Found 2 broken local documentation link/);
  assert.match(result.stderr, /outside repository/);
});

test('ignores external references, footnotes and fenced examples', (t) => {
  const result = run(t, '[web]: https://example.com/guide\n[^note]: explanatory text\n\n```md\n[ref]: missing.md\n```\n~~~md\n[ref]: missing.md\n~~~\n`[ref]: missing.md`\n');
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Checked 0 local link\(s\)/);
});

test('still rejects missing inline and HTML targets', (t) => {
  const result = run(t, '[missing](docs/no.md)\n<img src="docs/no.png">\n');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Found 2 broken local documentation link/);
});
