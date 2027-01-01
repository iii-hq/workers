/** Numbers and moments in words. The VM has no Intl, so the script groups its own thousands. */

export const grouped = (n: number) => String(n).replace(/\B(?=(\d{3})+$)/g, ',')

/** "212 files", "1 file", "50,000 files or more". */
export const countOf = (files: number, all = true) =>
  files === 1 && all ? '1 file' : `${grouped(files)} files${all ? '' : ' or more'}`
