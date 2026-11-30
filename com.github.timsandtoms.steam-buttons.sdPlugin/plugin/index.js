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

const RECENT_ACTION = 'com.github.timsandtoms.steam-buttons.recent';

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

// ---------------------------------------------------------- key contexts

/** context -> { action, settings, appliedIcon, recent? } */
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

async function onKeyDown(msg) {
  const context = msg.context;
  if (msg.action === RECENT_ACTION) { onRecentKeyDown(msg); return; }
  const cached = contexts.get(context);
  const fromEvent = msg.payload && msg.payload.settings;
  const settings = fromEvent && fromEvent.url ? fromEvent : (cached && cached.settings) || fromEvent || {};
  const url = SteamUrl.normalizeForOpen(settings.url);
  if (!url) {
    log('Key pressed without a valid steam:// URL: ' + JSON.stringify(settings.url || ''));
    send({ event: 'showAlert', context });
    return;
  }
  const ok = await openSteamUrl(url);
  if (ok) {
    send({ event: 'showOk', context });
  } else {
    // Last resort: let the host application open it.
    log('No OS launcher accepted ' + url + '; asking the host to open it');
    send({ event: 'openUrl', payload: { url } });
    send({ event: 'showOk', context });
  }
}

// ------------------------------------------------------- Launch Recent

/*
 * Launch Recent keys show and launch the Nth most recently played title. Their game changes on
 * its own, so the plugin draws their icons itself (lib/keyicon.js) instead of the inspector.
 * Options shared with the Launch action (Steam folder, online artwork, default icon style and
 * launch method) come from the plugin's global settings.
 */
let globalSettings = {};
// The Steam folder is a global setting: wait (briefly) for it before the first scan.
let globalArrived;
const globalReady = new Promise((resolve) => { globalArrived = resolve; });
setTimeout(() => globalArrived(), 1500).unref();

function libraryOptions() {
  return { steamPath: String(globalSettings.steamPath || '') };
}

const recent = new RecentTracker({
  load: async (force) => {
    await globalReady;
    try { await getLibrary(libraryOptions(), force); } catch (e) { return null; }
    return library.ctx ? { games: library.games, ctx: library.ctx, scannedAt: library.at } : null;
  },
  onChange: () => {
    for (const context of recentContexts()) {
      updateRecentKey(context);
      // An open inspector asks for the new list.
      send({ event: 'sendToPropertyInspector', action: RECENT_ACTION, context, payload: { event: 'recentChanged' } });
    }
  }
});

function recentContexts() {
  return [...contexts].filter(([, c]) => c.action === RECENT_ACTION && c.visible).map(([k]) => k);
}

function recentRank(settings) {
  const n = Math.round(Number(settings && settings.rank) || 1);
  return Math.min(5, Math.max(1, n));
}

function recentStyle(settings) {
  const s = (settings && settings.iconStyle) || globalSettings.iconStyle || 'cover';
  return ['cover', 'fit', 'icon'].includes(s) ? s : 'cover';
}

/** The tracker polls only while some Launch Recent key is on screen. */
function syncRecentPolling() {
  if (recentContexts().length) recent.start(5000);
  else recent.stop();
}

const recentIcons = new Map(); // "key|style" -> data URL (or '' when there is no artwork)

async function recentIcon(key, style) {
  const ck = key + '|' + style;
  if (recentIcons.has(ck)) return recentIcons.get(ck);
  let icon = '';
  try {
    const r = await art.resolve(key, style === 'icon' ? 'icon' : 'portrait');
    icon = (r && makeKeyIcon(r.data, r.mime, style)) || '';
  } catch (e) { log('Launch Recent icon for ' + key + ' failed: ' + (e && e.message || e)); }
  if (recentIcons.size > 60) recentIcons.delete(recentIcons.keys().next().value);
  recentIcons.set(ck, icon);
  return icon;
}

/** Shows the title now in this key's slot (or the default image when the slot is empty). */
async function updateRecentKey(context, force) {
  const c = contexts.get(context);
  if (!c || c.action !== RECENT_ACTION) return;
  const entry = recent.list[recentRank(c.settings) - 1] || null;
  const style = recentStyle(c.settings);
  const showName = !!(c.settings && c.settings.showName);
  const want = (entry ? entry.key : '') + '|' + style;
  const st = c.recent || (c.recent = { shown: null, title: null });
  if (force || st.shown !== want) {
    st.shown = want;
    const icon = entry ? await recentIcon(entry.key, style) : '';
    if (contexts.get(context) !== c || st.shown !== want) return; // changed meanwhile
    send({ event: 'setImage', context, payload: icon ? { image: icon, target: 0 } : { target: 0 } });
  }
  // The title is only touched when "Show the game's name" is on (or was just turned off),
  // so a title typed into OpenDeck is left alone otherwise.
  const title = showName ? (entry ? entry.name : '') : null;
  if (title !== null && (force || title !== st.title)) {
    send({ event: 'setTitle', context, payload: { title, target: 0 } });
  } else if (title === null && st.title) {
    send({ event: 'setTitle', context, payload: { title: '', target: 0 } });
  }
  st.title = title;
}

