import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import Ajv from 'ajv';
import { parse } from 'yaml';

// schema/workflow.schema.json is what editors load for completion and errors.
// Compiling it with ajv in strict mode proves an editor can load it; the
// checks below prove it accepts every workflow Whiphand ships or documents,
// and rejects the mistakes it exists to catch, at the right path.

const read = (file) => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');
const list = (dir) => readdirSync(new URL(`../${dir}/`, import.meta.url));

const ajv = new Ajv({ strict: true, allErrors: true });
const validate = ajv.compile(JSON.parse(read('schema/workflow.schema.json')));

const errorsText = (errors) =>
  (errors ?? [])
    .map((e) => `  ${e.instancePath || '/'} ${e.message} ${JSON.stringify(e.params)}`)
    .join('\n');

function assertValid(label, doc) {
  const ok = validate(doc);
  assert.ok(ok, `${label} does not match the schema:\n${errorsText(validate.errors)}`);
}

// ── Valid: the starters and examples ────────────────────────────────────

const yamlFiles = (dir) => list(dir).filter((f) => f.endsWith('.yaml')).sort();

test('the schema compiles in strict mode', () => {
  assert.equal(typeof validate, 'function');
});

for (const dir of ['crates/whiphand-core/templates', 'examples']) {
  const files = yamlFiles(dir);
  test(`${dir} has workflows to check`, () => {
    assert.ok(files.length > 0, `no .yaml files in ${dir}`);
  });
  for (const file of files) {
    test(`${dir}/${file} matches the schema`, () => {
      assertValid(`${dir}/${file}`, parse(read(`${dir}/${file}`)));
    });
  }
}

// ── Valid: the reference's whole-workflow examples ──────────────────────

// Mirrors yaml_blocks and FRAGMENT in crates/whiphand-core/src/reference.rs:
// a block opens on a line that is exactly ```yaml (trailing whitespace
// ignored) and closes on a line that is exactly ```; a block whose first
// line is exactly `# fragment` is a snippet, not a whole workflow. Lines are
// split on \r?\n, as Rust's str::lines does, so a CRLF checkout reads alike.
const FRAGMENT = '# fragment';

function yamlBlocks(text) {
  const blocks = [];
  let current = null;
  for (const line of text.split(/\r?\n/)) {
    if (current === null) {
      if (line.trimEnd() === '```yaml') current = [];
    } else if (line.trimEnd() === '```') {
      blocks.push(current.join('\n') + '\n');
      current = null;
    } else {
      current.push(line);
    }
  }
  assert.equal(current, null, 'an unclosed ```yaml block');
  return blocks;
}

const reference = 'crates/whiphand-core/reference/workflow-authoring.md';
const wholeBlocks = yamlBlocks(read(reference)).filter((b) => b.split('\n')[0] !== FRAGMENT);

test(`${reference} has whole-workflow examples`, () => {
  assert.ok(wholeBlocks.length >= 4, `expected the worked examples, got ${wholeBlocks.length}`);
});

wholeBlocks.forEach((block, i) => {
  const first = block.split('\n').find((l) => l.startsWith('name:')) ?? 'no name';
  test(`${reference} example ${i + 1} (${first}) matches the schema`, () => {
    assertValid(`${reference} example ${i + 1}:\n${block}`, parse(block));
  });
});

// ── Valid: the parity corpus ────────────────────────────────────────────

// Every schema-tests case whose golden records a non-null `workflow` passed
// Whiphand's shape check, so the schema must accept it too. A case is a YAML
// text (`yaml`) or the desktop editor's draft object (`draft`).
const suite = JSON.parse(read('parity/fixtures/core/suites/schema-tests.json'));
const golden = JSON.parse(read('parity/fixtures/core/golden/schema-tests.json'));

// Cases the schema is intentionally stricter on (case index → the path ajv
// must reject, and why). Each must still fail there, so the list can't go stale.
const STRICTER = new Map([
  [16, { path: '/steps/1/on_exhausted', why: 'on_exhausted: loop passes shape, validate rejects it later; the schema lists only report | interactive' }],
  [66, { path: '/steps/0/on_exhausted', why: 'draft with on_exhausted: loop, as case 16' }],
]);

test('the corpus and its golden line up', () => {
  assert.equal(suite.length, golden.length);
  for (const i of STRICTER.keys()) assert.notEqual(golden[i]?.workflow ?? null, null, `case ${i} no longer has a workflow`);
});

