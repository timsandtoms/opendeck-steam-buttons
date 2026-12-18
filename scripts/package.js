#!/usr/bin/env node
'use strict';
/*
 * Build the plugin zip locally, the same way the release workflow does.
 *
 *   node scripts/package.js  -> dist/com.github.timsandtoms.steam-buttons.sdPlugin.zip
 *
 * Install the zip from OpenDeck's Plugins tab.
 *
 * It compiles the Rust program in rust/ (cargo build --release) and puts it in the zip's bin/
 * folder, named for this computer's platform (for example steam-buttons-x86_64-pc-windows-msvc.exe).
 * A local build therefore only runs on this kind of computer. The release workflow builds the
 * program for every platform and passes them all in with:
 *
 *   node scripts/package.js --bin-dir <folder>   use the programs in <folder> instead of compiling
 *
 * The plugin folder is copied to a temporary folder first, so your working folder is left
 * untouched. No external zip tool is needed (works the same on Windows, macOS and Linux).
 */
const fs = require('fs');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const { execFileSync } = require('child_process');

function fail(msg) { console.error('\nError: ' + msg + '\n'); process.exit(1); }

const root = path.resolve(__dirname, '..');
const pluginDir = fs.readdirSync(root).find((d) => d.endsWith('.sdPlugin') && fs.statSync(path.join(root, d)).isDirectory());
if (!pluginDir) fail('Could not find the *.sdPlugin folder.');

const args = process.argv.slice(2);
let binDir = null;
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--bin-dir' && args[i + 1]) binDir = path.resolve(args[++i]);
  else fail('Unknown option "' + args[i] + '". The only option is --bin-dir <folder>.');
}

// The program file names the manifest expects, e.g. bin/steam-buttons-x86_64-pc-windows-msvc.exe.
const manifest = JSON.parse(fs.readFileSync(path.join(root, pluginDir, 'manifest.json'), 'utf8'));
const expected = new Set(Object.values(manifest.CodePaths || {}).map((p) => path.posix.basename(p)));

// Returns [{ full, name }] for the programs to put in bin/.
function programs() {
  if (binDir) {
    const found = fs.readdirSync(binDir).filter((n) => expected.has(n)).map((n) => ({ full: path.join(binDir, n), name: n }));
    if (!found.length) fail('No plugin programs found in ' + binDir + '.');
    const missing = [...expected].filter((n) => !found.some((f) => f.name === n));
    if (missing.length) console.log('Note: no program for ' + missing.join(', ') + '. Those platforms will not be able to run this build.');
    return found;
  }
  let host;
  try {
    host = /^host:\s*(\S+)/m.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))[1];
  } catch (e) {
    fail('Could not run "rustc". Is Rust installed? See DEVELOPMENT.md, "One-time setup".');
  }
  const exe = host.includes('windows') ? '.exe' : '';
  const name = 'steam-buttons-' + host + exe;
  if (!expected.has(name)) fail('This computer\'s Rust target is ' + host + ', but manifest.json has no program for it.\n'
    + 'On Windows, Rust must use the MSVC toolchain: run  rustup default stable-msvc  and try again.');
  console.log('Compiling the plugin (cargo build --release)...');
  try {
    execFileSync('cargo', ['build', '--release', '--locked'], { cwd: path.join(root, 'rust'), stdio: 'inherit' });
  } catch (e) {
    fail('The Rust build failed. The error is shown above.');
  }
  return [{ full: path.join(root, 'rust', 'target', 'release', 'steam-buttons' + exe), name }];
}


const CRC = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; t[n] = c >>> 0; }
  return t;
})();
function crc32(buf) { let c = 0xffffffff; for (let i = 0; i < buf.length; i++) c = CRC[(c ^ buf[i]) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; }

function walk(dir, base) {
  const out = [];
  for (const name of fs.readdirSync(dir).sort()) {
    const full = path.join(dir, name);
    const rel = base ? base + '/' + name : name;
    if (fs.statSync(full).isDirectory()) out.push(...walk(full, rel)); else out.push({ full, rel, exec: rel.startsWith(pluginDir + '/bin/') });
  }
  return out;
}

function writeZip(files, dest) {
  const parts = [], central = [];
  let offset = 0;
  const d = new Date(), dosTime = (d.getHours() << 11) | (d.getMinutes() << 5) | (d.getSeconds() >> 1);
  const dosDate = ((d.getFullYear() - 1980) << 9) | ((d.getMonth() + 1) << 5) | d.getDate();
  for (const f of files) {
    const data = fs.readFileSync(f.full);
    const comp = zlib.deflateRawSync(data, { level: 9 });
    const name = Buffer.from(f.rel, 'utf8');
    const crc = crc32(data);
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(20, 4); lh.writeUInt16LE(0x0800, 6); lh.writeUInt16LE(8, 8);
    lh.writeUInt16LE(dosTime, 10); lh.writeUInt16LE(dosDate, 12); lh.writeUInt32LE(crc, 14);
    lh.writeUInt32LE(comp.length, 18); lh.writeUInt32LE(data.length, 22); lh.writeUInt16LE(name.length, 26);
    parts.push(lh, name, comp);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE((3 << 8) | 20, 4); ch.writeUInt16LE(20, 6); ch.writeUInt16LE(0x0800, 8);
    ch.writeUInt16LE(8, 10); ch.writeUInt16LE(dosTime, 12); ch.writeUInt16LE(dosDate, 14); ch.writeUInt32LE(crc, 16);
    ch.writeUInt32LE(comp.length, 20); ch.writeUInt32LE(data.length, 24); ch.writeUInt16LE(name.length, 28);
    ch.writeUInt32LE(((f.exec ? 0o100755 : 0o100644) << 16) >>> 0, 38); ch.writeUInt32LE(offset, 42);
    central.push(ch, name);
    offset += 30 + name.length + comp.length;
  }
  const cdSize = central.reduce((n, b) => n + b.length, 0);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(cdSize, 12); end.writeUInt32LE(offset, 16);
  fs.writeFileSync(dest, Buffer.concat([...parts, ...central, end]));
}

const stage = fs.mkdtempSync(path.join(os.tmpdir(), 'steam-buttons-'));
try {
  const staged = path.join(stage, pluginDir);
  const bins = programs();
  fs.cpSync(path.join(root, pluginDir), staged, { recursive: true, filter: (src) => path.basename(src) !== 'node_modules' && src !== path.join(root, pluginDir, 'bin') });
  fs.mkdirSync(path.join(staged, 'bin'));
  for (const b of bins) fs.copyFileSync(b.full, path.join(staged, 'bin', b.name));

  const files = walk(staged, pluginDir);
  const dist = path.join(root, 'dist');
  fs.mkdirSync(dist, { recursive: true });
  const zip = path.join(dist, pluginDir + '.zip');
  writeZip(files, zip);
  const version = JSON.parse(fs.readFileSync(path.join(staged, 'manifest.json'), 'utf8')).Version;
  console.log('\nBuilt ' + path.relative(root, zip) + '  (version ' + version + ', ' + files.length + ' files, ' + Math.round(fs.statSync(zip).size / 1024) + ' KB)');
  console.log('Programs included: ' + bins.map((b) => b.name).join(', '));
  console.log('Install it from OpenDeck\'s Plugins tab.');
} finally {
  fs.rmSync(stage, { recursive: true, force: true });
}
