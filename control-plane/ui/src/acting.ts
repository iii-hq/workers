/**
 * The rows the person is acting on here. The machine closes an item before it answers the call, and the list drops it:
 * without this the row would go without a word, or say it twice. Free of React.
 */
export class Acting {
  private rows = new Map<string, { at: number; gone: boolean; said: boolean }>()

  started(id: string, at: number): void {
    this.rows.set(id, { at, gone: false, said: false })
  }

  /** The list no longer has it. True when the row itself says why. */
  gone(id: string): boolean {
    const row = this.rows.get(id)
    if (!row) return false
    row.gone = true
    if (row.said) this.rows.delete(id)
    return true
  }

  /** The row said what happened, and left. */
  said(id: string): void {
    const row = this.rows.get(id)
    if (row?.gone) this.rows.delete(id)
    else if (row) row.said = true
  }

  /** The machine refused. The place it had, when it meanwhile closed some other way and that is still to be said. */
  refused(id: string): number | null {
    const row = this.rows.get(id)
    this.rows.delete(id)
    return row?.gone ? row.at : null
  }
}
