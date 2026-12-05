package databasestore

import (
	"crypto/sha256"
	"database/sql/driver"
	"encoding/hex"
	"errors"
	"strconv"
	"strings"
)

func owned(name string) bool {
	return strings.HasPrefix(name, "inbox_") || strings.HasPrefix(name, "whatsmeow_") || strings.HasPrefix(name, "idx_whatsmeow_") || name == "storage_migration"
}

type token struct {
	text string
	kind byte
}

// Only SQL shipped with the worker/library crosses this adapter. Lexing keeps
// identifiers, strings, comments and numbered placeholders separate.
func tokens(query string) ([]token, error) {
	var out []token
	for i := 0; i < len(query); {
		start := i
		ch := query[i]
		kind := byte(0)
		switch {
		case ch == '\'' || ch == '"' || ch == '`' || ch == '[':
			kind = ch
			end := ch
			if ch == '[' {
				end = ']'
			}
			i++
			closed := false
			for i < len(query) {
				if query[i] == end {
					i++
					if i < len(query) && query[i] == end {
						i++
						continue
					}
					closed = true
					break
				}
				i++
			}
			if !closed {
				return nil, errors.New("unterminated SQL quote")
			}
		case ch == '-' && i+1 < len(query) && query[i+1] == '-':
			kind = 'c'
			i += 2
			for i < len(query) && query[i] != '\n' {
				i++
			}
		case ch == '/' && i+1 < len(query) && query[i+1] == '*':
			kind = 'c'
			i += 2
			end := strings.Index(query[i:], "*/")
			if end < 0 {
				return nil, errors.New("unterminated SQL comment")
			}
			i += end + 2
		case letter(ch):
			kind = 'i'
			i++
			for i < len(query) && (letter(query[i]) || digit(query[i])) {
				i++
			}
		case ch == '?' || ch == '$':
			kind = 'p'
			i++
			for i < len(query) && digit(query[i]) {
				i++
			}
		default:
			i++
		}
		out = append(out, token{query[start:i], kind})
	}
	return out, nil
}
func letter(ch byte) bool { return ch == '_' || ch >= 'a' && ch <= 'z' || ch >= 'A' && ch <= 'Z' }
func digit(ch byte) bool  { return ch >= '0' && ch <= '9' }

// PhysicalName preserves existing SQLite names. Long server identifiers use
// a digest of the scoped name rather than truncating away logical suffixes.
func (d Dialect) PhysicalName(prefix, logical string) string {
	name := prefix + logical
	limit := 63
	if d == MySQL {
		limit = 64
		if strings.HasPrefix(logical, "whatsmeow_") {
			// InnoDB appends suffixes such as _ibfk_1 and _chk_1.
			limit = 56
		}
	}
	if d == SQLite || len(name) <= limit {
		return name
	}
	// Prefix is a fixed-width scope hash. Hash the complete physical name to
	// preserve all components within the server's limit.
	sum := sha256.Sum256([]byte(name))
	return "wa_h_" + hex.EncodeToString(sum[:24])
}

