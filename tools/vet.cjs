#!/usr/bin/env node
'use strict';
// Download gate: inspect a URL or a local file before it is trusted, installed or run.
// Usage: node tools/vet.cjs <path-or-url> [--sha256 <hex>] [--quiet]
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const { spawnSync } = require('child_process');

const args = process.argv.slice(2);
const quiet = args.includes('--quiet');
const shaAt = args.indexOf('--sha256');
const expected = shaAt >= 0 ? String(args[shaAt + 1] || '').toUpperCase() : '';
const target = args.filter((a, i) => a !== '--quiet' && (shaAt < 0 || (i !== shaAt && i !== shaAt + 1)))[0];
if (!target) { console.error('usage: node tools/vet.cjs <path-or-url> [--sha256 <hex>] [--quiet]'); process.exit(2); }

const root = path.resolve(__dirname, '..');
const quarantine = path.join(root, '.temp', 'quarantine');
fs.mkdirSync(quarantine, { recursive: true });
let file = target;
let fetchInfo = '';
if (/^https?:\/\//i.test(target)) {
  const name = path.basename(new URL(target).pathname) || 'downloaded.bin';
  file = path.join(quarantine, name);
  const r = spawnSync('curl.exe', ['--location', '--fail', '--silent', '--show-error',
    '--connect-timeout', '10', '--max-time', '180', '--output', file,
    '--write-out', '%{http_code} %{remote_ip}', target], { encoding: 'utf8', timeout: 200000 });
  fetchInfo = (r.stdout || '').trim() + (r.stderr ? ' | ' + r.stderr.trim() : '');
  if (r.status !== 0 || !fs.existsSync(file)) {
    console.log(`VERDICT MALICIOUS url=${target} reason=fetch-failed ${fetchInfo}`);
    process.exit(2);
  }
}
const buf = fs.readFileSync(file);
const sha = crypto.createHash('sha256').update(buf).digest('hex').toUpperCase();
const size = buf.length;
const head = buf.subarray(0, 8);
const magic = head[0] === 0x4d && head[1] === 0x5a ? 'PE/DLL' :
  head[0] === 0x7f && head[1] === 0x45 ? 'ELF' :
  head[0] === 0xcf && head[1] === 0xfa ? 'Mach-O' :
  head[0] === 0x50 && head[1] === 0x4b ? 'ZIP' :
  head[0] === 0x1f && head[1] === 0x8b ? 'GZIP/TAR' : 'unknown';
const sample = buf.subarray(0, Math.min(size, 1024 * 1024));
const counts = new Array(256).fill(0);
for (const b of sample) counts[b]++;
let entropy = 0;
for (const n of counts) if (n) { const p = n / sample.length; entropy -= p * Math.log2(p); }

const ascii = buf.subarray(0, Math.min(size, 4 * 1024 * 1024)).toString('latin1');
const utf16len = Math.min(size, 4 * 1024 * 1024) & ~1;
const utf16 = Buffer.from(buf.subarray(0, utf16len)).swap16().toString('latin1');
const text = ascii + '\n' + utf16;
const patterns = [
  ['download-cradle', /powershell\s+-(?:enc|encodedcommand)|certutil\s+-urlcache|bitsadmin\s+\/transfer|mshta\b|regsvr32\s+scrobj|WScript\.Shell|Net\.WebClient|iex\b|iwr\b/i],
  ['persistence', /CurrentVersion\\Run\b|schtasks\s+\/create/i],
  ['anti-recovery', /vssadmin\s+delete|wbadmin\s+delete|bcdedit\s+\/delete/i],
  ['log-wipe', /wevtutil\s+cl\b/i],
  ['injection-api', /VirtualAllocEx|WriteProcessMemory|CreateRemoteThread|NtUnmapViewOfSection/i],
  ['keylogger-api', /SetWindowsHookEx|GetAsyncKeyState|GetRawInputData/i],
  ['defender-tamper', /DisableRemediation|DisableRealtimeMonitoring|Add-MpPreference/i],
  ['bidi-name', /[\u202e\u202d]/],
];
const findings = [];
for (const [name, re] of patterns) if (re.test(text)) findings.push(name);
const isArchive = magic === 'ZIP' || magic === 'GZIP/TAR';
let members = [];
if (isArchive) {
  const r = spawnSync('tar.exe', ['-tf', file], { encoding: 'utf8', timeout: 120000, maxBuffer: 16 * 1024 * 1024 });
  members = (r.stdout || '').split(/\r?\n/).filter(Boolean);
  if (r.status !== 0) findings.push('archive-list-failed');
  const danger = members.filter(n => /(^|[\\/])\.\.([\\/]|$)/.test(n) || /\.(exe|dll|msi|scr|pif|com|cpl|ps1|vbs|vbe|bat|cmd|jar)$/i.test(n));
  const scripts = members.filter(n => /\.(js|jse)$/i.test(n));
  if (danger.length) findings.push(`archive-executable-or-traversal:${danger.slice(0, 5).join(',')}`);
  if (scripts.length) findings.push(`archive-script-members:${scripts.length}`);
}

