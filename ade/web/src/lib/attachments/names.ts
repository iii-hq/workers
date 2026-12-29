/**
 * What a file is called: by its own name, on the chip, in the sent message and
 * to the agent. Two pasted screenshots are both `image.png`, so the second one
 * becomes `image-2.png` when it is attached.
 *
 * The numbering is session-manager's, which has the last word: it knows the
 * files of the whole conversation, and the name it answers an upload with
 * replaces this one (`store.ts`).
 */

/** Two names are the same however the disk they come from spells them. */
const key = (name: string) => name.toLowerCase().normalize('NFC')

/** The name, and the extension a number goes in front of. */
const PARTS = /^(.+?)((?:\.tar)?\.[^\s./\\]{1,12})$/isu

/** `arriving` with names no file in `present`, nor one before it, has. */
export function withOwnNames<T extends { name: string }>(
  arriving: readonly T[],
  present: readonly { name: string }[] = [],
): T[] {
  const taken = new Set(present.map(({ name }) => key(name)))
  return arriving.map((file) => {
    const wanted = file.name.trim().normalize('NFC')
    const [, stem, extension] = PARTS.exec(wanted) ?? [wanted, wanted, '']
    let name = wanted
    for (let n = 2; taken.has(key(name)); n++) name = `${stem}-${n}${extension}`
    taken.add(key(name))
    return name === file.name ? file : { ...file, name }
  })
}

/** The number `withOwnNames` put behind a file's own name, 1 for none. */
function numberOf({ name, file }: Named): { plain: string; n: number } {
  const own = file?.name.trim().normalize('NFC') || name
  const [, stem, extension] = PARTS.exec(own) ?? [own, own, '']
  const middle = name.slice(stem.length, name.length - extension.length)
  const numbered =
    name.startsWith(stem) && name.endsWith(extension) && /^-\d+$/.test(middle)
  return numbered
    ? { plain: own, n: Number(middle.slice(1)) }
    : { plain: name, n: 1 }
}

interface Named {
  name: string
  file?: File
  attachmentId?: string
}

/**
 * `files` in the order the store has to get them: it numbers files of one name
 * as they come, so `image.png` goes before `image-2.png`, wherever the two
 * stand in the sentence.
 */
export const inNameOrder = <T extends Named>(files: readonly T[]): T[] =>
  files
    .map((file) => ({ file, n: numberOf(file).n }))
    .sort((a, b) => a.n - b.n)
    .map(({ file }) => file)

/**
 * What to ask the store for: `image.png` for an `image-2.png` made here beside
 * an `image.png`. In a chat that has an `image.png` already the two become
 * `image-2.png` and `image-3.png`; asked for `image-2.png` it would answer
 * `image-2-2.png`. One that is stored counts whatever its number is now: the
 * store may have given it this file's.
 */
export function nameToAsk(file: Named, beside: readonly Named[]): string {
  const { plain, n } = numberOf(file)
  const follows = beside.some((other) => {
    const its = numberOf(other)
    return (
      other !== file &&
      key(its.plain) === key(plain) &&
      (its.n < n || other.attachmentId !== undefined)
    )
  })
  return follows ? plain : file.name
}

/**
 * The name a stored file goes by: the store's, unless another chip has it. A
 * store from before iii-hq/workers#3248 doesn't number and answers the same
 * name twice.
 */
export const storedName = (
  answered: string,
  file: Named,
  beside: readonly Named[],
): string =>
  beside.some((other) => other !== file && key(other.name) === key(answered))
    ? file.name
    : answered
