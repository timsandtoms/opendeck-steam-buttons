/*
 * Steam Buttons – property inspector for every action.
 *
 * Launch buttons pick their game here. Launch Recent buttons have their game picked for them by
 * the plugin ("dynamic" buttons): this panel then edits the icon of the game the button shows
 * right now. Either way, an icon that differs from the default is saved for that game by the
 * plugin, and every button showing that game uses it.
 */
(function () {
  'use strict';

  var SU = window.SteamUrl;

  var DEFAULT_CHIPS = ['-fullscreen', '-windowed', '-noborder', '-novid', '-novideo', '-console',
    '-w 1920', '-h 1080', '-dx11', '-dx12', '-vulkan', '-nojoy'];
  var SCOPES = ['installed', 'notinstalled', 'custom', 'all'];
  var ICON_STYLES = ['cover', 'fit', 'icon'];       // styles offered as the global default
  var CROP_MIN = 0.25, CROP_MAX = 4;              // zoom range of the custom crop (1 = fill the square)
  var HISTORY_MAX = 50;                           // icon changes that can be undone
  var SG_API_PAGE = 'https://www.steamgriddb.com/profile/preferences/api';
  var SG_TYPES = ['grids', 'heroes', 'logos', 'icons'];
  var SG_NAMES = { grids: 'grids', heroes: 'heroes', logos: 'logos', icons: 'icons' };
  // Style and size filters per artwork type, as on steamgriddb.com.
  var SG_STYLES = {
    grids: [['alternate', 'Alternate'], ['blurred', 'Blurred'], ['white_logo', 'White logo'], ['material', 'Material'], ['no_logo', 'No logo']],
    heroes: [['alternate', 'Alternate'], ['blurred', 'Blurred'], ['material', 'Material']],
    logos: [['official', 'Official'], ['white', 'White'], ['black', 'Black'], ['custom', 'Custom']],
    icons: [['official', 'Official'], ['custom', 'Custom']]
  };
  var SG_DIMS = {
    grids: [['', 'Any size'], ['512x512,1024x1024', 'Square'], ['600x900,342x482,660x930', 'Vertical'], ['460x215,920x430', 'Horizontal']],
    heroes: [['', 'Any size'], ['1920x620', '1920\u00d7620'], ['3840x1240', '3840\u00d71240'], ['1600x650', '1600\u00d7650']]
  };

  var PLACEHOLDER = {
    normal: 'Search your Steam library',
    custom: 'Enter the custom AppID here, for example 730'
  };

  var DEFAULT_GLOBAL = {
    defaultMethod: 'run',
    scope: 'installed',
    chips: DEFAULT_CHIPS.slice(),
    iconStyle: 'cover',
    steamPath: '',
    iconFolder: '',           // '' = the default folder for plugin data
    steamApiKey: '',          // the person's own Steam Web API key (Launch Friends)
    storeOpen: 'steam',       // where store pages open: 'steam' or 'browser'
    priceCountry: '',         // '' = Steam picks the region
    pools: [],                // [{ id, name, sort: 'manual'|'name'|'recent', items: [{ key, kind, id, name }] }]
    cdn: true,
    sgdbKey: '',              // the person's own SteamGridDB API key
    sgdbHumor: false,
    sgdbNsfw: false,
    customApps: []            // [{ id: '730', name: 'Counter-Strike 2' }]
  };
  var SECRETS = ['steamApiKey', 'sgdbKey'];   // only kept in OpenDeck's settings, never in the panel's own copy

  var MAX_ROWS = 200;
  var MAX_CUSTOM = 200;
  var ICON_SIZE = 144;
  var RECENT_MAX = 50;
  var ACTION_MODES = {
    'com.github.timsandtoms.steam-buttons.launch': 'launch',
    'com.github.timsandtoms.steam-buttons.recent': 'recent',
    'com.github.timsandtoms.steam-buttons.friends': 'friends',
    'com.github.timsandtoms.steam-buttons.pool-knob': 'pool-knob',
    'com.github.timsandtoms.steam-buttons.pool-display': 'pool-display'
  };
  var MAX_POOL_ITEMS = 500;
  var STATE_NAMES = ['Offline', 'Online', 'Busy', 'Away', 'Snooze', 'Online', 'Online'];

  var state = {
    uuid: '', action: '', ws: null,
    mode: 'launch',
    settings: {},           // Launch: the button's settings. Dynamic buttons: the shown game's icon settings.
    actionSettings: {},     // dynamic buttons: the button's own settings (which slot, show name, ...)
    slot: { game: null, items: [], held: false, steamFound: true, loaded: false, reqId: 0, extra: {} },
    friends: { list: [], loaded: false, reqId: 0, error: null, onTop: [] },
    pool: { editing: '', deleteArmed: false, drag: -1 },
    storedWait: new Map(), folder: { reqId: 0, pending: null },
    got: { settings: false, global: false },   // which of the two answers asked for at the start have arrived
    global: clone(DEFAULT_GLOBAL),
    early: { shown: null, changed: false },    // the global settings shown before OpenDeck sent them, and if they were changed
    libGames: [], games: [], meta: null, base: '', httpOk: null,
    loaded: false, scanning: false, scanTimer: null, scanNote: null, manualScan: false,
    open: false, active: -1, rows: [],
    editChips: false, initDone: false,
    cropOpen: false, crop: null,   // crop: { img, game, value: {x, y, z}, timer, drag }
    reqId: 0, iconSeq: 0, imgWaiters: {}, lookups: {}, customTimer: null, iconFor: null,
    saveTimer: null,
    history: { past: [], future: [], original: null, awaitOriginal: false },
    sgWait: {}, sgImgWait: {},
    sgdb: {
      started: '', game: null, type: 'grids', style: '', dim: '', items: [], page: 0, hasMore: false,
      loading: false, finding: false, seq: 0, badKey: false, results: [], active: -1, searchTimer: null, searchSeq: 0
    }
  };

  function clone(o) { return JSON.parse(JSON.stringify(o)); }
  function $(id) { return document.getElementById(id); }
  function el(tag, cls, text) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }

  /** Redraws a list with `draw`, and puts the keyboard focus back on the control that had it. */
  function keepFocus(box, draw) {
    var at = Array.prototype.indexOf.call(box.querySelectorAll('button, input'), document.activeElement);
    draw();
    if (at === -1) return;
    var now = box.querySelectorAll('button, input');
    if (now.length) now[Math.min(at, now.length - 1)].focus();
  }

  // ------------------------------------------------------------ socket

  function send(obj) {
    if (state.ws && state.ws.readyState === 1) state.ws.send(JSON.stringify(obj));
  }
  function toPlugin(payload) {
    send({ event: 'sendToPlugin', action: state.action, context: state.uuid, payload: payload });
  }

  window.connectElgatoStreamDeckSocket = function (port, uuid, registerEvent, info, actionInfo) {
    state.uuid = uuid;
    try {
      var ai = JSON.parse(actionInfo);
      state.action = ai.action;
      state.mode = ACTION_MODES[ai.action] || 'launch';
      if (state.mode === 'launch') state.settings = (ai.payload && ai.payload.settings) || {};
      else state.actionSettings = (ai.payload && ai.payload.settings) || {};
    } catch (e) { /* keep defaults */ }
    document.body.className = 'mode-' + state.mode + (state.mode === 'launch' ? '' : ' dynamic');

    state.ws = new WebSocket('ws://127.0.0.1:' + port);
    state.ws.onopen = function () {
      send({ event: registerEvent, uuid: uuid });
      // The settings that came with the page can be out of date (OpenDeck hands over an older copy
      // after a device was plugged in or removed), and saving those would undo newer changes.
      send({ event: 'getSettings', context: uuid });
      send({ event: 'getGlobalSettings', context: uuid });
      // Don't wait forever for the answers.
      setTimeout(function () { init(true); }, 900);
      setTimeout(function () { if (!state.got.global) onGlobal(null); }, 10000);
    };
    state.ws.onmessage = function (ev) {
      var msg;
      try { msg = JSON.parse(ev.data); } catch (e) { return; }
      onMessage(msg);
    };
  };

  function onMessage(msg) {
    if (msg.event === 'didReceiveGlobalSettings') {
      onGlobal((msg.payload && msg.payload.settings) || {});
      if (state.initDone) { rebuildGames(); renderAll(); } else if (state.got.settings) init(false);
    } else if (msg.event === 'didReceiveSettings') {
      var s = (msg.payload && msg.payload.settings) || {};
      var first = !state.got.settings;
      state.got.settings = true;
      if (!state.initDone) {
        if (state.mode === 'launch') state.settings = s; else state.actionSettings = s;
        if (state.got.global) init(false);
      } else if (state.mode !== 'launch') {
        state.actionSettings = s;
        renderSlot();
      } else if (document.activeElement !== $('url') && s.url !== undefined && s.url !== state.settings.url) {
        state.settings = s;
        renderAll();
      } else if (iconSig(s) !== iconSig(state.settings)) {
        // The plugin brought this button in line with its game's saved icon (edited elsewhere).
        adoptIcon(s);
      }
      if (first && state.initDone && state.mode === 'launch' && !state.history.past.length) {
        state.history.original = snapshot(); // the answer came late: this is what the button really had
        renderHistory();
      }
    } else if (msg.event === 'sendToPropertyInspector') {
      var p = msg.payload || {};
      if (p.event === 'library') onLibrary(p);
      else if (p.event === 'image') onImage(p);
      else if (p.event === 'custom') onCustom(p);
      else if (p.event === 'customInUse') onCustomInUse(p);
      else if (p.event === 'sgdbImage') onSgImage(p);
      else if (p.event === 'sgdbGame' || p.event === 'sgdbSearch' || p.event === 'sgdbAssets') onSgReply(p);
      else if (p.event === 'panelShown') onPanelShown();
      else if (p.event === 'slotState') onSlotState(p);
      else if (p.event === 'friendList') onFriendList(p);
      else if (p.event === 'storeRegion') onStoreRegion(p);
      else if (p.event === 'slotChanged') requestSlot(false);
      else if (p.event === 'storedIcon') settleStored(p);
      else if (p.event === 'iconFolderInfo') onFolderInfo(p);
      else if (p.event === 'iconFolderMoved') onFolderMoved(p);
      else if (p.event === 'error') onPluginError(p);
    }
  }

  // ---------------------------------------------------------- settings

  function mergeGlobal(g) {
    var out = clone(DEFAULT_GLOBAL);
    if (typeof g.steamPath === 'string') out.steamPath = g.steamPath;
    if (typeof g.iconFolder === 'string') out.iconFolder = g.iconFolder.trim();
    if (typeof g.steamApiKey === 'string') out.steamApiKey = g.steamApiKey.trim().slice(0, 64);
    if (Array.isArray(g.pools)) out.pools = cleanPools(g.pools);
    if (g.storeOpen === 'browser') out.storeOpen = 'browser';
    if (typeof g.priceCountry === 'string' && /^([A-Z]{2})?$/.test(g.priceCountry)) out.priceCountry = g.priceCountry;
    if (typeof g.cdn === 'boolean') out.cdn = g.cdn;
    if (typeof g.sgdbKey === 'string') out.sgdbKey = g.sgdbKey.trim().slice(0, 128);
    if (typeof g.sgdbHumor === 'boolean') out.sgdbHumor = g.sgdbHumor;
    if (typeof g.sgdbNsfw === 'boolean') out.sgdbNsfw = g.sgdbNsfw;
    if (ICON_STYLES.indexOf(g.iconStyle) !== -1) out.iconStyle = g.iconStyle;
    if (SU.METHODS.indexOf(g.defaultMethod) !== -1) out.defaultMethod = g.defaultMethod;
    // Older versions stored defaultVerb ('launch' then meant launch + dialog) and showAll.
    if (g.defaultMethod === undefined && typeof g.defaultVerb === 'string') out.defaultMethod = g.defaultVerb === 'launch' ? 'dialog' : 'run';
    if (SCOPES.indexOf(g.scope) !== -1) out.scope = g.scope;
    else if (g.showAll === true) out.scope = 'all';
    if (Array.isArray(g.chips)) out.chips = g.chips.filter(function (c) { return typeof c === 'string' && c.trim(); });
    if (Array.isArray(g.customApps)) {
      out.customApps = g.customApps.filter(function (c) {
        return c && /^\d{1,10}$/.test(String(c.id)) && typeof c.name === 'string';
      }).map(function (c) { return { id: String(c.id), name: c.name }; }).slice(0, MAX_CUSTOM);
    }
    state.global = out;
  }

  function loadLocalGlobal() {
    try {
      var raw = window.localStorage.getItem('steam-buttons.global');
      if (raw) mergeGlobal(JSON.parse(raw));
    } catch (e) { /* storage unavailable */ }
  }

  /** Keeps a copy for when OpenDeck answers late. The API keys aren't in it. */
  function saveLocalGlobal() {
    var copy = {};
    Object.keys(state.global).forEach(function (k) { if (SECRETS.indexOf(k) === -1) copy[k] = state.global[k]; });
    try { window.localStorage.setItem('steam-buttons.global', JSON.stringify(copy)); } catch (e) { /* ignore */ }
  }

  function saveGlobal() {
    // OpenDeck replaces all the settings at once, so saving before it sent them would erase the API keys.
    if (!state.got.global) { state.early.changed = true; return; }
    send({ event: 'setGlobalSettings', context: state.uuid, payload: state.global });
    saveLocalGlobal();
  }

  /** OpenDeck sent the global settings (null: it didn't, and we stop waiting). Keeps what was changed before that. */
  function onGlobal(settings) {
    var mine = state.global, early = state.early;
    state.got.global = true;
    state.early = { shown: null, changed: false };
    if (settings) mergeGlobal(settings);
    if (settings && early.changed) {
      Object.keys(mine).forEach(function (k) {
        if (JSON.stringify(mine[k]) !== JSON.stringify(early.shown[k])) state.global[k] = mine[k];
      });
    }
    if (early.changed) saveGlobal(); else if (settings) saveLocalGlobal();
  }

  /**
   * Saves the icon settings. A Launch button stores them with the button; on a dynamic button
   * they belong to the game it shows, and the plugin saves them for that game.
   */
  function saveSettings(now) {
    clearTimeout(state.saveTimer);
    var run;
    if (state.mode === 'launch') {
      run = function () { send({ event: 'setSettings', context: state.uuid, payload: state.settings }); };
    } else {
      var game = state.slot.game;
      if (!game) return;
      run = function () {
        var s = state.settings;
        toPlugin({ cmd: 'saveGameIcon', game: game, settings: {
          icon: s.icon || '', iconStyle: s.iconStyle || '', crop: s.crop || null, sgdb: s.sgdb || null, sgdbGame: s.sgdbGame || null
        } });
      };
    }
    if (now) run(); else state.saveTimer = setTimeout(run, 250);
  }

  /** A dynamic button's own settings (slot, show name, ...). */
  function saveActionSettings() {
    send({ event: 'setSettings', context: state.uuid, payload: state.actionSettings });
  }

  function iconSig(s) {
    s = s || {};
    return JSON.stringify([s.icon || '', s.iconStyle || '', s.crop || null, s.sgdb || null]);
  }

  /** Takes over icon settings changed outside this panel (another button, or a file replaced by hand). */
  function adoptIcon(s) {
    if (state.crop) clearTimeout(state.crop.timer);
    state.crop = null;
    state.cropOpen = false;
    state.iconFor = ++state.iconSeq;
    var st = state.settings;
    ['icon', 'iconStyle', 'crop', 'sgdb', 'sgdbGame', 'iconSyncedAt'].forEach(function (k) {
      if (s[k] !== undefined && s[k] !== null) st[k] = s[k]; else delete st[k];
    });
    renderCurrent();
    renderIconStyle();
    markSgSelection();
  }

  // -------------------------------------------------------------- init

  function init(fromTimeout) {
    if (state.initDone) return;
    if (fromTimeout && !state.got.global) {
      loadLocalGlobal();
      state.early.shown = clone(state.global);
    }
    state.initDone = true;
    // Buttons saved by older versions have no style of their own (''), so they would follow the
    // default. Pin the current default onto them so they stop changing with it.
    if (state.mode === 'launch' && state.got.settings && state.settings.selected && !state.settings.iconStyle) {
      state.settings.iconStyle = state.global.iconStyle;
      saveSettings(false);
    }
    rebuildGames();
    if (state.mode !== 'launch') {
      // The game box (and the "holding still" note) sit in the action's own panel.
      var host = $(state.mode.indexOf('pool') === 0 ? 'slot-host-pool' : 'slot-host-' + state.mode);
      host.appendChild($('current'));
      host.appendChild($('slot-held'));
      if (state.mode.indexOf('pool') === 0) $('picker-label').textContent = 'Add games or programs to the pool';
    }
    bind();
    renderAll();
    state.history.original = snapshot();
    renderHistory();
    requestLibrary(false);
    if (state.mode !== 'launch') requestSlot(false);
    if (state.mode === 'friends') requestFriends(false);
  }

  function renderAll() {
    $('url').value = state.settings.url || '';
    $('opt-default-method').value = state.global.defaultMethod;
    $('opt-icon-style').value = state.global.iconStyle;
    $('opt-steam-path').value = state.global.steamPath;
    $('opt-icon-folder').value = state.global.iconFolder;
    $('opt-steam-api-key').value = state.global.steamApiKey;
    $('opt-store-open').value = state.global.storeOpen;
    $('opt-price-country').value = state.global.priceCountry;
    $('opt-cdn').checked = !!state.global.cdn;
    $('opt-sgdb-key').value = state.global.sgdbKey;
    $('opt-sgdb-humor').checked = !!state.global.sgdbHumor;
    $('opt-sgdb-nsfw').checked = !!state.global.sgdbNsfw;
    renderScope(false);
    renderControls();
    renderCurrent();
    renderIconStyle();
    renderChipEditor();
    updateCount();
    if (state.open) renderList();
    renderSlot();
  }

  // ------------------------------------------------------- url controls

  function currentUrl() { return $('url').value.trim(); }

  function setUrl(url) {
    $('url').value = url;
    state.settings.url = url;
    renderControls();
    saveSettings(false);
  }

  function renderControls() {
    var url = currentUrl();
    var p = SU.parse(url);
    var method = SU.methodOf(p);
    SU.METHODS.forEach(function (m) {
      var b = $('method-' + m);
      b.disabled = !method;
      b.setAttribute('aria-pressed', String(method === m));
    });

    // Only explain the states where the buttons are unavailable; what each button does is in its tooltip.
    var hint = $('verb-hint');
    if (url && !p) hint.textContent = 'Not a steam://run, launch or rungameid URL, so options and switching are off. It will still be opened as written.';
    else if (p && p.verb === 'rungameid') hint.textContent = 'Non-Steam shortcut: run, launch and dialog don\u2019t apply.';
    else hint.textContent = '';

    var md = $('make-default');
    if (!method) { md.textContent = 'Default for new selections: ' + state.global.defaultMethod; md.disabled = true; }
    else if (method === state.global.defaultMethod) { md.textContent = '\u2713 Default for new selections'; md.disabled = true; }
    else { md.textContent = 'Make ' + method + ' the default?'; md.disabled = false; }

    $('clear-opts').disabled = !p || !p.args;
    renderChips();
  }

  function renderChips() { keepFocus($('chips'), drawChips); }

  function drawChips() {
    var box = $('chips');
    box.textContent = '';
    var url = currentUrl();
    var p = SU.parse(url);
    if (!state.global.chips.length) {
      box.appendChild(el('span', 'hint', 'No launch options yet. Use \u201cEdit list\u201d to add some.'));
      return;
    }
    state.global.chips.forEach(function (chip) {
      var b = el('button', 'chip', chip);
      b.type = 'button';
      b.disabled = !p;
      b.setAttribute('aria-pressed', String(!!p && SU.hasOption(url, chip)));
      b.addEventListener('click', function () { setUrl(SU.toggleOption(currentUrl(), chip)); });
      box.appendChild(b);
    });
  }

  function renderChipEditor() {
    $('chip-editor').hidden = !state.editChips;
    $('edit-chips').textContent = state.editChips ? 'Done' : 'Edit list';
    $('edit-chips').setAttribute('aria-expanded', String(state.editChips));
    if (!state.editChips) return;
    var rows = $('chip-rows');
    rows.textContent = '';
    state.global.chips.forEach(function (chip, i) {
      var row = el('div', 'editor-row');
      var input = el('input', 'mono');
      input.type = 'text';
      input.value = chip;
      input.spellcheck = false;
      input.setAttribute('aria-label', 'Launch option ' + (i + 1));
      input.addEventListener('change', function () {
        var v = input.value.trim();
        if (v) state.global.chips[i] = v; else state.global.chips.splice(i, 1);
        saveGlobal(); renderChips();
        // Redrawing the rows would swallow the click that ended the typing, so only do it when one goes.
        if (!v) renderChipEditor();
      });
      var del = el('button', 'icon-btn', '\u00d7');
      del.type = 'button';
      del.setAttribute('aria-label', 'Remove ' + chip);
      del.addEventListener('click', function () {
        state.global.chips.splice(i, 1);
        saveGlobal(); renderChips(); keepFocus(rows, renderChipEditor);
      });
      row.appendChild(input);
      row.appendChild(del);
      rows.appendChild(row);
    });
  }

  function addChip() {
    var input = $('chip-new');
    var v = input.value.trim();
    if (!v) return;
    if (state.global.chips.indexOf(v) === -1) state.global.chips.push(v);
    input.value = '';
    saveGlobal(); renderChips(); renderChipEditor();
    input.focus();
  }

  // ------------------------------------------------------- current pick

  function selectedGame() {
    if (state.mode !== 'launch') return state.slot.game;
    var sel = state.settings.selected;
    if (!sel) return null;
    var known = state.games.filter(function (g) { return g.key === sel.key; })[0];
    if (known) return known;
    // Not in the list (any more), such as a game that was uninstalled: its icon can still be changed.
    return state.loaded && sel.key && sel.id ? makeGame({ key: String(sel.key), kind: sel.kind, id: String(sel.id), name: sel.name || ('AppID ' + sel.id), installed: false }) : null;
  }

  function renderCurrent() {
    var sel = state.settings.selected;
    if (state.mode !== 'launch') {
      var g = state.slot.game;
      $('current-name').textContent = g ? g.name : (state.slot.loaded ? 'Nothing here yet' : 'Looking…');
      $('current-sub').textContent = g ? slotSubtitle(g) : slotEmptyText();
    } else {
      $('current-name').textContent = sel && sel.name ? sel.name : (SU.parse(currentUrl()) ? 'Custom URL' : 'Nothing selected');
      $('current-sub').textContent = state.settings.icon ? 'This icon is shown on the button.' : 'No icon set. Pick a title to use its icon.';
    }
    var prev = $('key-preview');
    var ok = /^data:image\/(jpeg|png|webp|svg\+xml);base64,[A-Za-z0-9+\/=]+$/.test(state.settings.icon || '');
    prev.style.backgroundImage = ok ? 'url("' + state.settings.icon + '")' : 'none';
    $('sg-preview').style.backgroundImage = prev.style.backgroundImage;
    renderHistory();
  }

  function renderIconStyle() {
    var sel = $('icon-style');
    var game = selectedGame();
    sel.disabled = !game;
    sel.value = state.settings.iconStyle || state.global.iconStyle;
    var savedOpt = $('icon-style-saved');
    savedOpt.hidden = savedOpt.disabled = sel.value !== 'saved';
    $('icon-hint').textContent = !game ? (state.mode === 'launch' ? 'Pick a title above to choose how its icon looks.' : '')
      : 'Belongs to ' + game.name + ': every button showing it uses this icon. Anything but the default is saved in your icons folder (Settings).';
    var custom = !!game && sel.value === 'custom';
    var onSgdb = !!game && sel.value === 'sgdb';
    $('sgdb').hidden = !onSgdb;
    $('crop').hidden = !((custom || onSgdb) && state.cropOpen);
    $('crop-edit').hidden = !(custom && !state.cropOpen);
    if (onSgdb) renderSgdb();
    renderHistory();
  }

  function syncSelectionFromUrl() {
    if (state.mode !== 'launch') return;
    var p = SU.parse(currentUrl());
    if (!p || !state.games.length) return;
    var g = state.games.filter(function (x) { return x.id === p.id; })[0];
    if (g) state.settings.selected = { key: g.key, id: g.id, kind: g.kind, name: g.name };
    else if (state.settings.selected && state.settings.selected.id !== p.id) delete state.settings.selected;
    renderCurrent();
    renderIconStyle();
  }

  // ------------------------------------------------------------ library

  function libraryOptions() {
    return {
      steamPath: state.global.steamPath,
      cdn: state.global.cdn,
      customApps: state.global.customApps
    };
  }

  /**
   * The plugin keeps the scan for the whole session, so a plain request is normally
   * answered from its cache. Only refresh=true (the rescan button, or a changed
   * Steam folder) makes it read Steam again.
   */
  function requestLibrary(refresh) {
    state.scanning = true;
    state.manualScan = !!refresh;
    $('refresh').classList.add('busy');
    $('refresh').disabled = true;
    clearTimeout(state.scanNote);
    var note = function () {
      if (!state.scanning) return;
      setStatus('Scanning your Steam library\u2026');
      if (state.open && !state.loaded) renderList();
    };
    // A cached answer arrives almost instantly, so only announce a scan that takes a moment.
    if (refresh) note(); else state.scanNote = setTimeout(note, 350);
    toPlugin({ cmd: 'library', refresh: !!refresh, requestId: ++state.reqId, options: libraryOptions() });
    clearTimeout(state.scanTimer);
    state.scanTimer = setTimeout(function () {
      if (state.scanning) { finishScan(); setStatus('The scan is taking too long. Is the plugin running?'); }
    }, 30000);
  }

  function finishScan() {
    state.scanning = false;
    clearTimeout(state.scanTimer);
    clearTimeout(state.scanNote);
    $('refresh').classList.remove('busy');
    $('refresh').disabled = false;
  }

  var collator = (typeof Intl !== 'undefined' && Intl.Collator) ? new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' }) : null;

  function norm(s) {
    return String(s).normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase()
      .replace(/[\u2122\u00ae\u00a9:'\u2019"\-_.,!?&]/g, ' ').replace(/\s+/g, ' ').trim();
  }

  function makeGame(g) {
    return {
      key: g.key, kind: g.kind, id: g.id, name: g.name, installed: g.installed, custom: !!g.custom,
      hay: norm(g.name + ' ' + g.id)
    };
  }

  /** Library entries plus remembered custom AppIDs (unless the library already has that id). */
  function rebuildGames() {
    var seen = {};
    var games = state.libGames.map(function (g) { seen[g.id] = true; return makeGame(g); });
    state.global.customApps.forEach(function (c) {
      if (seen[c.id]) return;
      games.push(makeGame({ key: 'c' + c.id, kind: 'steam', id: c.id, name: c.name || ('AppID ' + c.id), installed: false, custom: true }));
    });
    games.sort(function (a, b) { return collator ? collator.compare(a.name, b.name) : (a.name < b.name ? -1 : 1); });
    state.games = games;
  }

  /** The address of the plugin's artwork server, which is always on this computer. Anything else gives ''. */
  function artworkBase(base) {
    var m = /^http:\/\/127\.0\.0\.1:(\d{1,5})\/([0-9a-f]+)$/.exec(base);
    return m ? 'http://127.0.0.1:' + Number(m[1]) + '/' + encodeURIComponent(m[2]) : '';
  }

  function onLibrary(p) {
    finishScan();
    state.meta = p.meta || {};
    state.base = artworkBase(p.base);
    state.libGames = p.games || [];
    rebuildGames();
    state.loaded = true;

    renderDiag();
    updateCount();
    var m = state.meta;
    if (m.error === 'not_found') {
      setStatus('Steam wasn\u2019t found. Open Settings and enter your Steam folder, then rescan.');
      $('settings').open = true;
    } else if (m.error === 'not_found_custom') {
      setStatus('That folder doesn\u2019t look like a Steam install (no steamapps or userdata inside).');
    } else if (m.warnings && m.warnings.length) {
      setStatus(m.warnings[0]);
    } else {
      setStatus(state.manualScan ? 'Rescanned.' : '');
    }
    state.manualScan = false;

    syncSelectionFromUrl();
    rememberSelected();

    // Find out whether the web view can reach the plugin's artwork server.
    state.httpOk = null;
    probeHttp().then(function (ok) {
      state.httpOk = ok;
      if (state.open) renderList();
      if (!ok && !$('sgdb').hidden) renderSgGrid(true);
      findMissingIcon();
    });
    if (state.open) renderList();
    maybeStartSgdb();
  }

  function onPluginError(p) {
    var w = p.requestId && state.sgWait[p.requestId];
    if (w) {
      delete state.sgWait[p.requestId];
      var err = new Error(p.message || 'SteamGridDB request failed');
      err.code = p.code;
      w.reject(err);
      return;
    }
    if (p.cmd !== 'library') return;
    finishScan();
    setStatus('Could not scan Steam: ' + (p.message || 'unknown error'));
  }

  function probeHttp() {
    if (!state.base || typeof fetch !== 'function') return Promise.resolve(false);
    var ctl = typeof AbortController === 'function' ? new AbortController() : null;
    var timer = setTimeout(function () { if (ctl) ctl.abort(); }, 1500);
    return fetch(state.base + '/ping', ctl ? { signal: ctl.signal } : {})
      .then(function (r) { clearTimeout(timer); return r.ok; })
      .catch(function () { clearTimeout(timer); return false; });
  }

  function renderDiag() {
    var m = state.meta || {};
    var lines = [];
    lines.push('Steam folder: ' + (m.steamRoot || 'not found'));
    if (m.user) lines.push('Steam account read: ' + (m.user.name || '(unnamed)') + ' [' + m.user.accountId + '] (most recent sign-in)');
    if (m.counts) {
      lines.push('Library folders: ' + m.libraryFolders);
      lines.push('Installed: ' + m.counts.installed + ', not installed: ' + m.counts.notInstalled + ', non-Steam: ' + m.counts.nonSteam);
      lines.push('appinfo.vdf entries read: ' + m.appInfoEntries);
    }
    if (m.scannedAt) lines.push('Scanned: ' + new Date(m.scannedAt).toLocaleTimeString() + ' (' + m.scanMs + ' ms), kept until you rescan or restart OpenDeck');
    (m.warnings || []).forEach(function (w) { lines.push('Warning: ' + w); });
    $('diag').textContent = lines.join('\n');
  }

  function setStatus(text) { $('status').textContent = text || ''; }

  /** One line of counts, shown beside the scope buttons. */
  function updateCount() {
    var box = $('count');
    if (!state.loaded) { box.textContent = ''; return; }
    var inst = 0, not = 0, cust = 0;
    state.games.forEach(function (g) {
      if (g.custom) cust++; else if (g.installed) inst++; else not++;
    });
    box.textContent = inst + ' installed \u00b7 ' + not + ' not installed \u00b7 ' + cust + ' custom \u00b7 ' + state.games.length + ' total';
  }

  // -------------------------------------------------------------- scope

  function renderScope(flash) {
    var scope = state.global.scope;
    SCOPES.forEach(function (s) { $('scope-' + s).setAttribute('aria-pressed', String(scope === s)); });
    $('clear-custom').hidden = scope !== 'custom';
    var search = $('search');
    search.placeholder = scope === 'custom' ? PLACEHOLDER.custom : PLACEHOLDER.normal;
    search.setAttribute('inputmode', scope === 'custom' ? 'numeric' : 'text');
    if (flash && scope === 'custom') flashSearch();
  }

  function flashSearch() {
    var s = $('search');
    s.classList.remove('flash');
    void s.offsetWidth; // restart the animation
    s.classList.add('flash');
    s.addEventListener('animationend', function done() { s.classList.remove('flash'); s.removeEventListener('animationend', done); });
  }

  function setScope(scope) {
    var before = state.global.scope;
    if (before === scope) { if (scope === 'custom') { $('search').focus(); openList(); } return; }
    state.global.scope = scope;
    // The search box holds text in most scopes but an AppID in Custom, so don't carry it across.
    if ((before === 'custom') !== (scope === 'custom')) $('search').value = '';
    saveGlobal();
    renderScope(true);
    state.active = 0;
    if (scope === 'custom') { $('search').focus(); openList(); }
    if (state.open) renderList();
  }

  // --------------------------------------------------------------- list

  function parseAppId(text) {
    var t = String(text || '').trim();
    var m = /^(\d{1,10})$/.exec(t) || /\/(?:app|run|launch)\/(\d{1,10})(?:[\/?#]|$)/.exec(t);
    if (!m) return null;
    var n = Number(m[1]);
    return n > 0 && n <= 4294967295 ? String(n) : null;
  }

  function inScope(g, scope) {
    if (scope === 'installed') return g.installed && !g.custom;
    if (scope === 'notinstalled') return !g.installed && !g.custom;
    if (scope === 'custom') return g.custom;
    return true;
  }

  function queryTokens() { return norm($('search').value).split(' ').filter(Boolean); }

  function matches(g, tokens) {
    for (var i = 0; i < tokens.length; i++) if (g.hay.indexOf(tokens[i]) === -1) return false;
    return true;
  }

  /** @returns {{rows: object[], notes: string[]}} */
  function buildRows() {
    var scope = state.global.scope;
    var text = $('search').value;
    if (scope !== 'custom') {
      var tokens = queryTokens();
      var rows = state.games.filter(function (g) { return inScope(g, scope) && matches(g, tokens); });
      var notes = [];
      if (!rows.length) {
        var msg = 'No matches.';
        if (!state.games.length) msg = 'Nothing found in your Steam library.';
        else if (tokens.length && scope !== 'all') {
          var others = state.games.filter(function (g) { return !inScope(g, scope) && matches(g, tokens); }).length;
          if (others) msg = 'No match here. ' + others + ' more ' + (others === 1 ? 'title matches' : 'titles match') + ' under other filters, or switch to \u201cEverything\u201d.';
        }
        notes.push(msg);
      }
      return { rows: rows, notes: notes };
    }

    // Custom: the box takes an AppID. Show that AppID first, then the remembered custom entries.
    var result = { rows: [], notes: [] };
    var id = parseAppId(text);
    var existing = id && state.games.filter(function (g) { return g.id === id; })[0];
    if (id && existing) {
      result.rows.push(existing);
    } else if (id) {
      var look = state.lookups[id];
      if (look && look.state === 'done') {
        var cand = makeGame({ key: 'c' + id, kind: 'steam', id: id, name: look.name || ('AppID ' + id), installed: false, custom: true });
        cand.candidate = true;
        cand.noArt = !look.hasArt;
        result.rows.push(cand);
      } else {
        result.notes.push('Looking up AppID ' + id + '\u2026');
      }
    } else if (text.trim()) {
      result.notes.push('Enter a number such as 730, or paste a store.steampowered.com/app/\u2026 link.');
    }
    var q = norm(text);
    state.games.forEach(function (g) {
      if (!g.custom || g === existing) return;
      if (!q || (id ? g.id.indexOf(id) === 0 : g.hay.indexOf(q) !== -1)) result.rows.push(g);
    });
    if (!result.rows.length && !result.notes.length) {
      result.notes.push('Type an AppID above to add one. Custom AppIDs you use are remembered here.');
    }
    return result;
  }

  var observer = null;

  function renderList() {
    var list = $('list');
    list.textContent = '';
    if (observer) observer.disconnect();
    if (typeof IntersectionObserver === 'function') {
      observer = new IntersectionObserver(function (entries) {
        entries.forEach(function (e) {
          if (e.isIntersecting) { observer.unobserve(e.target); loadThumb(e.target); }
        });
      }, { root: list, rootMargin: '120px' });
    } else observer = null;

    if (!state.loaded && state.global.scope !== 'custom') {
      list.appendChild(el('li', 'note', 'Scanning your Steam library\u2026'));
      state.rows = [];
      return;
    }

    var built = buildRows();
    state.rows = built.rows;
    built.notes.forEach(function (n) { list.appendChild(el('li', 'note', n)); });

    var shown = built.rows.slice(0, MAX_ROWS);
    var selKey = state.settings.selected && state.settings.selected.key;
    var inPool = {};
    if (state.mode.indexOf('pool') === 0) {
      var ep = editingPool();
      (ep ? ep.items : []).forEach(function (it) { inPool[it.key] = true; });
      selKey = null;
    }
    shown.forEach(function (g, i) {
      var li = el('li', (g.installed ? '' : 'dim') + (g.candidate ? ' candidate' : ''));
      li.id = 'opt-' + i;
      li.setAttribute('role', 'option');
      li.setAttribute('aria-selected', String(g.key === selKey || !!inPool[g.key]));
      if (inPool[g.key]) li.title = 'In this pool. Click to take it out.';
      li.dataset.index = String(i);
      li.dataset.key = g.key;

      var img = el('img', 'thumb empty');
      img.alt = '';
      img.width = 28; img.height = 28;
      li.appendChild(img);

      var text = el('div', 'item-text');
      text.appendChild(el('div', 'title', g.name));
      var tags = [];
      if (g.candidate) tags.push(['New custom AppID ' + g.id + (g.noArt ? ' \u00b7 no artwork found' : ''), '']);
      else if (g.custom) tags.push(['Custom AppID ' + g.id, '']);
      if (g.kind === 'nonsteam') tags.push(['Non-Steam', '']);
      if (!g.installed && !g.custom) tags.push(['Not installed', 'tag-off']);
      if (tags.length) {
        var t = el('div', 'tags');
        tags.forEach(function (tag, n) {
          if (n) t.appendChild(document.createTextNode(' \u00b7 '));
          t.appendChild(el('span', tag[1], tag[0]));
        });
        text.appendChild(t);
      }
      li.appendChild(text);
      if (!inPool[g.key]) li.title = g.name;
      list.appendChild(li);
      if (observer) observer.observe(li); else loadThumb(li);
    });
    if (built.rows.length > MAX_ROWS) {
      list.appendChild(el('li', 'note', 'Showing the first ' + MAX_ROWS + ' of ' + built.rows.length + '. Keep typing to narrow it down.'));
    }
    setActive(shown.length ? Math.min(Math.max(state.active, 0), shown.length - 1) : -1, false);
  }

  function loadThumb(li) {
    var img = li.querySelector('img');
    var key = li.dataset.key;
    if (!img || !key) return;
    img.onload = function () { img.classList.remove('empty'); };
    function viaSocket() {
      requestImage(key, 'thumb').then(function (url) {
        if (url) img.src = url; else img.classList.add('empty');
      });
    }
    if (!state.base || state.httpOk === false) { viaSocket(); return; }
    // The reachability probe may still be running; if it later fails the list is redrawn.
    img.onerror = function () { if (state.httpOk === false) viaSocket(); else img.classList.add('empty'); };
    img.src = state.base + '/img/' + encodeURIComponent(key) + '/thumb';
  }

  function setActive(i, scroll) {
    var items = $('list').querySelectorAll('li[role="option"]');
    state.active = i;
    Array.prototype.forEach.call(items, function (li, n) { li.classList.toggle('active', n === i); });
    var cur = items[i];
    $('search').setAttribute('aria-activedescendant', cur ? cur.id : '');
    if (cur && scroll !== false && cur.scrollIntoView) cur.scrollIntoView({ block: 'nearest' });
  }

  function openList() {
    if (state.open) return;
    state.open = true;
    $('list').hidden = false;
    $('search').setAttribute('aria-expanded', 'true');
    renderList();
  }

  function closeList() {
    state.open = false;
    $('list').hidden = true;
    $('search').setAttribute('aria-expanded', 'false');
    $('search').setAttribute('aria-activedescendant', '');
  }

  // ---------------------------------------------------- custom AppIDs

  function lookupCustom(id) {
    if (state.lookups[id]) return;
    state.lookups[id] = { state: 'pending' };
    toPlugin({ cmd: 'custom', id: id, options: { steamPath: state.global.steamPath, cdn: state.global.cdn } });
    setTimeout(function () {
      var l = state.lookups[id];
      if (l && l.state === 'pending') {
        state.lookups[id] = { state: 'done', name: null, hasArt: false };
        if (state.open && state.global.scope === 'custom') renderList();
      }
    }, 15000);
  }

  function onCustom(p) {
    state.lookups[p.id] = p.invalid ? { state: 'done', name: null, hasArt: false } : { state: 'done', name: p.name || null, hasArt: !!p.hasArt };
    if (state.open && state.global.scope === 'custom') renderList();
  }

  function rememberCustom(game) {
    var list = state.global.customApps;
    if (list.some(function (c) { return c.id === game.id; })) return;
    var name = game.name === 'AppID ' + game.id ? '' : game.name;
    list.push({ id: game.id, name: name });
    if (list.length > MAX_CUSTOM) list.shift();
    saveGlobal();
    rebuildGames();
    updateCount();
  }

  /**
   * This button uses a custom AppID that isn't remembered (any more): "Clear unused custom entries"
   * only knows about buttons it has seen, not about ones on another profile.
   */
  function rememberSelected() {
    var sel = state.mode === 'launch' && state.got.global ? state.settings.selected : null;
    if (!sel || !/^c\d{1,10}$/.test(String(sel.key))) return;
    if (state.games.some(function (g) { return g.id === String(sel.id); })) return;
    rememberCustom({ id: String(sel.id), name: sel.name || '' });
    renderIconStyle();
  }

  function onCustomInUse(p) {
    var keep = {};
    (p.ids || []).forEach(function (id) { keep[id] = true; });
    var sel = state.settings.selected;
    if (sel && String(sel.key).charAt(0) === 'c') keep[String(sel.key).slice(1)] = true;
    var before = state.global.customApps.length;
    state.global.customApps = state.global.customApps.filter(function (c) { return keep[c.id]; });
    var removed = before - state.global.customApps.length;
    if (removed) { saveGlobal(); rebuildGames(); updateCount(); if (state.open) renderList(); }
    setStatus(removed ? 'Removed ' + removed + ' unused custom AppID' + (removed === 1 ? '' : 's') + '.' : 'No unused custom AppIDs to remove.');
  }

  // ------------------------------------------------------------ artwork

  function requestImage(key, kind) {
    return new Promise(function (resolve) {
      var k = key + '|' + kind;
      var first = !state.imgWaiters[k];
      (state.imgWaiters[k] = state.imgWaiters[k] || []).push(resolve);
      if (first) {
        toPlugin({ cmd: 'image', key: key, kind: kind });
        setTimeout(function () { settleImage(key, kind, null); }, 15000);
      }
    });
  }

  function settleImage(key, kind, dataUrl) {
    var k = key + '|' + kind;
    var waiting = state.imgWaiters[k];
    if (!waiting) return;
    delete state.imgWaiters[k];
    waiting.forEach(function (fn) { fn(dataUrl); });
  }

  function onImage(p) { settleImage(p.key, p.kind, p.dataUrl || null); }

  function loadImage(game, kind) {
    return new Promise(function (resolve, reject) {
      function fromSocket() {
        requestImage(game.key, kind).then(function (url) {
          if (!url) return reject(new Error('no artwork'));
          var im = new Image();
          im.onload = function () { resolve(im); };
          im.onerror = function () { reject(new Error('bad image')); };
          im.src = url;
        });
      }
      if (state.httpOk === false || !state.base) return fromSocket();
      var im = new Image();
      im.crossOrigin = 'anonymous';
      im.onload = function () { resolve(im); };
      im.onerror = function () { if (state.httpOk === false) fromSocket(); else reject(new Error('no artwork')); };
      im.src = state.base + '/img/' + encodeURIComponent(game.key) + '/' + kind;
    });
  }

  function compose(img, style) {
    var S = ICON_SIZE;
    var canvas = document.createElement('canvas');
    canvas.width = canvas.height = S;
    var ctx = canvas.getContext('2d');
    ctx.fillStyle = '#000';
    ctx.fillRect(0, 0, S, S);
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    var w = img.naturalWidth || img.width, h = img.naturalHeight || img.height;
    var small = Math.max(w, h) <= 128;
    if (style === 'custom') {
      drawCrop(ctx, img, normalizeCrop(state.settings.crop) || defaultCrop(img), S);
    } else if (style === 'sgdb') {
      var art = state.settings.sgdb || {};
      drawCrop(ctx, img, normalizeCrop(art.crop) || defaultCrop(img, art.type === 'logos'), S);
    } else if (style === 'fit' || (style === 'icon' && small)) {
      var k = Math.min(S / w, S / h);
      ctx.drawImage(img, (S - w * k) / 2, (S - h * k) / 2, w * k, h * k);
    } else {
      var side = Math.min(w, h);
      var sx = (w - side) / 2;
      var sy = (h - side) * 0.25; // favour the top of tall cover art, where the title usually sits
      ctx.drawImage(img, sx, sy, side, side, 0, 0, S, S);
    }
    return canvas.toDataURL('image/jpeg', 0.92);
  }

  function iconFor(game, style) {
    return loadImage(game, style === 'icon' ? 'icon' : 'portrait').then(function (img) { return compose(img, style); });
  }

  // ---------------------------------------------------- custom crop

  function imgSize(img) { return { w: img.naturalWidth || img.width, h: img.naturalHeight || img.height }; }

  function clamp(v, lo, hi) { return Math.min(hi, Math.max(lo, v)); }

  /** Wraps a rotation in degrees into (-180, 180]. */
  function wrapDeg(r) { return ((((r + 180) % 360) + 360) % 360) - 180; }

  /** Validates a stored crop ({ x, y, z, r }: centre as a fraction of the image, zoom 1 = fill the square, r = rotation in degrees). */
  function normalizeCrop(c) {
    if (!c || typeof c !== 'object') return null;
    var x = Number(c.x), y = Number(c.y), z = Number(c.z), r = Number(c.r || 0);
    if (!isFinite(x) || !isFinite(y) || !isFinite(z) || !isFinite(r)) return null;
    return { x: clamp(x, 0, 1), y: clamp(y, 0, 1), z: clamp(z, CROP_MIN, CROP_MAX), r: wrapDeg(r) };
  }

  /** The crop the "cropped to a square" style uses, so the editor starts from what the button already shows. */
  function defaultCrop(img, fitWhole) {
    var d = imgSize(img);
    // Logos are wide and mostly transparent: show the whole thing rather than a square cut out of the middle.
    if (fitWhole) return { x: 0.5, y: 0.5, z: clamp(Math.min(d.w, d.h) / Math.max(d.w, d.h), CROP_MIN, 1), r: 0 };
    var side = Math.min(d.w, d.h);
    return { x: 0.5, y: d.h > side ? ((d.h - side) * 0.25 + side / 2) / d.h : 0.5, z: 1, r: 0 };
  }

  /**
   * Paints the crop square onto ctx at S x S, rotated by crop.r degrees. Areas outside the
   * picture (zoom < 1, or rotation exposing a corner past the image edge) stay black.
   */
  function drawCrop(ctx, img, crop, S) {
    var d = imgSize(img);
    var theta = ((crop.r || 0) * Math.PI) / 180;
    // A square rotated by theta needs to be this many times bigger to still fully cover an
    // axis-aligned square of the same centre - i.e. how much extra source image to sample.
    var k = Math.abs(Math.cos(theta)) + Math.abs(Math.sin(theta));
    var side = (Math.min(d.w, d.h) / crop.z) * k;
    var big = S * k;
    var sx = crop.x * d.w - side / 2, sy = crop.y * d.h - side / 2;
    var x0 = Math.max(sx, 0), y0 = Math.max(sy, 0);
    var x1 = Math.min(sx + side, d.w), y1 = Math.min(sy + side, d.h);
    ctx.save();
    ctx.fillStyle = '#000';
    ctx.fillRect(0, 0, S, S);
    if (x1 > x0 && y1 > y0) {
      ctx.imageSmoothingEnabled = true;
      ctx.imageSmoothingQuality = 'high';
      ctx.translate(S / 2, S / 2);
      if (theta) ctx.rotate(theta);
      ctx.translate(-big / 2, -big / 2);
      ctx.drawImage(img, x0, y0, x1 - x0, y1 - y0,
        (x0 - sx) / side * big, (y0 - sy) / side * big, (x1 - x0) / side * big, (y1 - y0) / side * big);
    }
    ctx.restore();
  }

  function roundCrop(c) {
    return {
      x: Math.round(c.x * 10000) / 10000, y: Math.round(c.y * 10000) / 10000,
      z: Math.round(c.z * 1000) / 1000, r: Math.round(c.r * 10) / 10
    };
  }

  function drawCropPreview() {
    var c = state.crop;
    var canvas = $('crop-canvas');
    if (!c || !canvas.getContext) return;
    var ctx = canvas.getContext('2d');
    if (!ctx) return;
    drawCrop(ctx, c.img, c.value, canvas.width);
    $('crop-zoom').value = String(Math.round(c.value.z * 100));
    $('crop-rotate').value = String(Math.round(c.value.r));
  }

  /** Writes the crop into the button's settings and re-composes the key icon from it. */
  function commitCrop() {
    var c = state.crop;
    if (!c) return;
    clearTimeout(c.timer);
    state.iconFor = ++state.iconSeq; // supersede any icon compose still in flight
    if (c.src === 'sgdb') {
      // The crop of SteamGridDB art lives with that art, apart from the crop of the title's own cover.
      if (!state.settings.sgdb) return;
      state.settings.iconStyle = 'sgdb';
      state.settings.sgdb.crop = roundCrop(c.value);
      state.settings.icon = compose(c.img, 'sgdb');
    } else {
      state.settings.iconStyle = 'custom';
      state.settings.crop = roundCrop(c.value);
      state.settings.icon = compose(c.img, 'custom');
    }
    renderCurrent();
    saveSettings(true);
  }

  function scheduleCrop() {
    var c = state.crop;
    if (!c) return;
    clearTimeout(c.timer);
    c.timer = setTimeout(commitCrop, 250);
  }

  function closeCrop() {
    if (state.crop) commitCrop();
    state.cropOpen = false;
    state.crop = null;
    renderIconStyle();
  }

  /** Opens the editor for the selected title. Resolves true when it opened, false when there is no artwork, null if superseded. */
  function openCrop(game, before) {
    var stamp = ++state.iconSeq;
    state.iconFor = stamp;
    $('current').classList.add('busy');
    var art = state.settings.iconStyle === 'sgdb' && state.settings.sgdb && state.settings.sgdb.url ? state.settings.sgdb : null;
    var loading = art ? loadRemoteImage(art.url) : loadImage(game, 'portrait');
    return loading.then(function (img) {
      if (state.iconFor !== stamp) return null; // superseded by another action
      $('current').classList.remove('busy');
      pushHistory(before || snapshot()); // one undo step covers the whole editing session
      var start = art ? (normalizeCrop(art.crop) || defaultCrop(img, art.type === 'logos')) : (normalizeCrop(state.settings.crop) || defaultCrop(img));
      state.crop = {
        img: img, game: game.key, src: art ? 'sgdb' : 'game', fit: !!art && art.type === 'logos',
        value: start, timer: null, drag: null
      };
      state.cropOpen = true;
      renderIconStyle();
      drawCropPreview();
      commitCrop();
      return true;
    }).catch(function () {
      if (state.iconFor !== stamp) return null;
      $('current').classList.remove('busy');
      iconStatus(art ? 'Couldn\u2019t download that SteamGridDB artwork, so it can\u2019t be cropped.'
        : 'No cover art found for \u201c' + game.name + '\u201d, so it can\u2019t be cropped.');
      return false;
    });
  }

  /**
   * Moves the crop by (dx, dy) - a fraction of the *picture on screen* moving in that direction,
   * i.e. pressing the right arrow moves the picture right, the same way dragging it does. Positive
   * dz multiplies the zoom in; a truthy dr rotates by that many degrees.
   */
  function nudgeCrop(dx, dy, dz, dr) {
    var c = state.crop;
    if (!c) return;
    var d = imgSize(c.img);
    var side = Math.min(d.w, d.h) / c.value.z;
    if (dx) c.value.x = clamp(c.value.x - dx * side / d.w, 0, 1);
    if (dy) c.value.y = clamp(c.value.y - dy * side / d.h, 0, 1);
    if (dz) c.value.z = clamp(c.value.z * dz, CROP_MIN, CROP_MAX);
    if (dr) c.value.r = wrapDeg(c.value.r + dr);
    drawCropPreview();
    scheduleCrop();
  }

  function bindCrop() {
    var canvas = $('crop-canvas');

    canvas.addEventListener('pointerdown', function (e) {
      if (!state.crop) return;
      state.crop.drag = { x: e.clientX, y: e.clientY };
      canvas.classList.add('dragging');
      try { canvas.setPointerCapture(e.pointerId); } catch (err) { /* not capturable */ }
      e.preventDefault();
    });
    canvas.addEventListener('pointermove', function (e) {
      var c = state.crop;
      if (!c || !c.drag) return;
      var rect = canvas.getBoundingClientRect();
      if (!rect.width) return;
      // Dragging the picture right/down moves it right/down, the same distance the pointer moved.
      nudgeCrop((e.clientX - c.drag.x) / rect.width, (e.clientY - c.drag.y) / rect.height, 0);
      c.drag = { x: e.clientX, y: e.clientY };
    });
    function endDrag() {
      var c = state.crop;
      canvas.classList.remove('dragging');
      if (c && c.drag) { c.drag = null; commitCrop(); }
    }
    canvas.addEventListener('pointerup', endDrag);
    canvas.addEventListener('pointercancel', endDrag);

    canvas.addEventListener('wheel', function (e) {
      if (!state.crop) return;
      e.preventDefault();
      nudgeCrop(0, 0, e.deltaY < 0 ? 1.1 : 1 / 1.1);
    }, { passive: false });

    // Directional pad and zoom +/- buttons: fire once on click, then repeat while held.
    function repeatable(el, fire) {
      var timer = null, delay = null;
      function stop() {
        clearTimeout(timer);
        timer = null;
        if (delay !== null) commitCrop();
        delay = null;
      }
      function tick(first) {
        fire();
        delay = first ? 450 : Math.max(60, delay * 0.85);
        timer = setTimeout(function () { tick(false); }, delay);
      }
      el.addEventListener('pointerdown', function (e) {
        if (!state.crop || e.button > 0) return;
        e.preventDefault();
        delay = 0;
        tick(true);
      });
      ['pointerup', 'pointerleave', 'pointercancel'].forEach(function (ev) { el.addEventListener(ev, stop); });
      // Enter, Space and screen readers send a click without any pointer events (detail is then 0).
      el.addEventListener('click', function (e) { if (e.detail === 0 && state.crop) fire(); });
    }
    var STEP = 0.02, ROT_STEP = 2;
    // Each button moves (or rotates) the picture itself in the direction shown, the same way
    // dragging it would - not the viewing window.
    repeatable($('crop-left'), function () { nudgeCrop(-STEP, 0, 0); });
    repeatable($('crop-right'), function () { nudgeCrop(STEP, 0, 0); });
    repeatable($('crop-up'), function () { nudgeCrop(0, -STEP, 0); });
    repeatable($('crop-down'), function () { nudgeCrop(0, STEP, 0); });
    repeatable($('crop-zoom-in'), function () { nudgeCrop(0, 0, 1.05); });
    repeatable($('crop-zoom-out'), function () { nudgeCrop(0, 0, 1 / 1.05); });
    repeatable($('crop-rotate-cw'), function () { nudgeCrop(0, 0, 0, ROT_STEP); });
    repeatable($('crop-rotate-ccw'), function () { nudgeCrop(0, 0, 0, -ROT_STEP); });
    $('crop-center').addEventListener('click', function () {
      var c = state.crop;
      if (!c) return;
      c.value.x = 0.5;
      c.value.y = 0.5;
      drawCropPreview();
      commitCrop();
    });
    $('crop-center-h').addEventListener('click', function () {
      var c = state.crop;
      if (!c) return;
      c.value.x = 0.5;
      drawCropPreview();
      commitCrop();
    });
    $('crop-center-v').addEventListener('click', function () {
      var c = state.crop;
      if (!c) return;
      c.value.y = 0.5;
      drawCropPreview();
      commitCrop();
    });

    $('crop-zoom').addEventListener('input', function (e) {
      var c = state.crop;
      if (!c) return;
      c.value.z = clamp(Number(e.target.value) / 100, CROP_MIN, CROP_MAX);
      drawCropPreview();
      scheduleCrop();
    });
    $('crop-rotate').addEventListener('input', function (e) {
      var c = state.crop;
      if (!c) return;
      c.value.r = wrapDeg(Number(e.target.value));
      drawCropPreview();
      scheduleCrop();
    });
    $('crop-reset').addEventListener('click', function () {
      var c = state.crop;
      if (!c) return;
      c.value = defaultCrop(c.img, c.fit);
      drawCropPreview();
      commitCrop();
    });
    $('crop-done').addEventListener('click', closeCrop);
    $('crop-edit').addEventListener('click', function () {
      var game = selectedGame();
      if (game) openCrop(game);
    });
  }

  function applyIconFor(game) {
    var box = $('current');
    box.classList.add('busy');
    var style = state.settings.iconStyle || state.global.iconStyle;
    var stamp = ++state.iconSeq;
    state.iconFor = stamp;
    return iconFor(game, style).then(function (dataUrl) {
      if (state.iconFor !== stamp) return;
      state.settings.icon = dataUrl;
    }).catch(function () {
      if (state.iconFor !== stamp) return;
      state.settings.icon = '';
      iconStatus('No artwork found for \u201c' + game.name + '\u201d, so the button shows its default icon.');
    }).then(function () {
      if (state.iconFor !== stamp) return;
      box.classList.remove('busy');
      if (state.history.awaitOriginal) { state.history.original = snapshot(); state.history.awaitOriginal = false; }
      renderCurrent();
      saveSettings(true);
    });
  }

  /** A Launch button whose artwork couldn't be found when its game was picked: look again. */
  function findMissingIcon() {
    var s = state.settings;
    var game = selectedGame();
    if (state.mode !== 'launch' || !state.got.settings || !game || s.icon || ICON_STYLES.indexOf(s.iconStyle) === -1) return;
    if (state.httpOk === null || $('current').classList.contains('busy')) return; // too early, or already being looked up
    state.history.awaitOriginal = true;
    applyIconFor(game);
  }

  // ----------------------------------------------------- undo / redo

  /** The parts of the settings that make up the button's icon. */
  function snapshot() {
    var s = state.settings;
    return {
      icon: s.icon || '',
      iconStyle: s.iconStyle || '',
      crop: s.crop ? clone(s.crop) : null,
      sgdb: s.sgdb ? clone(s.sgdb) : null
    };
  }

  function sameSnap(a, b) {
    return a.icon === b.icon && a.iconStyle === b.iconStyle &&
      JSON.stringify(a.crop) === JSON.stringify(b.crop) && JSON.stringify(a.sgdb) === JSON.stringify(b.sgdb);
  }

  /** Remember the icon as it was before a change, so Undo can bring it back. */
  function pushHistory(snap) {
    var h = state.history;
    snap = snap || snapshot();
    if (h.past.length && sameSnap(h.past[h.past.length - 1], snap)) return;
    h.past.push(snap);
    if (h.past.length > HISTORY_MAX) h.past.shift();
    h.future = [];
    iconStatus('');
    renderHistory();
  }

  function applySnapshot(s) {
    if (state.crop) clearTimeout(state.crop.timer);
    state.crop = null;
    state.cropOpen = false;
    state.iconFor = ++state.iconSeq; // drop any icon still being built
    $('current').classList.remove('busy');
    var st = state.settings;
    st.icon = s.icon;
    if (s.iconStyle) st.iconStyle = s.iconStyle; else delete st.iconStyle;
    if (s.crop) st.crop = clone(s.crop); else delete st.crop;
    if (s.sgdb) st.sgdb = clone(s.sgdb); else delete st.sgdb;
    renderCurrent();
    renderIconStyle();
    markSgSelection();
    saveSettings(true);
    maybeStartSgdb();
  }

  function undo() {
    var h = state.history;
    if (!h.past.length) return;
    h.future.push(snapshot());
    applySnapshot(h.past.pop());
    iconStatus('Icon change undone.');
  }

  function redo() {
    var h = state.history;
    if (!h.future.length) return;
    h.past.push(snapshot());
    applySnapshot(h.future.pop());
    iconStatus('Icon change redone.');
  }

  function restoreOriginal() {
    var h = state.history;
    if (!h.original || sameSnap(h.original, snapshot())) return;
    h.past.push(snapshot());
    if (h.past.length > HISTORY_MAX) h.past.shift();
    h.future = [];
    applySnapshot(clone(h.original));
    iconStatus('Restored the icon this button had when you opened this panel.');
  }

  /** The line under Undo / Redo / Restore original: what the last of them did, or why an icon change failed. */
  function iconStatus(text) { $('icon-history-status').textContent = text || ''; }

  /**
   * OpenDeck keeps each button's panel loaded in the background and only hides it, so the page
   * is not reloaded when the panel is opened again. The plugin tells us when it is shown: start a
   * fresh history there, with "original" being the icon the button has right now.
   */
  function onPanelShown() {
    if (!state.initDone) return;
    var h = state.history;
    state.history = {
      past: [], future: [],
      original: h.awaitOriginal ? null : snapshot(),
      awaitOriginal: !!h.awaitOriginal  // a title was just picked and its icon is still being built
    };
    iconStatus('');
    renderHistory();
    if (state.mode !== 'launch') requestSlot(false);
    if (state.mode === 'friends') requestFriends(false);
    findMissingIcon();
    // Settings may have changed while this panel sat hidden.
    send({ event: 'getSettings', context: state.uuid });
    send({ event: 'getGlobalSettings', context: state.uuid });
    // The artwork wall may never have loaded while the panel sat in the background: try again.
    var sg = state.sgdb;
    if (!$('sgdb').hidden && !sg.items.length && !sg.loading && !sg.finding) reloadSgdb();
  }

  function renderHistory() {
    var h = state.history;
    var has = !!selectedGame();
    $('icon-history').hidden = !has;
    $('icon-undo').disabled = !h.past.length;
    $('icon-redo').disabled = !h.future.length;
    $('icon-original').disabled = !h.original || sameSnap(h.original, snapshot());
  }

  function bindHistory() {
    $('icon-undo').addEventListener('click', undo);
    $('icon-redo').addEventListener('click', redo);
    $('icon-original').addEventListener('click', restoreOriginal);
    document.addEventListener('keydown', function (e) {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      var t = e.target && e.target.tagName;
      if (t === 'INPUT' || t === 'TEXTAREA' || t === 'SELECT') return; // leave text editing alone
      var k = String(e.key).toLowerCase();
      if (k === 'z' && !e.shiftKey) { e.preventDefault(); undo(); }
      else if ((k === 'z' && e.shiftKey) || k === 'y') { e.preventDefault(); redo(); }
    });
  }

  // ------------------------------------------------------ SteamGridDB

  function sgKey() { return String(state.global.sgdbKey || '').trim(); }
  function sgHasKey() { return /^[A-Za-z0-9]{8,128}$/.test(sgKey()); }
  function sgStatus(text) { $('sg-status').textContent = text || ''; renderSgLoad(); }

  /**
   * The Load / Reload artwork button: shown whenever nothing is being fetched, so the wall can
   * always be (re)loaded, e.g. if an earlier attempt failed while the panel was in the background.
   */
  function renderSgLoad() {
    var sg = state.sgdb, b = $('sg-load');
    b.hidden = sg.loading || sg.finding || !selectedGame();
    b.innerHTML = sg.items.length ? '&#8635; Reload artwork' : '&#8635; Load artwork';
  }

  /** Starts the SteamGridDB lookup and first page of artwork over, as if the option had just been picked. */
  function reloadSgdb() {
    var sg = state.sgdb;
    sg.started = '';
    sg.seq++;
    sg.loading = false;
    maybeStartSgdb();
  }

  /** Ask the plugin something and wait for the answer carrying the same requestId. */
  function sgCall(cmd, payload) {
    return new Promise(function (resolve, reject) {
      var id = ++state.reqId;
      state.sgWait[id] = { resolve: resolve, reject: reject };
      payload.cmd = cmd;
      payload.requestId = id;
      payload.key = sgKey();
      toPlugin(payload);
      setTimeout(function () {
        if (!state.sgWait[id]) return;
        delete state.sgWait[id];
        var err = new Error('SteamGridDB didn’t answer in time.');
        err.code = 'timeout';
        reject(err);
      }, 25000);
    });
  }

  function onSgReply(p) {
    var w = state.sgWait[p.requestId];
    if (!w) return;
    delete state.sgWait[p.requestId];
    w.resolve(p);
  }

  function sgImageData(url) {
    return new Promise(function (resolve) {
      var first = !state.sgImgWait[url];
      (state.sgImgWait[url] = state.sgImgWait[url] || []).push(resolve);
      if (first) {
        toPlugin({ cmd: 'sgdbImage', url: url });
        setTimeout(function () { settleSgImage(url, null); }, 20000);
      }
    });
  }
  function settleSgImage(url, dataUrl) {
    var waiting = state.sgImgWait[url];
    if (!waiting) return;
    delete state.sgImgWait[url];
    waiting.forEach(function (fn) { fn(dataUrl); });
  }
  function onSgImage(p) { settleSgImage(p.url, p.dataUrl || null); }

  function sgHttpUrl(url) { return state.base + '/sgdb/art?u=' + encodeURIComponent(url); }

  /** Loads artwork into a canvas-safe Image: from the plugin's local server, or over the socket if that is unreachable. */
  function loadRemoteImage(url) {
    return new Promise(function (resolve, reject) {
      function fromSocket() {
        sgImageData(url).then(function (data) {
          if (!data) return reject(new Error('no artwork'));
          var im = new Image();
          im.onload = function () { resolve(im); };
          im.onerror = function () { reject(new Error('bad image')); };
          im.src = data;
        });
      }
      if (state.httpOk === false || !state.base) return fromSocket();
      var im = new Image();
      im.crossOrigin = 'anonymous';
      im.onload = function () { resolve(im); };
      im.onerror = fromSocket;
      im.src = sgHttpUrl(url);
    });
  }

  function loadRemoteThumb(img, url) {
    img.onload = function () { img.classList.remove('empty'); };
    function viaSocket() {
      sgImageData(url).then(function (data) {
        if (data) img.src = data; else img.classList.add('empty');
      });
    }
    if (!state.base || state.httpOk === false) { viaSocket(); return; }
    img.onerror = function () { if (state.httpOk === false) viaSocket(); else img.classList.add('empty'); };
    img.src = sgHttpUrl(url);
  }

  /** Starts (once per title) the lookup of the game on SteamGridDB and the first page of artwork. */
  function maybeStartSgdb() {
    var game = selectedGame();
    if ($('icon-style').value !== 'sgdb' || !game) return;
    var sg = state.sgdb;
    renderSgdb();
    if (!sgHasKey() || sg.badKey) return;
    if (sg.started === game.key) return;
    sg.started = game.key;
    var saved = state.settings.sgdbGame;
    if (saved && saved.id) {
      sg.game = saved;
      renderSgdb();
      loadSgAssets(true);
      return;
    }
    sg.game = null;
    sg.finding = true;
    sgStatus('Finding “' + game.name + '” on SteamGridDB…');
    renderSgdb();
    var steamId = game.kind === 'steam' && /^\d+$/.test(game.id) ? game.id : '';
    sgCall('sgdbGame', { steamAppId: steamId, name: game.name }).then(function (r) {
      if (state.sgdb.started !== game.key) return;
      sg.finding = false;
      if (!r.game) {
        sgStatus('SteamGridDB doesn’t know “' + game.name + '” by that name. Search for it above.');
        $('sg-search').focus();
        return;
      }
      sg.game = r.game;
      state.settings.sgdbGame = { id: r.game.id, name: r.game.name };
      saveSettings(false);
      renderSgdb();
      loadSgAssets(true);
    }).catch(function (e) {
      if (state.sgdb.started !== game.key) return;
      sg.finding = false;
      sgError(e);
    });
  }

  function sgError(err) {
    state.sgdb.loading = false;
    state.sgdb.finding = false;
    if (err && (err.code === 'bad_key' || err.code === 'no_key')) {
      state.sgdb.badKey = true;
      state.sgdb.started = '';
      $('sg-setup-msg').textContent = err.code === 'bad_key' ? 'SteamGridDB rejected that key. Check it and paste it again.' : '';
      renderSgdb();
      return;
    }
    sgStatus((err && err.message) || 'Something went wrong talking to SteamGridDB.');
  }

  function renderSgdb() {
    var sg = state.sgdb;
    var needKey = !sgHasKey() || sg.badKey;
    $('sg-setup').hidden = !needKey;
    $('sg-main').hidden = needKey;
    if (needKey) return;
    $('sg-game').textContent = sg.game ? sg.game.name : 'SteamGridDB';
    Array.prototype.forEach.call(document.querySelectorAll('.sg-tabs [data-type]'), function (b) {
      b.setAttribute('aria-selected', String(b.dataset.type === sg.type));
    });
    renderSgFilters();
    renderSgLoad();
    var art = state.settings.sgdb;
    $('sg-picked').hidden = !art;
    if (art) {
      $('sg-picked-name').textContent = 'Using ' + (SG_NAMES[art.type] || 'artwork').replace(/s$/, '') + ' #' + art.id;
      $('sg-picked-sub').textContent = (art.w && art.h ? art.w + '×' + art.h : '') + (art.author ? (art.w ? ' · ' : '') + 'by ' + art.author : '');
      $('sg-crop').hidden = state.cropOpen;
    }
  }

  function renderSgFilters() {
    var sg = state.sgdb;
    var style = $('sg-style'), dim = $('sg-dim');
    var sig = sg.type + '|' + sg.style + '|' + sg.dim;
    if (style.dataset.sig === sig) return;
    style.dataset.sig = sig;
    style.textContent = '';
    var any = document.createElement('option');
    any.value = ''; any.textContent = 'All styles';
    style.appendChild(any);
    (SG_STYLES[sg.type] || []).forEach(function (s) {
      var o = document.createElement('option');
      o.value = s[0]; o.textContent = s[1];
      style.appendChild(o);
    });
    style.value = sg.style;
    var dims = SG_DIMS[sg.type];
    $('sg-dim-wrap').hidden = !dims;
    dim.textContent = '';
    (dims || []).forEach(function (d) {
      var o = document.createElement('option');
      o.value = d[0]; o.textContent = d[1];
      dim.appendChild(o);
    });
    dim.value = sg.dim;
  }

  function sgFiltersChanged() {
    if ($('sgdb').hidden || !state.sgdb.game) return;
    loadSgAssets(true);
  }

  /** Fetches the next (or first) page of artwork for the current game, tab and filters. */
  function loadSgAssets(reset) {
    var sg = state.sgdb;
    if (!sg.game || !sgHasKey()) return;
    if (reset) {
      sg.items = []; sg.page = 0; sg.hasMore = false;
      $('sg-grid').textContent = '';
      $('sg-more').hidden = true;
    } else if (sg.loading || !sg.hasMore) return;
    var seq = ++sg.seq;
    var page = reset ? 0 : sg.page + 1;
    sg.loading = true;
    sgStatus('Loading…');
    sgCall('sgdbAssets', {
      gameId: sg.game.id, type: sg.type, styles: sg.style ? [sg.style] : [],
      dimensions: sg.dim ? sg.dim.split(',') : [], page: page,
      nsfw: !!state.global.sgdbNsfw, humor: !!state.global.sgdbHumor
    }).then(function (r) {
      if (seq !== sg.seq) return; // a newer request (other tab, filter or game) took over
      sg.loading = false;
      if (r.base && !state.base) {
        state.base = artworkBase(r.base);
        probeHttp().then(function (ok) { state.httpOk = ok; if (!ok) renderSgGrid(true); });
      }
      var known = {};
      sg.items.forEach(function (i) { known[i.id] = true; });
      var fresh = (r.items || []).filter(function (i) { return !known[i.id]; });
      var from = sg.items.length;
      sg.items = sg.items.concat(fresh);
      sg.page = r.page || page;
      sg.hasMore = !!r.hasMore && fresh.length > 0;
      renderSgGrid(false, from);
      sgStatus(sg.items.length ? '' : 'Nothing on SteamGridDB for this game with these filters.');
      $('sg-more').hidden = !sg.hasMore;
    }).catch(function (e) { if (seq === sg.seq) sgError(e); });
  }

  function sgIsPicked(item) {
    var art = state.settings.sgdb;
    return !!art && art.id === item.id && art.type === state.sgdb.type;
  }

  function sgCard(item) {
    var b = el('button', 'sg-card');
    b.type = 'button';
    b.setAttribute('role', 'option');
    b.setAttribute('aria-selected', String(sgIsPicked(item)));
    b.dataset.id = String(item.id);
    var ar = item.width && item.height ? item.width / item.height : 1;
    b.style.setProperty('--ar', clamp(ar, 0.4, 3).toFixed(3));
    var img = el('img', 'empty');
    img.alt = '';
    img.loading = 'lazy';
    b.appendChild(img);
    var meta = (item.width && item.height ? item.width + '×' + item.height : '') + (item.author ? ' · ' + item.author : '');
    b.appendChild(el('span', 'sg-meta', meta));
    b.appendChild(el('span', 'sg-check', '✓'));
    b.title = (item.author ? 'By ' + item.author + '\n' : '') + (item.style ? 'Style: ' + item.style.replace(/_/g, ' ') + '\n' : '') +
      (item.upvotes || item.downvotes ? '▲ ' + item.upvotes + '  ▼ ' + item.downvotes : '');
    b.setAttribute('aria-label', 'Artwork ' + item.id + (meta ? ', ' + meta : ''));
    loadRemoteThumb(img, item.thumb || item.url);
    b.addEventListener('click', function () { pickSgdb(item, b); });
    return b;
  }

  function renderSgGrid(all, from) {
    var grid = $('sg-grid');
    var sg = state.sgdb;
    if (all) { grid.textContent = ''; from = 0; }
    for (var i = from || 0; i < sg.items.length; i++) grid.appendChild(sgCard(sg.items[i]));
  }

  function markSgSelection() {
    var sg = state.sgdb;
    Array.prototype.forEach.call($('sg-grid').querySelectorAll('.sg-card'), function (c) {
      var item = sg.items.filter(function (i) { return String(i.id) === c.dataset.id; })[0];
      c.setAttribute('aria-selected', String(!!item && sgIsPicked(item)));
    });
    if (!$('sgdb').hidden) renderSgdb();
  }

  /**
   * Puts SteamGridDB art on the button: downloads it, builds the key icon (using the art's own crop
   * if it has one) and saves. `before` is the icon as it was, kept so Undo can restore it.
   */
  function setSgdbArt(art, before, card) {
    var stamp = ++state.iconSeq;
    state.iconFor = stamp;
    $('current').classList.add('busy');
    if (card) card.classList.add('busy');
    return loadRemoteImage(art.url).then(function (img) {
      if (state.iconFor !== stamp) return;
      if (state.crop) { clearTimeout(state.crop.timer); state.crop = null; }
      state.cropOpen = false;
      if (before) pushHistory(before);
      state.settings.sgdb = art;
      state.settings.iconStyle = 'sgdb';
      state.settings.icon = compose(img, 'sgdb');
      renderCurrent();
      renderIconStyle();
      markSgSelection();
      saveSettings(true);
    }).catch(function () {
      if (state.iconFor === stamp) sgStatus('Couldn’t download that artwork. Try another, or check your connection.');
    }).then(function () {
      if (card) card.classList.remove('busy');
      if (state.iconFor === stamp) $('current').classList.remove('busy');
    });
  }

  function pickSgdb(item, card) {
    var sg = state.sgdb;
    if (!sg.game || !selectedGame()) return;
    setSgdbArt({
      gameId: sg.game.id, type: sg.type, id: item.id, url: item.url, thumb: item.thumb,
      w: item.width, h: item.height, author: item.author, style: item.style
    }, snapshot(), card);
  }

  /** Forget the browsed game and its artwork (a different title was picked). */
  function resetSgdb() {
    var sg = state.sgdb;
    sg.started = '';
    sg.game = null;
    sg.items = []; sg.page = 0; sg.hasMore = false; sg.loading = false; sg.finding = false;
    sg.type = 'grids'; sg.style = ''; sg.dim = '';
    sg.seq++;          // answers to requests for the old title are ignored
    sg.searchSeq++;
    $('sg-grid').textContent = '';
    $('sg-more').hidden = true;
    $('sg-search').value = '';
    closeSgSuggest();
    sgStatus('');
  }

  function chooseSgGame(g) {
    var sg = state.sgdb;
    closeSgSuggest();
    $('sg-search').value = '';
    sg.game = { id: g.id, name: g.name };
    state.settings.sgdbGame = { id: g.id, name: g.name };
    saveSettings(false);
    renderSgdb();
    loadSgAssets(true);
  }

  function closeSgSuggest() {
    $('sg-suggest').hidden = true;
    $('sg-search').setAttribute('aria-expanded', 'false');
    state.sgdb.results = [];
    state.sgdb.active = -1;
  }

  function renderSgSuggest(note) {
    var sg = state.sgdb;
    var ul = $('sg-suggest');
    ul.textContent = '';
    if (note) ul.appendChild(el('li', 'note', note));
    sg.results.forEach(function (g, i) {
      var li = el('li', i === sg.active ? 'active' : '', g.name);
      li.setAttribute('role', 'option');
      li.addEventListener('mousedown', function (e) { e.preventDefault(); chooseSgGame(g); });
      ul.appendChild(li);
    });
    ul.hidden = !(note || sg.results.length);
    $('sg-search').setAttribute('aria-expanded', String(!ul.hidden));
  }

  /** Saves the SteamGridDB key. `line` is the message line next to the box it was typed in. */
  function saveSgKey(raw, line) {
    var v = String(raw || '').trim();
    $('sg-setup-msg').textContent = $('opt-sgdb-key-msg').textContent = '';
    if (v && !/^[A-Za-z0-9]{8,128}$/.test(v)) {
      line.textContent = 'Not saved: that doesn’t look like a SteamGridDB API key (8 or more letters and numbers).';
      return;
    }
    state.global.sgdbKey = v;
    state.sgdb.badKey = false;
    state.sgdb.started = '';
    saveGlobal();
    $('opt-sgdb-key').value = v;
    $('sg-key').value = '';
    renderSgdb();
    maybeStartSgdb();
  }

  function bindSgdb() {
    var save = function () { saveSgKey($('sg-key').value, $('sg-setup-msg')); };
    $('sg-key-save').addEventListener('click', save);
    $('sg-key').addEventListener('keydown', function (e) { if (e.key === 'Enter') { e.preventDefault(); save(); } });
    $('sg-key-open').addEventListener('click', function () { send({ event: 'openUrl', payload: { url: SG_API_PAGE } }); });

    Array.prototype.forEach.call(document.querySelectorAll('.sg-tabs [data-type]'), function (b) {
      b.addEventListener('click', function () {
        var sg = state.sgdb;
        if (sg.type === b.dataset.type) return;
        sg.type = b.dataset.type;
        sg.style = ''; sg.dim = '';
        renderSgdb();
        loadSgAssets(true);
      });
    });
    $('sg-style').addEventListener('change', function (e) { state.sgdb.style = e.target.value; loadSgAssets(true); });
    $('sg-dim').addEventListener('change', function (e) { state.sgdb.dim = e.target.value; loadSgAssets(true); });
    $('sg-more').addEventListener('click', function () { loadSgAssets(false); });
    $('sg-load').addEventListener('click', reloadSgdb);

    // Keep loading as the wall is scrolled to the bottom.
    $('sg-grid').addEventListener('scroll', function () {
      var g = $('sg-grid');
      if (g.scrollTop + g.clientHeight >= g.scrollHeight - 160) loadSgAssets(false);
    });

    var search = $('sg-search');
    search.addEventListener('input', function () {
      var sg = state.sgdb;
      clearTimeout(sg.searchTimer);
      var term = search.value.trim();
      if (term.length < 2) { closeSgSuggest(); return; }
      sg.searchTimer = setTimeout(function () {
        var n = ++sg.searchSeq;
        sgCall('sgdbSearch', { term: term }).then(function (r) {
          if (n !== sg.searchSeq) return;
          sg.results = r.results || [];
          sg.active = sg.results.length ? 0 : -1;
          renderSgSuggest(sg.results.length ? '' : 'No games found.');
        }).catch(function (e) { if (n === sg.searchSeq) { closeSgSuggest(); sgError(e); } });
      }, 300);
    });
    search.addEventListener('keydown', function (e) {
      var sg = state.sgdb;
      if (e.key === 'ArrowDown' && sg.results.length) { e.preventDefault(); sg.active = Math.min(sg.active + 1, sg.results.length - 1); renderSgSuggest(''); }
      else if (e.key === 'ArrowUp' && sg.results.length) { e.preventDefault(); sg.active = Math.max(sg.active - 1, 0); renderSgSuggest(''); }
      else if (e.key === 'Enter' && sg.results[sg.active]) { e.preventDefault(); chooseSgGame(sg.results[sg.active]); }
      else if (e.key === 'Escape') { closeSgSuggest(); }
    });
    search.addEventListener('blur', function () { setTimeout(closeSgSuggest, 120); });

    $('sg-crop').addEventListener('click', function () {
      var game = selectedGame();
      if (game) openCrop(game);
    });
  }

  // ------------------------------------------------------------- choose

  function choose(game) {
    if (state.mode.indexOf('pool') === 0) { togglePoolItem(game); return; }
    closeList();
    if (game.custom) {
      rememberCustom(game);
      game = state.games.filter(function (g) { return g.key === game.key; })[0] || game;
    }
    $('search').value = '';
    state.settings.selected = { key: game.key, id: game.id, kind: game.kind, name: game.name };
    // New entries start from the current default, then keep their own style: later changes to the
    // default must not touch this button.
    state.settings.iconStyle = state.global.iconStyle;
    delete state.settings.crop; // a crop belongs to the title it was made for
    delete state.settings.sgdb; // and so does SteamGridDB art
    delete state.settings.sgdbGame;
    resetSgdb();
    state.history = { past: [], future: [], original: null, awaitOriginal: true };
    iconStatus('');
    if (state.crop) clearTimeout(state.crop.timer);
    state.crop = null;
    state.cropOpen = false;
    setUrl(SU.forGame(game, state.global.defaultMethod));
    renderCurrent();
    renderIconStyle();
    saveSettings(true);
    // A game with a saved icon (from this or any other button) starts with that.
    var stamp = ++state.iconSeq;
    state.iconFor = stamp;
    askStored(game).then(function (entry) {
      if (state.iconFor !== stamp) return;
      if (entry && entry.icon) applyStored(entry);
      else applyIconFor(game);
    });
  }

  function askStored(game) {
    return new Promise(function (resolve) {
      var id = ++state.reqId;
      state.storedWait.set(id, resolve);
      toPlugin({ cmd: 'storedIcon', key: game.key, requestId: id });
      setTimeout(function () { settleStored({ requestId: id, entry: null }); }, 4000);
    });
  }
  function settleStored(p) {
    var fn = state.storedWait.get(p.requestId);
    if (typeof fn !== 'function') return;
    state.storedWait.delete(p.requestId);
    fn(p.entry || null);
  }

  function applyStored(entry) {
    var st = state.settings;
    st.icon = entry.icon;
    st.iconStyle = entry.iconStyle || 'saved';
    ['crop', 'sgdb', 'sgdbGame'].forEach(function (k) { if (entry[k]) st[k] = clone(entry[k]); else delete st[k]; });
    if (state.history.awaitOriginal) { state.history.original = snapshot(); state.history.awaitOriginal = false; }
    renderCurrent();
    renderIconStyle();
    saveSettings(true);
  }

  // ----------------------------------------------- dynamic buttons (slots)

  function requestSlot(refresh) {
    var id = ++state.slot.reqId;
    toPlugin({ cmd: 'slotState', requestId: id, refresh: !!refresh });
  }

  /**
   * The plugin says which game this button shows (and holds it there while the panel is open).
   * A different game than before starts a fresh editor and history.
   */
  function onSlotState(p) {
    if (p.requestId && p.requestId !== state.slot.reqId) return; // an older answer
    var sl = state.slot;
    var before = sl.game ? sl.game.key : '';
    sl.loaded = true;
    sl.held = !!p.held;
    sl.items = p.items || [];
    sl.steamFound = p.steamFound !== false;
    sl.extra = p;
    var g = p.game ? makeGame(p.game) : null;
    sl.game = g;
    var icon = p.iconSettings || {};
    if ((g ? g.key : '') !== before) {
      clearTimeout(state.saveTimer);
      if (state.crop) clearTimeout(state.crop.timer);
      state.crop = null;
      state.cropOpen = false;
      state.iconFor = ++state.iconSeq;
      state.settings = g ? { selected: { key: g.key, id: g.id, kind: g.kind, name: g.name } } : {};
      ['icon', 'iconStyle', 'crop', 'sgdb', 'sgdbGame'].forEach(function (k) { if (icon[k]) state.settings[k] = clone(icon[k]); });
      resetSgdb();
      state.history = { past: [], future: [], original: snapshot(), awaitOriginal: false };
      iconStatus('');
    } else if (g && !state.cropOpen && iconSig(icon) !== iconSig(state.settings)) {
      adoptIcon(icon);
    }
    renderCurrent();
    renderIconStyle();
    renderSlot();
    maybeStartSgdb();
  }

  function slotSubtitle(g) {
    if (state.mode.indexOf('pool') === 0) {
      var pool = state.mode === 'pool-knob' ? currentPool() : null;
      return (pool ? 'From ' + pool.name + '. ' : '') + 'The icon you set here is saved for this game.';
    }
    if (state.mode === 'friends') {
      var x = state.slot.extra || {};
      var who = x.who ? 'Started by ' + x.who.name + (x.who.since ? ' ' + ago(x.who.since / 1000) : '') + '. ' : 'The last game a friend played. ';
      return who + (x.owned === false ? 'You don’t own it, so pressing opens its store page.' : 'Pressing the button launches it.');
    }
    var it = state.slot.items.filter(function (i) { return i.key === g.key; })[0];
    var when = it && it.t ? 'Last played ' + ago(it.t) + '. ' : '';
    return when + 'Pressing the button launches it.';
  }

  function slotEmptyText() {
    if (!state.slot.loaded) return '';
    if (state.mode === 'pool-knob') return currentPool() ? 'This pool is empty: add games below.' : 'Choose or create a pool below.';
    if (state.mode === 'pool-display') return state.global.pools.length ? 'Nothing picked yet in these pools.' : 'Create a pool below (or on a Pool Knob).';
    if (state.mode === 'friends') {
      var x = state.slot.extra || {};
      if (!x.hasKey) return 'Add your Steam Web API key below to follow friends.';
      if (x.error) return x.error.message || 'Couldn’t reach Steam.';
      if (!(state.actionSettings.friends || []).length) return 'Choose friends to follow below.';
      return 'Nobody you follow is playing a game that fits right now' +
        (x.idle ? ', so the button shows ' + x.idle.name + ' (' + (STATE_NAMES[x.idle.state] || 'online') + ').' : '.');
    }
    if (!state.slot.steamFound) return 'Steam wasn’t found. Set the Steam folder under Settings.';
    return 'Fewer than ' + rank() + ' recently played games were found, so the button shows its default icon.';
  }

  function ago(t) {
    var s = Math.max(0, Date.now() / 1000 - t);
    if (s < 90) return 'just now';
    if (s < 3600) return Math.round(s / 60) + ' min ago';
    if (s < 86400) return Math.round(s / 3600) + ' h ago';
    var d = Math.round(s / 86400);
    if (d === 1) return 'yesterday';
    if (d < 30) return d + ' days ago';
    return new Date(t * 1000).toLocaleDateString();
  }

  function rank() {
    var n = Math.round(Number(state.actionSettings.rank) || 1);
    return Math.min(RECENT_MAX, Math.max(1, n));
  }

  function renderSlot() {
    $('slot-held').hidden = !(state.slot.held && state.slot.game);
    if (state.mode === 'friends') { renderFriendsPanel(); return; }
    if (state.mode.indexOf('pool') === 0) { renderPoolPanel(); return; }
    if (state.mode !== 'recent') return;
    var input = $('rank');
    if (document.activeElement !== input) input.value = String(rank());
    $('show-name').checked = !!state.actionSettings.showName;
    $('method-hint').textContent = { run: 'steam://run', launch: 'steam://launch', dialog: 'steam://launch/…/dialog' }[state.global.defaultMethod] || 'steam://run';
    keepFocus($('recent-list'), drawRecent);
  }

  function drawRecent() {
    var ol = $('recent-list');
    ol.textContent = '';
    state.slot.items.forEach(function (it, i) {
      var li = document.createElement('li');
      var b = el('button');
      b.type = 'button';
      b.setAttribute('aria-current', String(i + 1 === rank()));
      b.title = 'Show this one on the button';
      b.appendChild(el('span', 'rank', (i + 1) + '.'));
      b.appendChild(el('span', 'name', it.name));
      b.appendChild(el('span', 'when', it.t ? ago(it.t) : ''));
      b.addEventListener('click', function () { setRank(i + 1); });
      li.appendChild(b);
      ol.appendChild(li);
    });
  }

  function setRank(n) {
    n = Math.min(RECENT_MAX, Math.max(1, Math.round(Number(n) || 1)));
    if (n === rank() && state.actionSettings.rank) return;
    state.actionSettings.rank = n;
    saveActionSettings();
    renderSlot();
  }

  function bindSlot() {
    if (state.mode === 'friends') { bindFriends(); return; }
    if (state.mode.indexOf('pool') === 0) { bindPools(); return; }
    if (state.mode !== 'recent') return;
    var input = $('rank');
    input.addEventListener('change', function () { setRank(input.value); input.value = String(rank()); });
    $('show-name').addEventListener('change', function (e) { state.actionSettings.showName = e.target.checked; saveActionSettings(); });
    $('slot-refresh').addEventListener('click', function () { requestSlot(true); });
  }

  // ------------------------------------------------------------- pools

  function cleanPools(list) {
    var seen = {};
    return list.filter(function (p) {
      var ok = p && typeof p.id === 'string' && /^[a-z0-9]{1,24}$/i.test(p.id) && !seen[p.id];
      if (ok) seen[p.id] = true;
      return ok;
    }).slice(0, 100).map(function (p) {
      var keys = {};
      return {
        id: p.id, name: String(p.name || 'Pool').slice(0, 60),
        sort: p.sort === 'name' || p.sort === 'recent' ? p.sort : 'manual',
        items: (Array.isArray(p.items) ? p.items : []).filter(function (g) {
          var ok = g && /^[scn]\d{1,10}$/.test(String(g.key)) && !keys[g.key];
          if (ok) keys[g.key] = true;
          return ok;
        }).slice(0, MAX_POOL_ITEMS).map(function (g) {
          return { key: String(g.key), kind: g.kind === 'nonsteam' ? 'nonsteam' : 'steam', id: String(g.id || String(g.key).slice(1)), name: String(g.name || '') };
        })
      };
    });
  }

  function poolById(id) { return state.global.pools.filter(function (p) { return p.id === id; })[0] || null; }
  /** The knob's own pool. */
  function currentPool() { return poolById(state.actionSettings.pool); }
  /** The pool the editor shows: the knob's pool, or the one picked in a display's "Edit pool". */
  function editingPool() {
    if (state.mode === 'pool-knob') return currentPool();
    return poolById(state.pool.editing) || state.global.pools[0] || null;
  }

  function savePools() {
    saveGlobal();
    renderPoolPanel();
    if (state.open) renderList();
  }

  function newPool() {
    var n = state.global.pools.length + 1;
    var names = state.global.pools.map(function (p) { return p.name; });
    while (names.indexOf('Pool ' + n) !== -1) n++;
    var pool = { id: 'p' + Date.now().toString(36) + Math.floor(Math.random() * 1e6).toString(36), name: 'Pool ' + n, sort: 'manual', items: [] };
    state.global.pools.push(pool);
    if (state.mode === 'pool-knob') { state.actionSettings.pool = pool.id; saveActionSettings(); }
    else state.pool.editing = pool.id;
    savePools();
    var name = $('pool-name');
    name.focus();
    name.select();
  }

  function deletePool() {
    var pool = editingPool();
    if (!pool) return;
    if (!state.pool.deleteArmed) {
      state.pool.deleteArmed = true;
      $('pool-delete').textContent = 'Delete “' + pool.name + '”?';
      setTimeout(function () { state.pool.deleteArmed = false; renderPoolPanel(); }, 4000);
      return;
    }
    state.pool.deleteArmed = false;
    state.global.pools = state.global.pools.filter(function (p) { return p.id !== pool.id; });
    if (state.mode === 'pool-knob') { delete state.actionSettings.pool; saveActionSettings(); }
    else {
      state.pool.editing = '';
      var ids = (state.actionSettings.pools || []).filter(function (id) { return id !== pool.id; });
      if (ids.length !== (state.actionSettings.pools || []).length) { state.actionSettings.pools = ids; saveActionSettings(); }
    }
    savePools();
  }

  function togglePoolItem(game) {
    var pool = editingPool();
    if (!pool) {
      newPool();
      pool = editingPool();
    }
    if (game.custom) rememberCustom(game);
    var i = -1;
    pool.items.forEach(function (it, n) { if (it.key === game.key) i = n; });
    if (i !== -1) pool.items.splice(i, 1);
    else if (pool.items.length < MAX_POOL_ITEMS) pool.items.push({ key: game.key, kind: game.kind, id: String(game.id), name: game.name });
    savePools();
  }

  function moveItem(from, to) {
    var pool = editingPool();
    if (!pool || from === to || from < 0 || to < 0 || from >= pool.items.length || to > pool.items.length) return;
    var it = pool.items.splice(from, 1)[0];
    pool.items.splice(to > from ? to - 1 : to, 0, it);
    savePools();
  }

  function poolThumb(img, key) {
    img.onload = function () { img.style.visibility = ''; };
    img.style.visibility = 'hidden';
    if (state.base && state.httpOk !== false) {
      img.onerror = function () { requestImage(key, 'thumb').then(function (u) { if (u) img.src = u; }); };
      img.src = state.base + '/img/' + encodeURIComponent(key) + '/thumb';
    } else requestImage(key, 'thumb').then(function (u) { if (u) img.src = u; });
  }

  var TURN_ACTIONS = ['next', 'previous', 'random', 'back'];
  /** What turning one way does (the knob's own setting, or the older single "turn" mode). */
  function turnAction(s, clockwise) {
    var own = s[clockwise ? 'cw' : 'ccw'];
    if (TURN_ACTIONS.indexOf(own) !== -1) return own;
    if (s.turn === 'random') return clockwise ? 'random' : 'back';
    if (s.turn === 'shuffle') return 'random';
    return clockwise ? 'next' : 'previous';
  }

  function drawPoolItems(ol, pool, manual) {
    var curKey = state.slot.game ? state.slot.game.key : '';
    ol.textContent = '';
    pool.items.forEach(function (it, i) {
      var li = el('li', it.key === curKey ? 'picked' : '');
      li.dataset.index = String(i);
      if (manual) li.draggable = true;
      var img = el('img');
      img.alt = '';
      poolThumb(img, it.key);
      li.appendChild(img);
      var name = it.name || it.key;
      li.appendChild(el('span', 'pname', name));
      if (manual) {
        var up = el('button', 'icon-btn', '↑');
        up.type = 'button'; up.disabled = i === 0; up.setAttribute('aria-label', 'Move ' + name + ' up');
        up.addEventListener('click', function () { moveItem(i, i - 1); focusPoolItem(i - 1, 0); });
        var down = el('button', 'icon-btn', '↓');
        down.type = 'button'; down.disabled = i === pool.items.length - 1; down.setAttribute('aria-label', 'Move ' + name + ' down');
        down.addEventListener('click', function () { moveItem(i, i + 2); focusPoolItem(i + 1, 1); });
        li.appendChild(up);
        li.appendChild(down);
      }
      var del = el('button', 'icon-btn', '×');
      del.type = 'button';
      del.setAttribute('aria-label', 'Take ' + name + ' out of the pool');
      del.addEventListener('click', function () {
        var now = editingPool(); // looked up again: `pool` is replaced when the settings are read again
        if (!now) return;
        now.items.splice(i, 1);
        savePools();
      });
      li.appendChild(del);
      ol.appendChild(li);
    });
  }

  /** After a move, keeps the focus on the same arrow of the game that moved (or its other arrow, at the end of the list). */
  function focusPoolItem(index, arrow) {
    var li = $('pool-items').children[index];
    var b = li && li.querySelectorAll('button');
    if (b && b.length) (b[arrow].disabled ? b[1 - arrow] : b[arrow]).focus();
  }

  function renderPoolPanel() {
    if (state.mode.indexOf('pool') !== 0) return;
    var pools = state.global.pools;
    var knob = state.mode === 'pool-knob';
    var pool = editingPool();
    $('pool-select-label').textContent = knob ? 'This knob\u2019s pool' : 'Pool to edit';

    var sel = $('pool-select');
    sel.textContent = '';
    if (knob && !pool) {
      var none = el('option', '', pools.length ? 'Choose a pool…' : 'No pools yet: create one');
      none.value = '';
      sel.appendChild(none);
    }
    pools.forEach(function (p) {
      var o = el('option', '', p.name + ' (' + p.items.length + ')');
      o.value = p.id;
      sel.appendChild(o);
    });
    sel.value = pool ? pool.id : '';
    sel.disabled = !pools.length;
    $('pool-delete').disabled = !pool;
    if (!state.pool.deleteArmed) $('pool-delete').textContent = 'Delete';

    $('pool-editor').hidden = !pool;
    if (pool) {
      if (document.activeElement !== $('pool-name')) $('pool-name').value = pool.name;
      $('pool-sort').value = pool.sort;
      var manual = pool.sort === 'manual';
      // Only redraw the list when it changed: a redraw swallows a click that has just started on it.
      var ol = $('pool-items');
      var sig = JSON.stringify([pool.id, manual, pool.items, state.slot.game ? state.slot.game.key : '', state.base, state.httpOk]);
      if (ol.dataset.sig !== sig) {
        ol.dataset.sig = sig;
        keepFocus(ol, function () { drawPoolItems(ol, pool, manual); });
      }
      $('pool-items-hint').textContent = !pool.items.length ? 'No games yet.' :
        pool.items.length + ' game' + (pool.items.length === 1 ? '' : 's') + '.' + (manual ? ' Drag them, or use the arrows, to change the order.' : ' Switch to “Your order” to arrange them by hand.');
    }

    if (knob) {
      var s = state.actionSettings;
      $('knob-cw').value = turnAction(s, true);
      $('knob-ccw').value = turnAction(s, false);
      $('knob-press').value = s.press === 'random' || s.press === 'none' ? s.press : 'launch';
      $('knob-touch').value = s.touch === 'random' || s.touch === 'none' ? s.touch : 'launch';
    } else {
      keepFocus($('display-pools'), drawDisplayPools);
    }
  }

  function drawDisplayPools() {
    var box = $('display-pools'), pools = state.global.pools;
    box.textContent = '';
    var chosen = Array.isArray(state.actionSettings.pools) ? state.actionSettings.pools : [];
    pools.forEach(function (p) {
      var lab = el('label');
      var cb = el('input');
      cb.type = 'checkbox';
      cb.checked = chosen.indexOf(p.id) !== -1;
      cb.addEventListener('change', function () {
        var ids = (state.actionSettings.pools || []).filter(function (id) { return id !== p.id && poolById(id); });
        if (cb.checked) ids.push(p.id);
        state.actionSettings.pools = ids;
        saveActionSettings();
      });
      lab.appendChild(cb);
      lab.appendChild(document.createTextNode(p.name));
      box.appendChild(lab);
    });
    if (!pools.length) box.appendChild(el('span', 'hint', 'No pools yet.'));
  }

  function bindPools() {
    $('pool-select').addEventListener('change', function (e) {
      if (state.mode === 'pool-knob') { state.actionSettings.pool = e.target.value; saveActionSettings(); }
      else state.pool.editing = e.target.value;
      renderPoolPanel();
      if (state.open) renderList();
    });
    $('pool-new').addEventListener('click', newPool);
    $('pool-delete').addEventListener('click', deletePool);
    $('pool-name').addEventListener('change', function (e) {
      var pool = editingPool();
      if (!pool) return;
      pool.name = e.target.value.trim().slice(0, 60) || pool.name;
      savePools();
    });
    $('pool-sort').addEventListener('change', function (e) {
      var pool = editingPool();
      if (!pool) return;
      pool.sort = e.target.value;
      savePools();
    });
    ['cw', 'ccw', 'press', 'touch'].forEach(function (k) {
      $('knob-' + k).addEventListener('change', function (e) {
        // Turning settings from before the two directions were separate: write both out.
        if (k === 'cw' || k === 'ccw') {
          state.actionSettings.cw = turnAction(state.actionSettings, true);
          state.actionSettings.ccw = turnAction(state.actionSettings, false);
          delete state.actionSettings.turn;
        }
        state.actionSettings[k] = e.target.value;
        saveActionSettings();
      });
    });
    // Drag to reorder (in "Your order")
    var ol = $('pool-items');
    ol.addEventListener('dragstart', function (e) {
      var li = e.target.closest && e.target.closest('li');
      if (!li) return;
      state.pool.drag = Number(li.dataset.index);
      li.classList.add('dragging');
      try { e.dataTransfer.setData('text/plain', li.dataset.index); e.dataTransfer.effectAllowed = 'move'; } catch (err) { /* ignore */ }
    });
    ol.addEventListener('dragover', function (e) {
      if (state.pool.drag < 0) return;
      e.preventDefault();
      Array.prototype.forEach.call(ol.children, function (x) { x.classList.remove('drop-before'); });
      var li = e.target.closest && e.target.closest('li');
      if (li) li.classList.add('drop-before');
    });
    ol.addEventListener('drop', function (e) {
      e.preventDefault();
      var li = e.target.closest && e.target.closest('li');
      var from = state.pool.drag;
      state.pool.drag = -1;
      var pool = editingPool();
      if (!pool) return;
      var to = li ? Number(li.dataset.index) : pool.items.length;
      moveItem(from, to);
    });
    ol.addEventListener('dragend', function () {
      state.pool.drag = -1;
      Array.prototype.forEach.call(ol.children, function (x) { x.classList.remove('dragging', 'drop-before'); });
    });
  }

  // ----------------------------------------------------- Launch Friends

  function requestFriends(refresh) {
    var id = ++state.friends.reqId;
    if (!state.global.steamApiKey) {
      state.friends.list = [];
      state.friends.loaded = false;
      renderFriendsPanel();
      return;
    }
    $('friends-status').textContent = state.friends.loaded ? '' : 'Loading your friends…';
    toPlugin({ cmd: 'friendList', requestId: id, refresh: !!refresh });
  }

  function onFriendList(p) {
    var f = state.friends;
    if (p.requestId !== f.reqId) return;
    f.loaded = true;
    f.error = p.error || null;
    f.list = p.friends || [];
    f.onTop = chosenFriends();
    renderFriendsPanel();
  }

  function friendState(fr) {
    if (fr.gameName) return { text: 'Playing ' + fr.gameName, cls: 'playing' };
    if (!fr.state && fr.visible === false) return { text: 'hidden', cls: '' };
    return { text: STATE_NAMES[fr.state] || 'Offline', cls: fr.state ? 'online' : '' };
  }

  function chosenFriends() { return Array.isArray(state.actionSettings.friends) ? state.actionSettings.friends.map(String) : []; }

  function renderFriendsPanel() {
    if (state.mode !== 'friends') return;
    var s = state.actionSettings, f = state.friends;
    var hasKey = !!state.global.steamApiKey;
    $('friends-setup').hidden = hasKey && !(f.error && f.error.code === 'bad_key');
    if (f.error && f.error.code === 'bad_key') $('friends-key-msg').textContent = 'Steam rejected that key. Check it and paste it again.';
    $('friends-scope').value = s.scope === 'owned' || s.scope === 'any' ? s.scope : 'installed';
    $('friends-price').checked = !!s.showPrice;
    // Only offered with "Any game": the other choices never show games you don't own.
    $('friends-price-row').hidden = $('friends-scope').value !== 'any';
    $('friends-idle').value = s.keepLast ? 'keep' : '';
    var chosen = chosenFriends();
    var ul = $('friends-list');
    var sig = JSON.stringify([f.list, f.onTop, $('friends-search').value]);
    if (ul.dataset.sig !== sig) {
      ul.dataset.sig = sig;
      keepFocus(ul, function () { drawFriends(ul); });
    }
    Array.prototype.forEach.call(ul.querySelectorAll('input'), function (cb) { cb.checked = chosen.indexOf(cb.value) !== -1; });
    var msg = '';
    if (!hasKey) msg = '';
    else if (f.error) msg = f.error.message || 'Couldn’t reach Steam.';
    else if (f.loaded && !f.list.length) msg = 'No friends found. Is your friend list private, or is this the right Steam account?';
    else if (f.loaded) msg = chosen.length ? 'Following ' + chosen.length + ' friend' + (chosen.length === 1 ? '' : 's') + '.' : 'Tick the friends this button should follow.';
    $('friends-status').textContent = msg;
  }

  /** The friends, with the ones ticked when the list was loaded on top. Ticking one doesn't move it away under the pointer. */
  function drawFriends(ul) {
    var f = state.friends;
    var q = norm($('friends-search').value);
    var list = f.list.slice().sort(function (a, b) {
      var ca = f.onTop.indexOf(a.id) !== -1, cb = f.onTop.indexOf(b.id) !== -1;
      if (ca !== cb) return ca ? -1 : 1;
      if (!!a.state !== !!b.state) return a.state ? -1 : 1;
      return collator ? collator.compare(a.name, b.name) : (a.name < b.name ? -1 : 1);
    }).filter(function (fr) { return !q || norm(fr.name).indexOf(q) !== -1; });
    ul.textContent = '';
    list.forEach(function (fr) {
      var li = el('li');
      var lab = el('label');
      var cb = el('input');
      cb.type = 'checkbox';
      cb.value = fr.id;
      cb.addEventListener('change', function () { toggleFriend(fr.id, cb.checked); });
      var img = el('img');
      img.alt = '';
      if (/^https:\/\/[a-z.]*steamstatic\.com\//.test(fr.avatar || '')) img.src = fr.avatar;
      var st = friendState(fr);
      lab.appendChild(cb);
      lab.appendChild(img);
      lab.appendChild(el('span', 'fname', fr.name || fr.id));
      lab.appendChild(el('span', 'fstate ' + st.cls, st.text));
      li.appendChild(lab);
      ul.appendChild(li);
    });
  }

  function toggleFriend(id, on) {
    var ids = chosenFriends().filter(function (x) { return x !== id; });
    if (on) ids.push(id);
    state.actionSettings.friends = ids;
    saveActionSettings();
    renderFriendsPanel();
  }

  /** Saves the Steam Web API key. `line` is the message line next to the box it was typed in. */
  function saveFriendsKey(raw, line) {
    var v = String(raw || '').trim();
    $('friends-key-msg').textContent = $('opt-steam-api-key-msg').textContent = '';
    if (v && !/^[A-Fa-f0-9]{32}$/.test(v)) {
      line.textContent = 'Not saved: that doesn’t look like a Steam Web API key (32 letters and numbers, 0-9 and A-F).';
      return;
    }
    state.global.steamApiKey = v;
    state.friends.error = null;
    saveGlobal();
    $('opt-steam-api-key').value = v;
    $('friends-key').value = '';
    if (state.mode !== 'friends') return;
    renderFriendsPanel();
    setTimeout(function () { requestFriends(true); requestSlot(false); }, 300);
  }

  function bindFriends() {
    var save = function () { saveFriendsKey($('friends-key').value, $('friends-key-msg')); };
    $('friends-key-save').addEventListener('click', save);
    $('friends-key').addEventListener('keydown', function (e) { if (e.key === 'Enter') { e.preventDefault(); save(); } });
    $('friends-key-open').addEventListener('click', function () { send({ event: 'openUrl', payload: { url: 'https://steamcommunity.com/dev/apikey' } }); });
    $('friends-refresh').addEventListener('click', function () { requestFriends(true); requestSlot(false); });
    $('friends-search').addEventListener('input', renderFriendsPanel);
    $('friends-scope').addEventListener('change', function (e) {
      state.actionSettings.scope = e.target.value;
      saveActionSettings();
      renderFriendsPanel();
    });
    $('friends-price').addEventListener('change', function (e) { state.actionSettings.showPrice = e.target.checked; saveActionSettings(); });
    $('friends-idle').addEventListener('change', function (e) { state.actionSettings.keepLast = e.target.value === 'keep'; saveActionSettings(); });
  }

  // ------------------------------------------------------- store region

  /** Says which currency Steam's store gives prices in when "Your region" is chosen. */
  function requestStoreRegion() {
    var line = $('price-region');
    if (state.global.priceCountry) {
      line.textContent = 'Prices are shown for: ' + $('opt-price-country').selectedOptions[0].textContent + '.';
      line.title = '';
      return;
    }
    line.textContent = 'Checking which region Steam detects\u2026';
    toPlugin({ cmd: 'storeRegion', requestId: ++state.reqId });
  }

  function onStoreRegion(p) {
    if (state.global.priceCountry) return;
    $('price-region').textContent = p.currency
      ? 'Steam currently detects your region from your connection and gives prices in ' + p.currency + '. If that\u2019s not your currency, pick a country above.'
      : 'Couldn\u2019t reach Steam to check which region it detects. Prices still follow that region once it can be reached.';
    $('price-region').title = p.currency ? '' : String(p.error || '');
  }

  // ------------------------------------------------------- icons folder

  /** Changing the icons folder asks first whether to move the icons saved so far. */
  function onFolderInput(value) {
    var id = ++state.folder.reqId;
    state.folder.pending = { path: value, id: id };
    $('folder-msg').textContent = 'Checking…';
    toPlugin({ cmd: 'iconFolderInfo', path: value, requestId: id });
  }

  function onFolderInfo(p) {
    var f = state.folder;
    if (!f.pending || p.requestId !== f.pending.id) return;
    $('opt-icon-folder').placeholder = p.defaultDir || '';
    if (p.same) {
      f.pending = null;
      $('folder-ask').hidden = true;
      $('folder-msg').textContent = 'Icons are saved in ' + p.current + '.';
      if (state.global.iconFolder !== $('opt-icon-folder').value.trim()) { state.global.iconFolder = $('opt-icon-folder').value.trim(); saveGlobal(); }
      return;
    }
    if (!p.count) { finishFolder(false); return; }
    $('folder-ask-text').textContent = 'Move your ' + p.count + ' saved icon' + (p.count === 1 ? '' : 's') + ' from ' + p.current + ' to ' + p.target + '?' +
      (p.targetCount ? ' The new folder already has ' + p.targetCount + '; those are kept.' : '');
    $('folder-ask').hidden = false;
    $('folder-msg').textContent = '';
  }

  function finishFolder(move) {
    var f = state.folder;
    if (!f.pending) return;
    $('folder-ask').hidden = true;
    $('folder-msg').textContent = move ? 'Moving…' : 'Switching…';
    toPlugin({ cmd: 'iconFolderMove', path: f.pending.path, move: move, requestId: f.pending.id });
  }

  function onFolderMoved(p) {
    var f = state.folder;
    if (!f.pending || p.requestId !== f.pending.id) return;
    state.global.iconFolder = f.pending.path;
    f.pending = null;
    saveGlobal();
    $('folder-msg').textContent = (p.failed ? p.failed + ' icon' + (p.failed === 1 ? '' : 's') + ' couldn’t be moved and stayed where they were. ' : '') +
      (p.moved ? 'Moved ' + p.moved + ' icon' + (p.moved === 1 ? '' : 's') + '. ' : '') + 'Icons are now saved in ' + p.dir + '.';
  }

  function cancelFolder() {
    state.folder.pending = null;
    $('folder-ask').hidden = true;
    $('folder-msg').textContent = '';
    $('opt-icon-folder').value = state.global.iconFolder;
  }

  // ------------------------------------------------------------- events

  function bind() {
    var url = $('url');
    url.addEventListener('input', function () {
      state.settings.url = url.value.trim();
      renderControls();
      syncSelectionFromUrl();
      saveSettings(false);
    });

    SU.METHODS.forEach(function (m) {
      $('method-' + m).addEventListener('click', function () { setUrl(SU.setMethod(currentUrl(), m)); });
    });
    $('make-default').addEventListener('click', function () {
      var method = SU.methodOf(currentUrl());
      if (!method) return;
      state.global.defaultMethod = method;
      $('opt-default-method').value = method;
      saveGlobal();
      renderControls();
    });

    $('clear-opts').addEventListener('click', function () { setUrl(SU.clearOptions(currentUrl())); });
    $('edit-chips').addEventListener('click', function () { state.editChips = !state.editChips; renderChipEditor(); });
    $('chip-add').addEventListener('click', addChip);
    $('chip-new').addEventListener('keydown', function (e) { if (e.key === 'Enter') { e.preventDefault(); addChip(); } });
    $('chip-reset').addEventListener('click', function () {
      state.global.chips = DEFAULT_CHIPS.slice();
      saveGlobal(); renderChips(); renderChipEditor();
    });

    // per-button icon style
    $('icon-style').addEventListener('change', function (e) {
      var game = selectedGame();
      if (!game) return;
      var previous = state.settings.iconStyle || state.global.iconStyle;
      var before = snapshot(); // what Undo goes back to
      var next = e.target.value;
      if (state.crop) { clearTimeout(state.crop.timer); state.crop = null; }
      state.cropOpen = false;
      if (next === 'sgdb') {
        state.settings.iconStyle = 'sgdb';
        if (state.settings.sgdb && state.settings.sgdb.url) {
          setSgdbArt(state.settings.sgdb, before, null); // come back to the art picked earlier
        } else {
          pushHistory(before);
          saveSettings(true);
        }
        renderIconStyle();
        maybeStartSgdb();
        return;
      }
      if (next === 'custom') {
        // Keep any crop made earlier for this button; the editor opens once the artwork has loaded.
        state.settings.iconStyle = 'custom';
        openCrop(game, before).then(function (ok) {
          if (ok !== false) return;
          state.settings.iconStyle = previous; // no artwork to crop: keep what was there
          renderIconStyle();
          saveSettings(true);
        });
        renderIconStyle();
        return;
      }
      pushHistory(before);
      state.settings.iconStyle = next;
      renderIconStyle();
      saveSettings(true);
      applyIconFor(game);
    });
    bindCrop();
    bindHistory();
    bindSgdb();
    bindSlot();

    // picker
    var search = $('search');
    search.addEventListener('focus', openList);
    search.addEventListener('click', openList);
    search.addEventListener('input', function () {
      state.active = 0;
      if (state.global.scope === 'custom') {
        clearTimeout(state.customTimer);
        state.customTimer = setTimeout(function () {
          var id = parseAppId(search.value);
          if (id && !state.games.some(function (g) { return g.id === id; })) lookupCustom(id);
        }, 250);
      }
      if (!state.open) openList(); else renderList();
    });
    search.addEventListener('keydown', function (e) {
      var count = $('list').querySelectorAll('li[role="option"]').length;
      if (e.key === 'ArrowDown') { e.preventDefault(); if (!state.open) openList(); else setActive(Math.min(state.active + 1, count - 1)); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(Math.max(state.active - 1, 0)); }
      else if (e.key === 'Enter') {
        if (state.open && state.active >= 0 && state.rows[state.active]) { e.preventDefault(); choose(state.rows[state.active]); }
      } else if (e.key === 'Escape') { if (state.open) { e.preventDefault(); closeList(); } }
    });
    $('list').addEventListener('click', function (e) {
      var li = e.target.closest ? e.target.closest('li[role="option"]') : null;
      if (li) choose(state.rows[Number(li.dataset.index)]);
    });
    document.addEventListener('mousedown', function (e) {
      if (state.open && !$('picker').contains(e.target)) closeList();
    });

    $('refresh').addEventListener('click', function () { requestLibrary(true); });

    Array.prototype.forEach.call(document.querySelectorAll('[data-scope]'), function (b) {
      b.addEventListener('click', function () { setScope(b.dataset.scope); });
    });
    $('clear-custom').addEventListener('click', function () { toPlugin({ cmd: 'customInUse' }); });

    // settings
    $('opt-default-method').addEventListener('change', function (e) { state.global.defaultMethod = e.target.value; saveGlobal(); renderControls(); });
    $('opt-icon-style').addEventListener('change', function (e) { state.global.iconStyle = e.target.value; saveGlobal(); renderIconStyle(); });
    $('opt-steam-path').addEventListener('change', function (e) { state.global.steamPath = e.target.value.trim(); saveGlobal(); requestLibrary(true); });
    $('opt-icon-folder').addEventListener('change', function (e) { onFolderInput(e.target.value.trim()); });
    $('opt-steam-api-key').addEventListener('change', function (e) { saveFriendsKey(e.target.value, $('opt-steam-api-key-msg')); });
    $('opt-store-open').addEventListener('change', function (e) { state.global.storeOpen = e.target.value; saveGlobal(); });
    $('opt-price-country').addEventListener('change', function (e) { state.global.priceCountry = e.target.value; saveGlobal(); requestStoreRegion(); });
    $('folder-move').addEventListener('click', function () { finishFolder(true); });
    $('folder-leave').addEventListener('click', function () { finishFolder(false); });
    $('folder-cancel').addEventListener('click', cancelFolder);
    $('settings').addEventListener('toggle', function () {
      if ($('settings').open) requestStoreRegion();
      if (!$('settings').open || state.folder.pending) return;
      var id = ++state.folder.reqId;
      state.folder.pending = { path: state.global.iconFolder, id: id };
      toPlugin({ cmd: 'iconFolderInfo', path: state.global.iconFolder, requestId: id });
    });
    $('opt-cdn').addEventListener('change', function (e) { state.global.cdn = e.target.checked; saveGlobal(); });
    $('opt-sgdb-key').addEventListener('change', function (e) { saveSgKey(e.target.value, $('opt-sgdb-key-msg')); });
    $('opt-sgdb-humor').addEventListener('change', function (e) { state.global.sgdbHumor = e.target.checked; saveGlobal(); sgFiltersChanged(); });
    $('opt-sgdb-nsfw').addEventListener('change', function (e) { state.global.sgdbNsfw = e.target.checked; saveGlobal(); sgFiltersChanged(); });
  }
})();
