'use strict';
/*
 * Keeps the list of recently played titles (most recent first) for the Launch Recent action:
 * the same idea as the "recent games" list in Steam's tray menu.
 *
 * Play times come from Steam's own files (steam.js readLastPlayed). Steam doesn't always save
 * them the moment a game starts, so two more hints are layered on top:
 *   - the game Steam reports as running right now counts as played now;
 *   - a title launched from one of this plugin's buttons counts as played now.
 *
 * While any Launch Recent key is on screen the files are checked every few seconds (only their
 * modification times, unless something changed).
 */
const { readLastPlayed, lastPlayedSignature, runningAppId } = require('./steam.js');

const RESCAN_GAP_MS = 60 * 1000; // at most one library rescan a minute for titles we don't know

class RecentTracker {
  /**
   * @param {{load: function(boolean): Promise<{games: object[], ctx: object} | null>,
   *          onChange: function(object[]): void, now?: function(): number}} opts
   *   load(force): the library scan (force: scan again), onChange(list): called when the list changes
   */
  constructor(opts) {
    this.load = opts.load;
    this.onChange = opts.onChange;
    this.now = opts.now || (() => Date.now());
    this.max = opts.max || 10;
    this.list = [];          // [{ key, name, t, game }]
    this.sig = '';
    this.launched = new Map(); // key -> seconds, launched from our buttons
    this.running = { id: 0, since: 0 };
    this.lastRescan = 0;
    this.timer = null;
    this.busy = null;
  }

  start(intervalMs) {
    if (this.timer) return;
    this.timer = setInterval(() => { this.refresh(false); }, intervalMs || 5000);
    if (this.timer.unref) this.timer.unref();
    this.refresh(true);
  }

  stop() {
    clearInterval(this.timer);
    this.timer = null;
  }

  /** A title was just launched from one of our buttons. */
  noteLaunch(key) {
    this.launched.set(key, Math.floor(this.now() / 1000));
    return this.refresh(false);
  }

  /** Re-reads play times if anything changed (or always, with force). Resolves true if the list changed. */
  refresh(force) {
    if (this.busy) return this.busy.then(() => (force ? this.refresh(true) : false));
    this.busy = this._refresh(force).catch(() => false).finally(() => { this.busy = null; });
    return this.busy;
  }

  async _refresh(force) {
    let lib = await this.load(false);
    if (!lib || !lib.ctx) return this._set([]);
    const nowSec = Math.floor(this.now() / 1000);

    const running = await runningAppId(lib.ctx.root);
    if (running !== this.running.id) this.running = { id: running, since: running ? nowSec : 0 };

    const sig = lastPlayedSignature(lib.ctx) + '|' + this.running.id + '|' + [...this.launched.values()].join(',');
    if (!force && sig === this.sig) return false;
    this.sig = sig;

    const times = readLastPlayed(lib.ctx);
    const bump = (key, t) => { if (t > (times.get(key) || 0)) times.set(key, t); };
    for (const [key, t] of this.launched) bump(key, t);
    if (this.running.id) bump('s' + this.running.id, this.running.since);

    let byKey = new Map(lib.games.map((g) => [g.key, g]));
    // A title played after the last library scan that the scan doesn't know: probably just
    // installed. Scan again (not too often), so it can be named and shown.
    const scannedAt = lib.scannedAt || 0;
    const unknownNew = [...times].some(([key, t]) => !byKey.has(key) && t * 1000 > scannedAt);
    if (unknownNew && this.now() - this.lastRescan > RESCAN_GAP_MS) {
      this.lastRescan = this.now();
      const again = await this.load(true);
      if (again && again.ctx) { lib = again; byKey = new Map(lib.games.map((g) => [g.key, g])); }
    }

    const list = [...times]
      .map(([key, t]) => ({ key, t, game: byKey.get(key) }))
      // Only titles the library lists as installed (Proton, runtimes and other tools aren't in it).
      .filter((e) => e.game && e.game.installed)
      .sort((a, b) => b.t - a.t)
      .slice(0, this.max)
      .map((e) => ({ key: e.key, name: e.game.name, t: e.t, game: e.game }));
    return this._set(list);
  }

  _set(list) {
    const same = list.length === this.list.length && list.every((e, i) => e.key === this.list[i].key && e.name === this.list[i].name);
    this.list = list;
    if (!same) this.onChange(list);
    return !same;
  }
}

module.exports = { RecentTracker };
