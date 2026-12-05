'use strict';
/*
 * Steam Buttons - plugin backend.
 * Speaks the Stream Deck plugin protocol (as implemented by OpenDeck).
 *
 *   node index.js -port <n> -pluginUUID <id> -registerEvent <name> -info <json>
 */
const WebSocket = require('ws');
const SteamUrl = require('../shared/url-tools.js');
const { scanLibrary, lookupApp } = require('./lib/steam.js');
const { ArtService, ImageServer } = require('./lib/images.js');
const { openSteamUrl } = require('./lib/opener.js');
const { SteamGridDb } = require('./lib/steamgriddb.js');
const { RecentTracker } = require('./lib/recent.js');
const { makeKeyIcon } = require('./lib/keyicon.js');
const { IconStore, iconId, defaultIconDir } = require('./lib/iconstore.js');

const LAUNCH_ACTION = 'com.github.timsandtoms.steam-buttons.launch';
const RECENT_ACTION = 'com.github.timsandtoms.steam-buttons.recent';
const RECENT_MAX = 50;
const BUILT_IN_STYLES = ['cover', 'fit', 'icon'];

// ------------------------------------------------------------------ args

function parseArgs(argv) {
  const out = {};
  for (let i = 2; i < argv.length; i += 2) out[String(argv[i]).replace(/^-+/, '')] = argv[i + 1];
  return out;
}

const args = parseArgs(process.argv);
const PORT = args.port;
const PLUGIN_UUID = args.pluginUUID;
const REGISTER_EVENT = args.registerEvent;

process.on('uncaughtException', (e) => log('uncaughtException: ' + (e && e.stack || e)));
process.on('unhandledRejection', (e) => log('unhandledRejection: ' + (e && e.stack || e)));

let ws = null;
function send(obj) {
  if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(obj));
}
function log(msg) {
  console.error('[steam-buttons] ' + msg);
  try { send({ event: 'logMessage', payload: { message: String(msg) } }); } catch (e) { /* ignore */ }
}

// -------------------------------------------------------- library service

const art = new ArtService();
const sgdb = new SteamGridDb();
const imageServer = new ImageServer(art, sgdb);
let library = { key: '', data: null, ctx: null, games: null, at: 0 };
let scanning = null;

/**
 * The scan result is kept for the whole session (as long as this process runs).
 * It is only redone when the inspector asks for a refresh or the Steam folder
 * changes.
 */
async function getLibrary(options, force) {
  const key = JSON.stringify([options.steamPath || '']);
  if (!force && library.data && library.key === key) return Object.assign({}, library.data, { cached: true });
  if (scanning && scanning.key === key) return scanning.promise;

  const promise = (async () => {
    const t0 = Date.now();
    const result = await scanLibrary(options);
    const byKey = new Map(result.games.map((g) => [g.key, g]));
    art.setLibrary(byKey, result.ctx);
    const payload = {
      games: result.games.map((g) => ({ key: g.key, kind: g.kind, id: g.id, name: g.name, installed: g.installed })),
      meta: Object.assign({ scanMs: Date.now() - t0, scannedAt: new Date().toISOString() }, result.meta)
    };
    library = { key, data: payload, ctx: result.ctx, games: result.games, at: t0 };
    log('Scanned Steam library: ' + payload.games.length + ' entries in ' + payload.meta.scanMs + ' ms');
    return Object.assign({}, payload, { cached: false });
  })();
  scanning = { key, promise };
  try { return await promise; } finally { if (scanning && scanning.promise === promise) scanning = null; }
}

// Custom AppIDs the user typed in (not part of the scan cache).
function registerCustom(id, name) {
  const appid = Number(id);
  if (!/^\d{1,10}$/.test(String(id)) || !(appid > 0 && appid <= 4294967295)) return null;
  const game = { key: 'c' + appid, kind: 'steam', id: String(appid), appid, name: name || '', installed: false, custom: true };
  art.addExtra(game);
  return game;
}

/** A plain game record the inspector and URL helpers understand. */
function publicGame(g) {
  return g ? { key: g.key, kind: g.kind, id: String(g.id), name: g.name, installed: !!g.installed } : null;
}

