import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parse } from 'yaml';

// The issue forms are what new issues are offered, so a typo in the YAML
// silently turns them back into a blank box. These checks keep the forms
// parseable and complete, and keep the contact link on this repository.

const read = (file) => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');

for (const file of ['bug.yml', 'feature.yml']) {
  test(`${file} is a complete issue form`, () => {
    const form = parse(read(`.github/ISSUE_TEMPLATE/${file}`));
    for (const key of ['name', 'description']) {
      assert.equal(typeof form[key], 'string', `${key} missing`);
      assert.ok(form[key].length > 0, `${key} empty`);
    }
    assert.ok(Array.isArray(form.labels) && form.labels.length > 0, 'labels missing');
    assert.ok(Array.isArray(form.body) && form.body.length > 0, 'body missing');
    assert.ok(
      form.body.some((field) => field.validations?.required === true),
      'no required field in body',
    );
  });
}

test('issue config disables blank issues and links to this repository', () => {
  const config = parse(read('.github/ISSUE_TEMPLATE/config.yml'));
  assert.equal(config.blank_issues_enabled, false);
  assert.ok(config.contact_links.length > 0, 'no contact link');
  for (const link of config.contact_links) {
    assert.ok(
      link.url.startsWith('https://github.com/PlainBytes/whip-hand/'),
      `contact link points elsewhere: ${link.url}`,
    );
  }
});

test('CODE_OF_CONDUCT.md exists and has no contact placeholder', () => {
  const text = read('CODE_OF_CONDUCT.md');
  assert.ok(text.length > 0);
  assert.ok(!text.includes('[INSERT'), 'placeholder left in CODE_OF_CONDUCT.md');
});
