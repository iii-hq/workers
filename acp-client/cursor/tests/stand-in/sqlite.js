/** The stand-in for `@cursor/sdk/sqlite`. */
export class SqliteLocalAgentStore {
  constructor(at) {
    this.at = at
  }
  static async open(at) {
    return new SqliteLocalAgentStore(at)
  }
  async dispose() {}
}
