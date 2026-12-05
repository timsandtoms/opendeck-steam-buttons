'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const path = require('node:path');

const root = path.join(__dirname, '..', 'com.github.timsandtoms.steam-buttons.sdPlugin');
const { SteamWeb, keyOk } = require(path.join(root, 'plugin', 'lib', 'steamweb.js'));
const { FriendsTracker, statusRank } = require(path.join(root, 'plugin', 'lib', 'friends.js'));

const KEY = '0123456789ABCDEF0123456789ABCDEF';

/** A fake https.request answering from a table of path prefix -> [status, body]. */
function fakeRequest(table, log) {
  return (options, cb) => {
    const req = new EventEmitter();
    req.setTimeout = () => {};
    req.destroy = () => {};
    req.end = () => {
      log.push(options.hostname + options.path);
      const hit = Object.keys(table).find((p) => (options.hostname + options.path).startsWith(p));
      const [status, body] = hit ? table[hit] : [404, ''];
      setImmediate(() => {
        const res = new EventEmitter();
        res.statusCode = status;
        res.headers = { 'content-type': 'application/json' };
        cb(res);
        res.emit('data', Buffer.from(typeof body === 'string' ? body : JSON.stringify(body)));
        res.emit('end');
      });
    };
    return req;
  };
}

test('summaries, friends and owned games are parsed; only Steam hosts are contacted', async () => {
  const log = [];
  const web = new SteamWeb({ request: fakeRequest({
    'api.steampowered.com/ISteamUser/GetFriendList': [200, { friendslist: { friends: [{ steamid: '76561198000000001' }, { steamid: 'nope' }] } }],
    'api.steampowered.com/ISteamUser/GetPlayerSummaries': [200, { response: { players: [
      { steamid: '76561198000000001', personaname: 'Alice', avatarfull: 'https://avatars.steamstatic.com/a_full.jpg', personastate: 1, gameid: '730', gameextrainfo: 'Counter-Strike 2', communityvisibilitystate: 3 }
    ] } }],
    'api.steampowered.com/IPlayerService/GetOwnedGames': [200, { response: { games: [{ appid: 10 }, { appid: 20 }] } }],
    'store.steampowered.com/api/appdetails?appids=600&filters=price_overview': [200, { 600: { success: true, data: { price_overview: { final_formatted: '$9.99' } } } }],
    'store.steampowered.com/api/appdetails?appids=700&filters=price_overview': [200, { 700: { success: true, data: [] } }],
    'store.steampowered.com/api/appdetails?appids=700&filters=basic': [200, { 700: { success: true, data: { is_free: true } } }]
  }, log) });
  assert.deepEqual(await web.friendIds(KEY, '76561198000000009'), ['76561198000000001']);
  const s = await web.summaries(KEY, ['76561198000000001', 'junk']);
  assert.deepEqual(s.get('76561198000000001'), {
    id: '76561198000000001', name: 'Alice', avatar: 'https://avatars.steamstatic.com/a_full.jpg',
    state: 1, gameId: '730', gameName: 'Counter-Strike 2', visible: true
  });
  assert.deepEqual([...await web.ownedApps(KEY, '76561198000000009')], ['10', '20']);
  assert.deepEqual(await web.price(600, 'us'), { text: '$9.99', free: false, discount: 0, normal: '' });
  assert.deepEqual(await web.price(700, ''), { text: 'Free', free: true });
  assert.ok(log.every((u) => /^(api|store)\.steampowered\.com\//.test(u)));
  assert.ok(log.some((u) => u.includes('cc=US')));
  await assert.rejects(web._get('https://evil.example.com/x'), /host not allowed/);
  await assert.rejects(web.summaries('short', []), (e) => e.code === 'no_key');
  assert.equal(keyOk(KEY), true);
});

test('a rejected key is reported as bad_key', async () => {
  const web = new SteamWeb({ request: fakeRequest({ 'api.steampowered.com/': [403, 'Forbidden'] }, []) });
  await assert.rejects(web.summaries(KEY, ['76561198000000001']), (e) => e.code === 'bad_key');
});

test('the tracker notes when a game was first seen and when someone came online', async () => {
  let clock = 1000;
  let state = { '76561198000000001': { id: '76561198000000001', name: 'A', avatar: '', state: 1, gameId: '', gameName: '', visible: true } };
  let changes = 0;
  const t = new FriendsTracker({
    web: { summaries: async () => new Map(Object.entries(JSON.parse(JSON.stringify(state)))) },
    apiKey: () => KEY, steamId: async () => '1', onChange: () => changes++, now: () => clock
  });
  t.watch(['76561198000000001']);
  assert.equal(await t.poll(), true);
  assert.equal(t.people.get('76561198000000001').onlineSince, 1000);
  clock = 2000;
  assert.equal(await t.poll(), false); // nothing new
  state['76561198000000001'].gameId = '730';
  clock = 3000;
  await t.poll();
  assert.equal(t.people.get('76561198000000001').gameSince, 3000);
  clock = 4000;
  await t.poll();
  assert.equal(t.people.get('76561198000000001').gameSince, 3000); // still the same game
  assert.equal(t.people.get('76561198000000001').onlineSince, 1000);
  assert.equal(changes, 2);
  assert.deepEqual([1, 3, 2, 0].map(statusRank), [0, 1, 2, 9]);
});
