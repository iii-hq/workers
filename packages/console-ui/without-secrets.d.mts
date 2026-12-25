/** The names that hold a credential when a name ends in one: the approval gate's list. */
export declare const CREDENTIAL_ENDINGS: readonly string[]

/**
 * A command or an error line without the credentials people usually pass
 * there: `Authorization:`, `--token x`, `API_KEY=x`, `docker login -p x`, an
 * address's sign-in, `curl -u`. Common forms, not every one, and never what a
 * shell would run. Use it when you put a command or an error line on a row.
 */
export declare function withoutSecrets(command: string): string

/**
 * The arguments of a command, each without its credentials. For a call that
 * has them apart: use it before you quote and join them, then
 * `withoutSecrets` on the line.
 */
export declare function argsWithoutSecrets(command: string, args: readonly string[]): string[]
