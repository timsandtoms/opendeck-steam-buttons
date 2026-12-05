'use strict';
/*
 * Saved per-game icons.
 *
 * Whenever a button's icon differs from the default (another built-in style, a custom crop,
 * SteamGridDB art), the finished icon is saved here as a picture, so the next button that gets
 * that game - from any action - starts with it. Setting a game back to the default deletes it.
 *
 * Files are named after the game so they are easy to find, e.g.
 *   Half-Life 2 (Steam 220).jpg
 *   My Emulator (non-Steam 2147483649).jpg
 * The part in brackets is what links a file to its game; the name before it is only for people.
 * Next to them, steam-buttons-icons.json remembers how each icon was made (style, crop,
 * SteamGridDB art) so it can be edited again later.
 *
 * Files may be replaced or deleted by hand: scan() notices and reports it.
 */
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');

const INDEX = 'steam-buttons-icons.json';
const FILE_RE = /\((Steam|non-Steam) (\d{1,10})\)\.(jpe?g|png)$/i;
const MAX_BYTES = 8 * 1024 * 1024;
const DATA_URL_RE = /^data:image\/(jpeg|png);base64,([A-Za-z0-9+/]+={0,2})$/;

/** Where plugin data normally goes for this user. */
function defaultIconDir() {
  const home = os.homedir();
  let base;
  if (process.platform === 'win32') base = process.env.APPDATA || path.join(home, 'AppData', 'Roaming');
  else if (process.platform === 'darwin') base = path.join(home, 'Library', 'Application Support');
  else base = process.env.XDG_DATA_HOME || path.join(home, '.local', 'share');
  return path.join(base, 'steam-buttons', 'icons');
}

/** 's220' / 'c220' -> 'steam:220', 'n2147483649' -> 'nonsteam:2147483649' (null for anything else) */
function iconId(key) {
  const m = /^([scn])(\d{1,10})$/.exec(String(key || ''));
  if (!m) return null;
  return (m[1] === 'n' ? 'nonsteam:' : 'steam:') + m[2];
}

