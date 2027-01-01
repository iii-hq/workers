/** Numbers and sizes in words. The VM has no Intl, so the script groups its own thousands. */

export const grouped = (n: number) => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

/** 512 B, 1.2 KB, 34 MB: as the app writes the size of the same file beside it, in powers of 1024. */
export function sizeOf(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  let n = bytes / 1024
  let unit = 0
  for (; n >= 1024 && unit < 4; unit++) n /= 1024
  return `${n < 10 ? n.toFixed(1).replace(/\.0$/, '') : Math.floor(n)} ${['KB', 'MB', 'GB', 'TB', 'PB'][unit]}`
}

/** "212 files", "1 file", "50,000 files or more". */
export const countOf = (files: number, all = true) =>
  files === 1 && all ? '1 file' : `${grouped(files)} files${all ? '' : ' or more'}`
