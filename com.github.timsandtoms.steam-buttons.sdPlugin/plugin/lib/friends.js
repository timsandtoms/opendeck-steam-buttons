'use strict';
/*
 * Follows what chosen Steam friends are doing, for the Launch Friends action.
 *
 * Steam's servers are asked (with the person's own Web API key, lib/steamweb.js) every 30
 * seconds while a Launch Friends key is on screen, only about the friends those keys follow.
 * Steam doesn't say when a friend started a game, so "started" means "first seen playing it".
 */

const FRIENDS_TTL = 10 * 60 * 1000;
const OWNED_TTL = 30 * 60 * 1000;

class FriendsTracker {
  /**
   * @param {{web: object, apiKey: function(): string, steamId: function(): Promise<string|null>,
   *          onChange: function(): void, now?: function(): number}} opts
   */
  constructor(opts) {
    this.web = opts.web;
    this.apiKey = opts.apiKey;
    this.steamId = opts.steamId;
    this.onChange = opts.onChange;
    this.now = opts.now || (() => Date.now());
    this.watching = new Set();
    this.people = new Map(); // id -> { id, name, avatar, state, gameId, gameName, visible, gameSince, onlineSince }
    this.friendsCache = null; // { at, ids }
    this.ownedCache = null;   // { at, set }
    this.error = null;        // { code, message } of the last failed poll
    this.timer = null;
    this.busy = null;
  }

  /** The friends any Launch Friends key follows. */
  watch(ids) {
    const next = new Set(ids);
    const added = [...next].some((id) => !this.watching.has(id));
    this.watching = next;
    if (added && this.timer) this.poll();
  }

  start(ms) {
    if (this.timer) return;
    this.timer = setInterval(() => { this.poll(); }, ms || 30000);
    if (this.timer.unref) this.timer.unref();
    this.poll();
  }

  stop() { clearInterval(this.timer); this.timer = null; }

  /** Updates what the watched friends are doing. Resolves true if anything changed. */
  poll() {
    if (this.busy) return this.busy;
    this.busy = this._poll().finally(() => { this.busy = null; });
    return this.busy;
  }

  async _poll() {
    const ids = [...this.watching];
    if (!ids.length) return false;
    let got;
    try {
      got = await this.web.summaries(this.apiKey(), ids);
      this.error = null;
    } catch (e) {
      this.error = { code: e.code || 'error', message: e.message };
      return false;
    }
    return this._merge(got) && (this.onChange(), true);
  }

  _merge(got) {
    const t = this.now();
    let changed = false;
    for (const [id, p] of got) {
      const old = this.people.get(id);
      const playing = p.gameId || p.gameName ? p.gameId + '|' + p.gameName : '';
      const before = old ? (old.gameId || old.gameName ? old.gameId + '|' + old.gameName : '') : null;
      const rec = Object.assign({}, p, {
        gameSince: playing && playing === before ? old.gameSince : (playing ? t : 0),
        onlineSince: p.state > 0 ? (old && old.state > 0 ? old.onlineSince : t) : 0
      });
      if (!old || before !== playing || old.state !== p.state || old.name !== p.name || old.avatar !== p.avatar) changed = true;
      this.people.set(id, rec);
    }
    return changed;
  }

  /** All friends with their status, for the inspector's picker. */
  async friendList(force) {
    const key = this.apiKey();
    const me = await this.steamId();
    if (!me) { const e = new Error('Your Steam account wasn’t found on this computer.'); e.code = 'no_user'; throw e; }
    // A forced refresh (the panel's Refresh) still reuses a list fetched in the last 30 seconds.
    const age = this.friendsCache ? this.now() - this.friendsCache.at : Infinity;
    if (age > FRIENDS_TTL || (force && age > 30000)) {
      this.friendsCache = { at: this.now(), ids: await this.web.friendIds(key, me) };
    }
    const got = await this.web.summaries(key, this.friendsCache.ids);
    if (this._merge(got)) this.onChange();
    return this.friendsCache.ids.map((id) => this.people.get(id)).filter(Boolean);
  }

  /** App ids the person owns according to Steam (empty if Steam won't say). */
  async owned() {
    if (this.ownedCache && this.now() - this.ownedCache.at < OWNED_TTL) return this.ownedCache.set;
    let set = new Set();
    try {
      const me = await this.steamId();
      if (me) set = await this.web.ownedApps(this.apiKey(), me);
    } catch (e) { /* keep empty; local files still count */ }
    this.ownedCache = { at: this.now(), set };
    return set;
  }
}

/** Status order for "who to show when nobody is playing": online, then away, then busy. */
function statusRank(state) {
  if (state === 1 || state === 5 || state === 6) return 0;
  if (state === 3 || state === 4) return 1;
  if (state === 2) return 2;
  return 9;
}

module.exports = { FriendsTracker, statusRank };
