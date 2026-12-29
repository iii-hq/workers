// Makes test-data.json: node wire/make-test-data.mjs > wire/test-data.json
//
// A second implementation of FORMAT.md, with nothing but Node.js, so that the
// data doesn't come from the code it is there to check. Every key and secret in
// here is made up and fixed. Never use this to encrypt anything real.

import { createCipheriv, createHash, createHmac, createPrivateKey, createPublicKey, diffieHellman } from 'node:crypto'
import { readFileSync } from 'node:fs'

const WORDS = readFileSync(new URL('words.txt', import.meta.url), 'utf8').trim().split('\n')
const ZERO = Buffer.from([0])
const bytes = (text) => Buffer.from(text, 'utf8')
const base64url = (data) => Buffer.from(data).toString('base64url')
const sha256 = (...parts) => createHash('sha256').update(Buffer.concat(parts)).digest()

// ── HPKE, RFC 9180, base mode, one message ──────────────────────────────────

const number = (value, length) => {
  const out = Buffer.alloc(length)
  out.writeUIntBE(value, 0, length)
  return out
}
const extract = (salt, key) => createHmac('sha256', salt.length ? salt : Buffer.alloc(32)).update(key).digest()
const expand = (key, info, length) => {
  let out = Buffer.alloc(0)
  for (let last = out, n = 1; out.length < length; n += 1) {
    last = createHmac('sha256', key).update(Buffer.concat([last, info, number(n, 1)])).digest()
    out = Buffer.concat([out, last])
  }
  return out.subarray(0, length)
}
const labeledExtract = (suite, salt, label, key) =>
  extract(salt, Buffer.concat([bytes('HPKE-v1'), suite, bytes(label), key]))
const labeledExpand = (suite, key, label, info, length) =>
  expand(key, Buffer.concat([number(length, 2), bytes('HPKE-v1'), suite, bytes(label), info]), length)

const PKCS8 = Buffer.from('302e020100300506032b656e04220420', 'hex')
const SPKI = Buffer.from('302a300506032b656e032100', 'hex')
const privateKey = (raw) => createPrivateKey({ key: Buffer.concat([PKCS8, raw]), format: 'der', type: 'pkcs8' })
const publicKey = (raw) => createPublicKey({ key: Buffer.concat([SPKI, raw]), format: 'der', type: 'spki' })
const publicOf = (raw) =>
  createPublicKey(privateKey(raw)).export({ format: 'der', type: 'spki' }).subarray(SPKI.length)

/** With AES-256-GCM. */
function seal({ receiver, ephemeral, info, aad, plain }) {
  const enc = publicOf(ephemeral)
  const shared = diffieHellman({ privateKey: privateKey(ephemeral), publicKey: publicKey(receiver) })
  const kem = Buffer.concat([bytes('KEM'), number(0x20, 2)])
  const secret = labeledExpand(
    kem,
    labeledExtract(kem, Buffer.alloc(0), 'eae_prk', shared),
    'shared_secret',
    Buffer.concat([enc, receiver]),
    32,
  )
  const suite = Buffer.concat([bytes('HPKE'), number(0x20, 2), number(1, 2), number(2, 2)])
  const none = Buffer.alloc(0)
  const context = Buffer.concat([
    number(0, 1),
    labeledExtract(suite, none, 'psk_id_hash', none),
    labeledExtract(suite, none, 'info_hash', info),
  ])
  const schedule = labeledExtract(suite, secret, 'secret', none)
  const cipher = createCipheriv(
    'aes-256-gcm',
    labeledExpand(suite, schedule, 'key', context, 32),
    labeledExpand(suite, schedule, 'base_nonce', context, 12),
  )
  cipher.setAAD(aad)
  return { enc, sealed: Buffer.concat([cipher.update(plain), cipher.final(), cipher.getAuthTag()]) }
}

