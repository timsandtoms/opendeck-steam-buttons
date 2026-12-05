'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const root = path.join(__dirname, '..', 'com.github.timsandtoms.steam-buttons.sdPlugin');
const { IconStore, iconId, fileNameFor, safeName } = require(path.join(root, 'plugin', 'lib', 'iconstore.js'));

const JPEG = 'data:image/jpeg;base64,' + Buffer.from([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3]).toString('base64');
const JPEG2 = 'data:image/jpeg;base64,' + Buffer.from([0xff, 0xd8, 0xff, 0xe0, 9, 9, 9]).toString('base64');
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'sb-icons-'));

test('ids and file names', () => {
  assert.equal(iconId('s220'), 'steam:220');
  assert.equal(iconId('c220'), 'steam:220');
  assert.equal(iconId('n2147483649'), 'nonsteam:2147483649');
  assert.equal(iconId('x1'), null);
  assert.equal(fileNameFor('steam:220', 'Half-Life 2', 'jpg'), 'Half-Life 2 (Steam 220).jpg');
  assert.equal(fileNameFor('nonsteam:5', 'My: Emu/lator?', 'png'), 'My Emu lator (non-Steam 5).png');
  assert.equal(safeName('...'), 'Untitled');
});

test('save, rename on a new name, skip identical, remove', async () => {
  const dir = tmp();
  const s = new IconStore({ dir });
  assert.equal(await s.save('steam:220', 'Half-Life 2', JPEG, { iconStyle: 'fit' }), true);
  assert.equal(await s.save('steam:220', 'Half-Life 2', JPEG, { iconStyle: 'fit' }), false);
  assert.ok(fs.existsSync(path.join(dir, 'Half-Life 2 (Steam 220).jpg')));
  assert.equal(await s.save('steam:220', 'Half-Life 2: Remastered', JPEG2, { iconStyle: 'custom', crop: { x: 0.5, y: 0.5, z: 1, r: 0 } }), true);
  assert.deepEqual(fs.readdirSync(dir).sort(), ['Half-Life 2 Remastered (Steam 220).jpg', 'steam-buttons-icons.json']);
  const again = new IconStore({ dir });
  assert.equal(again.get('steam:220').meta.iconStyle, 'custom');
  assert.equal(await again.readDataUrl('steam:220'), JPEG2);
  assert.equal(await again.remove('steam:220'), true);
  assert.deepEqual(fs.readdirSync(dir), ['steam-buttons-icons.json']);
  assert.equal(await s.save('steam:1', 'x', 'data:text/html;base64,AAAA', {}), false);
});

test('scan notices files replaced, added and deleted by hand', async () => {
  const dir = tmp();
  const seen = [];
  const s = new IconStore({ dir, onChange: (id, e) => seen.push([id, e && e.meta.iconStyle]) });
  await s.save('steam:10', 'Ten', JPEG, { iconStyle: 'fit' });
  assert.equal(await s.scan(), 0);
  fs.writeFileSync(path.join(dir, 'Ten (Steam 10).jpg'), Buffer.from([0xff, 0xd8, 0xff, 0xe0, 7]));
  fs.writeFileSync(path.join(dir, 'Whatever I like (non-Steam 77).png'), Buffer.from([0x89, 0x50, 0x4e, 0x47]));
  fs.writeFileSync(path.join(dir, 'notes.txt'), 'ignored');
  await s.scan();
  assert.deepEqual(seen.sort(), [['nonsteam:77', 'saved'], ['steam:10', 'saved']]);
  seen.length = 0;
  fs.unlinkSync(path.join(dir, 'Ten (Steam 10).jpg'));
  await s.scan();
  assert.deepEqual(seen, [['steam:10', null]]);
  assert.equal(s.has('steam:10'), false);
});

test('changeDir moves icons, keeping ones already in the new folder', async () => {
  const a = tmp(), b = tmp();
  const s = new IconStore({ dir: a });
  await s.save('steam:1', 'One', JPEG, { iconStyle: 'fit' });
  await s.save('steam:2', 'Two', JPEG, { iconStyle: 'fit' });
  const other = new IconStore({ dir: b });
  await other.save('steam:2', 'Two', JPEG2, { iconStyle: 'icon' });
  const r = await s.changeDir(b, true);
  assert.deepEqual(r, { moved: 1, failed: 0 });
  assert.equal(s.dir, path.resolve(b));
  assert.equal(s.get('steam:2').meta.iconStyle, 'icon');
  assert.ok(s.has('steam:1'));
  // The old folder's copy of an icon the new folder already had is left alone.
  assert.deepEqual(fs.readdirSync(a), ['Two (Steam 2).jpg']);
});
