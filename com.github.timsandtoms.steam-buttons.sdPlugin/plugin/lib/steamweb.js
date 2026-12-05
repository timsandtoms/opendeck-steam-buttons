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
 *
 * Rate limits. Steam allows 100,000 Web API calls a day per key; the store's price lookups have
 * no published limit but start refusing at roughly 200 per 5 minutes. The plugin keeps well
 * below both, whatever else happens:
 *   Web API   at most 30 calls a minute and 20,000 a day; after a "slow down" answer, none for
 *             2 minutes (doubling up to 30 while Steam keeps refusing)
 *   store     at most 30 lookups per 5 minutes, at least a second apart; none for 10 minutes
 *             after a "slow down" answer
 */
const https = require('https');

const HOSTS = new Set([
  'api.steampowered.com', 'store.steampowered.com',
  'avatars.steamstatic.com', 'avatars.akamai.steamstatic.com', 'avatars.cloudflare.steamstatic.com',
  'avatars.fastly.steamstatic.com', 'steamcdn-a.akamaihd.net'
]);
const MAX_BYTES = 4 * 1024 * 1024;
const LIMITS = {
  api: { perMinute: 30, perDay: 20000 },
  store: { perWindow: 30, windowMs: 5 * 60 * 1000, gapMs: 1000, coolMs: 10 * 60 * 1000 }
};

function rateError(message) {
  const e = new Error(message);
  e.code = 'rate';
  return e;
}

function keyOk(key) { return typeof key === 'string' && /^[A-Fa-f0-9]{32}$/.test(key.trim()); }
function idOk(id) { return typeof id === 'string' && /^\d{17}$/.test(id); }

class SteamWeb {
  /** @param {{request?: function}} [opts] request: https.request replacement (tests) */
  constructor(opts) {
    this.request = (opts && opts.request) || https.request;
    this.now = (opts && opts.now) || (() => Date.now());
    this.api = { minute: [], dayStart: 0, day: 0, until: 0, backoff: 0 };
    this.store = { window: [], last: 0, until: 0 };
    this.currency = null; // { at, code }
  }

  /** Counts a Web API call, or refuses it when it would go over the plugin's limits. */
  _takeApi() {
    const t = this.now(), a = this.api;
    if (t < a.until) throw rateError('Steam asked the plugin to slow down; trying again in a few minutes.');
    if (t - a.dayStart > 24 * 3600 * 1000) { a.dayStart = t; a.day = 0; }
    a.minute = a.minute.filter((x) => t - x < 60000);
    if (a.minute.length >= LIMITS.api.perMinute) throw rateError('Too many requests this minute; waiting a moment.');
    if (a.day >= LIMITS.api.perDay) throw rateError('Today\u2019s request limit for the Steam Web API key was reached.');
    a.minute.push(t);
    a.day++;
  }

  /** Counts a store lookup, waiting for the gap between lookups, or refuses it. */
  async _takeStore() {
    const s = this.store;
    let t = this.now();
    if (t < s.until) throw rateError('The Steam store asked the plugin to slow down; prices are paused for a few minutes.');
    s.window = s.window.filter((x) => t - x < LIMITS.store.windowMs);
    if (s.window.length >= LIMITS.store.perWindow) throw rateError('Too many price lookups in the last few minutes.');
    const wait = s.last + LIMITS.store.gapMs - t;
    if (wait > 0) { s.last = t + wait; await new Promise((r) => setTimeout(r, wait)); t = this.now(); } else s.last = t;
    s.window.push(t);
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
    const isApi = url.startsWith('https://api.steampowered.com/');
    if (isApi) this._takeApi(); else await this._takeStore();
    const r = await this._get(url);
    if (r.status === 429 || (!isApi && r.status === 403)) {
      if (isApi) {
        this.api.backoff = Math.min(30 * 60000, this.api.backoff ? this.api.backoff * 2 : 2 * 60000);
        this.api.until = this.now() + this.api.backoff;
      } else {
        this.store.until = this.now() + LIMITS.store.coolMs;
      }
    } else if (isApi && r.status === 200) {
      this.api.backoff = 0;
    }
    if (!isApi && (r.status === 429 || r.status === 403)) throw rateError('The Steam store asked the plugin to slow down; prices are paused for a few minutes.');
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
    if (po && po.final_formatted) {
      const discount = Number(po.discount_percent) || 0;
      return {
        text: String(po.final_formatted).trim(), free: false, discount,
        normal: discount > 0 && po.initial_formatted ? String(po.initial_formatted).trim() : ''
      };
    }
    // No price: free, or not for sale. Ask once more for the "is it free" flag.
    const b = await this._json('https://store.steampowered.com/api/appdetails?appids=' + Number(appId) + '&filters=basic' + cc);
    const be = b && b[String(Number(appId))];
    return be && be.success && be.data && be.data.is_free ? { text: 'Free', free: true } : null;
  }

  /**
   * The currency the store uses for this connection when no country is chosen (it goes by
   * where the connection seems to come from). Looked up from a paid game's price, every 6 hours.
   * @returns {Promise<string|null>} e.g. 'USD'
   */
  async storeCurrency() {
    if (this.currency && this.now() - this.currency.at < 6 * 3600 * 1000) return this.currency.code;
    const j = await this._json('https://store.steampowered.com/api/appdetails?appids=620&filters=price_overview');
    const po = j && j['620'] && j['620'].data && j['620'].data.price_overview;
    const code = po && /^[A-Z]{3}$/.test(po.currency) ? po.currency : null;
    this.currency = { at: this.now(), code };
    return code;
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
