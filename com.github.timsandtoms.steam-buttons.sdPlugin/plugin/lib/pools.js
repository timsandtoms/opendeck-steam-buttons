'use strict';
/*
 * Game pools for the Pool Knob and Pool Display actions.
 *
 * A pool is a named list of games ("Multiplayer", "Singleplayer", ...). Pools live in the
 * plugin's global settings, so they exist on their own: removing a key doesn't remove its pool.
 * Each pool has a current pick that knobs move (in order or at random) and displays show; the
 * picks are kept in a small file so they survive restarts.
 */
const fs = require('fs');
const path = require('path');

const MAX_POOLS = 100;
const MAX_ITEMS = 500;
const HISTORY = 100;

/** The pools from global settings, cleaned up. */
function readPools(global) {
  const out = [];
  const seen = new Set();
  for (const p of (global && Array.isArray(global.pools) ? global.pools : []).slice(0, MAX_POOLS)) {
    if (!p || typeof p.id !== 'string' || !/^[a-z0-9]{1,24}$/i.test(p.id) || seen.has(p.id)) continue;
    seen.add(p.id);
    const keys = new Set();
    const items = (Array.isArray(p.items) ? p.items : []).filter((g) => {
      const ok = g && /^[scn]\d{1,10}$/.test(String(g.key)) && !keys.has(g.key);
      if (ok) keys.add(g.key);
      return ok;
    }).slice(0, MAX_ITEMS).map((g) => ({
      key: String(g.key), kind: g.kind === 'nonsteam' ? 'nonsteam' : 'steam', id: String(g.id || String(g.key).slice(1)), name: String(g.name || '')
    }));
    out.push({ id: p.id, name: String(p.name || 'Pool').slice(0, 60), items, sort: ['name', 'recent'].includes(p.sort) ? p.sort : 'manual' });
  }
  return out;
}

class PoolPicks {
  /**
   * @param {{file?: string, random?: function(): number, now?: function(): number}} [opts]
   */
  constructor(opts) {
    opts = opts || {};
    this.file = opts.file || null;
    this.random = opts.random || Math.random;
    this.now = opts.now || (() => Date.now());
    this.picks = new Map(); // pool id -> { key, history: [keys], pos, changedAt }
    this.saveTimer = null;
    this._load();
  }

  _load() {
    if (!this.file) return;
    try {
      const raw = JSON.parse(fs.readFileSync(this.file, 'utf8'));
      for (const [id, v] of Object.entries(raw || {})) {
        if (!v || typeof v.key !== 'string') continue;
        const history = Array.isArray(v.history) ? v.history.filter((k) => typeof k === 'string').slice(-HISTORY) : [];
        this.picks.set(id, { key: v.key, history, pos: Math.min(Number(v.pos) || 0, Math.max(0, history.length - 1)), changedAt: Number(v.changedAt) || 0 });
      }
    } catch (e) { /* none yet */ }
  }