// Nothing is made before this agrees with the RFC.
{
  const vector = JSON.parse(readFileSync(new URL('rfc9180.json', import.meta.url), 'utf8'))
  const [receiver, ephemeral, info, aad, plain] = ['pkRm', 'skEm', 'info', 'aad', 'pt'].map((field) => Buffer.from(vector[field], 'hex'))
  const { enc, sealed } = seal({ receiver, ephemeral, info, aad, plain })
  if (enc.toString('hex') !== vector.enc || sealed.toString('hex') !== vector.ct) throw new Error('not what RFC 9180 says')
}

// ── The format ──────────────────────────────────────────────────────────────

const codeWith = (json, version = 1) => `iii-sign-ins-${version}.${base64url(json)}`
const codeOf = (payload, version) => codeWith(bytes(JSON.stringify(payload)), version)
const idOf = (code) => sha256(bytes('iii-sign-ins-1 id'), ZERO, bytes(code)).subarray(0, 16)

function packageFor(code, receiver, content, ephemeral = EPHEMERAL) {
  const head = Buffer.concat([number(1, 1), idOf(code)])
  const { enc, sealed } = seal({
    receiver,
    ephemeral,
    info: Buffer.concat([bytes('iii-sign-ins-1 package'), ZERO, bytes(code)]),
    aad: head,
    plain: Buffer.isBuffer(content) ? content : bytes(typeof content === 'string' ? content : JSON.stringify(content)),
  })
  return Buffer.concat([head, enc, sealed])
}

function wordsFor(code, enc) {
  const first = BigInt(`0x${sha256(bytes('iii-sign-ins-1 words'), ZERO, bytes(code), enc).subarray(0, 6).toString('hex')}`) >> 4n
  return [33n, 22n, 11n, 0n].map((shift) => WORDS[Number((first >> shift) & 2047n)])
}

// ── The cases ───────────────────────────────────────────────────────────────

const madeUp = (text) => sha256(bytes(`made up for the test data: ${text}`))
const RECEIVER = madeUp('receiver')
const EPHEMERAL = madeUp('ephemeral')
const key = publicOf(RECEIVER)
const secret = madeUp('secret').subarray(0, 16)

// Codes are made at MADE and end 300 seconds later.
const MADE = 1800000000
const ADDRESS = 'https://iii.example.com'
const payload = {
  receiver: 'browser',
  address: ADDRESS,
  into: 'Work',
  sites: 'any',
  until: MADE + 300,
  key: base64url(key),
  secret: base64url(secret),
}
const sites = { service: 'Example', hosts: ['app.example.com', 'example.org'] }
const servicePayload = { ...payload, receiver: 'account', into: 'mira', sites }
const code = codeOf(payload)
const serviceCode = codeOf(servicePayload)

const cookie = {
  name: 'sid',
  value: 'made-up',
  domain: 'example.com',
  host_only: false,
  path: '/',
  expires: 4102444800,
  secure: true,
  http_only: true,
  same_site: 'Lax',
}
const session = {
  name: '__Host-id',
  value: 'made-up "ü"',
  domain: 'login.example.com',
  host_only: true,
  path: '/',
  secure: true,
  http_only: false,
}
const content = {
  sites: [
    { site: 'example.com', cookies: [cookie, session], left_out: { partitioned: 2, expired: 1 } },
    { site: 'example.org', cookies: [], left_out: {} },
  ],
}
const { expires: _end, same_site: _said, ...plain } = cookie
const office = { ...plain, domain: 'wiki', host_only: true, secure: false }
const anySite = { sites: [...content.sites, { site: 'wiki', cookies: [office], left_out: {} }] }
const good = packageFor(code, key, anySite)

