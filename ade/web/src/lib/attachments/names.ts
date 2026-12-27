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