// --------------------------------------------------------- global settings

let globalSettings = {};
// The Steam folder is a global setting: wait (briefly) for it before the first scan.
let globalArrived;
const globalReady = new Promise((resolve) => { globalArrived = resolve; });
setTimeout(() => globalArrived(), 1500).unref();

function libraryOptions() {
  return { steamPath: String(globalSettings.steamPath || '') };
}

function defaultStyle() {
  return BUILT_IN_STYLES.includes(globalSettings.iconStyle) ? globalSettings.iconStyle : 'cover';
}

function iconDir() {
  const v = String(globalSettings.iconFolder || '').trim();
  return v || defaultIconDir();
}

// ---------------------------------------------------------- key contexts

/**
 * context -> {
 *   action, settings, appliedIcon, visible,
 *   panelOpen   (its inspector is showing: dynamic keys hold still while it is),
 *   shown       (dynamic keys: what is on the key now)
 * }
 */
const contexts = new Map();

/**
 * context -> custom AppID that key uses. OpenDeck only reports keys that are on screen,
 * and can't tell "removed" from "scrolled away", so entries are kept for the session.
 */
const customInUse = new Map();

function noteAssignment(context, settings) {
  const k = settings && settings.selected && String(settings.selected.key || '');
  if (k && k[0] === 'c') customInUse.set(context, k.slice(1));
  else customInUse.delete(context);
}

function applyIcon(context, force) {
  const c = contexts.get(context);
  if (!c) return;
  const icon = (c.settings && c.settings.icon) || '';
  if (!force && c.appliedIcon === icon) return;
  const hadIcon = !!c.appliedIcon;
  c.appliedIcon = icon;
  if (icon) {
    send({ event: 'setImage', context, payload: { image: icon, target: 0 } });
  } else if (hadIcon) {
    // We set an icon earlier and it has been removed: hand the key back to its default image.
    // A key that never had a plugin icon is left alone so an icon chosen in OpenDeck survives.
    send({ event: 'setImage', context, payload: { target: 0 } });
  }
}

async function openUrlForKey(context, url) {
  const ok = await openSteamUrl(url);
  if (!ok) {
    // Last resort: let the host application open it.
    log('No OS launcher accepted ' + url + '; asking the host to open it');
    send({ event: 'openUrl', payload: { url } });
  }
  send({ event: 'showOk', context });
}

async function onKeyDown(msg) {
  const context = msg.context;
  const provider = PROVIDERS[msg.action];
  if (provider) { onDynamicKeyDown(msg, provider); return; }
  const cached = contexts.get(context);
  const fromEvent = msg.payload && msg.payload.settings;
  const settings = fromEvent && fromEvent.url ? fromEvent : (cached && cached.settings) || fromEvent || {};
  const url = SteamUrl.normalizeForOpen(settings.url);
  if (!url) {
    log('Key pressed without a valid steam:// URL: ' + JSON.stringify(settings.url || ''));
    send({ event: 'showAlert', context });
    return;
  }
  await openUrlForKey(context, url);
  // Launch Recent keys move a game launched here to the top straight away.
  if (settings.selected && settings.selected.key && dynamicContexts(RECENT_ACTION).length) recent.noteLaunch(String(settings.selected.key));
}

// ----------------------------------------------------- saved game icons

/*
 * Every icon that differs from the default is saved per game (lib/iconstore.js), and a game
 * assigned to a button later starts from it. When a saved icon changes - edited on another
 * button, or the file replaced by hand - every button showing that game follows.
 */
const store = new IconStore({
  dir: iconDir(),
  onChange: (id) => { syncGame(id, null); }
});
let storeMoving = false;

/** True if these icon settings differ from the default. */
function isCustomIcon(s) {
  const style = s && s.iconStyle;
  if (!style) return false;
  if (style === 'custom' || style === 'sgdb' || style === 'saved') return true;
  return style !== defaultStyle();
}

function iconSig(s) {
  s = s || {};
  return JSON.stringify([s.icon || '', s.iconStyle || '', s.crop || null, s.sgdb || null]);
}

