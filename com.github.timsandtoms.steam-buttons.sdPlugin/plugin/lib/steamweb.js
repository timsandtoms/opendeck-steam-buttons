'use strict';
/*
 * Steam Web API and store lookups for the Launch Friends action.
 *
 * Steam doesn't keep friends' live status on disk, so it comes from Steam's servers, with the
 * person's own Steam Web API key (steamcommunity.com/dev/apikey). Only these hosts are ever
 * contacted, and the key is only sent to api.steampowered.com:
 *   api.steampowered.com      friend list, friends' status and current game, owned games
 *   store.steampowered.com    prices (no key)
 *   avatars.*steamstatic.com  friends' avatars (no key)
 */
const https = require('https');

const HOSTS = new Set([
  'api.steampowered.com', 'store.steampowered.com',
  'avatars.steamstatic.com', 'avatars.akamai.steamstatic.com', 'avatars.cloudflare.steamstatic.com',
  'avatars.fastly.steamstatic.com', 'steamcdn-a.akamaihd.net'
]);
const MAX_BYTES = 4 * 1024 * 1024;

function keyOk(key) { return typeof key === 'string' && /^[A-Fa-f0-9]{32}$/.test(key.trim()); }
function idOk(id) { return typeof id === 'string' && /^\d{17}$/.test(id); }

class SteamWeb {
  /** @param {{request?: function}} [opts] request: https.request replacement (tests) */
  constructor(opts) {
    this.request = (opts && opts.request) || https.request;
  }

  /** @returns {Promise<{status: number, body: Buffer, type: string}>} */
  _get(url, timeoutMs) {
    return new Promise((resolve, reject) => {
      let u;
      try { u = new URL(url); } catch (e) { reject(new Error('bad url')); return; }
      if (u.protocol !== 'https:' || !HOSTS.has(u.hostname)) { reject(new Error('host not allowed')); return; }
      const req = this.request({ hostname: u.hostname, path: u.pathname + u.search, method: 'GET', headers: { 'User-Agent': 'steam-buttons-opendeck' } }, (res) => {
        const chunks = [];
        let n = 0;
        res.on('data', (c) => {
          n += c.length;
          if (n > MAX_BYTES) { req.destroy(); reject(new Error('response too large')); return; }
          chunks.push(c);
        });
        res.on('end', () => resolve({ status: res.statusCode, body: Buffer.concat(chunks), type: String((res.headers && res.headers['content-type']) || '') }));
        res.on('error', reject);
      });
      req.setTimeout(timeoutMs || 12000, () => req.destroy(new Error('timeout')));
      req.on('error', reject);
      req.end();
    });
  }

  async _json(url) {
    const r = await this._get(url);
    if (r.status === 401 || r.status === 403) {
      const e = new Error(r.status === 403 ? 'Steam rejected the Web API key.' : 'Steam didn’t allow that (is the friend list private?).');
      e.code = r.status === 403 ? 'bad_key' : 'private';
      throw e;
    }
    if (r.status === 429) { const e = new Error('Steam asked to slow down. Trying again later.'); e.code = 'rate'; throw e; }
    if (r.status !== 200) { const e = new Error('Steam answered ' + r.status + '.'); e.code = 'http'; throw e; }
    try { return JSON.parse(r.body.toString('utf8')); } catch (e) { const err = new Error('Steam sent something unexpected.'); err.code = 'bad_json'; throw err; }
  }

  /** SteamID64s of the account's friends. */
  async friendIds(key, steamId) {
    if (!keyOk(key)) { const e = new Error('No valid Steam Web API key.'); e.code = 'no_key'; throw e; }
    const j = await this._json('https://api.steampowered.com/ISteamUser/GetFriendList/v1/?key=' + key.trim() + '&steamid=' + steamId + '&relationship=friend');
    return ((j.friendslist && j.friendslist.friends) || []).map((f) => String(f.steamid)).filter(idOk);
  }

  /**
   * Profiles (name, avatar, status, current game) for up to any number of SteamID64s.
   * @returns {Promise<Map<string, {id, name, avatar, state, gameId, gameName, visible}>>}
   */
  async summaries(key, ids) {
    if (!keyOk(key)) { const e = new Error('No valid Steam Web API key.'); e.code = 'no_key'; throw e; }
    const out = new Map();
    const list = [...new Set(ids.filter(idOk))];
    for (let i = 0; i < list.length; i += 100) {
      const j = await this._json('https://api.steampowered.com/ISteamUser/GetPlayerSummaries/v2/?key=' + key.trim() + '&steamids=' + list.slice(i, i + 100).join(','));
      for (const p of (j.response && j.response.players) || []) {
        if (!idOk(String(p.steamid))) continue;
        out.set(String(p.steamid), {
          id: String(p.steamid),
          name: String(p.personaname || ''),
          avatar: String(p.avatarfull || p.avatarmedium || p.avatar || ''),
          state: Number(p.personastate) || 0, // 0 offline, 1 online, 2 busy, 3 away, 4 snooze, 5 trade, 6 play
          gameId: /^\d{1,20}$/.test(String(p.gameid || '')) ? String(p.gameid) : '',
          gameName: String(p.gameextrainfo || ''),
          visible: Number(p.communityvisibilitystate) === 3
        });
      }
    }
    return out;
  }

  /** App ids the account owns (needs the key's own account, or a public game list). */
  async ownedApps(key, steamId) {
    if (!keyOk(key)) return new Set();
    const j = await this._json('https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?key=' + key.trim() + '&steamid=' + steamId + '&include_played_free_games=1&include_free_sub=1&skip_unvetted_apps=0');
    return new Set(((j.response && j.response.games) || []).map((g) => String(g.appid)));
  }

  /**
   * The store price of an app for a country ('' = Steam picks from the connection).
   * @returns {Promise<{text: string, free: boolean} | null>} null when there is no price to show
   */
  async price(appId, country) {
    const cc = /^[A-Za-z]{2}$/.test(country || '') ? '&cc=' + country.toUpperCase() : '';
    const j = await this._json('https://store.steampowered.com/api/appdetails?appids=' + Number(appId) + '&filters=price_overview' + cc);
    const e = j && j[String(Number(appId))];
    if (!e || !e.success) return null;
    const po = e.data && e.data.price_overview;
    if (po && po.final_formatted) return { text: String(po.final_formatted).trim(), free: false };
    // No price: free, or not for sale. Ask once more for the "is it free" flag.
    const b = await this._json('https://store.steampowered.com/api/appdetails?appids=' + Number(appId) + '&filters=basic' + cc);
    const be = b && b[String(Number(appId))];
    return be && be.success && be.data && be.data.is_free ? { text: 'Free', free: true } : null;
  }

  /** Downloads a friend's avatar. @returns {Promise<{data: Buffer, mime: string} | null>} */
  async avatar(url) {
    try {
      const r = await this._get(url, 10000);
      if (r.status !== 200 || !r.body.length) return null;
      return { data: r.body, mime: r.type.split(';')[0] || 'image/jpeg' };
    } catch (e) { return null; }
  }
}

module.exports = { SteamWeb, keyOk, idOk };