function powershellJson(script, file) {
  const psPath = "'" + String(file).replace(/'/g, "''") + "'";
  const r = spawnSync('powershell.exe', ['-NoProfile', '-Command', script.replace('%FILE%', psPath)], { encoding: 'utf8', timeout: 120000 });
  return (r.stdout || '').trim();
}
let signature = 'not-checked';
if (process.platform === 'win32' && magic === 'PE/DLL') {
  try {
    signature = powershellJson('$s=Get-AuthenticodeSignature -LiteralPath %FILE%; [pscustomobject]@{Status=$s.Status.ToString();Subject=[string]$s.SignerCertificate.Subject} | ConvertTo-Json -Compress', file) || 'unavailable';
  } catch (e) { signature = 'unavailable'; }
}
let defender = 'not-checked';
const mp = 'C:\\Program Files\\Windows Defender\\MpCmdRun.exe';
if (process.platform === 'win32' && fs.existsSync(mp)) {
  const r = spawnSync(mp, ['-Scan', '-ScanType', '3', '-File', file], { encoding: 'utf8', timeout: 240000 });
  const out = ((r.stdout || '') + '\n' + (r.stderr || '')).trim();
  defender = /(?:^|\s)found\s+(?!no\s)threat|threat\s+detected|infected/i.test(out) ? 'threat-found: ' + out.slice(0, 300) : 'clean';
} else { defender = 'cli-unavailable'; }

const inertText = magic === 'unknown' && /\.(md|txt|json|toml|yml|yaml)$/i.test(file) && findings.length === 0;
let verdict = magic === 'unknown' ? (inertText ? 'PASS' : 'MALICIOUS') : 'SUSPICIOUS';
let reason = magic === 'unknown' ? (inertText ? 'inert-text; no-download-cradle' : 'type-mismatch') : 'unpinned-binary';
if (expected && sha !== expected) { verdict = 'MALICIOUS'; reason = 'sha256-mismatch'; }
else if (defender.startsWith('threat-found')) { verdict = 'MALICIOUS'; reason = 'defender'; }
else if (isArchive && !findings.some(f => f.startsWith('archive-executable') || f === 'archive-list-failed')) {
  verdict = 'PASS'; reason = 'archive-listed; no-executable-or-traversal';
}
else if (expected && sha === expected && /"Status":"Valid"/.test(signature) && defender === 'clean') {
  verdict = 'PASS'; reason = 'pinned-vendor-binary; signature-valid; defender-clean';
}

const line = `VERDICT ${verdict} file=${file} sha256=${sha} size=${size} type=${magic} entropy=${entropy.toFixed(2)} reason=${reason}`;
if (!quiet) {
  console.log(`source: ${target}`);
  if (fetchInfo) console.log(`fetch: ${fetchInfo}`);
  console.log(`signature: ${signature}`);
  console.log(`defender: ${defender}`);
  console.log(`findings: ${findings.length ? findings.join(',') : 'none'}`);
  if (isArchive) console.log(`members: ${members.length}`);
  console.log(`quarantine: ${file}`);
}
console.log(line);
process.exit(verdict === 'MALICIOUS' ? 2 : verdict === 'SUSPICIOUS' ? 1 : 0);
