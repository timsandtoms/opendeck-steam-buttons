'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const root = path.join(__dirname, '..', 'com.github.timsandtoms.steam-buttons.sdPlugin');
const { PNG } = require(path.join(root, 'node_modules', 'pngjs'));
const jpeg = require(path.join(root, 'node_modules', 'jpeg-js'));
const steam = require(path.join(root, 'plugin', 'lib', 'steam.js'));
const { RecentTracker } = require(path.join(root, 'plugin', 'lib', 'recent.js'));
const { makeKeyIcon } = require(path.join(root, 'plugin', 'lib', 'keyicon.js'));

// ------------------------------------------------------------ a fake Steam

const ACCOUNT = '12345';
const STEAMID = String(76561197960265728n + 12345n);

function binVdf(obj) {
  const parts = [];
  const str = (s) => Buffer.concat([Buffer.from(s, 'utf8'), Buffer.alloc(1)]);
  (function walk(o) {
    for (const [k, v] of Object.entries(o)) {
      if (typeof v === 'number') { const b = Buffer.alloc(4); b.writeUInt32LE(v >>> 0); parts.push(Buffer.from([2]), str(k), b); }
      else if (typeof v === 'string') parts.push(Buffer.from([1]), str(k), str(v));
      else { parts.push(Buffer.from([0]), str(k)); walk(v); parts.push(Buffer.from([8])); }
    }
  })(obj);
  parts.push(Buffer.from([8]));
  return Buffer.concat(parts);
}

function write(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
}

function manifest(id, name, lastPlayed) {
  return '"AppState"\n{\n\t"appid"\t\t"' + id + '"\n\t"name"\t\t"' + name + '"\n\t"StateFlags"\t\t"4"\n' +
    (lastPlayed ? '\t"LastPlayed"\t\t"' + lastPlayed + '"\n' : '') + '}\n';
}

/** Steam in a temp folder: four installed games, one non-Steam shortcut, play times in all three files. */
function fakeSteam() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sb-steam-'));
  const st = path.join(dir, 'Steam');
  write(path.join(st, 'config', 'loginusers.vdf'),
    '"users"\n{\n\t"' + STEAMID + '"\n\t{\n\t\t"PersonaName"\t\t"me"\n\t\t"MostRecent"\t\t"1"\n\t}\n}\n');
  write(path.join(st, 'steamapps', 'libraryfolders.vdf'), '"libraryfolders"\n{\n\t"0"\n\t{\n\t\t"path"\t\t"' + st.replace(/\\/g, '\\\\') + '"\n\t}\n}\n');
  write(path.join(st, 'steamapps', 'appmanifest_10.acf'), manifest(10, 'Alpha', 1000));
  write(path.join(st, 'steamapps', 'appmanifest_20.acf'), manifest(20, 'Bravo', 0));
  write(path.join(st, 'steamapps', 'appmanifest_30.acf'), manifest(30, 'Charlie', 3000));
  write(path.join(st, 'steamapps', 'appmanifest_40.acf'), manifest(40, 'Delta', 0));
  // localconfig: Bravo newest; a stale Charlie time (the manifest's is newer); a tool not in the library
  write(path.join(st, 'userdata', ACCOUNT, 'config', 'localconfig.vdf'),
    '"UserLocalConfigStore"\n{\n\t"Software"\n\t{\n\t\t"Valve"\n\t\t{\n\t\t\t"Steam"\n\t\t\t{\n\t\t\t\t"apps"\n\t\t\t\t{\n' +
    '\t\t\t\t\t"20"\n\t\t\t\t\t{\n\t\t\t\t\t\t"LastPlayed"\t\t"5000"\n\t\t\t\t\t}\n' +
    '\t\t\t\t\t"30"\n\t\t\t\t\t{\n\t\t\t\t\t\t"LastPlayed"\t\t"2000"\n\t\t\t\t\t}\n' +
    '\t\t\t\t\t"1493710"\n\t\t\t\t\t{\n\t\t\t\t\t\t"LastPlayed"\t\t"9000"\n\t\t\t\t\t}\n' +
    '\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n');
  fs.writeFileSync(path.join(st, 'userdata', ACCOUNT, 'config', 'shortcuts.vdf'), binVdf({
    shortcuts: { 0: { appid: 0x80000001, AppName: 'My Emulator', Exe: '"/usr/bin/emu"', LastPlayTime: 4000 } }
  }));
  return { dir, st };
}

async function scan(st) {
  const r = await steam.scanLibrary({ steamPath: st });
  return { games: r.games, ctx: r.ctx, scannedAt: Date.now() };
}

// ---------------------------------------------------------------- tests

test('readLastPlayed takes the newest time from localconfig, manifests and shortcuts', async () => {
  const { dir, st } = fakeSteam();
  const { ctx } = await scan(st);
  const t = steam.readLastPlayed(ctx);
  assert.equal(t.get('s10'), 1000);   // manifest only
  assert.equal(t.get('s20'), 5000);   // localconfig only
  assert.equal(t.get('s30'), 3000);   // manifest newer than localconfig
  assert.equal(t.get('s40'), undefined);
  assert.equal(t.get('n' + 0x80000001), 4000);
  fs.rmSync(dir, { recursive: true, force: true });
});

