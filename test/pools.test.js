'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const root = path.join(__dirname, '..', 'com.github.timsandtoms.steam-buttons.sdPlugin');
const { readPools, PoolPicks } = require(path.join(root, 'plugin', 'lib', 'pools.js'));

const POOL = readPools({ pools: [
  { id: 'p1', name: 'Multi', items: [{ key: 's3', name: 'Charlie' }, { key: 's1', name: 'alpha' }, { key: 's2', name: 'Bravo' }, { key: 's2', name: 'dupe' }, { key: 'bad' }] },
  { id: 'bad id!', name: 'x' }
] });

test('readPools cleans up pools and their games', () => {
  assert.equal(POOL.length, 1);
  assert.deepEqual(POOL[0].items.map((i) => i.key), ['s3', 's1', 's2']);
  assert.equal(POOL[0].sort, 'manual');
});

test('scroll steps in order and wraps; sorting by name or recent play', () => {
  const pk = new PoolPicks({});
  const p = POOL[0];
  assert.equal(pk.current(p).key, 's3');
  assert.equal(pk.turn(p, 1, 'scroll').key, 's1');
  assert.equal(pk.turn(p, 2, 'scroll').key, 's3');
  assert.equal(pk.turn(p, -1, 'scroll').key, 's2');
  assert.deepEqual(pk.ordered(Object.assign({}, p, { sort: 'name' })).map((i) => i.name), ['alpha', 'Bravo', 'Charlie']);
  const played = new Map([['s1', 10], ['s2', 30], ['s3', 20]]);
  assert.deepEqual(pk.ordered(Object.assign({}, p, { sort: 'recent' }), played).map((i) => i.key), ['s2', 's3', 's1']);
});

test('random: right picks something else, left walks back, right again walks forward', () => {
  let r = 0;
  const seq = [0.1, 0.9, 0.5, 0.2];
  const pk = new PoolPicks({ random: () => seq[r++ % seq.length] });
  const p = POOL[0];
  const a = pk.current(p).key;
  const b = pk.turn(p, 1, 'random').key;
  const c = pk.turn(p, 1, 'random').key;
  assert.notEqual(b, a);
  assert.notEqual(c, b);
  assert.equal(pk.turn(p, -1, 'random').key, b);
  assert.equal(pk.turn(p, -1, 'random').key, a);
  assert.equal(pk.turn(p, 1, 'random').key, b); // forward through history again
  assert.equal(pk.turn(p, 1, 'random').key, c);
  assert.notEqual(pk.turn(p, -1, 'shuffle').key, c);
});

test('picks survive a restart and record when they changed', () => {
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'sb-pools-')), 'pool-state.json');
  let t = 100;
  const pk = new PoolPicks({ file, now: () => t });
  pk.turn(POOL[0], 1, 'scroll');
  assert.equal(pk.changedAt('p1'), 100);
  clearTimeout(pk.saveTimer);
  pk._save(); clearTimeout(pk.saveTimer);
  fs.writeFileSync(file, JSON.stringify(Object.fromEntries(pk.picks)));
  const again = new PoolPicks({ file });
  assert.equal(again.current(POOL[0]).key, 's1');
});