function metaOf(s) {
  const m = { iconStyle: s.iconStyle };
  if (s.crop) m.crop = s.crop;
  if (s.sgdb) m.sgdb = s.sgdb;
  if (s.sgdbGame) m.sgdbGame = s.sgdbGame;
  return m;
}

/** A game's default icon (the default style, made here), or '' when it has no artwork. */
const defaultIcons = new Map(); // "key|style" -> data URL or ''
async function defaultIcon(key, style) {
  style = BUILT_IN_STYLES.includes(style) ? style : defaultStyle();
  const ck = key + '|' + style;
  if (defaultIcons.has(ck)) return defaultIcons.get(ck);
  let icon = '';
  try {
    const r = await art.resolve(key, style === 'icon' ? 'icon' : 'portrait');
    icon = (r && makeKeyIcon(r.data, r.mime, style)) || '';
  } catch (e) { log('Icon for ' + key + ' failed: ' + (e && e.message || e)); }
  if (defaultIcons.size > 200) defaultIcons.delete(defaultIcons.keys().next().value);
  defaultIcons.set(ck, icon);
  return icon;
}

/** The saved icon as something setImage can show (files replaced by hand are scaled to fit). */
async function storedIcon(id) {
  const e = store.get(id);
  if (!e) return '';
  if (e.meta && e.meta.iconStyle === 'saved') {
    const buf = await store.readBuffer(id);
    return (buf && makeKeyIcon(buf, buf[0] === 0x89 ? 'image/png' : 'image/jpeg', 'cover')) || '';
  }
  return (await store.readDataUrl(id)) || '';
}

/** The icon settings a button gets for this game: the saved ones, or null when there are none. */
async function storedIconSettings(key) {
  const id = iconId(key);
  const e = id && store.get(id);
  if (!e) return null;
  const icon = await storedIcon(id);
  if (!icon) return null;
  return Object.assign({ icon }, e.meta, { iconStyle: (e.meta && e.meta.iconStyle) || 'saved' });
}

/** What any key shows for a game: its saved icon, else the default-style icon. */
async function gameIcon(key) {
  const id = iconId(key);
  if (id && store.has(id)) {
    const icon = await storedIcon(id);
    if (icon) return icon;
  }
  return defaultIcon(key, defaultStyle());
}

/**
 * A Launch button's icon settings changed. Save non-default icons; forget the saved icon when
 * the button was explicitly set back to the default. Then bring other buttons along.
 */
async function onLaunchIconChange(context, before, after) {
  const sel = after && after.selected;
  const id = sel && iconId(sel.key);
  if (!id || iconSig(before) === iconSig(after)) return;
  const sameGame = !!(before && before.selected && before.selected.key === sel.key);
  let changed = false;
  if (isCustomIcon(after) && after.icon) {
    changed = await store.save(id, sel.name, after.icon, metaOf(after));
  } else if (sameGame && isCustomIcon(before)) {
    changed = await store.remove(id);
  }
  if (changed) syncGame(id, context);
}

/**
 * A game's saved icon changed (or was deleted): update every button showing it, except `except`
 * (the button the change came from).
 */
async function syncGame(id, except) {
  const entry = store.get(id);
  const stored = entry ? await storedIcon(id) : '';
  for (const [context, c] of contexts) {
    if (context === except) continue;
    if (c.action === LAUNCH_ACTION) {
      const sel = c.settings && c.settings.selected;
      if (!sel || iconId(sel.key) !== id) continue;
      const s = Object.assign({}, c.settings);
      delete s.crop; delete s.sgdb; delete s.sgdbGame;
      if (entry && stored) {
        Object.assign(s, JSON.parse(JSON.stringify(entry.meta || {})), { icon: stored, iconSyncedAt: entry.updated || Date.now() });
        if (!s.iconStyle) s.iconStyle = 'saved';
      } else if (isCustomIcon(c.settings)) {
        s.iconStyle = defaultStyle();
        s.icon = await defaultIcon(sel.key, s.iconStyle);
      } else continue;
      if (iconSig(s) === iconSig(c.settings)) continue;
      c.settings = s;
      send({ event: 'setSettings', context, payload: s });
      applyIcon(context, false);
    } else if (PROVIDERS[c.action] && c.shown && iconId(c.shown.key) === id) {
      renderDynamic(context, true);
    }
  }
}

