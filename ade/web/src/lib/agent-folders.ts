/**
 * The folders an agent worked in before a reply. A reply names files from where
 * the agent stood, and that isn't always the chat's folder: it ran `cd` into
 * another checkout, or a command with a folder of its own.
 */
import type { FunctionCallMessage, Message } from '@/types/chat'
import { entryIdOfMessage } from './sessions/entry-mapper'

export interface AgentFolders {
  /** Where its commands went. */
  folders: string[]
  /** The chat's own folders at the time, when they are not among those. */
  former: string[]
  /** False when a call, or where a command went, could not be read: there may
      be another folder. Messages the page hasn't loaded don't count. */
  complete: boolean
}

/** More than these are not where the agent is any more. */
const FOLDERS = 8
/** How many calls are asked for whose arguments the page doesn't have. */
const CALLS = 200

/** A redirection, a word with its quotes, what ends a command, or a comment. */
const TOKEN =
  /\d*(?:<<<|<<|>>|<>|>\||[<>])&?|(?:[^\s;&|()<>"'\\#]|\\[\s\S]|"(?:[^"\\]|\\[\s\S])*"|'[^']*'|(?<=\S)#)+|[;&|()\n]|#[^\n]*/g
/** What may stand before a command, and changes nothing about where it runs. */
const BEFORE = /^(?:\w+=.*|[{!]|if|then|elif|else|while|until|do|exec)$/
/** Programs that run the one they are given, after options of their own. */
const RUNS = /^(?:time|timeout|env|sudo|nohup|nice|ionice|setsid|stdbuf)$/
/** Which of their options go to a folder first, and which have a value in the
    next word. */
const OPTIONS: Record<string, { to?: RegExp; valued?: RegExp }> = {
  env: {
    to: /^(?:-[i0v]*C|--chdir(?:=|$))(.*)$/,
    valued: /^(?:-[i0v]*[uS]|--unset)$/,
  },
  sudo: {
    to: /^(?:-[ABbEHiKkNnPSsVv]*D|--chdir(?:=|$))(.*)$/,
    valued:
      /^(?:-[ABbEHiKkNnPSsVv]*[ugphrtTURC]|--(?:user|group|prompt|host|chroot))$/,
  },
  timeout: { valued: /^(?:-[ks]|--(?:kill-after|signal))$/ },
  nice: { valued: /^(?:-n|--adjustment)$/ },
  ionice: { valued: /^-[cn]$/ },
  stdbuf: { valued: /^-[ioe]$/ },
  time: { valued: /^-[fo]$/ },
}
/** Words in front of a command that begin a group or a loop, those that only
    stand there, and what ends one. */
const OPENS = /^(?:\{|if|while|until|for|case|select)$/
const LEADS = /^(?:!|then|elif|else|do|time|-p)$/
const CLOSES = /^(?:\}|fi|done|esac)$/
const LOOPS = /^(?:while|until|for|select)$/
const MOVES = /^(?:cd|pushd)$/
/** The programs whose words name a folder. */
const GOES = /^(?:git|cd|pushd|(?:ba|da|z|k)?sh)$/
/** Programs that run what they are given on another disk. */
const ELSEWHERE = /^(?:docker|podman|nerdctl|kubectl|ssh|chroot)$/
const SHELL = /^(?:ba|da|z|k)?sh$/
/** A command in the middle of a text: only the shell sees where it ends. */
const WITHIN = /\$\([^)]*\b(?:cd|pushd|git\s+-C)\s/

const nameOf = (program = '') => program.slice(program.lastIndexOf('/') + 1)

const unquoted = (word: string) =>
  word.replace(
    /"((?:[^"\\]|\\[\s\S])*)"|'([^']*)'|\\([\s\S])/g,
    (_, double, single, escaped) =>
      double?.replace(/\\(["\\$`])/g, '$1') ?? single ?? escaped,
  )

/** Where the shell is: null below the chat's folder, or `PAST`. */
type At = string | null
/** One of the places before, which count already. Only the shell knows which:
    after `cd -`, or a `cd` that may not have run. */
const PAST = ''

/** Commands joined by `&&` and `||`. */
interface List {
  start: At
  /** Where the pipe in it began. */
  pipe: At
  piped: boolean
  /** Nothing but `cd`s so far, which are taken to work: the next one runs. */
  sure: boolean
  /** A `cd` in it may not have run. */
  maybe: boolean
  /** Where the shell is when what stands before an `||` worked, and where what
      stands behind it begins. */
  tried?: { at: At; from: At }
}
const listFrom = (at: At): List => ({
  start: at,
  pipe: at,
  piped: false,
  sure: true,
  maybe: false,
})

/** Every folder that commands go through. A command between two of them could
    have run in either, so all of them count. */
class Trail {
  readonly folders: string[] = []
  /** False once a command goes where only the shell knows. */
  complete = true
  /** Where each relative path began. */
  private readonly starts: string[] = []

  /** Goes to `path` from `from`; null when that isn't known from here. */
  go(path: string, from: string | null): string | null {
    // A variable, a pattern, or up through what may be a symlink.
    if (/[$`*?[\]{}\\\n~]|^-|^\/\/|(?:^|\/)\.\.(?:\/|$)/.test(path)) {
      this.complete = false
      return null
    }
    // Below an unknown folder: the chat's, or one that counts already.
    if (!path.startsWith('/') && from === null) return null
    if (!path.startsWith('/') && from === PAST) {
      this.complete = false
      return null
    }
    if (!path.startsWith('/') && from !== null) this.starts.push(from)
    const whole = path.startsWith('/') ? path : `${from}/${path}`
    const names = whole.split('/').filter((name) => name !== '' && name !== '.')
    const folder = `/${names.join('/')}`
    this.folders.push(folder)
    return folder
  }

  /** Where programs like `env -C /repo` and `sudo -D /repo` run the one they are
      given, and which word that is. Its own options, `curl -D -`, are none of
      theirs. */
  wrapped(words: string[], start: number, at: string | null) {
    let from = at
    let i = start
    while (RUNS.test(nameOf(words[i]))) {
      const program = nameOf(words[i])
      const { to, valued } = OPTIONS[program] ?? {}
      for (i += 1; /^-|^\w+=/.test(words[i] ?? ''); i += 1) {
        if (words[i] === '--') {
          i += 1
          break
        }
        const folder = to?.exec(words[i])?.[1]
        if (folder !== undefined)
          from = this.go(folder || (words[++i] ?? '~'), from)
        else if (valued?.test(words[i])) i += 1
      }
      // How long it waits.
      if (program === 'timeout') i += 1
    }
    return { from, start: i }
  }

  /** Runs one command in `at` and says where it leaves the shell. What a
      program other than these does with its words, they are only words. */
  command(argv: string[], at: string | null): string | null {
    // Where it runs; the shell itself stays where it is.
    let from = at
    let start = 0
    let through = false
    const next = (fits: (word: string) => boolean) =>
      argv.findIndex((word, i) => i >= start && fits(word))
    for (;;) {
      start = next((word) => !BEFORE.test(word))
      const name = nameOf(argv[start])
      if (RUNS.test(name)) {
        through = true
        ;({ from, start } = this.wrapped(argv, start, from))
        continue
      }
      if (start < 0 || !through || GOES.test(name) || ELSEWHERE.test(name))
        break
      // Another program that runs one, like `xargs`, or an option not known here.
      start = next((word) => GOES.test(nameOf(word)) || RUNS.test(nameOf(word)))
      if (start < 0) break
    }
    const [program, ...words] = start < 0 ? [] : argv.slice(start)
    const name = nameOf(program)
    if (name === 'cd' || name === 'pushd') {
      const to = words.find((word) => !/^-(?:[LPe@]+|-)$/.test(word))
      return to === '-' ? PAST : this.go(to ?? '~', from)
    }
    if (name === 'popd') return PAST
    if (name === 'git') {
      let there = from
      for (let i = 0; words[i]?.startsWith('-'); i += 1) {
        if (words[i] === '-C') there = this.go(words[++i] ?? '~', there)
        else if (words[i] === '-c') i += 1
      }
    } else if (SHELL.test(name)) {
      const flag = words.findIndex((word) => /^-\w*c$/.test(word))
      const body = flag < 0 ? undefined : words[flag + 1]
      if (body !== undefined) this.script(body, from)
    }
    return at
  }

  script(written: string, from: string | null): void {
    // A line that goes on in the next one, but no comment does.
    const script = written.replace(
      /"(?:[^"\\]|\\[\s\S])*"|'[^']*'|(?:^|\s)#[^\n]*|\\\n/g,
      (text) => (text === '\\\n' ? '' : text),
    )
    if (/`[^`]*\b(?:cd|pushd|git\s+-C)\s/.test(script)) this.complete = false
    let at = from
    // What runs in a pipe or behind a `&` has a shell of its own: after it the
    // shell is where it was when the pipe, or the whole list, began.
    let now = listFrom(from)
    /** A group, a loop or an `if` that is open, and how it was before it. */
    interface Group {
      word: string
      at: At
      now: List
      /** Where the part that may not run began, and whether one of them moved. */
      body: At
      moved: boolean
      /** How many relative paths there were before it. */
      starts: number
    }
    let groups: Group[] = []
    // After a `)` the shell is back where it was, too.
    const outer: { at: At; now: List; groups: Group[] }[] = []
    /** What a `(` leaves as it is. */
    let stands = now
    /** A function's body runs later, from wherever that is. */
    let defines = false
    let words: string[] = []
    let redirected = false
    let last = ''
    const end = (by = '') => {
      // A line may end behind a `|` or `&&`: the next one goes on.
      if (by === '\n' && words.length === 0 && /[|&]$/.test(last)) return
      last = by === '&' ? '' : by
      if (words[0] === 'function') {
        defines = true
        words = words.slice(2)
      }
      const open = groups.at(-1)
      if (open && words[0] === 'then') open.body = at
      if (open && /^(?:else|elif)$/.test(words[0])) {
        open.moved ||= at !== open.body
        at = open.body === open.at ? open.at : PAST
        now = listFrom(at)
      }
      let began = at
      for (const word of words) {
        if (OPENS.test(word)) {
          groups.push({
            word,
            at,
            now,
            body: at,
            moved: false,
            starts: this.starts.length,
          })
          now = listFrom(at)
        } else if (!LEADS.test(word)) break
      }
      const group = CLOSES.test(words[0]) ? groups.pop() : undefined
      if (group) ({ at: began, now } = group)
      stands = { ...now }
      const program = words.find((word) => !BEFORE.test(word)) ?? ''
      let then = this.command(words, at)
      if (group && group.word !== '{' && (group.moved || then !== group.body)) {
        // The next round begins where this one ended.
        const again = this.starts.slice(group.starts)
        if (LOOPS.test(group.word) && again.some((one) => one === group.body))
          this.complete = false
        // It may not have run.
        then = PAST
      }
      const moved = then !== began
      if (defines && moved) this.complete = false
      words = []
      redirected = false
      if (by === '(') {
        at = then
        now = listFrom(at)
        return
      }
      if (by === '|') now.piped = true
      // Some shells run the last part of a pipe themselves.
      else if (now.piped && moved) this.complete = false
      if (moved && !now.piped && !now.sure && !now.tried) now.maybe = true
      now.sure &&= MOVES.test(program) && !now.piped
      at = by === '&' ? now.start : now.piped ? now.pipe : then
      if (by === '|') return
      now.piped = false
      if (now.tried && by !== '&') {
        at = at === now.tried.from ? now.tried.at : PAST
        now.tried = undefined
      }
      if (by === '||') {
        now.tried = {
          at: now.maybe ? PAST : at,
          from: at === now.start ? at : PAST,
        }
        at = now.tried.from
        now.sure = false
      } else if (by !== '&&') {
        if (now.maybe && by !== '&') at = PAST
        now = listFrom(at)
      }
      now.pipe = at
    }
    let skipped = -1
    /** Before a pattern of a `case`, whose `)` closes nothing. */
    let pattern = false
    for (const { 0: token, index } of script.matchAll(TOKEN)) {
      if (index === skipped) continue
      if (/^\d*<<$/.test(token.replace('&', ''))) {
        // Text for a program follows, and only the shell sees where it ends.
        if (/\b(?:cd|pushd|git|env|sudo)\b/.test(script.slice(index)))
          this.complete = false
        break
      }
      if (/^\d*[<>]/.test(token)) redirected = true
      else if (/^[;&|()\n]$/.test(token)) {
        const following = script[index + 1]
        // `&> file`
        if (token === '&' && following === '>') continue
        const twice = /[&|]/.test(token) && following === token
        if (twice || (token === '|' && following === '&')) skipped = index + 1
        if (token === '(') {
          if (pattern) continue
          // `files=()` is an empty list.
          const named = /[^=]$/.test(words.at(-1) ?? '')
          if (named && /^\(\s*\)/.test(script.slice(index))) defines = true
          end('(')
          outer.push({ at, now: stands, groups })
          groups = []
        } else if (token === ')' && pattern) {
          pattern = false
          words = words.slice(0, words.indexOf('in') + 1)
          end(')')
          const open = groups.at(-1)
          if (!open) continue
          // Each branch of a `case` begins where the `case` did.
          open.moved ||= at !== open.at
          at = open.at
          now = listFrom(at)
        } else if (token === ')') {
          end(')')
          const back = outer.pop()
          if (back) ({ at, now, groups } = back)
        } else {
          end(twice ? token + token : token)
          if (token === ';' && /[;&]/.test(following ?? ''))
            pattern = groups.at(-1)?.word === 'case'
        }
      } else if (redirected) redirected = false
      else if (!token.startsWith('#')) {
        if (!token.startsWith("'") && WITHIN.test(token)) this.complete = false
        words.push(unquoted(token))
        // `case "$x" in`, or what is left of it after a `$(…)`.
        if (token === 'in') {
          const before = words.slice(0, -3)
          pattern =
            words.length === 1
              ? groups.at(-1)?.word === 'case'
              : words.at(-3) === 'case' &&
                before.every((word) => OPENS.test(word) || BEFORE.test(word))
        }
        if (token === 'esac') pattern = false
      }
    }
    end()
  }

  /** What a call's arguments say about where it ran. */
  call(input: unknown, depth = 0): this {
    if (!input || typeof input !== 'object' || depth > 3) return this
    const { cwd, args, ...rest } = input as Record<string, unknown>
    // In a sandbox a path names another disk.
    const target = rest.target as { sandbox_id?: unknown } | null | undefined
    if (rest.sandbox_id || target?.sandbox_id) return this
    // The arguments of a recorded call may be wrapped in those of another.
    for (const value of Object.values(input))
      if (!Array.isArray(value)) this.call(value, depth + 1)
    const at = typeof cwd === 'string' ? this.go(cwd, null) : null
    const command = rest.command ?? rest.cmd
    if (Array.isArray(command) || Array.isArray(args)) {
      // No shell reads these: each is one word, whatever is in it.
      const words = [command, args].flat()
      this.command(
        words.filter((word) => typeof word === 'string'),
        at,
      )
    } else if (typeof command === 'string') this.script(command, at)
    return this
  }
}

/** Where one call ran. */
export function foldersOfCall(input: unknown): Omit<AgentFolders, 'former'> {
  const { folders, complete } = new Trail().call(input)
  return { folders: [...new Set(folders)], complete }
}

/**
 * The folders the calls before `messageId` worked in, the latest first. `load`
 * gets the arguments of the calls the page left out, by call id, from the
 * entries they are in.
 */
export async function agentFolders(
  messages: readonly Message[],
  messageId: string | undefined,
  load: (entryIds: string[]) => Promise<ReadonlyMap<string, unknown>>,
): Promise<AgentFolders> {
  const reply = messages.findIndex((message) => message.id === messageId)
  const calls = messages
    .slice(0, Math.max(reply, 0))
    .filter(
      (message): message is FunctionCallMessage =>
        message.role === 'function-call',
    )
  const leftOut = calls.filter((call) => call.unloaded).slice(-CALLS)
  const ids = new Set(leftOut.map((call) => entryIdOfMessage(call.id)))
  const loaded =
    ids.size > 0 ? await load([...ids]).catch(() => undefined) : undefined
  const trail = new Trail()
  for (const call of calls) {
    const id = call.functionCallId ?? ''
    if (!call.unloaded) trail.call(call.input)
    else if (loaded?.has(id)) trail.call(loaded.get(id))
    else trail.complete = false
  }
  const folders = [...new Set(trail.folders.reverse())]
  // A command without a folder of its own ran in the chat's.
  const roots = calls.flatMap(({ root }) => root ?? []).reverse()
  const former = [...new Set(roots)].filter((root) => !folders.includes(root))
  return {
    folders: folders.slice(0, FOLDERS),
    former: former.slice(0, FOLDERS),
    complete:
      trail.complete && Math.max(folders.length, former.length) <= FOLDERS,
  }
}
