/**
 * A command as a row shows it: without the credentials people usually pass
 * there. Common forms, not every one. The opened call shows the whole command.
 *
 * It must not hide what a command does either, and nobody can tell for sure
 * what a shell makes of a line. So only what can be nothing but a secret goes:
 * one word of plain characters, or a form like `Bearer x`, and no path or name
 * of a common command. However wrong the rest is read, no more than one unknown
 * word is missing at each mask. The price: a password with a blank, a comma, a
 * backslash, a `$`, a `%` or the like in it shows. What another program makes of
 * its own code (`perl -e`) is beyond this.
 *
 * without-secrets.cases.json holds a command and what a row shows of it.
 */

const MASK = '•••'
/** Enough for any row, long keys included, and a bound for a very long command. */
const CHARS = 4000
/** A row ends long before this argument. From here on one is read by itself:
 *  looking back at all before it takes seconds for a few thousand files. */
const ARGS = 200

/** The approval gate's list for the arguments of a call
 *  (CREDENTIAL_ENDINGS in approval-gate/src/redact.rs), word for word. */
export const CREDENTIAL_ENDINGS = [
  'password',
  'passwords',
  'passwordconfirm',
  'passwordconfirmation',
  'passwd',
  'passcode',
  'passphrase',
  'secret',
  'secrets',
  'token',
  'accesstokens',
  'apitokens',
  'authtokens',
  'refreshtokens',
  'jwt',
  'bearer',
  'apikey',
  'apikeys',
  'accesskey',
  'accesskeys',
  'secretkey',
  'secretkeys',
  'privatekey',
  'privatekeys',
  'privatekeypem',
  'sshkey',
  'sshkeys',
  'signingkey',
  'signingkeys',
  'clientkey',
  'clientkeys',
  'auth',
  'authorization',
  'authheader',
  'authheaders',
  'credential',
  'credentials',
  'cookie',
  'cookies',
]

function namesCredential(name) {
  const plain = name.replace(/[-_]/g, '').toLowerCase()
  // A page token is a place in a list.
  return !plain.endsWith('pagetoken') && CREDENTIAL_ENDINGS.some((ending) => plain.endsWith(ending))
}

/** `--no-token` switches something off. */
const flagTakesSecret = (name) => !name.toLowerCase().startsWith('no-') && namesCredential(name)

/** Without `-H` before it, "auth: fix the login" is a message. */
const headerHoldsSecret = (name, afterFlag) =>
  namesCredential(name) && (afterFlag || name.includes('-') || /^(?:authorization|cookie)$/i.test(name))