test('the tracker lists installed titles newest first and follows changes', async () => {
  const { dir, st } = fakeSteam();
  const home = process.env.HOME;
  process.env.HOME = dir; // registry.vdf is looked up in the home folder on Linux / macOS
  try {
    let lib = await scan(st);
    let clock = 10000 * 1000;
    const changes = [];
    const tracker = new RecentTracker({
      load: async (force) => (force ? (lib = await scan(st)) : lib),
      onChange: (list) => changes.push(list.map((e) => e.name)),
      now: () => clock
    });
    await tracker.refresh(true);
    // The tool (1493710) isn't in the library, so it is skipped.
    assert.deepEqual(tracker.list.map((e) => e.name), ['Bravo', 'My Emulator', 'Charlie', 'Alpha']);

    // Nothing changed on disk: no work, no change.
    assert.equal(await tracker.refresh(false), false);

    // Steam saves a new play time for Delta.
    write(path.join(st, 'steamapps', 'appmanifest_40.acf'), manifest(40, 'Delta', 6000));
    const t = new Date(Date.now() + 5000);
    fs.utimesSync(path.join(st, 'steamapps', 'appmanifest_40.acf'), t, t);
    assert.equal(await tracker.refresh(false), true);
    assert.equal(tracker.list[0].name, 'Delta');

    // Launched from one of our buttons: on top straight away.
    clock = 20000 * 1000;
    await tracker.noteLaunch('s10');
    assert.equal(tracker.list[0].name, 'Alpha');

    // Steam says Charlie is running (registry.vdf on Linux / macOS).
    if (process.platform !== 'win32') {
      clock = 30000 * 1000;
      write(path.join(dir, '.steam', 'registry.vdf'),
        '"Registry"\n{\n\t"HKCU"\n\t{\n\t\t"Software"\n\t\t{\n\t\t\t"Valve"\n\t\t\t{\n\t\t\t\t"Steam"\n\t\t\t\t{\n\t\t\t\t\t"RunningAppID"\t\t"30"\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n');
      await tracker.refresh(false);
      assert.equal(tracker.list[0].name, 'Charlie');
    }
    assert.ok(changes.length >= 3);
  } finally {
    process.env.HOME = home;
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

// -------------------------------------------------------------- key icons

function pngOf(w, h, paint) {
  const png = new PNG({ width: w, height: h });
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const [r, g, b, a] = paint(x, y);
    const i = (y * w + x) * 4;
    png.data[i] = r; png.data[i + 1] = g; png.data[i + 2] = b; png.data[i + 3] = a === undefined ? 255 : a;
  }
  return PNG.sync.write(png);
}

function decodeIcon(dataUrl) {
  assert.match(dataUrl, /^data:image\/jpeg;base64,/);
  return jpeg.decode(Buffer.from(dataUrl.split(',')[1], 'base64'), { useTArray: true });
}
function px(img, x, y) { const i = (y * img.width + x) * 4; return [img.data[i], img.data[i + 1], img.data[i + 2]]; }
function near(a, b) { return a.every((v, i) => Math.abs(v - b[i]) < 24); }

test('cover crops tall art to a square near the top, like the Launch action', () => {
  // 60 x 90 cover: red band at the very top (rows 0-6), green middle, blue bottom (rows 84+).
  const cover = pngOf(60, 90, (x, y) => (y < 7 ? [255, 0, 0] : y >= 84 ? [0, 0, 255] : [0, 200, 0]));
  const img = decodeIcon(makeKeyIcon(cover, 'image/png', 'cover'));
  assert.equal(img.width, 144);
  assert.equal(img.height, 144);
  // the crop starts (90 - 60) * 0.25 = 7.5 rows down: no red, and the blue bottom is cut off
  assert.ok(near(px(img, 72, 2), [0, 200, 0]));
  assert.ok(near(px(img, 72, 141), [0, 200, 0]));
});

test('fit letterboxes on black, and tiny icons are not cropped', () => {
  const wide = pngOf(100, 50, () => [250, 250, 250]);
  const img = decodeIcon(makeKeyIcon(wide, 'image/png', 'fit'));
  assert.ok(near(px(img, 72, 72), [250, 250, 250]));
  assert.ok(near(px(img, 72, 5), [0, 0, 0]));
  const icon = pngOf(32, 16, () => [10, 120, 250, 255]);
  const small = decodeIcon(makeKeyIcon(icon, 'image/png', 'icon'));
  assert.ok(near(px(small, 72, 72), [10, 120, 250]));
  assert.ok(near(px(small, 72, 3), [0, 0, 0]));
});

test('JPEG art works, transparency becomes black, unknown formats fall back or fail cleanly', () => {
  const rgba = Buffer.alloc(40 * 40 * 4, 200);
  const jpg = Buffer.from(jpeg.encode({ data: rgba, width: 40, height: 40 }, 90).data);
  assert.ok(near(px(decodeIcon(makeKeyIcon(jpg, 'image/jpeg', 'cover')), 70, 70), [200, 200, 200]));
  const clear = pngOf(20, 20, () => [255, 255, 255, 0]);
  assert.ok(near(px(decodeIcon(makeKeyIcon(clear, 'image/png', 'cover')), 70, 70), [0, 0, 0]));
  assert.match(makeKeyIcon(Buffer.from('RIFF....WEBPVP8 '), 'image/webp', 'cover'), /^data:image\/svg\+xml;base64,/);
  assert.equal(makeKeyIcon(Buffer.from('nonsense'), 'image/jpeg', 'cover'), null);
});