async function onRecentKeyDown(msg) {
  const c = contexts.get(msg.context);
  await recent.refresh(false);
  const entry = recent.list[recentRank(c && c.settings) - 1];
  const url = entry && SteamUrl.normalizeForOpen(SteamUrl.forGame(entry.game, globalSettings.defaultMethod || 'run'));
  if (!url) { send({ event: 'showAlert', context: msg.context }); return; }
  const ok = await openSteamUrl(url);
  if (!ok) {
    log('No OS launcher accepted ' + url + '; asking the host to open it');
    send({ event: 'openUrl', payload: { url } });
  }
  send({ event: 'showOk', context: msg.context });
  recent.noteLaunch(entry.key);
}

function onGlobalSettings(settings) {
  const before = globalSettings;
  globalSettings = settings || {};
  globalArrived();
  art.allowCdn = globalSettings.cdn !== false;
  const restyle = (before.iconStyle || 'cover') !== (globalSettings.iconStyle || 'cover');
  if (String(before.steamPath || '') !== String(globalSettings.steamPath || '')) {
    recentIcons.clear();
    recent.refresh(true).then(() => { for (const k of recentContexts()) updateRecentKey(k, true); });
  } else if (restyle) {
    for (const k of recentContexts()) updateRecentKey(k);
  }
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
    } else if (p.cmd === 'recentList') {
      if (p.refresh) await recent.refresh(true);
      else if (!recent.timer) await recent.refresh(false);
      const items = recent.list.slice(0, 5);
      const pick = items[recentRank(p) - 1];
      const style = ['cover', 'fit', 'icon'].includes(p.style) ? p.style : 'cover';
      toInspector(msg, {
        event: 'recentList', requestId: p.requestId,
        items: items.map((e) => ({ key: e.key, name: e.name, t: e.t })),
        icon: pick ? await recentIcon(pick.key, style) : '',
        steamFound: !!library.ctx
      });
    } else if (p.cmd === 'image') {
      const dataUrl = await art.resolveDataUrl(String(p.key), String(p.kind));
      toInspector(msg, { event: 'image', key: p.key, kind: p.kind, dataUrl });
    }
  } catch (e) {
    log('sendToPlugin ' + p.cmd + ' failed: ' + (e && e.stack || e));
    toInspector(msg, { event: 'error', cmd: p.cmd, requestId: p.requestId, code: e && e.code, message: String(e && e.message || e) });
  }
}

// ------------------------------------------------------------------ main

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
      case 'willAppear': {
        const settings = (msg.payload && msg.payload.settings) || {};
        contexts.set(msg.context, { action: msg.action, settings, appliedIcon: null, visible: true });
        if (msg.action === RECENT_ACTION) {
          syncRecentPolling();
          updateRecentKey(msg.context, true);
        } else {
          noteAssignment(msg.context, settings);
          applyIcon(msg.context, true);
        }
        break;
      }
      case 'willDisappear':
        contexts.delete(msg.context);
        if (msg.action === RECENT_ACTION) syncRecentPolling();
        break;
      case 'didReceiveSettings': {
        const c = contexts.get(msg.context) || { action: msg.action, appliedIcon: null, visible: false };
        c.settings = (msg.payload && msg.payload.settings) || {};
        contexts.set(msg.context, c);
        if (c.action === RECENT_ACTION) {
          updateRecentKey(msg.context);
        } else {
          noteAssignment(msg.context, c.settings);
          applyIcon(msg.context, false);
        }
        break;
      }
      case 'didReceiveGlobalSettings':
        onGlobalSettings(msg.payload && msg.payload.settings);
        break;
      case 'keyDown':
        onKeyDown(msg);
        break;
      case 'propertyInspectorDidAppear':
        // OpenDeck keeps inspectors loaded while hidden, so tell this one it is being shown again.
        toInspector(msg, { event: 'panelShown' });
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
