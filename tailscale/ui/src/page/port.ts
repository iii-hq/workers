/**
 * What the port field shows: what was typed, an emptied field included, else the worker's default port
 * as it is now. 0: the worker has none.
 */
export const shownPort = (typed: string | null, usual: number | undefined) => typed ?? (usual ? String(usual) : '')

/** Whether the field names a port a share can be asked for on. */
export const namesPort = (typed: string) => Number.isInteger(Number(typed)) && Number(typed) > 0