let storeTimer = setInterval(() => { if (!storeMoving) store.scan().catch(() => {}); }, 10000);
if (storeTimer.unref) storeTimer.unref();

// --------------------------------------------------- dynamic-game keys

/*
 * Some actions decide their game by themselves (Launch Recent: the Nth most recently played).
 * They share this machinery:
 *   provider.entry(context, c) -> the game record to show now, or null
 *   their key shows the game's saved icon, else its default-style icon;
 *   while the key's inspector is open, the key holds its game so the icon can be edited, and
 *   catches up when the inspector closes.
 */

const recent = new RecentTracker({
  load: async (force) => {
    await globalReady;
    try { await getLibrary(libraryOptions(), force); } catch (e) { return null; }
    return library.ctx ? { games: library.games, ctx: library.ctx, scannedAt: library.at } : null;
  },
  max: RECENT_MAX,
  onChange: () => {
    for (const context of dynamicContexts(RECENT_ACTION)) {
      renderDynamic(context);
      send({ event: 'sendToPropertyInspector', action: RECENT_ACTION, context, payload: { event: 'slotChanged' } });
    }
  }
});

function recentRank(settings) {
  const n = Math.round(Number(settings && settings.rank) || 1);
  return Math.min(RECENT_MAX, Math.max(1, n));
}

const PROVIDERS = {
  [RECENT_ACTION]: {
    entry: (context, c) => {
      const e = recent.list[recentRank(c.settings) - 1];
      return e ? publicGame(e.game) : null;
    },
    launchUrl: (game) => SteamUrl.forGame(game, globalSettings.defaultMethod || 'run'),
    afterLaunch: (game) => recent.noteLaunch(game.key),
    beforeKeyDown: () => recent.refresh(false),
    activate: () => recent.start(5000),
    deactivate: () => recent.stop()
  }
};

function dynamicContexts(action) {
  return [...contexts].filter(([, c]) => c.action === action && c.visible).map(([k]) => k);
}

function syncProviderPolling(action) {
  const p = PROVIDERS[action];
  if (!p) return;
  if (dynamicContexts(action).length) p.activate(); else p.deactivate();
}

/** The game this dynamic key shows now (its held game while its inspector is open). */
function dynamicGame(context) {
  const c = contexts.get(context);
  const p = c && PROVIDERS[c.action];
  if (!p) return null;
  if (c.panelOpen && c.held !== undefined) return c.held;
  return p.entry(context, c);
}

/** Puts the key's current game (icon and, if wanted, name) on it. */
async function renderDynamic(context, force) {
  const c = contexts.get(context);
  if (!c || !PROVIDERS[c.action]) return;
  const game = dynamicGame(context);
  const want = game ? game.key : '';
  const showName = !!(c.settings && c.settings.showName);
  if (force || !c.shown || c.shown.key !== want) {
    c.shown = { key: want };
    const icon = game ? await gameIcon(game.key) : '';
    if (contexts.get(context) !== c || !c.shown || c.shown.key !== want) return; // changed meanwhile
    send({ event: 'setImage', context, payload: icon ? { image: icon, target: 0 } : { target: 0 } });
  }
  // The title is only touched when "Show the game's name" is on (or was just turned off),
  // so a title typed into OpenDeck is left alone otherwise.
  const title = showName ? (game ? game.name : '') : null;
  if (title !== null && (force || title !== c.title)) send({ event: 'setTitle', context, payload: { title, target: 0 } });
  else if (title === null && c.title) send({ event: 'setTitle', context, payload: { title: '', target: 0 } });
  c.title = title;
}

async function onDynamicKeyDown(msg, provider) {
  const c = contexts.get(msg.context);
  if (provider.beforeKeyDown) await provider.beforeKeyDown();
  const game = dynamicGame(msg.context);
  const url = game && SteamUrl.normalizeForOpen(provider.launchUrl(game, c));
  if (!url) { send({ event: 'showAlert', context: msg.context }); return; }
  await openUrlForKey(msg.context, url);
  if (provider.afterLaunch) provider.afterLaunch(game);
}

