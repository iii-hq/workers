/**
 * The file a reply means by a short path. Agents write `gate.ts`, or a path
 * from their package or repository, where the chat's folder is another one.
 * The path as it is written always wins. When nothing is there, it is tried in
 * the folders the agent worked in, and a file that ends in it is looked for.
 * One that fits is opened; of several, the person chooses.
 */
import type { AgentFolders } from './agent-folders'
import { type CallFn, callOr } from './attachments/shared'
import { errText } from './errors'
import { SEARCH_FUNCTION_ID } from './file-search'
import { workspaceScope } from './fs-scope'
import type { SubAgentFolders } from './sub-agent-folders'

/** What a menu shows at a glance. */
const SHOWN = 8
/** Enough to put them in order first. */
const MATCHES = 50

/** Several files could be meant: the person knows which. */
export class SeveralFilesError extends Error {
  constructor(
    /** Their full paths, first those where the agent worked last. */
    readonly files: string[],
    /** The chat's folder. */
    readonly root: string,
    /** There can be more than `files`: in the chat's folder, where the search
        finds them, or only elsewhere. */
    readonly more: false | 'here' | 'elsewhere',
    /** The path as the reply has it. */
    readonly path: string,
  ) {
    super('Several files fit.')
  }
}

interface StatWire {
  /** `path` is the real one, with no symlink left in it. */
  results?: {
    path?: string
    success?: boolean
    error?: { code?: string } | null
  }[]
}
interface SearchWire {
  path_matches?: { path: string; kind?: string }[]
  truncated?: boolean
}

/** `ade/web/src/a.ts` in a chat that works in `/repo/ade/web`: a path from the
    repository's root repeats the end of the folder. */
function withoutRepeatedFolder(path: string, folder: string): string | null {
  const names = path.split('/')
  const folders = folder.split('/').filter(Boolean)
  for (let n = Math.min(folders.length, names.length - 1); n > 0; n--) {
    if (folders.slice(-n).every((name, i) => name === names[i]))
      return names.slice(n).join('/')
  }
  return null
}

const below = (folder: string, path: string) =>
  folder === '/' ? `/${path}` : `${folder}/${path}`

/** The places `path` can mean in `folder`. */
function placesIn(folder: string, path: string): string[] {
  const shorter = withoutRepeatedFolder(path, folder)
  return [path, shorter].flatMap((p) => (p === null ? [] : below(folder, p)))
}

/**
 * `path` is the relative path as written, `folder` the one it is meant in,
 * `worked` the folders the agent worked in, the latest first, and `subAgents`
 * those of its sub-agents. They count only when nothing fits anywhere else: a
 * sub-agent's worktree has the files of the checkout it came from.
 * Resolves to an absolute path; to the path as written when there is no better
 * answer, so the IDE can say what is wrong with it. Rejects with a
 * `SeveralFilesError` when several files could be meant.
 */
