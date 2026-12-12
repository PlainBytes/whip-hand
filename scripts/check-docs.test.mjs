import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { anchors, checkCliDocs, checkDocs, checkKeyDocs, codeSpans, schemaKeys, links, manifestDocs, slug } from './check-docs.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

/** A throwaway repo holding `files` (path -> content); removed after `fn`. */
function withRepo(files, fn) {
  const root = mkdtempSync(path.join(tmpdir(), 'check-docs-'));
  try {
    for (const [rel, content] of Object.entries(files)) {
      mkdirSync(path.dirname(path.join(root, rel)), { recursive: true });
      writeFileSync(path.join(root, rel), content);
    }
    return fn(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test('the repository\'s own docs pass', () => {
  assert.deepEqual(checkDocs(repoRoot), []);
});

test('slug follows GitHub: lower case, punctuation dropped, spaces to hyphens', () => {
  assert.equal(slug('What runs cost (`whiphand report`)'), 'what-runs-cost-whiphand-report');
  assert.equal(slug('Checking your setup'), 'checking-your-setup');
  assert.equal(slug('Step limits (timeout_ms, max_budget_usd)'), 'step-limits-timeout_ms-max_budget_usd');
});

test('anchors number duplicate headings and ignore code blocks', () => {
  const text = '# A\n## Usage\n```sh\n# not a heading\n```\n## Usage\n';
  assert.deepEqual([...anchors(text)], ['a', 'usage', 'usage-1']);
});

test('a longer fence holds a shorter one', () => {
  const text = ['````md', '```sh', '[a](inside.md)', '```', '````', '[b](outside.md)'].join('\n');
  assert.deepEqual(links(text).map(l => l.target), ['outside.md']);
});

test('links finds markdown links, images, src and srcset, but not code', () => {
  const text = [
    '[a](docs/a.md#x) ![b](img/b.png)',
    '<source srcset="img/dark.png"><img src="img/light.png">',
    '`[c](not-a-link.md)`',
    '```md',
    '[d](also-not.md)',
    '```',
  ].join('\n');
  assert.deepEqual(links(text).map(l => l.target), ['docs/a.md#x', 'img/b.png', 'img/light.png', 'img/dark.png']);
});

test('manifestDocs reads strings and path/title entries', () => {
  withRepo({ 'plainbytes.yml': 'name: X\nsummary: Y\ndocs:\n  - docs/index.md\n  - path: docs/b.md\n    title: B\n' }, root => {
    assert.deepEqual(manifestDocs(root), [{ path: 'docs/index.md' }, { path: 'docs/b.md', title: 'B' }]);
  });
});

test('a missing or untitled docs page is reported', () => {
  withRepo({
    'plainbytes.yml': 'docs:\n  - docs/index.md\n  - docs/gone.md\n  - docs/untitled.md\n  - docs/two.md\n',
    'docs/index.md': '# Home\n',
    'docs/untitled.md': 'Text first.\n',
    'docs/two.md': '# One\n\n# Two\n',
  }, root => {
    assert.deepEqual(checkDocs(root), [
      'plainbytes.yml: docs page docs/gone.md does not exist',
      'docs/untitled.md:1: a docs page must start with a "# " title',
      'docs/two.md:3: a docs page has exactly one "# " title',
    ]);
  });
});

test('broken files, broken anchors and site URLs are reported', () => {
  withRepo({
    'plainbytes.yml': 'docs:\n  - docs/index.md\n',
    'README.md': '# X\n\n[ok](docs/index.md#usage) [bad](docs/index.md#nope) [gone](docs/gone.md) [self](#x)\n',
    'docs/index.md': '# Home\n\n## Usage\n\n[site](https://plainbytes.github.io/whip-hand/docs/) [web](https://example.com)\n',
    'docs/notes.md': '[blob](https://github.com/PlainBytes/whip-hand/blob/main/README.md)\n',
  }, root => {
    assert.deepEqual(checkDocs(root), [
      'README.md:3: docs/index.md#nope names no heading in docs/index.md',
      'README.md:3: docs/gone.md does not exist',
      'docs/index.md:5: use a relative link instead of https://plainbytes.github.io/whip-hand/docs/',
    ]);
  });
});

const surface = commands => JSON.stringify({ commands });
const longOpt = long => ({ flags: long, required: false, hasDefault: false, long });

test('the CLI reference covers every command and option today', () => {
  assert.deepEqual(checkCliDocs(repoRoot), []);
});

test('a command with no section, a missing option and a stale heading are reported', () => {
  withRepo({
    'parity/fixtures/cli-surface.json': surface([
      { name: 'migrate', args: [], options: [] },
      { name: 'run', args: [], options: [longOpt('--bar'), longOpt('--foo'), { flags: '-C <dir>', short: '-C' }] },
      { name: 'config get', args: [], options: [] },
    ]),
    'docs/reference/cli.md': '# CLI\n\n## Commands\n\n### run\n\nUse `--bar` and -C.\n\n### config\n\nget\n\n### `serve`\n\nGone.\n',
  }, root => {
    assert.deepEqual(checkCliDocs(root), [
      "docs/reference/cli.md: the command 'migrate' has no section",
      "docs/reference/cli.md: the 'run' section never names --foo",
      "docs/reference/cli.md: the heading 'serve' names no command",
    ]);
  });
});

test('a short-only option must appear somewhere on the CLI page', () => {
  withRepo({
    'parity/fixtures/cli-surface.json': surface([{ name: 'run', args: [], options: [{ flags: '-C <dir>', short: '-C' }] }]),
    'docs/reference/cli.md': '# CLI\n\n### run\n\nNothing.\n',
  }, root => {
    assert.deepEqual(checkCliDocs(root), ['docs/reference/cli.md: the page never names -C']);
  });
});

const shapeWith = fields => `fn x() {\n${fields}\n    let steps = field!(cx, m, "steps", f);\n    let prompt = field!(cx, m, "prompt", f);\n    let model = field!(cx, m, "model", f);\n    let kind = m.get("kind");\n}\n`;

test('schemaKeys finds the root keys and keys from every scrape pattern', () => {
  const keys = schemaKeys(repoRoot);
  for (const k of ['name', 'description', 'inputs', 'on_findings', 'worktree', 'mcp', 'plugins', 'context', 'budget', 'steps', 'runner', 'run']) {
    assert.ok(keys.includes(k), `missing ${k}`);
  }
});

test('codeSpans keeps inline code and fenced lines, and drops prose', () => {
  assert.equal(codeSpans('prose `a_key` more\n```yaml\nb_key: 1\n```\nc_key\n'), 'a_key\nb_key: 1');
});

test('a workflow key missing from the reference and the guides is reported', () => {
  withRepo({
    'crates/whiphand-core/src/schema/shape.rs': shapeWith('    let v = field!(cx, m, "version", f);'),
    'crates/whiphand-core/reference/workflow-authoring.md': '`steps` `kind` `prompt` `model`\n',
    'docs/guides/a.md': '# A\n\n`steps` `kind` `prompt` `model`\n',
  }, root => {
    assert.deepEqual(checkKeyDocs(root), [
      "crates/whiphand-core/reference/workflow-authoring.md: the workflow key 'version' is never named in code",
      "docs/guides: the workflow key 'version' is never named in code",
    ]);
  });
});

test('a workflow key named only in prose is reported', () => {
  withRepo({
    'crates/whiphand-core/src/schema/shape.rs': shapeWith('    let v = field!(cx, m, "version", f);'),
    'crates/whiphand-core/reference/workflow-authoring.md': '`steps` `kind` `prompt` `model` `version`\n',
    'docs/guides/a.md': '# A\n\n`steps` `kind` `prompt` `model`\n\nThe version key is prose here.\n',
  }, root => {
    assert.deepEqual(checkKeyDocs(root), ["docs/guides: the workflow key 'version' is never named in code"]);
  });
});

test('a field! form the scrape no longer matches is reported, not passed', () => {
  // The other patterns still find steps and kind; most keys would be lost.
  const shape = 'fn x() {\n    let steps = fld!(cx, m, "steps", f);\n    let prompt = fld!(cx, m, "prompt", f);\n'
    + '    let kind = m.get("kind");\n    only_keys(cx, m, &["steps", "kind"]);\n}\n';
  withRepo({ 'crates/whiphand-core/src/schema/shape.rs': shape }, root => {
    assert.deepEqual(checkKeyDocs(root), [
      'crates/whiphand-core/src/schema/shape.rs: found no workflow keys; update schemaKeys in scripts/check-docs.mjs',
    ]);
  });
});

test('a scrape that finds no keys says to update schemaKeys', () => {
  withRepo({ 'crates/whiphand-core/src/schema/shape.rs': 'fn x() {}\n' }, root => {
    assert.deepEqual(checkKeyDocs(root), [
      'crates/whiphand-core/src/schema/shape.rs: found no workflow keys; update schemaKeys in scripts/check-docs.mjs',
    ]);
  });
});
