// Claude Code status line: Yggdrasil identity and connection, checkout, model, context.
//
// Install a copy so switching branches does not change the running version:
//   cp scripts/claude-statusline.js ~/.claude/statusline.js
// then add to ~/.claude/settings.json:
//   "statusLine": { "type": "command", "command": "node <home>/.claude/statusline.js", "refreshInterval": 30 }
// and from inside each session, after `ygg prime`, bind that session's agent name:
//   node ~/.claude/statusline.js --bind NAME
//
// Claude Code runs this afresh on every draw, so it prints from a cache file and
// leaves the lookup to a detached copy of itself. It never registers agents or
// marks messages read.
const fs = require('fs'), path = require('path'), os = require('os');
const { spawn, execFile, execFileSync } = require('child_process');

const DIR = path.join(process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude'), 'ygg');
const FRESH = 30e3, STALE = 90e3, RETRY = 20e3;
const validId = id => typeof id === 'string' && /^[\w-]{1,128}$/.test(id);
const validName = name => typeof name === 'string' && /^\w[\w.@:-]{0,159}$/.test(name);
const file = (id, ext) => path.join(DIR, id + ext);

const paint = n => s => `\x1b[${n}m${s}\x1b[0m`;
const red = paint(31), yellow = paint(33);

function bind(name) {
  const id = process.env.CLAUDE_CODE_SESSION_ID;
  if (!validId(id) || !validName(name)) throw Error('Expected CLAUDE_CODE_SESSION_ID and an agent name');
  fs.mkdirSync(DIR, { recursive: true, mode: 0o700 });
  fs.writeFileSync(file(id, '.name'), name, { mode: 0o600 });
  fs.rmSync(file(id, '.asked'), { force: true }); // Look the new name up at once.
}

function ygg(name, ...args) {
  const vars = { YGG_USER: process.env.YGG_USER || 'ng', YGG_AGENT_NAME: name };
  const win = process.platform === 'win32';
  const argv = win ? ['-d', process.env.YGG_WSL_DISTRO || 'Ubuntu-24.04', '-u', process.env.YGG_WSL_USER || 'ng',
    '--exec', 'env', ...Object.entries(vars).map(([k, v]) => k + '=' + v),
    process.env.YGG_BIN || '/home/ng/.cargo/bin/ygg', ...args] : args;
  return new Promise(done => execFile(win ? 'wsl.exe' : process.env.YGG_BIN || 'ygg', argv,
    { timeout: 10e3, windowsHide: true, env: { ...process.env, ...vars } },
    (error, out, err) => done({ ok: !error, out: String(out), err: String(err) })));
}

async function refresh(id, name) {
  const status = await ygg(name, 'status', '--agent', name);
  const data = { name, state: 'offline' };
  if (status.ok && status.out.split(/\r?\n/).includes('Agent: ' + name)) {
    data.state = 'ok';
    const [inbox, locks] = await Promise.all([ygg(name, 'msg', 'inbox'), ygg(name, 'lock', 'list')]);
    if (inbox.ok) data.unread = (inbox.out.match(/^\[ygg msg \|/gm) || []).length;
    if (locks.ok) data.locks = locks.out.split(/\r?\n/).filter(l => l.split(/\s+/)[1] === name).length;
  } else if (status.err.includes(`agent '${name}' not found`)) data.state = 'unknown';
  data.at = Date.now();
  const tmp = file(id, '.' + process.pid + '.tmp');
  fs.writeFileSync(tmp, JSON.stringify(data));
  fs.renameSync(tmp, file(id, '.json'));
}

function connection(id) {
  let name = '';
  try { if (validId(id)) name = fs.readFileSync(file(id, '.name'), 'utf8').trim(); } catch { /* Not bound yet. */ }
  if (!validName(name)) return '⚪ ygg:unbound';
  let c = {};
  try { c = JSON.parse(fs.readFileSync(file(id, '.json'), 'utf8')); } catch { /* First draw. */ }
  if (c.name !== name) c = {};
  const age = Date.now() - (c.at || 0);
  if (age > FRESH) {
    let asked = 0;
    try { asked = fs.statSync(file(id, '.asked')).mtimeMs; } catch { /* Never asked. */ }
    if (Date.now() - asked > RETRY) {
      fs.writeFileSync(file(id, '.asked'), '');
      spawn(process.execPath, [__filename, '--refresh', id, name],
        { detached: true, stdio: 'ignore', windowsHide: true }).unref();
    }
  }
  const label = ' ygg:' + name;
  if (!c.at || age > STALE) return '⚪' + label + ' checking';
  if (c.state === 'unknown') return '🟡' + label + ' unknown';
  if (c.state !== 'ok') return '🔴' + label + ' offline';
  return '🟢' + label + (c.unread ? yellow(' ✉ ' + c.unread) : '') + (c.locks ? yellow(' 🔒 ' + c.locks) : '');
}

function checkout(cwd) {
  try {
    const [root, branch] = execFileSync('git', ['-C', cwd, 'rev-parse', '--show-toplevel', '--abbrev-ref', 'HEAD'],
      { encoding: 'utf8', timeout: 1500, windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] }).trim().split(/\r?\n/);
    return path.basename(root) + ' ' + branch;
  } catch { return path.basename(cwd); }
}

function main() {
  let p = {};
  try { p = JSON.parse(fs.readFileSync(0, 'utf8')) || {}; } catch { /* Draw what we can. */ }
  let who = '🔴 ygg:error';
  try { who = connection(p.session_id); } catch { /* Keep the rest of the line. */ }
  const used = p.context_window?.used_percentage;
  let context = '';
  if (Number.isFinite(used)) {
    context = 'context ' + Math.round(used) + '%';
    if (used >= 80) context = red(context); else if (used >= 60) context = yellow(context);
  }
  console.log([who, checkout(p.workspace?.current_dir || p.cwd || process.cwd()),
    p.model?.display_name, context].filter(Boolean).join(' │ '));
}

if (process.argv[2] === '--bind') bind(process.argv[3]);
else if (process.argv[2] === '--refresh') refresh(process.argv[3], process.argv[4]);
else main();
