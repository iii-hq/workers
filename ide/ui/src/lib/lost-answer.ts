/** Runs a read, and once more when its answer went to a connection that is
    gone (`connectionLost`): the console stays open after such a break, so a
    failure kept from it would stand until the tab closes. Only for reads. */
export async function askTwice<T>(read: () => Promise<T>): Promise<T> {
  try {
    return await read()
  } catch (error) {
    if ((error as { connectionLost?: unknown } | null)?.connectionLost !== true) throw error
    return read()
  }
}
