/** One line without marks, for lists and notices. */
export function plain(source: string): string {
  return (
    source
      .replace(/(`{3,}|~{3,})[\w+#.-]*/g, ' ')
      .replace(/!?\[([^\]\n]+)\]\([^)\s]+\)/g, '$1')
      // An address of the chat itself says nothing to anybody.
      .replace(
        /iii:\/\/chat\/[\w-]+|https?:\/\/[^\s#]+#\/worker\/chat-client\/chat-client\?context=[^\s&#]+/gi,
        'a message',
      )
      .replace(/(\*\*|~~|`)/g, '')
      // More than one: a quote stands in a quote, and a list in it.
      .replace(/^\s*(?:(?:[>#]+|[-*•])\s+)+/gm, '')
      // As ./parse.ts takes them: not in `2*3*4` or `a_name_of`.
      .replace(/(?<![\p{L}\p{N}*])\*([^\s*](?:[^*\n]*[^\s*])?)\*(?![\p{L}\p{N}*])/gu, '$1')
      .replace(/(?<![\p{L}\p{N}~])~([^\s~](?:[^~\n]*[^\s~])?)~(?![\p{L}\p{N}~])/gu, '$1')
      .replace(/(?<![\p{L}\p{N}_])_([^\s_](?:[^_\n]*[^\s_])?)_(?![\p{L}\p{N}_])/gu, '$1')
      .replace(/\s+/g, ' ')
      .trim()
  )
}
