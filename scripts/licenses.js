#!/usr/bin/env node
'use strict';
/*
 * Lists the Rust libraries inside the plugin's program in THIRD-PARTY-LICENSES.md, with their licenses.
 *
 *   node scripts/licenses.js          write the list again (do this after changing or updating a library)
 *   node scripts/licenses.js --check  change nothing; fail if the list is out of date (GitHub runs this)
 *
 * Only the part of the file below MARKER is written here. The part above it, about the game art and the
 * font, is edited by hand.
 *
 * Most libraries let you choose between licenses. This uses the Apache license where that is possible,
 * because its text is the same for all of them. For the others, the text comes from the library itself.
 */
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const MARKER = '<!-- Everything below this line is written by scripts/licenses.js, so changes made by hand get lost. -->\n';
const root = path.resolve(__dirname, '..');
const plugin = path.join(root, fs.readdirSync(root).find((d) => d.endsWith('.sdPlugin')));
const file = path.join(plugin, 'THIRD-PARTY-LICENSES.md');

function fail(msg) { console.error('\nError: ' + msg + '\n'); process.exit(1); }
function cargo(...args) {
  try {
    return execFileSync('cargo', [...args, '--locked'], { cwd: path.join(root, 'rust'), encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] });
  } catch (e) { fail('Could not run "cargo ' + args[0] + '". See DEVELOPMENT.md, "One-time setup".'); }
}

/** The libraries that end up in the program on at least one platform: Map of "name version" -> package. */
function libraries() {
  const all = new Map(JSON.parse(cargo('metadata', '--format-version', '1')).packages.map((p) => [p.name + ' ' + p.version, p]));
  const targets = Object.keys(JSON.parse(fs.readFileSync(path.join(plugin, 'manifest.json'), 'utf8')).CodePaths);
  const used = new Map();
  for (const target of targets) {
    const tree = cargo('tree', '--edges', 'normal,no-proc-macro', '--target', target, '--prefix', 'none', '--format', '{p}');
    for (const line of tree.split(/\r?\n/).filter(Boolean)) {
      const [name, version] = line.split(' ');
      const p = all.get(name + ' ' + version.slice(1));
      if (p.source) used.set(p.name + ' ' + p.version, p); // no source: that's the plugin itself
    }
  }
  return used;
}

const read = (f) => fs.readFileSync(f, 'utf8').replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').replace(/[ \t]+$/gm, '').replace(/^\n+|\s+$/g, '');

/** Which license is used, and the files with its text. */
function choose(p) {
  const dir = path.dirname(p.manifest_path);
  const files = fs.readdirSync(dir).filter((n) => /^(un)?licen[cs]e|^notice/i.test(n)).sort();
  const pick = (re) => files.filter((n) => re.test(n)).map((n) => path.join(dir, n));
  const license = p.license || '';
  if (license === 'Apache-2.0' || (/\bApache-2\.0\b/.test(license) && / OR /.test(license))) {
    return { name: 'Apache License 2.0', apache: pick(/apache/i), own: pick(/notice|third-party|unicode/i) };
  }
  if (/\bMIT\b/.test(license) && / OR /.test(license)) return { name: 'MIT License', own: pick(/mit/i) };
  const names = { MIT: 'MIT License', ISC: 'ISC License', Zlib: 'zlib License', 'BSD-3-Clause': 'BSD 3-Clause License', 'Unicode-3.0': 'Unicode License', 'Apache-2.0 AND ISC': 'Apache License 2.0 and ISC License' };
  return { name: names[license] || license, own: pick(/./) };
}

function list() {
  const groups = new Map(); // license name -> Map of text -> Set of library names
  const add = (license, text, name) => {
    if (!groups.has(license)) groups.set(license, new Map());
    const texts = groups.get(license);
    if (!texts.has(text)) texts.set(text, new Set());
    texts.get(text).add(name);
  };
  const apacheTexts = new Map(), apacheNames = new Set(["Rust's standard library"]);
  for (const p of libraries().values()) {
    const c = choose(p);
    if (c.apache) {
      apacheNames.add(p.name);
      for (const f of c.apache) { const t = read(f); apacheTexts.set(t, (apacheTexts.get(t) || 0) + 1); }
    } else if (!c.own.length) fail(p.name + ' ' + p.version + ' (' + p.license + ') has no license file. Look for its license on ' + (p.repository || 'crates.io') + '.');
    if (c.own.length) add(c.apache ? 'Extra notices' : c.name, c.own.map(read).join('\n\n----\n\n'), p.name);
  }
  // The copies differ only in spacing and in the example at the end, so the most common one will do.
  const apache = [...apacheTexts].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))[0][0];
  groups.set('Apache License 2.0', new Map([[apache, apacheNames]]));

  const last = (n) => (n === 'Extra notices' ? 1 : 0);
  const names = (set) => [...set].sort().join(', ');
  let out = '';
  for (const [license, texts] of [...groups].sort((a, b) => last(a[0]) - last(b[0]) || (a[0] < b[0] ? -1 : 1))) {
    out += '\n### ' + license + '\n';
    for (const [text, set] of [...texts].sort((a, b) => (names(a[1]) < names(b[1]) ? -1 : 1))) out += '\nFor ' + names(set) + ':\n\n```text\n' + text + '\n```\n';
  }
  return out;
}

const before = fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n');
const at = before.indexOf(MARKER);
if (at < 0) fail('THIRD-PARTY-LICENSES.md has lost the line that says where the list starts:\n' + MARKER);
const after = before.slice(0, at) + MARKER + list();
const shown = path.relative(root, file);
if (after === before) console.log(shown + ' is up to date.');
else if (process.argv[2] === '--check') fail(shown + ' is out of date. Run  node scripts/licenses.js  and commit the result.');
else { fs.writeFileSync(file, after); console.log('Updated ' + shown + '. Look at the change, then commit it.'); }