func rewrite(query, prefix string, dialect Dialect, args []driver.NamedValue) (string, []any, error) {
	ts, err := tokens(query)
	if err != nil {
		return "", nil, err
	}
	params := make([]any, len(args))
	binary := make([]bool, len(args))
	for i, arg := range args {
		if arg.Name != "" {
			return "", nil, errors.New("named SQL parameters are not supported")
		}
		if b, ok := arg.Value.([]byte); ok {
			if b == nil {
				params[i] = nil
			} else {
				params[i] = hex.EncodeToString(b)
				binary[i] = true
			}
		} else {
			params[i] = arg.Value
		}
	}
	// dbutil introspects table names as bound values rather than identifiers.
	lower := strings.ToLower(query)
	pragmaInfo := dialect == SQLite && strings.Contains(lower, "pragma_table_info(")
	sqliteCatalog := dialect == SQLite && strings.Contains(lower, "sqlite_master")
	if pragmaInfo || (sqliteCatalog && (strings.Contains(lower, "tbl_name=") || strings.Contains(lower, "tbl_name ="))) {
		if len(params) > 0 {
			if name, ok := params[0].(string); ok && owned(name) {
				params[0] = prefix + name
			}
		}
	}
	// The pinned SQLStore passes its logical version table to these catalog
	// probes as a value. Limit the probe to the schema receiving its writes.
	if dialect == Postgres && len(params) > 0 && params[0] == "whatsmeow_version" {
		for _, probe := range []string{
			"SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_name=$1)",
			"SELECT EXISTS(SELECT 1 FROM information_schema.columns WHERE table_name=$1 AND column_name=$2)",
		} {
			if query == probe {
				params[0] = dialect.PhysicalName(prefix, "whatsmeow_version")
				ts, err = tokens(strings.Replace(probe, "WHERE ", "WHERE table_schema=current_schema() AND ", 1))
				if err != nil {
					return "", nil, err
				}
				break
			}
		}
	}
	var b strings.Builder
	positional := make([]any, 0, len(args))
	next := 1
	for _, t := range ts {
		switch t.kind {
		case 'i':
			if owned(t.text) {
				b.WriteString(dialect.PhysicalName(prefix, t.text))
			} else {
				b.WriteString(t.text)
			}
		case '"', '`', '[':
			name := t.text[1 : len(t.text)-1]
			if owned(name) {
				b.WriteByte(t.text[0])
				b.WriteString(dialect.PhysicalName(prefix, name))
				b.WriteByte(t.text[len(t.text)-1])
			} else {
				b.WriteString(t.text)
			}
		case '\'':
			name := t.text[1 : len(t.text)-1]
			// SQLite schema introspection uses quoted names as text.
			if owned(name) && (pragmaInfo || sqliteCatalog) {
				b.WriteByte('\'')
				b.WriteString(dialect.PhysicalName(prefix, name))
				b.WriteByte('\'')
			} else {
				b.WriteString(t.text)
			}
		case 'p':
			ordinal := next
			if len(t.text) > 1 {
				ordinal, err = strconv.Atoi(t.text[1:])
				if err != nil {
					return "", nil, errors.New("invalid SQL placeholder")
				}
			} else if t.text != "?" {
				return "", nil, errors.New("invalid SQL placeholder")
			}
			if ordinal < 1 || ordinal > len(params) {
				return "", nil, errors.New("missing SQL parameter")
			}
			next = max(next, ordinal+1)
			placeholder := "?" + strconv.Itoa(ordinal)
			if dialect != SQLite {
				positional = append(positional, params[ordinal-1])
				placeholder = "?"
				if dialect == Postgres {
					placeholder = "$" + strconv.Itoa(len(positional))
				}
			}
			if !binary[ordinal-1] {
				b.WriteString(placeholder)
			} else if dialect == Postgres {
				b.WriteString("decode(" + placeholder + ", 'hex')")
			} else {
				b.WriteString("unhex(" + placeholder + ")")
			}
		default:
			b.WriteString(t.text)
		}
	}
	if dialect != SQLite {
		params = positional
	}
	return b.String(), params, nil
}
func splitSQL(query string) ([]string, error) {
	ts, err := tokens(query)
	if err != nil {
		return nil, err
	}
	var out []string
	var b strings.Builder
	hasSQL := false
	for _, t := range ts {
		if t.text == ";" && t.kind == 0 {
			if hasSQL {
				out = append(out, b.String())
			}
			b.Reset()
			hasSQL = false
			continue
		}
		b.WriteString(t.text)
		if t.kind != 'c' && strings.TrimSpace(t.text) != "" {
			hasSQL = true
		}
	}
	if hasSQL {
		out = append(out, b.String())
	}
	return out, nil
}
