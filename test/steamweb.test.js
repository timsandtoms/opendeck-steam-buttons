'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const path = require('node:path');

const root = path.join(__dirname, '..', 'com.github.timsandtoms.steam-buttons.sdPlugin');
const { SteamWeb } = require(path.join(root, 'plugin', 'lib', 'steamweb.js'));
const { addBadge, decode, SIZE } = require(path.join(root, 'plugin', 'lib', 'keyicon.js'));

const KEY = '0123456789ABCDEF0123456789ABCDEF';

/** A fake https.request; answer(url) returns [status, body]. */
function fakeRequest(answer, log) {
  return (options, cb) => {
    const req = new EventEmitter();
    req.setTimeout = () => {};
    req.destroy = () => {};
    req.end = () => {
      const url = options.hostname + options.path;
      log.push(url);
      const [status, body] = answer(url);
      setImmediate(() => {
        const res = new EventEmitter();
        res.statusCode = status;
        res.headers = { 'content-type': 'application/json' };
        cb(res);
        res.emit('data', Buffer.from(JSON.stringify(body)));
        res.emit('end');
      });
    };
    return req;
  };
}

/** A clock the test moves by hand. */
function clock() { const c = { t: 1e12 }; c.now = () => c.t; return c; }

test('sale prices come back with the normal price; full prices without one', async () => {
  const log = [], c = clock();
  const web = new SteamWeb({ now: c.now, request: fakeRequest((url) => url.includes('appids=10&')
    ? [200, { 10: { success: true, data: { price_overview: { currency: 'USD', discount_percent: 75, initial_formatted: '$19.99', final_formatted: '$4.99' } } } }]
    : [200, { 20: { success: true, data: { price_overview: { currency: 'USD', discount_percent: 0, initial_formatted: '', final_formatted: '$9.99' } } } }], log) });
  assert.deepEqual(await web.price(10, ''), { text: '$4.99', free: false, discount: 75, normal: '$19.99' });
  c.t += 5000;
  assert.deepEqual(await web.price(20, 'gb'), { text: '$9.99', free: false, discount: 0, normal: '' });
  assert.ok(log[1].includes('&cc=GB'));
});

test('Web API calls are capped per minute and pause after Steam says to slow down', async () => {
  const log = [], c = clock();
  let status = 200;
  const web = new SteamWeb({ now: c.now, request: fakeRequest(() => [status, { friendslist: { friends: [] } }], log) });
  for (let i = 0; i < 30; i++) await web.friendIds(KEY, '76561198000000000');
  await assert.rejects(web.friendIds(KEY, '76561198000000000'), { code: 'rate' });
  assert.equal(log.length, 30, 'the 31st call in a minute never reaches Steam');
  c.t += 61000;
  status = 429;
  await assert.rejects(web.friendIds(KEY, '76561198000000000'), { code: 'rate' });
  status = 200;
  c.t += 60000; // still inside the 2-minute pause
  await assert.rejects(web.friendIds(KEY, '76561198000000000'), { code: 'rate' });
  assert.equal(log.length, 31);
  c.t += 61000;
  await web.friendIds(KEY, '76561198000000000');
  assert.equal(log.length, 32);
});

test('store lookups are capped per 5 minutes, and a refusal pauses them', async () => {
  const log = [], c = clock();
  let status = 200;
  const web = new SteamWeb({ now: c.now, request: fakeRequest(() => [status, { 620: { success: true, data: { price_overview: { currency: 'EUR', final_formatted: '9,75€' } } } }], log) });
  for (let i = 0; i < 30; i++) { await web.price(620, ''); c.t += 2000; }
  await assert.rejects(web.price(620, ''), { code: 'rate' });
  assert.equal(log.length, 30);
  c.t += 5 * 60000;
  status = 403;
  await assert.rejects(web.price(620, ''), { code: 'rate' });
  status = 200;
  c.t += 5 * 60000;
  await assert.rejects(web.price(620, ''), { code: 'rate' }, 'still cooling off');
  c.t += 6 * 60000;
  assert.equal(await web.storeCurrency(), 'EUR');
  c.t += 2000;
  assert.equal(await web.storeCurrency(), 'EUR');
  assert.equal(log.length, 32, 'the detected currency is cached');
});

test('price badges draw one or two lines, the sale line in its own colour', () => {
  const { PNG } = require(path.join(root, 'node_modules', 'pngjs'));
  const png = new PNG({ width: SIZE, height: SIZE });
  for (let i = 0; i < png.data.length; i += 4) { png.data[i] = 40; png.data[i + 1] = 40; png.data[i + 2] = 40; png.data[i + 3] = 255; }
  const blank = 'data:image/png;base64,' + PNG.sync.write(png).toString('base64');
  const one = addBadge(blank, '$9.99');
  const two = addBadge(blank, [{ text: '$4.99', color: [164, 208, 7] }, { text: '$19.99' }]);
  const greenish = (url) => {
    const img = decode(Buffer.from(url.split(',')[1], 'base64'));
    let n = 0;
    for (let i = 0; i < img.rgb.length; i += 3) if (img.rgb[i + 1] > 150 && img.rgb[i] < 190 && img.rgb[i + 2] < 60) n++;
    return n;
  };
  assert.notEqual(one, blank);
  assert.equal(greenish(one), 0);
  assert.ok(greenish(two) > 20, 'sale price is green');
});