function safeName(name) {
  let s = String(name || '').replace(/[<>:"/\\|?*\u0000-\u001f]/g, ' ').replace(/\s+/g, ' ').trim();
  s = s.replace(/[. ]+$/, '');
  if (s.length > 80) s = s.slice(0, 80).trim();
  return s || 'Untitled';
}

function fileNameFor(id, name, ext) {
  const [kind, num] = id.split(':');
  return safeName(name) + ' (' + (kind === 'nonsteam' ? 'non-Steam' : 'Steam') + ' ' + num + ').' + ext;
}

function sha1(buf) { return crypto.createHash('sha1').update(buf).digest('hex'); }

function cleanMeta(m) {
  const out = {};
  if (!m || typeof m !== 'object') return out;
  if (typeof m.iconStyle === 'string' && /^[a-z]{1,16}$/.test(m.iconStyle)) out.iconStyle = m.iconStyle;
  for (const k of ['crop', 'sgdb', 'sgdbGame']) {
    if (m[k] && typeof m[k] === 'object') {
      try {
        const s = JSON.stringify(m[k]);
        if (s.length < 4000) out[k] = JSON.parse(s);
      } catch (e) { /* skip */ }
    }
  }
  return out;
}

class IconStore {
  /**
   * @param {{dir?: string, onChange?: function(string, object|null): void}} opts
   *   onChange(id, entry): an icon was changed or deleted outside the plugin (entry null = deleted)
   */
  constructor(opts) {
    opts = opts || {};
    this.dir = opts.dir || defaultIconDir();
    this.onChange = opts.onChange || (() => {});
    this.index = new Map(); // id -> { id, file, name, meta, hash, size, mtime }
    this.loaded = false;
    this.busy = Promise.resolve();
  }

  /** Runs fn after any earlier store operation, so writes never overlap. */
  _queue(fn) {
    const run = this.busy.then(fn, fn);
    this.busy = run.catch(() => {});
    return run;
  }

  _load() {
    if (this.loaded) return;
    this.loaded = true;
    this.index.clear();
    try {
      const raw = JSON.parse(fs.readFileSync(path.join(this.dir, INDEX), 'utf8'));
      for (const e of Object.values((raw && raw.icons) || {})) {
        if (!e || !iconIdOk(e.id) || typeof e.file !== 'string' || !FILE_RE.test(e.file) || path.basename(e.file) !== e.file) continue;
        this.index.set(e.id, { id: e.id, file: e.file, name: String(e.name || ''), meta: cleanMeta(e.meta), hash: String(e.hash || ''), size: Number(e.size) || 0, mtime: Number(e.mtime) || 0, updated: Number(e.updated) || 0 });
      }
    } catch (e) { /* no index yet */ }
  }

  _writeIndex() {
    const icons = {};
    for (const [id, e] of this.index) icons[id] = e;
    fs.mkdirSync(this.dir, { recursive: true });
    const tmp = path.join(this.dir, INDEX + '.' + process.pid + '.tmp');
    fs.writeFileSync(tmp, JSON.stringify({ version: 1, icons }, null, 1));
    fs.renameSync(tmp, path.join(this.dir, INDEX));
  }

  has(id) { this._load(); return this.index.has(id); }

  get(id) { this._load(); return this.index.get(id) || null; }

  count() { this._load(); return this.index.size; }

  /** @returns {Promise<string|null>} the icon as a data URL */
  async readDataUrl(id) {
    const e = this.get(id);
    if (!e) return null;
    try {
      const buf = await fs.promises.readFile(path.join(this.dir, e.file));
      if (buf.length > MAX_BYTES) return null;
      const png = buf[0] === 0x89;
      return 'data:image/' + (png ? 'png' : 'jpeg') + ';base64,' + buf.toString('base64');
    } catch (err) { return null; }
  }

  /** Raw bytes, for icons that need scaling (files replaced by hand). */
  async readBuffer(id) {
    const e = this.get(id);
    if (!e) return null;
    try { return await fs.promises.readFile(path.join(this.dir, e.file)); } catch (err) { return null; }
  }

  /**
   * Saves (or replaces) a game's icon. Resolves true if anything changed.
   * @param {string} id iconId()
   * @param {string} name the game's name, for the file name
   * @param {string} dataUrl JPEG or PNG data URL
   * @param {object} meta how it was made: { iconStyle, crop, sgdb, sgdbGame }
   */
  save(id, name, dataUrl, meta) {
    return this._queue(async () => {
      this._load();
      const m = iconIdOk(id) && DATA_URL_RE.exec(String(dataUrl || ''));
      if (!m) return false;
      const buf = Buffer.from(m[2], 'base64');
      if (!buf.length || buf.length > MAX_BYTES) return false;
      const ext = m[1] === 'png' ? 'png' : 'jpg';
      const hash = sha1(buf);
      const clean = cleanMeta(meta);
      const old = this.index.get(id);
      const file = fileNameFor(id, name, ext);
      if (old && old.hash === hash && old.file === file && JSON.stringify(old.meta) === JSON.stringify(clean)) return false;
      await fs.promises.mkdir(this.dir, { recursive: true });
      const tmp = path.join(this.dir, '.' + file + '.' + process.pid + '.tmp');
      await fs.promises.writeFile(tmp, buf);
      await fs.promises.rename(tmp, path.join(this.dir, file));
      if (old && old.file !== file) await fs.promises.unlink(path.join(this.dir, old.file)).catch(() => {});
      const st = await fs.promises.stat(path.join(this.dir, file));
      this.index.set(id, { id, file, name: String(name || ''), meta: clean, hash, size: st.size, mtime: st.mtimeMs, updated: Date.now() });
      this._writeIndex();
      return true;
    });
  }

  /** Deletes a game's saved icon. Resolves true if there was one. */
  remove(id) {
    return this._queue(async () => {
      this._load();
      const old = this.index.get(id);
      if (!old) return false;
      this.index.delete(id);
      await fs.promises.unlink(path.join(this.dir, old.file)).catch(() => {});
      this._writeIndex();
      return true;
    });
  }

  /**
   * Looks for icons replaced, added or deleted by hand since the last look, and reports each
   * through onChange. Cheap when nothing changed (one directory listing and a stat per icon).
   */
  scan() {
    return this._queue(async () => {
      this._load();
      let names;
      try { names = await fs.promises.readdir(this.dir); } catch (e) { names = []; }
      const seen = new Set();
      const changed = [];
      for (const fileName of names) {
        const fm = FILE_RE.exec(fileName);
        if (!fm || fileName.charAt(0) === '.') continue;
        const id = (fm[1].toLowerCase() === 'non-steam' ? 'nonsteam:' : 'steam:') + Number(fm[2]);
        if (seen.has(id)) continue; // two files for one game: the first one listed counts
        let st;
        try { st = await fs.promises.stat(path.join(this.dir, fileName)); } catch (e) { continue; }
        if (!st.isFile() || st.size > MAX_BYTES) continue;
        seen.add(id);
        const old = this.index.get(id);
        if (old && old.file === fileName && old.size === st.size && Math.abs(old.mtime - st.mtimeMs) < 1) continue;
        const buf = await fs.promises.readFile(path.join(this.dir, fileName)).catch(() => null);
        if (!buf) continue;
        const hash = sha1(buf);
        if (old && old.hash === hash) {
          // Same picture (renamed or touched): just remember the new file details.
          this.index.set(id, Object.assign({}, old, { file: fileName, size: st.size, mtime: st.mtimeMs }));
          changed.push(null);
          continue;
        }
        const name = fileName.replace(FILE_RE, '').trim();
        // A picture put here by hand: shown as-is, with no crop or SteamGridDB details.
        this.index.set(id, { id, file: fileName, name, meta: { iconStyle: 'saved' }, hash, size: st.size, mtime: st.mtimeMs, updated: Date.now() });
        changed.push(id);
      }
      for (const id of [...this.index.keys()]) {
        if (!seen.has(id)) { this.index.delete(id); changed.push(id); }
      }
      if (changed.length) {
        try { this._writeIndex(); } catch (e) { /* read-only folder: keep going */ }
        for (const id of changed) if (id) this.onChange(id, this.index.get(id) || null);
      }
      return changed.filter(Boolean).length;
    });
  }

  /**
   * Switches to another folder. With move, this folder's icons (and index) are moved there first;
   * icons already in the new folder are kept, and win over moved ones for the same game.
   * @returns {Promise<{moved: number, failed: number}>}
   */
  changeDir(newDir, move) {
    return this._queue(async () => {
      this._load();
      const from = this.dir;
      const to = path.resolve(newDir || defaultIconDir());
      let moved = 0, failed = 0;
      if (path.resolve(from) === to) return { moved, failed };
      if (move && this.index.size) {
        await fs.promises.mkdir(to, { recursive: true });
        const target = new IconStore({ dir: to });
        target._load();
        for (const [id, e] of this.index) {
          if (target.index.has(id)) continue;
          try {
            const src = path.join(from, e.file), dst = path.join(to, e.file);
            await fs.promises.copyFile(src, dst);
            const st = await fs.promises.stat(dst);
            target.index.set(id, Object.assign({}, e, { size: st.size, mtime: st.mtimeMs }));
            await fs.promises.unlink(src).catch(() => {});
            moved++;
          } catch (err) { failed++; }
        }
        target._writeIndex();
        if (!failed) {
          await fs.promises.unlink(path.join(from, INDEX)).catch(() => {});
          await fs.promises.rmdir(from).catch(() => {}); // only if now empty
        } else {
          for (const id of target.index.keys()) this.index.delete(id);
          try { this._writeIndex(); } catch (e) { /* ignore */ }
        }
      }
      this.dir = to;
      this.loaded = false;
      this._load();
      return { moved, failed };
    });
  }
}

function iconIdOk(id) { return typeof id === 'string' && /^(steam|nonsteam):\d{1,10}$/.test(id); }

module.exports = { IconStore, iconId, defaultIconDir, fileNameFor, safeName };