/** Programs people know by name, above all those that change or run something. */
const COMMANDS = new Set(
  `alias apk apt apt-get at awk aws az base64 bash brew bun cargo cat chgrp chmod chown command cp crontab csh curl dash dd
  defaults del deno diskutil dnf doas docker dropdb echo env erase eval exec export find fish format ftp gcloud gem git go gpg
  halt hdiutil helm iii init install iptables java kill killall ksh kubectl launchctl ln ls make mkdir mkfs mongo mongosh mv
  mysql nc ncat node nohup npm npx open openssl osascript passwd perl php pip pip3 pkill pnpm podman poweroff printenv psql
  python python2 python3 reboot redis-cli rm rmdir rsync ruby scp screen security sed service set sh shred shutdown source
  sqlite3 srm ssh su sudo systemctl tar tcsh tee terraform tmux touch trap truncate ufw unlink unset unzip useradd userdel
  usermod visudo wget wipe xargs yarn yum zip zsh`.split(/\s+/),
)
/** After `://` a name without a dot is a folder, one with a dot a host. */
const PATH = /(?:^\/*|[:@])(?:(?:~[A-Za-z0-9_.+-]*|\.{1,2})(?:[/:@]|$)|\/(?:$|[:@]|(?:Users|Applications|Library|System|Volumes|[a-z_.][a-z0-9_.-]*)(?:[/:@]|$)))|[:@]\/\/(?:\/|$|\.\.\/|(?:Users|Applications|Library|System|Volumes|[a-z_.][a-z0-9_-]*)(?:\/|$))/
/** What a secret can be made of. Everything else shows, so nothing has to list
 *  what a shell, `printf` or a pattern for files makes more words of. */
const PLAIN = String.raw`[\p{L}\p{M}\p{N}_./+=:@~!#-]`
/** The only texts that go. */
const FORMS = [
  new RegExp(`^${PLAIN}+$`, 'u'),
  new RegExp(`^(?:bearer|basic|token|digest|apikey|bot) +${PLAIN}+$`, 'iu'),
]
/** `a=b; c=d`, in quotes or not */
const COOKIES = new RegExp(String.raw`^["']?[\w.-]+=(?:${PLAIN}|%)*(?:; *[\w.-]+=(?:${PLAIN}|%)*)+;? *["']?$`, 'u')
const COOKIE = new RegExp(`=(?:${PLAIN}|%)+`, 'gu')
const KEY = /^["']?[ \n]*-----BEGIN [A-Z ]*PRIVATE KEY-----\n[A-Za-z0-9+/=\n]+(?:-[A-Z -]*)?[ \n]*["']?$/
/** A short line can be a command: the last one of a key shows. */
const KEY_LINE = /^[A-Za-z0-9+/]{40,}=*/gm
/** Its path can be the secret, its host never. */
const ADDRESS = /^["']?([a-z][\w+.-]*:\/\/[^/@"']+\/?)(.*)$/i

/** Values of a setting that is only named like a secret: `--auth none`. */
const SETTING = /^(?:none|true|false|on|off|yes|no)$/i

/** Whether a value can be nothing but a secret. */
function isSecret(value) {
  // What comes after a line's end is the next command.
  if (/[\r\n]/.test(value)) return false
  // `\"x\"` is x in quotes, inside others.
  const plain = value.replace(/^\\["']|\\["']$|["']/g, '').trim()
  // `A=rm` too: `$A` can follow.
  return (
    FORMS.some((form) => form.test(plain)) &&
    // The rest of an address, which says where something comes from.
    !plain.startsWith('//') &&
    !SETTING.test(plain) &&
    plain
      .split(/[\s=]+/)
      .every((word) => !COMMANDS.has(word.toLowerCase().replace(/\.exe$/, '')) && !/^(?:[!@]|mkfs\.)/i.test(word) && !PATH.test(word))
  )
}

/** What a row shows for a value. Cookies and the lines of a key go one by one:
 *  to a shell they can be settings, which a later `$A $B` runs, and commands. */
function shownFor(value) {
  // The backslash of a `\"` after it.
  const end = value.endsWith('\\') ? '\\' : ''
  const text = value.slice(0, value.length - end.length)
  const part = COOKIES.test(text) ? COOKIE : KEY.test(text) ? KEY_LINE : null
  if (part) return text.replace(part, (held) => (isSecret(held) ? held.replace(/^(=?).*/, `$1${MASK}`) : held)) + end
  if (!isSecret(text)) return value
  const [, host = '', path = text] = ADDRESS.exec(text) ?? []
  return path ? host + MASK + end : value
}

/** `80:80` and `5432` after a `-p` are ports. */
const isPort = (value) => /^\d{1,5}(?::\d{1,5})*$/.test(value)

/** One word as a shell reads it, quoted parts and all. A quote that never
 *  closes was cut off with the end of a long line. */
const VALUE = String.raw`(?<value>(?:"(?:[^"\\]|\\[\s\S])*(?:"|\\?$)|'[^']*(?:'|$)|\\[\s\S]|[^\s'"\\;&|<>()])+)`
/** Not a line's end: what comes after it is the next command. */
const SPACE = String.raw`(?:[ \t]|\\\n)+`
/** More words of the same command, up to an option. */
const REST = String.raw`[ \t](?:(?:[^;&|\n'"\\]|\\[\s\S]|"(?:[^"\\]|\\[\s\S])*"|'[^']*')*?[ \t])??`
/** Where a command begins, and what can stand before its program. */
const RUN = String.raw`(?:^|[;&|(\n'"${'`'}])[ \t]*(?:(?:[A-Za-z_]\w*=[^\s;&|'"]*|sudo|env|command|exec|nohup|time)[ \t]+)*(?:[\w.~-]*/)*`
/** Where any word begins, as in `docker exec db mysql`. */
const WORD = String.raw`(?:^|[\s;&|(/'"${'`'}])`
const CURL = String.raw`(?:^|[^\w.-])curl${REST}`
/** curl's options that take no value: the `u` of `-ou` is the name of a file. */
const NO_VALUE = '[aBfgGiIjJkLlMnNOpqRsSvVZ0-6#]*'
const SIGN_IN = String.raw`(?:-${NO_VALUE}[uU]|--user|--proxy-user)[ =]?`
const HEADER = String.raw`(?<flag>(?:-H|--header)[ =]?[ \t]*)?`
const LOGIN = '(?:docker|podman|nerdctl|buildah|skopeo|oras|helm|az|oc|cf)'
const MONGO = 'mongo(?:sh|dump|restore|export|import)'
const MYSQL = '(?:mysql|mysqldump|mysqladmin|mysqlimport|mariadb|mariadb-dump)'

const isNamed = ({ name }) => namesCredential(name)
const isHeader = ({ name, flag }) => headerHoldsSecret(name, flag !== undefined)
const isNoPort = ({ value }) => !isPort(value)

/** `lead` stays, `value` goes, if the test says so. `quote`: the one the value stands in. */
const RULES = [
  // A header in quotes, then one without.
  [String.raw`(?<lead>${HEADER}(?<quote>")(?<name>[\w-]+)[ \t]*:[ \t]*)(?<value>[^"\r\n]+)`, isHeader],
  [String.raw`(?<lead>${HEADER}(?<quote>')(?<name>[\w-]+)[ \t]*:[ \t]*)(?<value>[^'\r\n]+)`, isHeader],
  [String.raw`(?<lead>(?:^|[ \t\n])${HEADER}(?<name>[\w-]+):)${VALUE}`, isHeader],
  // "password": "x"
  [String.raw`(?<lead>"(?<name>[\w-]+)\\?"[ \t]*:[ \t]*\\?(?<quote>"))(?<value>[^"\r\n]+)`, isNamed],
  // An address: its sign-in and its query.
  [String.raw`(?<lead>://)(?<value>[^\s/'"\\?#;&|<>(){},]+)@`],
  [String.raw`(?<lead>[?&](?<name>[\w.-]+)=)(?<value>[^\s'"\\&#;|<>()]+)`, isNamed],
  // curl -u me:x, curl -b session=x
  [String.raw`(?<lead>${CURL}${SIGN_IN}(?<quote>")[^:'"]+:)(?<value>[^"]+)`],
  [String.raw`(?<lead>${CURL}${SIGN_IN}(?<quote>')[^:'"]+:)(?<value>[^']+)`],
  [String.raw`(?<lead>${CURL}${SIGN_IN}[^\s:'"]+:)${VALUE}`],
  [String.raw`(?<lead>${CURL}-${NO_VALUE}b[ \t]*)${VALUE}`, ({ value }) => value.includes('=')],
  // -p x where it is a password. For mkdir, ssh, psql or docker run it is
  // something else, and in `mysql -p shop`, shop is the database.
  [String.raw`(?<lead>${RUN}sshpass(?:[ \t]+-[a-oq-zA-Z][^\s'"\\;&|]*)*[ \t]+-p[ \t]*)${VALUE}`],
  [String.raw`(?<lead>${RUN}mongo${REST}-p(?:=|[ \t]+)?)${VALUE}`, isNoPort],
  [String.raw`(?<lead>${WORD}${MONGO}${REST}-p(?:=|[ \t]+)?)${VALUE}`, isNoPort],
  [String.raw`(?<lead>${RUN}${LOGIN}${REST}login${REST}-p(?:=|[ \t]+)?)${VALUE}`, isNoPort],
  [String.raw`(?<lead>${WORD}${MYSQL}${REST}-p)${VALUE}`, isNoPort],
  [String.raw`(?<lead>${WORD}redis-cli${REST}-a[ \t]+)${VALUE}`],
  // PASSWORD=x, but not s/password=x/
  [String.raw`(?<lead>(?:^|[^\w?&/-])(?<name>[A-Za-z_][\w-]*)=)${VALUE}`, isNamed],
  // --password x, --password=x. `--token --dry-run` passes none.
  [
    String.raw`(?<lead>(?:^|[ \t\n'"])--?(?<name>[A-Za-z][\w-]*)(?<between>=|${SPACE}))${VALUE}`,
    ({ name, between, value }) => flagTakesSecret(name) && (between === '=' || !value.startsWith('-')),
  ],
].map(([pattern, hides]) => [new RegExp(pattern, 'g'), hides])

/** The quotes the text at `at` stands in, the outer one first. One in the
 *  other kind of quotes counts too: `sh -c "X='y' z"`. */
function quotesAround(line, at) {
  const open = []
  for (let i = 0; i < at; i++) {
    const char = line[i]
    // Single quotes keep a backslash as it is.
    if (char === '\\' && open[0] !== "'") i++
    else if (char === '"' || char === "'") {
      const from = open.indexOf(char)
      if (from < 0) open.push(char)
      else open.length = from
    }
  }
  return open
}

/** How much of `value` the quotes around it hold: in `sh -c 'TOKEN=x' y`, `x`. */
function heldLength(line, start, value, quote) {
  const around = quotesAround(line, start)
  for (let i = 0; i < value.length; i++) {
    if (value[i] === '\\' && around[0] !== "'") i++
    else if (value[i] !== quote && around.includes(value[i])) return i
  }
  return value.length
}

function mask(line, pattern, hides) {
  let out = ''
  let copied = 0
  pattern.lastIndex = 0
  for (let found = pattern.exec(line); found; found = pattern.exec(line)) {
    const { lead, value, quote } = found.groups
    const start = found.index + lead.length
    const names = !hides || hides(found.groups)
    const end = names ? start + heldLength(line, start, value, quote) : start
    const held = line.slice(start, end)
    const shown = shownFor(held)
    if (shown === held || /[({]/.test(line[end] ?? '')) {
      // A secret can be inside what this one is not: go on right before it.
      pattern.lastIndex = Math.max(start - 1, found.index + 1)
      continue
    }
    out += line.slice(copied, start) + shown
    copied = end
    pattern.lastIndex = end
  }
  return out + line.slice(copied)
}

/** One line, a command or an error, without its credentials. */
export function withoutSecrets(command) {
  // A row shows blanks as one, so they must not push what follows over the end.
  // Two line ends stay two: after a backslash only the second ends the command.
  const text = command.replace(/([^\S\n])[^\S\n]+/g, '$1').replace(/\n(?:[^\S\n]?\n)+/g, '\n\n')
  const line = RULES.reduce((shown, [pattern, hides]) => mask(shown, pattern, hides), text.slice(0, CHARS))
  return text.length > CHARS ? `${line}…` : line
}

const CURL_SIGN_IN = new RegExp(`^(?:-${NO_VALUE}[uU]|--user|--proxy-user)$`)
const CURL_COOKIE = new RegExp(`^-${NO_VALUE}b$`)
const baseName = (word) => word.split(/[\\/]/).at(-1).replace(/\.exe$/, '')
const PROGRAM = {
  login: new RegExp(`^${LOGIN}$`),
  mongo: new RegExp(`^(?:mongo|${MONGO})$`),
  mysql: new RegExp(`^${MYSQL}$`),
  // Not az, where it can be the name of a file.
  registry: /^(?:docker|podman|nerdctl|buildah|skopeo|oras|helm|oc|cf)$/,
}

/** Whether `-p` is a password after these words. */
function takesPassword(words) {
  const names = words.map(baseName)
  const at = names.lastIndexOf('sshpass')
  if (at >= 0) return names.slice(at + 1).every((word) => /^-[^p]/.test(word))
  return names.some((name) => PROGRAM.mongo.test(name)) || (names.some((name) => PROGRAM.login.test(name)) && names.includes('login'))
}

/** The part of one argument that is a secret, as [what stays, what goes]. */
function secretOf(arg, before, words) {
  const flag = /^--?([A-Za-z][\w-]*)$/.exec(before)
  const names = words.map(baseName)
  // `-psecret` of mysql has its value already.
  const isWhole = /^-[^-]/.test(before) && names.some(isKnown)
  if (flag && !isWhole && flagTakesSecret(flag[1]) && !arg.startsWith('-')) return ['', arg]
  const cut = (pattern) => {
    const found = pattern.exec(arg)
    return found ? [found[1], arg.slice(found[1].length)] : null
  }
  if (names.includes('curl')) {
    const separate = CURL_SIGN_IN.test(before)
    const signIn = cut(separate ? /^([^:]*:)./s : /^((?:-[uU]|--user=|--proxy-user=)[^:]*:)./s)
    if (signIn) return signIn
    if (CURL_COOKIE.test(before) && arg.includes('=')) return ['', arg]
  }
  if (before === '-p' && !isPort(arg) && takesPassword(words.slice(0, -1))) return ['', arg]
  const attached = cut(/^(-p)./s)
  if (attached && !isPort(attached[1]) && (takesPassword(words) || names.some((name) => PROGRAM.mysql.test(name)))) return attached
  if (before === '-a' && names.includes('redis-cli')) return ['', arg]
  const named = /^(?:--?([A-Za-z][\w-]*)|([A-Za-z_][\w-]*))=/.exec(arg)
  if (named && (named[1] ? flagTakesSecret(named[1]) : namesCredential(named[2]))) return [named[0], arg.slice(named[0].length)]
  const header = /^([\w-]+)[ \t]*:[ \t]*/.exec(arg)
  if (header && headerHoldsSecret(header[1], /^(?:-H|--header)$/.test(before))) return [header[0], arg.slice(header[0].length)]
  return null
}

/** The options whose value a program only reads: with the value in the same
 *  argument, and with it in the next one. The last says what can stand before. */
const READS = [
  [PROGRAM.mysql, /^(?:-p|--password=)$/, null],
  [PROGRAM.mongo, /^(?:-p|--password=)$/, /^(?:-p|--password)$/],
  // After its command an `-a` is data.
  [
    /^redis-cli$/,
    null,
    /^-a$/,
    (before) => /^(?:(?:-[hpnu] [^\s-]\S*|--(?:tls|raw|no-auth-warning)) )*$/.test(before.map((word) => `${word} `).join('')),
  ],
  [/^curl$/, /^-[uUH]/, /^(?:-[uUHb]|--(?:user|proxy-user|header|oauth2-bearer))$/],
  // What follows its password is a command, and ssh hands that to a shell.
  [/^sshpass$/, /^-p$/, /^-p$/, (before) => before.length === 0],
  [PROGRAM.registry, /^(?:-p|--password=)$/, /^(?:-p|--password)$/, (before) => /^(?:registry )?login(?: |$)/.test(before.join(' '))],
]
const isKnown = (word) => READS.some(([name]) => name.test(baseName(word)))

/** Options that don't take the next word as their value. */
const TAKES_NONE = [
  [PROGRAM.mysql, /^-[uhPS]./],
  [PROGRAM.mongo, /^--(?:quiet|norc|tls)$/],
  [PROGRAM.registry, /^-u./],
  [/^curl$/, /^(?:-[sSfLkvi]+|--(?:silent|show-error|fail|location|insecure|verbose|compressed))$/],
  [/^redis-cli$/, /^--(?:tls|raw|no-auth-warning)$/],
]

/** Whether the program itself takes this value and no shell sees it: then it
 *  is no command, whatever stands in it. `words` come before the argument. */
function isOnlyRead(words, stays) {
  const [program, ...before] = words[0] === 'sudo' ? words.slice(1) : words
  // Not one from a folder at hand, which can be anything.
  if (!/^(?:\/(?:usr|opt|bin)\/[\w./-]*\/|\/bin\/)?[\w-]+(?:\.exe)?$/.test(program ?? '') || program.includes('..')) return false
  const attached = stays.startsWith('-')
  const option = attached ? stays : (before.pop() ?? '')
  const is = (name) => name.test(baseName(program))
  // Options end at `--`. And what `curl -b` takes without a `=` is a file.
  if (before.includes('--') || (option === '-b' && stays)) return false
  // `-o -u x`: there `-u` is the name of a file, and x is something else.
  const last = before.at(-1) ?? ''
  const takesNone = /^--[\w-]+=/.test(last) || TAKES_NONE.some(([name, options]) => is(name) && options.test(last))
  if (last.startsWith('-') && !takesNone) return false
  return READS.some(([name, joined, apart, own]) => is(name) && (attached ? joined : apart)?.test(option) && (!own || own(before)))
}

/**
 * The arguments of a command, each without its credentials, for a call that
 * has them apart: use it before you quote and join them. An argument knows
 * its own end, and the one before it says what it is.
 */
export function argsWithoutSecrets(command, args) {
  return args.map((arg, i) => {
    if (i >= ARGS) return withoutSecrets(arg)
    const words = [command, ...args.slice(0, i)]
    // `docker login` as one word never starts, but its row shows.
    const all = [...command.trim().split(/\s+/), ...words.slice(1)]
    const secret = secretOf(arg, all.at(-1), all)
    const whole = secret?.[1] && !COOKIES.test(secret[1]) && isOnlyRead(words, secret[0])
    const shown = secret && (whole ? MASK : shownFor(secret[1]))
    if (secret && shown !== secret[1]) return secret[0] + shown
    // What `sh -c` runs is a line of its own.
    return withoutSecrets(arg)
  })
}