suite.forEach((c, i) => {
  if ((golden[i]?.workflow ?? null) === null) return;
  const doc = 'draft' in c ? c.draft : parse(c.yaml);
  const label = `schema-tests case ${i} (${'draft' in c ? 'draft' : 'yaml'})`;
  const stricter = STRICTER.get(i);
  if (stricter) {
    test(`${label} is rejected on purpose: ${stricter.why}`, () => {
      const steps = Array.isArray(doc?.steps) ? doc.steps : [];
      assert.ok(
        steps.some((s) => s?.on_exhausted === 'loop'),
        `${label} is allowlisted for on_exhausted: loop but no longer has one; the corpus moved, so re-index STRICTER`,
      );
      assert.equal(validate(doc), false, `${label} is allowlisted as stricter but now matches the schema`);
      assert.ok(
        validate.errors.some((e) => e.instancePath === stricter.path && e.keyword === 'enum'),
        `${label} should fail at ${stricter.path}, got:\n${errorsText(validate.errors)}`,
      );
    });
  } else {
    test(`${label} matches the schema`, () => {
      assertValid(`${label}:\n${'draft' in c ? JSON.stringify(c.draft, null, 2) : c.yaml}`, doc);
    });
  }
});

// ── Invalid: what the schema must catch, and where ──────────────────────

const base = () => ({
  name: 'x',
  inputs: { topic: { required: true } },
  steps: [
    { id: 'plan', runner: 'claude', mode: 'headless', writes: false, prompt: 'Plan.', output: 'plan.md' },
  ],
});

const invalid = [
  ['an unknown root key', (w) => { w.bogus = 1; }, '', 'additionalProperties', { additionalProperty: 'bogus' }],
  ['an unknown kind', (w) => { w.steps[0].kind = 'bogus'; }, '/steps/0/kind', 'enum'],
  ['a bad effort', (w) => { w.steps[0].effort = 'extreme'; }, '/steps/0/effort', 'enum'],
  ['missing steps', (w) => { delete w.steps; }, '', 'required', { missingProperty: 'steps' }],
  ['missing name', (w) => { delete w.name; }, '', 'required', { missingProperty: 'name' }],
  ['version: 2', (w) => { w.version = 2; }, '/version', 'maximum'],
  ['both allow and deny', (w) => { w.mcp = { allow: ['a'], deny: ['b'] }; }, '/mcp', 'not'],
  ['a step-level mcp.servers', (w) => { w.steps[0].mcp = { servers: { s: { command: 'x' } } }; }, '/steps/0/mcp', 'additionalProperties', { additionalProperty: 'servers' }],
  ['an unknown step key', (w) => { w.steps[0].bogus = true; }, '/steps/0', 'additionalProperties', { additionalProperty: 'bogus' }],
  ['an unknown input-spec key', (w) => { w.inputs.topic.bogus = true; }, '/inputs/topic', 'additionalProperties', { additionalProperty: 'bogus' }],
];

test('the invalid cases start from a valid workflow', () => {
  assertValid('the base workflow', base());
});

for (const [what, mutate, path, keyword, params] of invalid) {
  test(`the schema rejects ${what} at ${path || '/'}`, () => {
    const doc = base();
    mutate(doc);
    assert.equal(validate(doc), false, `${what} matches the schema`);
    const hit = validate.errors.some(
      (e) =>
        e.instancePath === path &&
        e.keyword === keyword &&
        Object.entries(params ?? {}).every(([k, v]) => e.params[k] === v),
    );
    assert.ok(hit, `${what} should fail with ${keyword} at ${path || '/'}, got:\n${errorsText(validate.errors)}`);
  });
}

// Each release carries the schema for its own format: publish attaches it to
// the draft before SHA256SUMS is built, so the checksums cover it, and before
// the draft is published, after which nothing can be uploaded.
test('the release attaches the workflow schema before SHA256SUMS and publishing', () => {
  const steps = parse(read('.github/workflows/release.yml')).jobs.publish.steps;
  const at = (find) => steps.findIndex(find);
  const attach = at((s) => s.name === 'Attach the workflow schema');
  const sums = at((s) => /sha256sum/.test(s.run ?? ''));
  const publish = at((s) => /draft=false/.test(s.run ?? ''));
  assert.ok(attach >= 0, 'publish has no "Attach the workflow schema" step');
  assert.ok(sums >= 0 && publish >= 0, 'publish has no SHA256SUMS or publish step');
  const { run } = steps[attach];
  assert.match(run, /schema\/workflow\.schema\.json/);
  assert.match(run, /gh release upload "\$TAG" assets\/workflow\.schema\.json/);
  assert.ok(attach < sums, 'the schema is attached after SHA256SUMS is built');
  assert.ok(attach < publish, 'the schema is attached after the draft is published');
});
