#!/usr/bin/env node
// Test double for agy's account: `login --no-browser`, `login --status`, `logout`, `models` and
// `usage --json`, with the words and exit codes of agy 1.6.1 (2026-12-21). Its sign-in is the
// file `account` in the folder FAKE_AGY_HOME, set by a wrapper script (agy's env is an allowlist);
// the file `play` there picks how it behaves, and `ran` has a line for each run.
import { appendFileSync, existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

const args = process.argv.slice(2).join(' ');
const at = (name) => `${process.env.FAKE_AGY_HOME}/${name}`;
const read = (name) => (existsSync(at(name)) ? readFileSync(at(name), 'utf8').trim() : '');
// Google can only be reached through the proxy, whose certificate is its own.
const reached = process.env.HTTPS_PROXY && process.env.SSL_CERT_FILE;
const play = read('play') === 'behind-proxy' ? (reached ? '' : 'offline') : read('play');
const account = read('account');
const say = (text) => process.stdout.write(`${text}\n`);
const fail = (text) => {
  process.stderr.write(`Error: ${text}\n`);
  process.exit(1);
};
const hang = () => setInterval(() => {}, 1_000);
appendFileSync(at('ran'), `${args}\n`);

const LOCKED = "failed to unlock correct collection '/org/freedesktop/secrets/collection/login'";
const NO_KEYRING = 'The name org.freedesktop.secrets was not provided by any .service files';
const keyring = { 'keyring-locked': LOCKED, 'no-keyring': NO_KEYRING }[play];
const keyringLog = (what) =>
  process.stderr.write(`W1221 14:12:09.122764       1 composite_token_storage.go:905] ${what}: ${keyring}\n`);

const PAGE =
  'https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=demo.apps.googleusercontent.com' +
  '&code_challenge=Zm9vYmFyYmF6cXV4cXV1eGNvcmdlZ3JhdWx0Z2FycGx5&code_challenge_method=S256&prompt=consent' +
  '&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code' +
  '&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fflexible-api&state=ZGVtby1zdGF0ZS0xNi1ieQ';

function signIn(email, plan) {
  writeFileSync(at('account'), email);
  say(`Signed in as ${email} (${plan}).`);
  process.exit(0);
}

// A menu this fake's agy never had, as a later one may word it.
function otherMenu() {
  say('Which plan should Antigravity use?\n  1) g1-pro-tier\n  2) standard-tier');
  process.stdout.write('Your choice > ');
  hang();
}

function choosePlan(lines, email, plans) {
  say(`Select a plan for ${email}:`);
  plans.forEach((plan, index) => say(`  ${index + 1}. ${plan}`));
  // In two writes, cut where twelve plans look like one.
  const question = `Enter plan number (1-${plans.length}, or q to cancel): `;
  process.stdout.write(question.slice(0, 22));
  setTimeout(() => process.stdout.write(question.slice(22)), 200);
  lines.once('line', (line) => {
    const plan = plans[Number(line.trim()) - 1];
    if (!plan) fail('login cancelled');
    signIn(email, plan);
  });
}

function login() {
  if (play === 'dies') process.kill(process.pid, 'SIGKILL');
  if (play === 'silent') return hang();
  if (play === 'api-key') {
    say('Using Gemini API key (GEMINI_API_KEY); Google OAuth login is not needed.');
    process.exit(0);
  }
  say('Open this URL in a browser to sign in with Google:\n');
  say(`  ${PAGE}\n`);
  say('Paste the authorization code (or full callback URL) and press Enter:');
  const lines = createInterface({ input: process.stdin });
  const code = (line) => {
    // An empty line keeps it waiting; any other wrong one ends it.
    if (!line.trim()) return lines.once('line', code);
    const typed = line.trim().replace(/^.*[?&]code=([^&]+).*$/, '$1');
    if (typed === '4/0Ademo-hangs') return hang();
    if (typed === '4/0Ademo-dies') return process.kill(process.pid, 'SIGKILL');
    if (typed === '4/0Ademo-offline') {
      return fail(
        'token exchange failed: Post "https://oauth2.googleapis.com/token": dial tcp: lookup oauth2.googleapis.com: no such host',
      );
    }
    if (typed === '4/0Ademo-other-link') return fail('oauth callback state mismatch');
    if (typed === '4/0Ademo-no-plan') return fail("no plan found for this account; launch 'agy' for other billing options");
    if (typed === '4/0Ademo-two-plans') return choosePlan(lines, 'ana@studio.example', ['g1-pro-tier', 'standard-tier']);
    if (typed === '4/0Ademo-twelve-plans') {
      return choosePlan(lines, 'ana@studio.example', Array.from({ length: 12 }, (_, index) => `plan-${index + 1}`));
    }
    if (typed === '4/0Ademo-other-menu') return otherMenu();
    if (typed === '4/0Ademo-client') return choosePlan(lines, 'ana@client.example', ['g1-pro-tier']);
    if (typed === '4/0Ademo-ok') return choosePlan(lines, 'ana@studio.example', ['g1-pro-tier']);
    return fail('token exchange failed: oauth2: "invalid_grant" "Bad Request"');
  };
  lines.once('line', code);
}

function status() {
  if (play === 'status-hangs') return hang();
  if (play === 'api-key') return say('Signed in via Gemini API key (GEMINI_API_KEY).');
  if (['offline', 'status-offline'].includes(play) && account) {
    return fail(
      'could not verify saved credentials: Post "https://oauth2.googleapis.com/token": dial tcp: network is unreachable',
    );
  }
  if (play === 'revoked') {
    return fail("not signed in (saved credentials are expired or revoked); run 'agy login' to sign in");
  }
  if (keyring) keyringLog('Failed to load stored token from keyring, falling back to file');
  if (!account) return fail("not signed in; run 'agy login' to sign in");
  say(`Signed in as ${account} (Google OAuth).`);
}

function logout() {
  if (play === 'api-key') {
    return fail(
      'cannot log out while using Gemini API key mode (GEMINI_API_KEY); remove "modelProvider" from settings.json to sign out',
    );
  }
  if (!account) return say('Not currently signed in.');
  if (play === 'logout-hangs') return hang();
  if (play === 'logout-keeps-it') return say(`Signed out of ${account}.`);
  rmSync(at('account'));
  if (play === 'logout-hangs-after') return hang();
  if (play === 'logout-then-hangs') writeFileSync(at('play'), 'status-hangs');
  if (keyring) {
    keyringLog('Failed keyring RemoveToken, falling back to file when applicable');
    return fail(`failed to remove saved credentials: ${keyring}\n${keyring}`);
  }
  say(`Signed out of ${account}.`);
}

function usage() {
  if (play === 'offline') {
    return fail(
      'retrieving quota summary: failed to retrieve user quota summary: Post "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist": dial tcp: network is unreachable',
    );
  }
  if (play === 'api-key') return fail('usage is not available with a Gemini API key; sign in with Google to see it');
  if (!account) return fail('Please sign in to view account usage. Launch the CLI without arguments to sign in.');
  const print = () => process.stdout.write(readFileSync(new URL('agy-usage.json', import.meta.url), 'utf8'));
  if (play === 'usage-slow') return setTimeout(print, 1_500);
  print();
}

if (args === '--version') say(read('version') || '1.6.1');
else if (args === 'login --no-browser') login();
else if (args === 'login --status') status();
else if (args === 'logout') logout();
else if (args === 'usage --json') usage();
else if (args === 'models') {
  if (!account && play !== 'api-key') {
    fail('Please sign in to view available models. Launch the CLI without arguments to sign in.');
  }
  say('Fetching available models...\nfake-pro-low\tFake Pro (Low)\nfake-pro-high\tFake Pro (High)');
} else fail(`unknown command "${args}" for "agy"`);