/** The inspector of a dynamic key opened: hold the key on its current game. */
function holdDynamic(context) {
  const c = contexts.get(context);
  if (!c || !PROVIDERS[c.action]) return;
  if (!c.panelOpen) {
    c.panelOpen = true;
    c.held = PROVIDERS[c.action].entry(context, c);
  }
}

/** It closed (or another key's inspector took over): catch up. */
function releaseDynamic(context) {
  const c = contexts.get(context);
  if (!c || !c.panelOpen) return;
  c.panelOpen = false;
  delete c.held;
  renderDynamic(context);
}

/** What the dynamic key's inspector needs: the game it shows and that game's icon settings. */
async function slotState(context) {
  const c = contexts.get(context);
  const game = dynamicGame(context);
  let icon = null;
  if (game) {
    icon = await storedIconSettings(game.key);
    if (!icon) icon = { iconStyle: defaultStyle(), icon: await defaultIcon(game.key, defaultStyle()) };
  }
  const out = { event: 'slotState', game, iconSettings: icon, held: !!(c && c.panelOpen) };
  if (c && c.action === RECENT_ACTION) {
    out.items = recent.list.map((e) => ({ key: e.key, name: e.name, t: e.t }));
    out.steamFound = !!library.ctx;
  }
  return out;
}

/** A dynamic key's inspector edited its game's icon. */
async function saveGameIcon(p) {
  const game = p.game || {};
  const id = iconId(game.key);
  const s = p.settings || {};
  if (!id) return;
  let changed = false;
  if (isCustomIcon(s) && s.icon) changed = await store.save(id, String(game.name || ''), s.icon, metaOf(s));
  else changed = await store.remove(id);
  if (changed) syncGame(id, null);
}

// ------------------------------------------------- global settings arrive

function onGlobalSettings(settings) {
  const before = globalSettings;
  globalSettings = settings || {};
  globalArrived();
  art.allowCdn = globalSettings.cdn !== false;
  if (!storeMoving && require('path').resolve(iconDir()) !== require('path').resolve(store.dir)) {
    store.changeDir(iconDir(), false).then(() => { for (const id of storeIdsInUse()) syncGame(id, null); });
  }
  const restyle = (before.iconStyle || 'cover') !== (globalSettings.iconStyle || 'cover');
  if (String(before.steamPath || '') !== String(globalSettings.steamPath || '')) {
    defaultIcons.clear();
    recent.refresh(true).then(() => { for (const k of dynamicContexts(RECENT_ACTION)) renderDynamic(k, true); });
  } else if (restyle) {
    for (const action of Object.keys(PROVIDERS)) for (const k of dynamicContexts(action)) renderDynamic(k, true);
  }
}

function storeIdsInUse() {
  const ids = new Set();
  for (const c of contexts.values()) {
    const key = (c.settings && c.settings.selected && c.settings.selected.key) || (c.shown && c.shown.key);
    const id = key && iconId(key);
    if (id) ids.add(id);
  }
  return ids;
}

// ------------------------------------------------- property inspector I/O

function toInspector(msg, payload) {
  send({ event: 'sendToPropertyInspector', action: msg.action, context: msg.context, payload });
}

