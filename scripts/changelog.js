#!/usr/bin/env node
'use strict';
/*
 * Reads CHANGELOG.md and turns its entries into the notes on GitHub's releases.
 *
 *   node scripts/changelog.js v1.2.3            print the notes for one release
 *   node scripts/changelog.js update            preview which releases on GitHub would change (changes nothing)
 *   node scripts/changelog.js update --publish  save the notes to those releases
 *
 * "update" is for the "Update release notes" workflow, which gives it the GITHUB_TOKEN it needs.
 *
 * Each entry is a heading with the tag and date, "## v1.2.3 (2026-01-31)", newest first. Changes that
 * aren't released yet go under "## Unreleased" at the top; scripts/release.js renames that heading.
 * The "Full Changelog" link is added here, so it doesn't go in CHANGELOG.md.
 */
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const file = path.join(__dirname, '..', 'CHANGELOG.md');
const HEADING = /^## (?:(Unreleased)|(v\d+\.\d+\.\d+(?:-beta\.\d+)?) \(\d{4}-\d{2}-\d{2}\))$/;

/** CHANGELOG.md -> [{ tag, body }], in the order of the file. The tag of unreleased changes is "Unreleased". */
function parse(text) {
  const entries = [];
  for (const line of text.replace(/^\uFEFF/, '').split(/\r?\n/)) {
    if (/^##(?!#)/.test(line)) {
      const m = HEADING.exec(line.trimEnd());
      if (!m) throw new Error('CHANGELOG.md has a heading I can\'t read: "' + line + '". Use "## Unreleased" or "## v1.2.3 (2026-01-31)".');
      const tag = m[1] || m[2];
      if (entries.some((e) => e.tag === tag)) throw new Error('CHANGELOG.md has two entries for ' + tag + '.');
      entries.push({ tag, lines: [] });
    } else if (entries.length) entries[entries.length - 1].lines.push(line);
  }
  return entries.map(({ tag, lines }) => ({ tag, body: lines.join('\n').trim() }));
}

/** True if an entry says something, not only headings such as "### Added". */
function hasText(entry) { return !!entry && entry.body.split('\n').some((l) => l.trim() && !/^#+ /.test(l)); }

/**
 * The text for one release: its entry, then a link to every code change. A stable release is compared
 * with the stable release before it, because that is what people update from; a beta with the release before it.
 */
function notes(entries, tag, repo) {
  const at = entries.findIndex((e) => e.tag === tag);
  if (!hasText(entries[at])) throw new Error('CHANGELOG.md has no entry for ' + tag + '.');
  const older = entries.slice(at + 1).filter((e) => tag.includes('-') || !e.tag.includes('-'));
  const link = older.length ? '/compare/' + older[0].tag + '...' + tag : '/commits/' + tag;
  return entries[at].body + '\n\n**Full Changelog**: https://github.com/' + repo + link + '\n';
}

function read() { return parse(fs.readFileSync(file, 'utf8')); }

function repoName() {
  if (process.env.GITHUB_REPOSITORY) return process.env.GITHUB_REPOSITORY;
  const url = execFileSync('git', ['config', '--get', 'remote.origin.url'], { cwd: __dirname, encoding: 'utf8' }).trim();
  const m = /github\.com[:/]+([^/]+\/[^/]+?)(?:\.git)?\/?$/i.exec(url);
  if (!m) throw new Error('The address of "origin" is not on GitHub: ' + url);
  return m[1];
}

async function api(method, route, body) {
  const res = await fetch((process.env.GITHUB_API_URL || 'https://api.github.com') + route, {
    method,
    headers: { Accept: 'application/vnd.github+json', Authorization: 'Bearer ' + process.env.GITHUB_TOKEN, 'User-Agent': 'changelog.js' },
    body: body && JSON.stringify(body),
  });
  if (res.status === 404 && method === 'GET') return null;
  if (!res.ok) throw new Error('GitHub answered ' + res.status + ' to ' + method + ' ' + route + ': ' + await res.text());
  return res.json();
}

async function update(publish) {
  if (!process.env.GITHUB_TOKEN) throw new Error('This part runs on GitHub: open the Actions page and choose "Update release notes".');
  const repo = repoName();
  const entries = read();
  const latestTag = async () => ((await api('GET', '/repos/' + repo + '/releases/latest')) || {}).tag_name;
  const latest = await latestTag();
  const releases = [];
  for (let page = 1; ; page++) {
    const some = await api('GET', '/repos/' + repo + '/releases?per_page=100&page=' + page);
    releases.push(...some);
    if (some.length < 100) break;
  }

  const report = [];
  const say = (text) => { console.log(text); report.push(text); };
  const plain = (text) => (text || '').replace(/\r\n/g, '\n').trim();
  say('# Release notes: ' + (publish ? 'publish' : 'preview, nothing is changed') + '\n');
  let changed = 0;
  for (const r of releases) {
    if (!hasText(entries.find((e) => e.tag === r.tag_name))) { say('## ' + r.tag_name + ': left alone, it has no entry in CHANGELOG.md\n'); continue; }
    const text = notes(entries, r.tag_name, repo);
    if (plain(r.body) === plain(text)) { say('## ' + r.tag_name + ': already up to date\n'); continue; }
    // Which release is "latest" decides what people are offered, so say that it stays as it is.
    if (publish) await api('PATCH', '/repos/' + repo + '/releases/' + r.id, { body: text, make_latest: String(r.tag_name === latest) });
    changed++;
    say('## ' + r.tag_name + ': ' + (publish ? 'updated' : 'would change') + '\n\n' + text);
    say('<details><summary>The text it replaces</summary>\n\n' + (plain(r.body) || '(empty)') + '\n\n</details>\n');
  }
  say(changed + ' release(s) ' + (publish ? 'updated.' : 'would change. To save this text, run the workflow again and choose "publish".'));
  if (process.env.GITHUB_STEP_SUMMARY) fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, report.join('\n') + '\n');
  const now = await latestTag();
  if (now !== latest) throw new Error('GitHub\'s latest release changed from ' + latest + ' to ' + now + '. Set it back: Releases page, edit ' + latest + ', tick "Set as the latest release".');
}

async function main([what, option]) {
  if (what === 'update' && (!option || option === '--publish')) await update(option === '--publish');
  else if (/^v\d/.test(what || '') && !option) process.stdout.write(notes(read(), what, repoName()));
  else throw new Error('Say which release, for example: node scripts/changelog.js v1.2.3');
}

module.exports = { file, parse, hasText, notes, repoName };
if (require.main === module) main(process.argv.slice(2)).catch((e) => { console.error('\nError: ' + e.message + '\n'); process.exitCode = 1; });
