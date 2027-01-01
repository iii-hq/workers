/** What a person does with a file, a folder or a bucket: the menus, and what each choice does. */
import { iii, type MenuAction, type NodeRef } from '@iii-dev/native-ui'
import { failureOf, type Stored, storage, whole } from './api'
import { uriOf } from './files'
import { folderOf, nameOf } from './kinds'
import { bucketOf, readBuckets } from './latest'
import { copyName, wrongWith } from './names'
import { sayOf } from './problem'

export type Choice = MenuAction & { run(): unknown }

export async function choose(
  anchor: NodeRef | null,
  title: string,
  choices: readonly (Choice | false)[],
  subtitle?: string,
) {
  const actions = choices.filter((c): c is Choice => !!c)
  const at = await iii.ui.actionMenu(anchor, {
    title,
    ...(subtitle ? { subtitle } : {}),
    actions: actions.map(({ run: _, ...a }) => a),
  })
  if (at >= 0) await actions[at].run()
}

/** Does it, and says why when it didn't go. True when it did. */
export async function attempt(what: () => Promise<unknown>): Promise<boolean> {
  try {
    await what()
    return true
  } catch (why) {
    const f = failureOf(why)
    if (f.code !== 'cancelled') iii.ui.toast(sayOf(f), 'error')
    return false
  }
}

const copied = (text: string, said: string) =>
  attempt(async () => {
    await iii.clipboard.writeText(text)
    iii.ui.toast(said, 'success')
  })

export const copyLink = (bucket: string, key: string) => copied(uriOf(bucket, key), 'Link copied')
export const copyPath = (bucket: string, key: string) => copied(`${bucket}/${key}`, 'Path copied')

export const download = (f: Stored) =>
  attempt(async () => {
    const { path } = await iii.saveFile({ file: whole(f), filename: nameOf(f.key) })
    iii.ui.toast(`Saved to ${path}`, 'success')
  })

const share = (f: Stored) => attempt(() => iii.share({ file: whole(f), filename: nameOf(f.key) }))

/** The files that the page of the one just opened goes through, in the order in which they were on screen. */
let shown: () => readonly Stored[] = () => []
export const among = () => shown

export const openFile = (f: Stored, from: Pick<Around, 'files' | 'changed'>) => {
  shown = from.files ?? (() => [])
  const { bucket, key, etag, size, last_modified: at, content_type: type = null } = f
  // Its page goes when a file is deleted, renamed or duplicated there, and the one under it reads again.
  void iii.nav.push('file', { bucket, key, etag, size, at, type }).then((came) => came === 'changed' && from.changed())
}

/** "Find a file", in `bucket` at first when the person is in one. */
export const findFile = (bucket?: string) => void iii.nav.push('find', bucket === undefined ? {} : { bucket })

export const openFolder = (bucket: string, prefix: string) => void iii.nav.push('folder', { bucket, prefix })

async function rename(f: Stored, taken: (name: string) => boolean): Promise<boolean> {
  const [name, folder] = [nameOf(f.key), folderOf(f.key)]
  let typed: string | null = name
  let message: string | undefined
  for (;;) {
    typed = await iii.ui.prompt({
      title: `Rename “${name}”`,
      initial: typed,
      confirm: 'Rename',
      ...(message ? { message } : {}),
    })
    if (typed === null || typed.trim() === name) return false
    const wrong = wrongWith(typed, folder, taken)
    if (!wrong) break
    message = wrong
  }
  const to = folder + typed.trim()
  return attempt(async () => {
    const { source_deleted } = await storage.move(f.bucket, f.key, to)
    if (!source_deleted) iii.ui.toast(`“${name}” changed meanwhile, so it stayed beside its copy.`)
  })
}

/** So many names are tried for a copy that the page thought free. */
const TRIES = 50

/** A copy beside it. A page may not know all that its folder holds: a name the worker finds taken gives the next one. */
async function duplicate(f: Stored, taken: (name: string) => boolean): Promise<void> {
  const known = new Set<string>()
  for (;;) {
    const name = copyName(nameOf(f.key), (n) => known.has(n) || taken(n))
    try {
      await storage.copy(f.bucket, f.key, folderOf(f.key) + name)
      return
    } catch (why) {
      if (failureOf(why).code !== 'OBJECT_EXISTS' || known.add(name).size >= TRIES) throw why
    }
  }
}