async function onSendToPlugin(msg) {
  const p = msg.payload || {};
  try {
    if (p.cmd === 'library') {
      const options = p.options || {};
      art.allowCdn = options.cdn !== false;
      (options.customApps || []).forEach((c) => registerCustom(c.id, c.name));
      const base = await imageServer.start();
      const data = await getLibrary(options, !!p.refresh);
      toInspector(msg, Object.assign({ event: 'library', requestId: p.requestId, base }, data));
    } else if (p.cmd === 'custom') {
      const options = p.options || {};
      art.allowCdn = options.cdn !== false;
      const game = registerCustom(p.id, '');
      if (!game) { toInspector(msg, { event: 'custom', id: String(p.id), invalid: true }); return; }
      const info = await lookupApp(game.appid, { steamPath: options.steamPath, online: options.cdn !== false });
      game.name = info.name || '';
      const hasArt = !!(await art.resolve(game.key, 'thumb'));
      toInspector(msg, { event: 'custom', id: game.id, name: info.name, hasArt });
    } else if (p.cmd === 'customInUse') {
      toInspector(msg, { event: 'customInUse', ids: [...new Set(customInUse.values())] });
    } else if (p.cmd === 'sgdbGame') {
      // SteamGridDB's record for this title: by Steam app id when there is one, else by name.
      let game = null;
      if (p.steamAppId) game = await sgdb.gameForSteamApp(p.key, p.steamAppId);
      if (!game && p.name) {
        const found = await sgdb.search(p.key, String(p.name));
        game = found[0] ? { id: found[0].id, name: found[0].name } : null;
      }
      toInspector(msg, { event: 'sgdbGame', requestId: p.requestId, game });
    } else if (p.cmd === 'sgdbSearch') {
      toInspector(msg, { event: 'sgdbSearch', requestId: p.requestId, results: await sgdb.search(p.key, String(p.term || '')) });
    } else if (p.cmd === 'sgdbAssets') {
      const base = await imageServer.start();
      const page = await sgdb.assets(p.key, {
        gameId: p.gameId, type: p.type, styles: p.styles, dimensions: p.dimensions,
        page: p.page, nsfw: !!p.nsfw, humor: !!p.humor
      });
      toInspector(msg, Object.assign({ event: 'sgdbAssets', requestId: p.requestId, base }, page));
    } else if (p.cmd === 'sgdbImage') {
      toInspector(msg, { event: 'sgdbImage', url: p.url, dataUrl: await sgdb.imageDataUrl(String(p.url || '')) });
    } else if (p.cmd === 'image') {
      const dataUrl = await art.resolveDataUrl(String(p.key), String(p.kind));
      toInspector(msg, { event: 'image', key: p.key, kind: p.kind, dataUrl });
    } else if (p.cmd === 'storedIcon') {
      toInspector(msg, { event: 'storedIcon', key: p.key, requestId: p.requestId, entry: await storedIconSettings(String(p.key || '')) });
    } else if (p.cmd === 'slotState') {
      const c = contexts.get(msg.context);
      if (c && c.action === RECENT_ACTION && p.refresh) await recent.refresh(true);
      else if (c && c.action === RECENT_ACTION && !recent.timer) await recent.refresh(false);
      toInspector(msg, Object.assign({ requestId: p.requestId }, await slotState(msg.context)));
    } else if (p.cmd === 'saveGameIcon') {
      await saveGameIcon(p);
    } else if (p.cmd === 'iconFolderInfo') {
      const path = require('path');
      const target = String(p.path || '').trim() || defaultIconDir();
      const other = new IconStore({ dir: target });
      toInspector(msg, {
        event: 'iconFolderInfo', requestId: p.requestId, current: store.dir, defaultDir: defaultIconDir(),
        target: path.resolve(target), same: path.resolve(target) === path.resolve(store.dir),
        count: store.count(), targetCount: other.count()
      });
    } else if (p.cmd === 'iconFolderMove') {
      storeMoving = true;
      let r;
      try { r = await store.changeDir(String(p.path || '').trim() || defaultIconDir(), !!p.move); } finally { storeMoving = false; }
      toInspector(msg, Object.assign({ event: 'iconFolderMoved', requestId: p.requestId, dir: store.dir }, r));
      for (const id of storeIdsInUse()) syncGame(id, null);
    }
  } catch (e) {
    log('sendToPlugin ' + p.cmd + ' failed: ' + (e && e.stack || e));
    toInspector(msg, { event: 'error', cmd: p.cmd, requestId: p.requestId, code: e && e.code, message: String(e && e.message || e) });
  }
}

// ------------------------------------------------------------- key events

