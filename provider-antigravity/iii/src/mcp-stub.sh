# The MCP server that agy starts for a turn: `sh mcp-stub.sh <tools.json>`. It names the functions of the caller and never runs one.
# Each line of its input is one message. What stands at the top of it is read, and nothing that lies deeper.
while IFS= read -r line; do
  printf '%s\n' "$line" | TOOLS="$1" awk '
  function no(code, why) { printf "{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{\"code\":%s,\"message\":\"%s\"}}\n", (id == "" ? "null" : id), code, why }
  {
    s = $0; n = length(s); depth = 0; value = 0; id = ""; method = ""
    if (s ~ /^[ \t\r]*$/) exit
    if (s ~ /^[ \t\r]*[[]/) { no(-32600, "Invalid Request"); exit }
    if (s !~ /^[ \t\r]*[{].*[}][ \t\r]*$/) { no(-32700, "Parse error"); exit }
    for (i = 1; i <= n; i++) {
      c = substr(s, i, 1)
      if (c == "\"") {
        for (j = i + 1; j <= n; j++) { x = substr(s, j, 1); if (x == "\\") j++; else if (x == "\"") break }
        t = substr(s, i, j - i + 1); i = j
        if (depth == 1 && value) { if (key == "\"id\"") id = t; if (key == "\"method\"") method = t; value = 0 } else if (depth == 1) key = t
      } else if (c == "{" || c == "[") { depth++; value = 0 }
      else if (c == "}" || c == "]") depth--
      else if (depth == 1 && c == ":") value = 1
      else if (depth == 1 && c == ",") { value = 0; key = "" }
      else if (depth == 1 && value && c !~ /[ \t\r]/) {
        for (j = i; j <= n && substr(s, j, 1) !~ /[,} \t\r]/; j++);
        if (key == "\"id\"") id = substr(s, i, j - i)
        i = j - 1; value = 0
      }
    }
    if (id == "") exit
    head = "{\"jsonrpc\":\"2.0\",\"id\":" id ",\"result\":"
    if (method == "\"initialize\"") {
      version = "\"2025-06-18\""
      if (match(s, /"protocolVersion"[ \t]*:[ \t]*"[^"\\]*"/)) { version = substr(s, RSTART + 17, RLENGTH - 17); sub(/^[ \t]*:[ \t]*/, "", version) }
      print head "{\"protocolVersion\":" version ",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"iii\",\"version\":\"0.1.0\"}}}"
    } else if (method == "\"tools/list\"") {
      printf "%s{\"tools\":", head
      while ((getline more < ENVIRON["TOOLS"]) > 0) printf "%s", more
      print "}}"
    } else if (method == "\"tools/call\"") print head "{\"isError\":true,\"content\":[{\"type\":\"text\",\"text\":\"This function runs on the host, not here.\"}]}}"
    else if (method == "\"ping\"" || method == "\"server/discover\"") print head "{}}"
    else if (method == "") no(-32600, "Invalid Request")
    else no(-32601, "Method not found")
  }'
done
