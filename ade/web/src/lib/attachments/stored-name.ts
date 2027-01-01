/** The number the store puts behind a taken name, before the extension
 *  (`image-2.png`, `backup-2.tar.gz`). */
const NUMBER = /-([2-9]|[1-9]\d+)(?=(\.tar)?(\.[^.\s/\\]{1,12})?$)/i

const clean = (name: string) => name.trim().normalize('NFC')

/**
 * Whether the store may keep a file picked as `name` under `stored`: a second
 * file of one name gets a number there, and names are kept trimmed and in NFC,
 * so `café.png` from a Mac's disk comes back as other characters. See
 * `session-manager/src/names.rs`, whose tests share `stored-names.json` with the
 * ones here. A numbered name the store had to shorten, one of about 255 bytes, is
 * not known again.
 */
export function nameKept(
  name: string,
  stored: string,
): 'same' | 'numbered' | null {
  const picked = clean(name)
  const kept = clean(stored)
  if (picked === kept) return 'same'
  return kept.replace(NUMBER, '') === picked ? 'numbered' : null
}

/** `name` without any number: the same for all files whose stored names could
 *  be taken for one another's, also for one picked as `image-2.png`. */
export function nameFamily(name: string): string {
  const cleaned = clean(name)
  const plain = cleaned.replace(NUMBER, '')
  return plain === cleaned ? plain : nameFamily(plain)
}