function onWillAppear(msg) {
  const settings = (msg.payload && msg.payload.settings) || {};
  const prev = contexts.get(msg.context);
  const c = { action: msg.action, settings, appliedIcon: null, visible: true, panelOpen: !!(prev && prev.panelOpen), held: prev && prev.held };
  if (c.held === undefined) delete c.held;
  contexts.set(msg.context, c);
  if (PROVIDERS[msg.action]) {
    syncProviderPolling(msg.action);
    renderDynamic(msg.context, true);
    return;
  }
  noteAssignment(msg.context, settings);
  applyIcon(msg.context, true);
  const sel = settings.selected;
  const id = sel && iconId(sel.key);
  const entry = id && store.get(id);
  // A button that follows its game's saved icon, and missed a change while it was off screen.
  if (entry && settings.iconSyncedAt && (entry.updated || 0) > settings.iconSyncedAt) { syncGame(id, null); return; }
  // Buttons from before icons were saved per game: their custom icon becomes the saved one,
  // unless another button already saved one for that game.
  if (id && isCustomIcon(settings) && settings.icon && !entry) store.save(id, sel.name, settings.icon, metaOf(settings)).catch(() => {});
}

function onDidReceiveSettings(msg) {
  const prev = contexts.get(msg.context);
  const c = prev || { action: msg.action, appliedIcon: null, visible: false };
  const before = c.settings;
  c.settings = (msg.payload && msg.payload.settings) || {};
  contexts.set(msg.context, c);
  if (PROVIDERS[c.action]) {
    // A new slot picked while the panel is open: hold the game now in that slot instead.
    if (c.panelOpen) {
      const now = PROVIDERS[c.action].entry(msg.context, c);
      if ((now ? now.key : '') !== (c.held ? c.held.key : '')) {
        c.held = now;
        toInspector(msg, { event: 'slotChanged' });
      }
    }
    renderDynamic(msg.context);
    return;
  }
  noteAssignment(msg.context, c.settings);
  applyIcon(msg.context, false);
  onLaunchIconChange(msg.context, before, c.settings).catch((e) => log('Saving the icon failed: ' + (e && e.message || e)));
}

// ------------------------------------------------------------------ main

let panelContext = null; // the key whose inspector is showing

function connect() {
  ws = new WebSocket('ws://127.0.0.1:' + PORT);
  ws.on('open', () => {
    send({ event: REGISTER_EVENT, uuid: PLUGIN_UUID });
    send({ event: 'getGlobalSettings', context: PLUGIN_UUID });
  });
  ws.on('close', () => process.exit(0));
  ws.on('error', (e) => { console.error('websocket error', e && e.message); });
  ws.on('message', (raw) => {
    let msg;
    try { msg = JSON.parse(String(raw)); } catch (e) { return; }
    switch (msg.event) {
      case 'willAppear':
        onWillAppear(msg);
        break;
      case 'willDisappear': {
        const c = contexts.get(msg.context);
        contexts.delete(msg.context);
        if (panelContext === msg.context) panelContext = null;
        if (c && PROVIDERS[c.action]) syncProviderPolling(c.action);
        break;
      }
      case 'didReceiveSettings':
        onDidReceiveSettings(msg);
        break;
      case 'didReceiveGlobalSettings':
        onGlobalSettings(msg.payload && msg.payload.settings);
        break;
      case 'keyDown':
        onKeyDown(msg);
        break;
      case 'propertyInspectorDidAppear':
        // Another key's inspector may not have reported closing: treat it as closed.
        if (panelContext && panelContext !== msg.context) releaseDynamic(panelContext);
        panelContext = msg.context;
        holdDynamic(msg.context);
        // OpenDeck keeps inspectors loaded while hidden, so tell this one it is being shown again.
        toInspector(msg, { event: 'panelShown' });
        break;
      case 'propertyInspectorDidDisappear':
        if (panelContext === msg.context) panelContext = null;
        releaseDynamic(msg.context);
        break;
      case 'sendToPlugin':
        onSendToPlugin(msg);
        break;
      default:
        break;
    }
  });
}

if (require.main === module) {
  if (!PORT || !PLUGIN_UUID || !REGISTER_EVENT) {
    console.error('Usage: node index.js -port <n> -pluginUUID <id> -registerEvent <name> -info <json>');
    process.exit(1);
  }
  connect();
}