async function remove(f: Stored): Promise<boolean> {
  const name = nameOf(f.key)
  const yes = await iii.ui.confirm({
    title: `Delete “${name}”?`,
    message: `It leaves ${f.bucket} for good.`,
    confirm: 'Delete',
    destructive: true,
  })
  return yes && attempt(() => storage.remove(f.bucket, f.key))
}

/** What a file's menu needs of the page it is on. */
export interface Around {
  taken(name: string): boolean
  /** Something changed: read again. */
  changed(): void
  /** The files it is among, as they are on screen. */
  files?(): readonly Stored[]
  /** Shows its details, where the page has a place for them. */
  details?(f: Stored): void
}

const then = (done: Promise<boolean>, around: Around) => done.then((went) => went && around.changed())

export function fileMenu(anchor: NodeRef | null, f: Stored, around: Around): Promise<void> {
  const writes = !bucketOf(f.bucket)?.read_only
  // The desktop app says macos on a Mac and web on Linux and Windows.
  const computer = iii.env.platform === 'macos' || iii.env.platform === 'web'
  return choose(anchor, nameOf(f.key), [
    { label: 'View', icon: 'eye', run: () => openFile(f, around) },
    { label: computer ? 'Save as…' : 'Download', icon: 'download', run: () => download(f) },
    !computer && { label: 'Share', icon: 'share', run: () => share(f) },
    { label: 'Copy link', icon: 'link', run: () => copyLink(f.bucket, f.key) },
    { label: 'Copy path', icon: 'copy', run: () => copyPath(f.bucket, f.key) },
    { label: 'Show in its folder', icon: 'folder-open', run: () => openFolder(f.bucket, folderOf(f.key)) },
    !!around.details && { label: 'Details', icon: 'info', run: () => around.details?.(f) },
    writes && { label: 'Rename…', icon: 'pencil', run: () => then(rename(f, around.taken), around) },
    writes && {
      label: 'Duplicate',
      icon: 'files',
      run: () =>
        then(
          attempt(() => duplicate(f, around.taken)),
          around,
        ),
    },
    writes && { label: 'Delete…', icon: 'trash-2', destructive: true, run: () => then(remove(f), around) },
  ])
}

/**
 * A folder's menu. Renaming and deleting one are not here: they are thousands of writes that must not stop halfway when
 * the page closes, so they wait for the worker to do them.
 */
export const folderMenu = (anchor: NodeRef | null, bucket: string, prefix: string) =>
  choose(anchor, nameOf(prefix), [
    { label: 'Open', icon: 'folder-open', run: () => openFolder(bucket, prefix) },
    { label: 'Copy link', icon: 'link', run: () => copyLink(bucket, prefix) },
    { label: 'Copy path', icon: 'copy', run: () => copyPath(bucket, prefix) },
  ])

export async function newFolder(bucket: string, prefix: string, around: Around): Promise<void> {
  let typed: string | null = ''
  let message: string | undefined
  for (;;) {
    typed = await iii.ui.prompt({
      title: 'New folder',
      initial: typed,
      placeholder: 'Name',
      confirm: 'Create',
      ...(message ? { message } : {}),
    })
    if (typed === null) return
    const wrong = wrongWith(typed, prefix, around.taken)
    if (!wrong) break
    message = wrong
  }
  const key = `${prefix}${typed.trim()}/`
  await then(
    attempt(() => storage.newFolder(bucket, key)),
    around,
  )
}

export const bucketMenu = (anchor: NodeRef | null, name: string, changed: () => void) =>
  choose(anchor, name, [
    { label: 'Open', icon: 'folder-open', run: () => void iii.nav.push('bucket', { bucket: name }) },
    { label: 'Edit', icon: 'pencil', run: () => iii.nav.push('editor', { name }).then(changed) },
    { label: 'Duplicate', icon: 'files', run: () => iii.nav.push('editor', { from: name }).then(changed) },
    {
      label: 'Delete…',
      icon: 'trash-2',
      destructive: true,
      run: async () => {
        const yes = await iii.ui.confirm({
          title: `Delete ${name}?`,
          message:
            'It leaves the engine’s storage configuration. Its files stay in the bucket, and its secrets stay in the secrets store.',
          confirm: 'Delete',
          destructive: true,
        })
        if (yes && (await attempt(() => storage.forget(name)))) await readBuckets().then(changed)
      },
    },
  ])
