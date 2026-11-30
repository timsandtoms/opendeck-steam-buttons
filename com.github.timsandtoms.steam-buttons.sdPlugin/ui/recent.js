/*
 * Steam Buttons - Launch Recent property inspector.
 *
 * Settings of a Launch Recent button: { rank: 1-5, iconStyle: '' | 'cover' | 'fit' | 'icon',
 * showName: boolean }. The plugin works out which title is in that slot and draws the icon;
 * this panel only shows the current list and saves the choices.
 */
(function () {
  'use strict';

  var STYLES = ['cover', 'fit', 'icon'];
  var METHOD_URL = { run: 'steam://run', launch: 'steam://launch', dialog: 'steam://launch/…/dialog' };

  var state = {
    ws: null, uuid: '', action: '',
    settings: {}, global: {},
    reqId: 0, lastReq: 0, items: [], icon: '', steamFound: true, loaded: false
  };

  function $(id) { return document.getElementById(id); }
  function send(obj) { if (state.ws && state.ws.readyState === 1) state.ws.send(JSON.stringify(obj)); }
  function toPlugin(payload) { send({ event: 'sendToPlugin', action: state.action, context: state.uuid, payload: payload }); }

  window.connectElgatoStreamDeckSocket = function (port, uuid, registerEvent, info, actionInfo) {
    state.uuid = uuid;
    try {
      var ai = JSON.parse(actionInfo);
      state.action = ai.action;
      state.settings = (ai.payload && ai.payload.settings) || {};
    } catch (e) { /* keep defaults */ }
    state.ws = new WebSocket('ws://127.0.0.1:' + port);
    state.ws.onopen = function () {
      send({ event: registerEvent, uuid: uuid });
      send({ event: 'getGlobalSettings', context: uuid });
      bind();
      render();
      request(false);
    };
    state.ws.onmessage = function (ev) {
      var msg;
      try { msg = JSON.parse(ev.data); } catch (e) { return; }
      onMessage(msg);
    };
  };

  function onMessage(msg) {
    if (msg.event === 'didReceiveGlobalSettings') {
      state.global = (msg.payload && msg.payload.settings) || {};
      render();
      request(false);
    } else if (msg.event === 'didReceiveSettings') {
      state.settings = (msg.payload && msg.payload.settings) || {};
      render();
      request(false);
    } else if (msg.event === 'sendToPropertyInspector') {
      var p = msg.payload || {};
      if (p.event === 'recentList') onList(p);
      // The list changed, or OpenDeck is showing this (kept-loaded) panel again.
      else if (p.event === 'recentChanged' || p.event === 'panelShown') request(false);
      else if (p.event === 'error') { $('status').textContent = p.message || 'Something went wrong.'; }
    }
  }

  // ----------------------------------------------------------- settings

  function rank() {
    var n = Math.round(Number(state.settings.rank) || 1);
    return Math.min(5, Math.max(1, n));
  }
  function ownStyle() { return STYLES.indexOf(state.settings.iconStyle) !== -1 ? state.settings.iconStyle : ''; }
  function style() { return ownStyle() || (STYLES.indexOf(state.global.iconStyle) !== -1 ? state.global.iconStyle : 'cover'); }

  function save() { send({ event: 'setSettings', context: state.uuid, payload: state.settings }); }

  function request(refresh) {
    var id = ++state.reqId;
    state.lastReq = id;
    toPlugin({ cmd: 'recentList', requestId: id, rank: rank(), style: style(), refresh: !!refresh });
  }

  function onList(p) {
    if (p.requestId && p.requestId !== state.lastReq) return; // an older answer
    state.loaded = true;
    state.items = p.items || [];
    state.icon = p.icon || '';
    state.steamFound = p.steamFound !== false;
    $('status').textContent = '';
    render();
  }

  // ------------------------------------------------------------- render

  function ago(t) {
    if (!t) return '';
    var s = Math.max(0, Date.now() / 1000 - t);
    if (s < 90) return 'just now';
    if (s < 3600) return Math.round(s / 60) + ' min ago';
    if (s < 86400) return Math.round(s / 3600) + ' h ago';
    var d = Math.round(s / 86400);
    if (d === 1) return 'yesterday';
    if (d < 30) return d + ' days ago';
    return new Date(t * 1000).toLocaleDateString();
  }

  function render() {
    $('rank').value = String(rank());
    $('icon-style').value = ownStyle();
    var def = { cover: 'cover art, cropped', fit: 'cover art, whole image', icon: 'small game icon' }[
      STYLES.indexOf(state.global.iconStyle) !== -1 ? state.global.iconStyle : 'cover'];
    $('icon-style').options[0].textContent = 'Default for new entries (' + def + ')';
    $('show-name').checked = !!state.settings.showName;
    $('method-hint').textContent = METHOD_URL[state.global.defaultMethod] || METHOD_URL.run;

    var entry = state.items[rank() - 1];
    var ok = /^data:image\/(jpeg|png|webp|svg\+xml);base64,[A-Za-z0-9+\/=]+$/.test(state.icon || '');
    $('key-preview').style.backgroundImage = entry && ok ? 'url("' + state.icon + '")' : 'none';
    if (!state.loaded) {
      $('current-name').textContent = 'Looking for your recent games…';
      $('current-sub').textContent = '';
    } else if (!state.steamFound) {
      $('current-name').textContent = 'Steam wasn’t found';
      $('current-sub').textContent = 'Set the Steam folder under Settings in a Launch button.';
    } else if (entry) {
      $('current-name').textContent = entry.name;
      $('current-sub').textContent = 'Last played ' + ago(entry.t) + '. Pressing the button launches it.';
    } else {
      $('current-name').textContent = 'Nothing in this slot yet';
      $('current-sub').textContent = 'Fewer than ' + rank() + ' recently played games were found.';
    }

    var ol = $('recent-list');
    ol.textContent = '';
    state.items.forEach(function (it, i) {
      var li = document.createElement('li');
      var b = document.createElement('button');
      b.type = 'button';
      b.setAttribute('aria-current', String(i + 1 === rank()));
      b.title = 'Show this slot on the button';
      var r = document.createElement('span'); r.className = 'rank'; r.textContent = (i + 1) + '.';
      var n = document.createElement('span'); n.className = 'name'; n.textContent = it.name;
      var w = document.createElement('span'); w.className = 'when'; w.textContent = ago(it.t);
      b.appendChild(r); b.appendChild(n); b.appendChild(w);
      b.addEventListener('click', function () { setRank(i + 1); });
      li.appendChild(b);
      ol.appendChild(li);
    });
  }

  function setRank(n) {
    state.settings.rank = n;
    save();
    render();
    request(false);
  }

  var bound = false;
  function bind() {
    if (bound) return;
    bound = true;
    $('rank').addEventListener('change', function (e) { setRank(Number(e.target.value)); });
    $('icon-style').addEventListener('change', function (e) {
      if (e.target.value) state.settings.iconStyle = e.target.value; else delete state.settings.iconStyle;
      save();
      request(false);
    });
    $('show-name').addEventListener('change', function (e) {
      state.settings.showName = e.target.checked;
      save();
    });
    $('refresh').addEventListener('click', function () {
      $('status').textContent = 'Checking…';
      request(true);
    });
  }
})();