export async function findChatFile(
  path: string,
  folder: string,
  invoke?: CallFn,
  worked?: () => Promise<AgentFolders>,
  subAgents?: () => Promise<SubAgentFolders>,
): Promise<string> {
  const root = folder.replace(/\/+$/, '') || '/'
  const written = below(root, path)
  if (/^(?:\.\/)?\.\.\//.test(path)) return written
  // `./a.ts` says where in a folder, only not in which.
  const exactly = path.startsWith('./')
  const name = exactly ? path.slice(2) : path
  const places = (where: string) =>
    exactly ? [below(where, name)] : placesIn(where, name)
  const call = callOr(invoke)
  const look = async (places: string[]) => {
    const { results = [] } = (await call('coder::read-file', {
      paths: places.map((place) => ({ path: place, stat: true })),
    })) as StatWire
    return places.map((place, i) => ({
      place,
      real: results[i]?.path ?? place,
      there: results[i]?.success === true,
      missing: results[i]?.error?.code === 'C211',
    }))
  }
  const search = async (where: string) => {
    if (exactly) {
      const [at] = await look([below(where, name)])
      return { files: at.there ? [at.real] : [], cut: false }
    }
    const { path_matches = [], truncated } = (await call(SEARCH_FUNCTION_ID, {
      query: '',
      path: '.',
      fs_scope: workspaceScope(where),
      include_globs: [`**/${name.replace(/[*?[\]{}]/g, '\\$&')}`],
      search_content: false,
      search_paths: true,
      respect_gitignore: true,
      max_matches: MATCHES,
    })) as SearchWire
    const files = path_matches
      .filter((match) => match.kind !== 'dir')
      .map((match) => match.path)
    return { files, cut: truncated === true }
  }
  /** What a folder the agent worked in has at `path`, and the checkout it is
      in, none when the folder is gone. */
  const lookWhereItWorked = async (folder: string) => {
    // By itself: one folder the IDE may not read refuses the whole call.
    const [self] = await look([folder]).catch((error) => {
      if (errText(error).includes('C215')) return [null]
      throw error
    })
    // The real path: a symlink can lead into the chat's own checkout.
    const where = self?.real ?? folder
    if (self === null) return { where, unclear: true }
    if (self.missing) return { where }
    const first = (await look(places(where))).find((at) => !at.missing)
    const hit = first?.there ? first.real : undefined
    const names = where.split('/').slice(1)
    const above = names.map((_, i) => `/${names.slice(0, i + 1).join('/')}`)
    // A checkout begins where a `.git` is: a folder, which answers that it is no
    // file, or a file in a linked worktree.
    const gits = await look(above.map((at) => below(at, '.git'))).catch(
      () => null,
    )
    const git = gits?.reverse().find((at) => !at.missing)
    const top = git && (git.place.slice(0, -'/.git'.length) || '/')
    return { where, hit, unclear: gits === null || (first && !hit), top }
  }
  const inside = (folder: string, of: string) =>
    of === '/' || `${folder}/`.startsWith(`${of}/`)
  const searchAll = (folders: string[]) =>
    Promise.all(
      [...new Set(folders)].map((folder) =>
        search(folder).catch(() => ({ files: [], cut: true })),
      ),
    )
  type Looked = Awaited<ReturnType<typeof lookWhereItWorked>>
  /** Each file once: from where the agent stood, then from the rest of those
      checkouts, then from the chat's folder. In each, the path just as it was
      written comes first. */
  const inOrder = (files: string[], looked: Looked[], chats?: Looked) => {
    const order = [
      ...looked.flatMap(({ where }) => (inside(home, where) ? [] : where)),
      ...looked.flatMap(({ top }) =>
        top === undefined || inside(home, top) ? [] : top,
      ),
    ]
    const tops = [...looked, ...(chats ? [chats] : [])]
    const exact = tops.flatMap(({ hit, top }) => [
      ...(hit ? [hit] : []),
      ...(top ? places(top) : []),
    ])
    const place = (file: string) => {
      const at = order.findIndex((folder) => inside(file, folder))
      return at < 0 ? order.length : at
    }
    return [...new Set(files)].sort(
      (a, b) =>
        place(a) - place(b) ||
        Number(exact.includes(b)) - Number(exact.includes(a)) ||
        a.localeCompare(b, 'en', { numeric: true }),
    )
  }
  let found: string[] = []
  let home = root
  let cut = false
  let doubt = false
  let inFolder: Awaited<ReturnType<typeof search>>
  // Whatever isn't clear is for the IDE to say, about the path as written. The
  // worker answers alike for a file that isn't there and one it protects.
  try {
    const looks = await look([...places(root), root])
    home = looks.pop()?.real ?? root
    const own = looks.find((at) => !at.missing)
    if (own) return own.there ? own.place : written
    const { folders, former, complete } = (await worked?.().catch(
      () => undefined,
    )) ?? {
      folders: [],
      former: [],
      complete: worked === undefined,
    }
    const looked = await Promise.all(folders.map(lookWhereItWorked))
    inFolder = await search(root)
    // Where the chat was once only counts when it has none where it is now: a
    // worktree has the files of the checkout it came from.
    if (inFolder.files.length === 0)
      looked.push(...(await Promise.all(former.map(lookWhereItWorked))))
    // Another checkout is worth a walk, also one inside the chat's folder, where
    // Git ignores it. Of the chat's own it is the folder the agent was in, or
    // all when the chat's folder has none. `/tmp` or a home folder isn't.
    const outside = looked.flatMap(({ where, top }) => {
      if (top !== undefined && !inside(home, top)) return top
      // A search that was cut off can leave out where the agent was last.
      if (inside(where, home))
        return inFolder.cut && where !== home ? where : []
      if (top === undefined) return []
      return inFolder.files.length === 0 || !inside(home, where) ? where : []
    })
    const others = (inFolder.files.length === 0 &&
      (await subAgents?.().catch(() => undefined))) || {
      folders: [],
      complete: true,
    }
    // Before a file from elsewhere opens alone: the chat's own checkout may have
    // one too.
    let chats = { unclear: false } as Looked
    if (
      inFolder.files.length === 0 &&
      (outside.length > 0 ||
        others.folders.length > 0 ||
        looked.some((at) => at.hit))
    )
      chats = await lookWhereItWorked(home)
    if (chats.top !== undefined && chats.top !== home) outside.push(chats.top)
    const searched = await searchAll(outside)
    const hits = [...looked, chats].flatMap(({ hit }) => hit ?? [])
    const all = [hits, inFolder.files, ...searched.map((at) => at.files)].flat()
    found = inOrder(all, looked, chats)
    cut = inFolder.cut || searched.some((at) => at.cut)
    const unclear =
      !complete || cut || chats.unclear || looked.some((at) => at.unclear)
    // One in the chat's folder is enough, unless even that isn't searched whole.
    doubt = inFolder.cut || (inFolder.files.length === 0 && unclear)
    if (found.length === 0 && others.folders.length > 0) {
      const theirs = await Promise.all(others.folders.map(lookWhereItWorked))
      const trees = await searchAll(theirs.flatMap(({ top }) => top ?? []))
      const files = [
        ...theirs.flatMap(({ hit }) => hit ?? []),
        ...trees.flatMap((at) => at.files),
      ]
      found = inOrder(files, theirs)
      cut = trees.some((at) => at.cut)
      doubt ||= !others.complete || cut || theirs.some((at) => at.unclear)
    }
  } catch {
    // An IDE from before one of the two, or a worker that is away.
    return written
  }
  if (found.length === 0) return written
  // The only one that was found, but maybe not the only one: the person says.
  if (found.length === 1 && !doubt) return found[0]
  const shown = found.slice(0, SHOWN)
  const here = (files: string[]) =>
    files.filter((file) => inFolder.files.includes(file)).length
  const more =
    inFolder.cut || here(found) > here(shown)
      ? 'here'
      : (cut || doubt || found.length > shown.length) && 'elsewhere'
  throw new SeveralFilesError(shown, home, more, path)
}