// What a sender that doesn't keep to the hosts sends, and what is kept of it.
const app = { ...cookie, domain: 'app.example.com', host_only: true }
const org = { ...cookie, domain: 'example.org' }
const tooMuch = {
  sites: [
    { site: 'example.com', cookies: [cookie, app, session], left_out: { partitioned: 1, other_host: { cookies: 1, hosts: ['a.example.com'] } } },
    { site: 'example.net', cookies: [{ ...cookie, domain: 'example.net' }], left_out: {} },
    { site: 'example.org', cookies: [org, { ...org, domain: 'app.example.org' }], left_out: {} },
  ],
}
const kept = {
  sites: [
    { site: 'example.com', cookies: [app], left_out: { partitioned: 1, other_host: { cookies: 3, hosts: ['a.example.com', 'example.com', 'login.example.com'] } } },
    { site: 'example.net', cookies: [], left_out: { other_host: { cookies: 1, hosts: ['example.net'] } } },
    { site: 'example.org', cookies: [org], left_out: { other_host: { cookies: 1, hosts: ['app.example.org'] } } },
  ],
}

const changed = (data, at) => {
  const out = Buffer.from(data)
  out[at < 0 ? out.length + at : at] ^= 1
  return out
}
const one = (fields, site = 'example.com', more = {}) => ({
  sites: [{ site, cookies: [{ ...cookie, ...fields }], left_out: {}, ...more }],
})
const without = (field) => {
  const { [field]: _, ...rest } = cookie
  return { sites: [{ site: 'example.com', cookies: [rest], left_out: {} }] }
}
/** The JSON of `value` with `field` a second time. */
const twice = (value, field) => JSON.stringify(value).replace(field, `${field},${field}`)
/** The JSON of `value` with the byte 0xff, which UTF-8 never has, in place of `text`. */
const notUtf8 = (value, text) => {
  const [before, after] = JSON.stringify(value).split(text)
  return Buffer.concat([bytes(before), Buffer.from([0xff]), bytes(after)])
}
const inside = (what, wrong) => ({ what, refusal: 'bad_content', package: base64url(packageFor(code, key, wrong)) })

/** For the code of one service: what it says of the hosts it left out. */
const otherHost = (what, other_host) => ({
  what,
  refusal: 'bad_content',
  package: base64url(packageFor(serviceCode, key, { sites: [{ site: 'example.com', cookies: [app], left_out: { other_host } }] })),
  known: 1,
})
const seventeen = Array.from({ length: 17 }, (_, n) => `h${String(n).padStart(2, '0')}.example.com`)

// Somebody in between changes the code that the sender gets. The package names
// that other code, or the right one, which doesn't help.
const changedCodes = [
  ['a changed host', { sites: { ...sites, hosts: ['app.example.com', 'example.net'] } }],
  ['a host more', { sites: { ...sites, hosts: [...sites.hosts, 'example.com'] } }],
  ['another service', { sites: { ...sites, service: 'Another' } }],
  ['any site instead of a service', { receiver: 'browser', sites: 'any' }],
  ['a changed address', { address: 'https://iii.example.net' }],
  ['another kind of receiver', { receiver: 'browser' }],
  ['a later end', { until: MADE + 3600 }],
].flatMap(([what, fields]) => {
  const other = packageFor(codeOf({ ...servicePayload, ...fields }), key, tooMuch)
  const renamed = Buffer.concat([other.subarray(0, 1), idOf(serviceCode), other.subarray(17)])
  return [
    { what, refusal: 'other_code', package: base64url(other), known: 1 },
    { what: `${what}, under the id of the right code`, refusal: 'not_opened', package: base64url(renamed), known: 1 },
  ]
})