  _save() {
    if (!this.file) return;
    clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      try {
        fs.mkdirSync(path.dirname(this.file), { recursive: true });
        const tmp = this.file + '.' + process.pid + '.tmp';
        fs.writeFileSync(tmp, JSON.stringify(Object.fromEntries(this.picks)));
        fs.renameSync(tmp, this.file);
      } catch (e) { /* picks still work this session */ }
    }, 1000);
    if (this.saveTimer.unref) this.saveTimer.unref();
  }

  /** The pool's games in the order the knob steps through them. */
  ordered(pool, lastPlayed) {
    const items = pool.items.slice();
    if (pool.sort === 'name') items.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }));
    else if (pool.sort === 'recent' && lastPlayed) items.sort((a, b) => (lastPlayed.get(b.key) || 0) - (lastPlayed.get(a.key) || 0));
    return items;
  }

  /** The current pick of a pool (its first game if nothing was picked yet, or the pick left the pool). */
  current(pool, lastPlayed) {
    const items = this.ordered(pool, lastPlayed);
    if (!items.length) return null;
    const st = this.picks.get(pool.id);
    const hit = st && items.find((g) => g.key === st.key);
    if (hit) return hit;
    // Nothing picked yet (or the pick left the pool): the first game becomes the pick, so that
    // reordering the pool later doesn't change what is shown.
    this.picks.set(pool.id, { key: items[0].key, history: [items[0].key], pos: 0, changedAt: st ? st.changedAt : 0 });
    this._save();
    return items[0];
  }

  changedAt(poolId) {
    const st = this.picks.get(poolId);
    return st ? st.changedAt : 0;
  }

  _set(pool, key, keepHistory) {
    const st = this.picks.get(pool.id) || { key: '', history: [], pos: -1, changedAt: 0 };
    st.key = key;
    if (!keepHistory) {
      st.history = st.history.slice(0, st.pos + 1);
      st.history.push(key);
      if (st.history.length > HISTORY) st.history.shift();
      st.pos = st.history.length - 1;
    }
    st.changedAt = this.now();
    this.picks.set(pool.id, st);
    this._save();
  }

  _randomOther(items, notKey) {
    if (items.length < 2) return items[0] || null;
    const others = items.filter((g) => g.key !== notKey);
    return others[Math.floor(this.random() * others.length)] || others[0];
  }

  /**
   * Turns the knob.
   * @param {'scroll'|'random'|'shuffle'} mode
   *   scroll  - step through the pool in order (wrapping round)
   *   random  - turning right picks a new random game; turning left goes back through earlier picks
   *   shuffle - every turn, either way, picks a new random game
   * @returns {object|null} the new pick
   */
  turn(pool, ticks, mode, lastPlayed) {
    const items = this.ordered(pool, lastPlayed);
    if (!items.length || !ticks) return this.current(pool, lastPlayed);
    const cur = this.current(pool, lastPlayed);
    if (!this.picks.has(pool.id)) this.picks.set(pool.id, { key: cur.key, history: [cur.key], pos: 0, changedAt: 0 });
    if (mode === 'scroll') {
      const i = items.findIndex((g) => g.key === cur.key);
      const n = items.length;
      const next = items[(((i + ticks) % n) + n) % n];
      this._set(pool, next.key, false);
      return next;
    }
    if (mode === 'shuffle' || ticks > 0) {
      let pick = cur;
      const steps = mode === 'shuffle' ? 1 : ticks;
      for (let i = 0; i < steps; i++) {
        const st = this.picks.get(pool.id);
        // Turning right after going back: step forward through the earlier picks again first.
        if (mode === 'random' && st && st.pos < st.history.length - 1) {
          st.pos++;
          const again = items.find((g) => g.key === st.history[st.pos]);
          if (again) { pick = again; this._set(pool, again.key, true); continue; }
        }
        pick = this._randomOther(items, pick.key);
        this._set(pool, pick.key, false);
      }
      return pick;
    }
    // random, turning left: back through earlier picks (a new random one once they run out)
    let pick = cur;
    for (let i = 0; i < -ticks; i++) {
      const st = this.picks.get(pool.id);
      if (st && st.pos > 0) {
        st.pos--;
        const back = items.find((g) => g.key === st.history[st.pos]);
        if (back) { pick = back; this._set(pool, back.key, true); continue; }
      }
      pick = this._randomOther(items, pick.key);
      const s2 = this.picks.get(pool.id) || { history: [] };
      this._set(pool, pick.key, true);
      const st2 = this.picks.get(pool.id);
      st2.history = [pick.key].concat(s2.history || []).slice(0, HISTORY);
      st2.pos = 0;
    }
    return pick;
  }

  /** Picks a random game (a knob press set to "random"). */
  shuffle(pool, lastPlayed) {
    const items = this.ordered(pool, lastPlayed);
    const pick = this._randomOther(items, (this.current(pool, lastPlayed) || {}).key);
    if (pick) this._set(pool, pick.key, false);
    return pick;
  }
}

function newPoolId() {
  return 'p' + Date.now().toString(36) + Math.floor(Math.random() * 1e6).toString(36);
}

module.exports = { readPools, PoolPicks, newPoolId, MAX_ITEMS };