const MAX = 4194304
const refusedCode = (what, text, refusal = 'not_a_code') => ({ what, refusal, code: text })
const data = {
  about: 'Test data for FORMAT.md, made by make-test-data.mjs. Every key, secret and cookie is made up.',
  receiver: { private_key: base64url(RECEIVER), public_key: base64url(key) },
  // `kept` is what the receiver has after opening `content`.
  known: [
    { what: 'any site', code, payload, ephemeral_private_key: base64url(EPHEMERAL), content: anySite, kept: anySite, package: base64url(good), words: wordsFor(code, publicOf(EPHEMERAL)) },
    (() => {
      const ephemeral = madeUp('another ephemeral')
      return { what: 'one service', code: serviceCode, payload: servicePayload, ephemeral_private_key: base64url(ephemeral), content: tooMuch, kept, package: base64url(packageFor(serviceCode, key, tooMuch, ephemeral)), words: wordsFor(serviceCode, publicOf(ephemeral)) }
    })(),
  ],
  refused_codes: [
    refusedCode('another beginning', code.replace('iii-', 'xii-')),
    refusedCode('a link with a code in it', `https://example.com/#${code}`),
    refusedCode('version 2', codeOf(payload, 2), 'other_version'),
    refusedCode('empty', ''),
    refusedCode('nothing after the dot', 'iii-sign-ins-1.'),
    refusedCode('the last characters are missing', code.slice(0, -5)),
    refusedCode('padded', `${code}=`),
    refusedCode('a character that is not base64url', `${code.slice(0, 40)}+${code.slice(41)}`),
    refusedCode('a line break inside', `${code.slice(0, 40)}\n${code.slice(40)}`),
    refusedCode('too long', codeOf({ ...payload, sites: { service: 'x', hosts: Array.from({ length: 16 }, (_, n) => `${'a'.repeat(60)}${n}.example`) } })),
    refusedCode('a field nobody knows', codeOf({ ...payload, only: 'later' })),
    ...Object.keys(payload).map((field) => {
      const { [field]: _, ...rest } = payload
      return refusedCode(`without ${field}`, codeOf(rest))
    }),
    refusedCode('a field twice', codeWith(bytes(twice(payload, '"into":"Work"')))),
    refusedCode("a service's hosts twice", codeWith(bytes(twice(servicePayload, `"hosts":${JSON.stringify(sites.hosts)}`)))),
    refusedCode('a byte that is not UTF-8', codeWith(notUtf8(payload, 'Work'))),
    refusedCode('another kind of receiver', codeOf({ ...payload, receiver: 'page' })),
    refusedCode('an account that takes any site', codeOf({ ...payload, receiver: 'account' })),
    refusedCode('another word than any', codeOf({ ...payload, sites: 'all' })),
    refusedCode('an address with a slash at the end', codeOf({ ...payload, address: `${ADDRESS}/` })),
    refusedCode('an address with a path', codeOf({ ...payload, address: `${ADDRESS}/chat` })),
    refusedCode('an address in capitals', codeOf({ ...payload, address: 'https://III.example.com' })),
    refusedCode("an address with its scheme's own port", codeOf({ ...payload, address: `${ADDRESS}:443` })),
    refusedCode('an address without encryption', codeOf({ ...payload, address: 'http://iii.example.com' })),
    refusedCode('an end that is a text', codeOf({ ...payload, until: String(MADE + 300) })),
    refusedCode('an end that is no whole number', codeOf({ ...payload, until: MADE + 0.5 })),
    refusedCode('a short key', codeOf({ ...payload, key: base64url(key.subarray(1)) })),
    refusedCode('a long secret', codeOf({ ...payload, secret: base64url(Buffer.concat([secret, ZERO])) })),
    refusedCode('goes nowhere', codeOf({ ...payload, into: '' })),
    refusedCode('a control character in the name', codeOf({ ...payload, into: 'Work\u001b[2J' })),
    refusedCode('a name of 81 characters', codeOf({ ...payload, into: 'ü'.repeat(81) })),
    refusedCode('null for the sites', codeOf({ ...payload, sites: null })),
    refusedCode('a service without a host', codeOf({ ...payload, sites: { service: 'Example', hosts: [] } })),
    refusedCode('a service with 17 hosts', codeOf({ ...payload, sites: { service: 'x', hosts: Array.from({ length: 17 }, (_, n) => `${n}.test`) } })),
    refusedCode('a host in capitals', codeOf({ ...payload, sites: { service: 'x', hosts: ['Example.com'] } })),
    refusedCode('a host with a dot in front', codeOf({ ...payload, sites: { service: 'x', hosts: ['.example.com'] } })),
    refusedCode('an address instead of a host', codeOf({ ...payload, sites: { service: 'x', hosts: ['https://example.com'] } })),
  ],
  // What the sender says to a whole code, by the address the person typed and
  // its clock; null when it goes on.
  sender: [
    { what: 'the same address', code, address: ADDRESS, now: MADE, answer: null },
    { what: 'in the last second', code, address: ADDRESS, now: MADE + 300, answer: null },
    { what: 'too late', code, address: ADDRESS, now: MADE + 301, answer: 'code_over' },
    { what: 'another computer', code, address: 'https://iii.example.net', now: MADE, answer: 'other_address' },
    { what: 'another port', code, address: `${ADDRESS}:8443`, now: MADE, answer: 'other_address' },
    { what: 'a name below it', code, address: 'https://a.iii.example.com', now: MADE, answer: 'other_address' },
    { what: 'another computer, and too late', code, address: 'https://iii.example.net', now: MADE + 301, answer: 'other_address' },
  ],
  // They read as codes; encrypting for them fails.
  unusable_keys: [refusedCode('a key of zeros', codeOf({ ...payload, key: base64url(Buffer.alloc(32)) }))],
  // Each goes to the receiver of the known code number `known`, which is still
  // valid. With `padded_to`, zeros are added up to that many bytes.
  refused_packages: [
    ...changedCodes,
    { what: 'one byte too large', refusal: 'too_large', package: base64url(good), padded_to: MAX + 1 },
    { what: 'as large as it may be', refusal: 'not_opened', package: base64url(good), padded_to: MAX },
    { what: 'empty', refusal: 'malformed', package: '' },
    { what: 'one byte short of the smallest', refusal: 'malformed', package: base64url(good.subarray(0, 64)) },
    { what: 'version 2', refusal: 'other_version', package: base64url(Buffer.concat([number(2, 1), good.subarray(1)])) },
    { what: 'made for another code', refusal: 'other_code', package: base64url(packageFor(serviceCode, key, content)) },
    { what: 'a changed byte in the id', refusal: 'other_code', package: base64url(changed(good, 1)) },
    { what: "a changed byte in the sender's key", refusal: 'not_opened', package: base64url(changed(good, 17)) },
    { what: 'a changed byte in the middle', refusal: 'not_opened', package: base64url(changed(good, 80)) },
    { what: 'a changed byte in the tag', refusal: 'not_opened', package: base64url(changed(good, -1)) },
    { what: 'the last byte is missing', refusal: 'not_opened', package: base64url(good.subarray(0, -1)) },
    {
      what: "the right id, sealed without the code's secret",
      refusal: 'not_opened',
      package: base64url(Buffer.concat([good.subarray(0, 17), packageFor(codeOf({ ...payload, secret: base64url(Buffer.alloc(16)) }), key, content).subarray(17)])),
    },
    inside('not JSON', 'sites'),
    inside('a byte that is not UTF-8', notUtf8(one({}), 'made-up')),
    inside('a field twice', twice(one({}), '"domain":"example.com"')),
    inside('a reason twice', twice(one({}, 'example.com', { left_out: { expired: 1 } }), '"expired":1')),
    inside('the sites twice', '{"sites":[],"sites":[]}'),
    inside('a field nobody knows', { ...content, more: true }),
    inside('a cookie with a field nobody knows', one({ partition_key: 'https://other.example' })),
    inside('a cookie without a value', without('value')),
    inside('a cookie that does not say host_only', without('host_only')),
    inside('a cookie of another site', one({ domain: 'example.net' })),
    inside('a cookie whose host only ends like the site', one({ domain: 'notexample.com' })),
    inside('a cookie for the hosts above the site', one({ domain: 'com' })),
    inside('a host with a dot in front', one({ domain: '.example.com' })),
    inside('a host in capitals', one({ domain: 'Example.com' })),
    inside('a path that does not begin with a slash', one({ path: 'app' })),
    inside('a line break in a value', one({ value: 'a\nb' })),
    inside('an unknown same_site', one({ same_site: 'lax' })),
    inside('an end that is no whole number', one({ expires: 1.5 })),
    inside('an end that is null', one({ expires: null })),
    inside('a cookie of a site below a public suffix', one({ domain: 'example.com' }, 'com')),
    inside('a cookie for everything below a name without a dot', one({ domain: 'wiki' }, 'wiki')),
    inside('a cookie for everything below an address', one({ domain: '192.0.2.7' }, '192.0.2.7')),
    inside('the same site twice', { sites: [content.sites[1], content.sites[1]] }),
    inside('an unknown reason', one({}, 'example.com', { left_out: { tired: 1 } })),
    otherHost('left out, of a host of another site', { cookies: 1, hosts: ['example.net'] }),
    otherHost('left out, of a host that only ends like the site', { cookies: 1, hosts: ['notexample.com'] }),
    otherHost('left out, of a host the code names', { cookies: 1, hosts: ['app.example.com'] }),
    otherHost('left out, of what is no host', { cookies: 1, hosts: ['.example.com'] }),
    otherHost('left out, without a host', { cookies: 1, hosts: [] }),
    otherHost('left out, with more hosts than cookies', { cookies: 1, hosts: ['a.example.com', 'b.example.com'] }),
    otherHost('left out, with a host twice', { cookies: 2, hosts: ['a.example.com', 'a.example.com'] }),
    otherHost('left out, with the hosts in another order', { cookies: 2, hosts: ['b.example.com', 'a.example.com'] }),
    otherHost('left out, with 17 hosts', { cookies: 17, hosts: seventeen }),
    otherHost('left out, only counted', 1),
    inside('of another host, though any site is taken', one({}, 'example.com', { left_out: { other_host: { cookies: 1, hosts: ['a.example.com'] } } })),
    inside('a reason with nothing left out', one({}, 'example.com', { left_out: { expired: 0 } })),
  ].map((refused) => ({ known: 0, ...refused })),
  // What becomes of a code over time. `at` counts seconds since it was made,
  // `package` is 'good' or 'changed' (its last byte), `ask` is the question's id;
  // `answer` is null when it opens, or for a yes.
  sequences: [
    { what: 'used once', steps: [{ at: 1, package: 'good', answer: null }, { at: 2, package: 'good', answer: 'code_over' }] },
    { what: 'asked first', steps: [...[0, 1, 2, 3, 4, 5].map((at) => ({ at, ask: base64url(idOf(code)), answer: null })), { at: 6, package: 'good', answer: null }, { at: 7, ask: base64url(idOf(code)), answer: 'code_over' }] },
    { what: 'asked too late', steps: [{ at: 300, ask: base64url(idOf(code)), answer: null }, { at: 301, ask: base64url(idOf(code)), answer: 'code_over' }] },
    { what: 'asked for another code', steps: [{ at: 0, ask: base64url(idOf(serviceCode)), answer: 'other_code' }, { at: 1, ask: base64url(idOf(code).subarray(1)), answer: 'other_code' }, { at: 2, ask: '', answer: 'other_code' }, { at: 3, package: 'good', answer: null }] },
    { what: 'in the last second', steps: [{ at: 300, package: 'good', answer: null }] },
    { what: 'too late', steps: [{ at: 301, package: 'good', answer: 'code_over' }] },
    { what: 'after four wrong ones', steps: [...Array.from({ length: 4 }, (_, n) => ({ at: n, package: 'changed', answer: 'not_opened' })), { at: 5, package: 'good', answer: null }] },
    { what: 'after five wrong ones', steps: [...Array.from({ length: 5 }, (_, n) => ({ at: n, package: 'changed', answer: 'not_opened' })), { at: 5, package: 'good', answer: 'code_over' }] },
  ],
}

if (process.argv[1] === new URL(import.meta.url).pathname) {
  process.stdout.write(`${JSON.stringify(data, null, 2)}\n`)
}
export { data }
