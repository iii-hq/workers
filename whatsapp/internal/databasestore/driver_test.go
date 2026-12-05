package databasestore

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"encoding/json"
	"errors"
	"fmt"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestSQLScopeAndBinaryParameters(t *testing.T) {
	query, params, err := rewrite("INSERT INTO whatsmeow_sessions(our_jid,their_id,session) VALUES($1,$2,$3) ON CONFLICT(our_jid,their_id) DO UPDATE SET session=$3", "wa_scope_", SQLite, []driver.NamedValue{{Ordinal: 1, Value: "inbox_messages"}, {Ordinal: 2, Value: "peer"}, {Ordinal: 3, Value: []byte{0, 255, 42}}})
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(query, "wa_scope_whatsmeow_sessions") || strings.Count(query, "unhex(?3)") != 2 || strings.Contains(query, "00ff2a") {
		t.Fatalf("bad scoped SQL: %s", query)
	}
	if !reflect.DeepEqual(params, []any{"inbox_messages", "peer", "00ff2a"}) {
		t.Fatalf("wrong parameters: %+v", params)
	}
	query, _, err = rewrite("SELECT 'inbox_messages;whatsmeow_device', \"inbox_messages\".text FROM inbox_messages -- whatsmeow_device\n WHERE text=?", "wa_scope_", SQLite, []driver.NamedValue{{Ordinal: 1, Value: "hello"}})
	if err != nil || !strings.Contains(query, "'inbox_messages;whatsmeow_device'") || !strings.Contains(query, "\"wa_scope_inbox_messages\".text") || !strings.Contains(query, "-- whatsmeow_device") {
		t.Fatalf("quote/comment rewriting: %s %v", query, err)
	}
	query, params, err = rewrite("SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)", "wa_scope_", SQLite, []driver.NamedValue{{Ordinal: 1, Value: "whatsmeow_version"}, {Ordinal: 2, Value: "version"}})
	if err != nil || params[0] != "wa_scope_whatsmeow_version" {
		t.Fatalf("bound schema lookup: %s %+v %v", query, params, err)
	}
	query, _, err = rewrite("SELECT * FROM pragma_table_info('inbox_external_receipts')", "wa_scope_", SQLite, nil)
	if err != nil || !strings.Contains(query, "'wa_scope_inbox_external_receipts'") {
		t.Fatal(query, err)
	}
	parts, err := splitSQL("-- migration\nCREATE TABLE inbox_meta(text TEXT); INSERT INTO inbox_meta VALUES('a;b'); /* trailing; */")
	if err != nil || len(parts) != 2 {
		t.Fatalf("statement splitting: %+v %v", parts, err)
	}
	for _, q := range []string{"SELECT 'broken", "SELECT /*broken", "SELECT ?2"} {
		if _, _, err = rewrite(q, "wa_scope_", SQLite, nil); err == nil {
			t.Fatalf("accepted %q", q)
		}
	}
	if Prefix("one", "cfg", "session:a", "device") == Prefix("two", "cfg", "session:a", "device") || Prefix("one", "cfg", "session:a", "device") == Prefix("one", "cfg", "session:a", "inbox") {
		t.Fatal("storage scopes collide")
	}
}

var driverCases = []struct {
	name    string
	dialect Dialect
}{
	{"sqlite", SQLite}, {"postgres", Postgres}, {"mysql", MySQL},
}

func TestDriverSelection(t *testing.T) {
	ctx := context.Background()
	for _, tc := range driverCases {
		t.Run("accept_"+tc.name, func(t *testing.T) {
			max := 4
			if tc.dialect == SQLite {
				max = 1
			}
			var probed bool
			call := func(_ context.Context, id string, input any) (json.RawMessage, error) {
				switch id {
				case "database::listDatabases":
					return json.RawMessage(fmt.Sprintf(`{"databases":[{"name":"other","driver":"sqlite","pool":{"max":1}},{"name":"desired","driver":%q,"pool":{"max":%d}}]}`, tc.name, max)), nil
				case "database::query":
					p := input.(map[string]any)
					if !reflect.DeepEqual(p, map[string]any{"db": "desired", "sql": "SELECT 1 AS ready"}) {
						t.Fatalf("unexpected discovery probe: %v", p)
					}
					probed = true
					return json.RawMessage(`{"columns":[{"name":"ready"}],"rows":[{"ready":1}]}`), nil
				default:
					t.Fatalf("unexpected database call: %s", id)
					return nil, nil
				}
			}
			dialect, err := Discover(ctx, call, "desired", time.Second)
			if err != nil || dialect != tc.dialect || !probed {
				t.Fatalf("Discover returned (%v, %v), pool probed: %v", dialect, err, probed)
			}
		})
	}
	for _, tc := range []struct {
		name, listing         string
		listFails, probeFails bool
		want                  error
	}{
		{"missing", `[{"name":"other","driver":"sqlite","pool":{"max":1}}]`, false, false, ErrConfiguration},
		{"unknown", `[{"name":"desired","driver":"other"}]`, false, false, ErrConfiguration},
		{"sqlite_large_pool", `[{"name":"desired","driver":"sqlite","pool":{"max":4}}]`, false, false, ErrConfiguration},
		{"unavailable_pool", `[{"name":"desired","driver":"postgres","pool":{"max":4},"error":"synthetic password"}]`, false, false, ErrUnavailable},
		{"unavailable_worker", `[]`, true, false, ErrUnavailable},
		{"unavailable_server", `[{"name":"desired","driver":"mysql","pool":{"max":4}}]`, false, true, ErrUnavailable},
	} {
		t.Run("reject_"+tc.name, func(t *testing.T) {
			synthetic := errors.New("synthetic password and connection string")
			probes := 0
			call := func(_ context.Context, id string, _ any) (json.RawMessage, error) {
				if id == "database::listDatabases" {
					if tc.listFails {
						return nil, synthetic
					}
					return json.RawMessage(`{"databases":` + tc.listing + `}`), nil
				}
				if id == "database::query" && tc.probeFails {
					probes++
					return nil, synthetic
				}
				t.Fatalf("rejected selection dispatched %s", id)
				return nil, nil
			}
			_, err := Discover(ctx, call, "desired", time.Second)
			if !errors.Is(err, tc.want) || strings.Contains(err.Error(), "synthetic") || (tc.probeFails && probes != 1) {
				t.Fatalf("Discover returned %v, probes=%d; want sanitized %v", err, probes, tc.want)
			}
		})
	}
}

func TestDialectBindings(t *testing.T) {
	const query = "SELECT $3 AS data, $1 AS label, $3 AS again, $2 AS absent, $4 AS empty_bytes, $5 AS seq"
	const label = "synthetic Bound Value ' ? $3"
	const sequence = int64(9007199254740993)
	for _, tc := range []struct {
		driverIndex                                     int
		statement, binaryType, integerType, integerJSON string
		params                                          []any
	}{
		{0, "SELECT unhex(?3) AS data, ?1 AS label, unhex(?3) AS again, ?2 AS absent, unhex(?4) AS empty_bytes, ?5 AS seq", "BLOB", "BIGINT", "9007199254740993", []any{label, nil, "00ff", "", sequence}},
		{1, "SELECT decode($1, 'hex') AS data, $2 AS label, decode($3, 'hex') AS again, $4 AS absent, decode($5, 'hex') AS empty_bytes, $6 AS seq", "bytea", "int8", `"9007199254740993"`, []any{"00ff", label, "00ff", nil, "", sequence}},
		{2, "SELECT unhex(?) AS data, ? AS label, unhex(?) AS again, ? AS absent, unhex(?) AS empty_bytes, ? AS seq", "varbinary", "bigint", "9007199254740993", []any{"00ff", label, "00ff", nil, "", sequence}},
	} {
		d := driverCases[tc.driverIndex]
		t.Run(d.name, func(t *testing.T) {
			call := func(_ context.Context, id string, req any) (json.RawMessage, error) {
				p := req.(map[string]any)
				if id != "database::query" || p["sql"] != tc.statement || !reflect.DeepEqual(p["params"], tc.params) {
					t.Fatalf("unexpected binding: %s %v", id, p)
				}
				response := fmt.Sprintf(`{"columns":[{"name":"data","type":%q},{"name":"label","type":"text"},{"name":"again","type":%q},{"name":"absent","type":%q},{"name":"empty_bytes","type":%q},{"name":"seq","type":%q}],"rows":[{"data":"AP8=","label":%q,"again":"AP8=","absent":null,"empty_bytes":"","seq":%s}]}`, tc.binaryType, tc.binaryType, tc.binaryType, tc.binaryType, tc.integerType, label, tc.integerJSON)
				return json.RawMessage(response), nil
			}
			db := Open(call, "whatsapp", "wa_test_", time.Second, d.dialect)
			defer db.Close()
			var data, again, empty, absent any
			var gotLabel string
			var seq any
			err := db.QueryRow(query, label, []byte(nil), []byte{0, 255}, []byte{}, sequence).Scan(&data, &gotLabel, &again, &absent, &empty, &seq)
			if err != nil {
				t.Fatal(err)
			}
			if !reflect.DeepEqual(data, []byte{0, 255}) || !reflect.DeepEqual(again, data) || absent != nil || !reflect.DeepEqual(empty, []byte{}) || gotLabel != label || seq != sequence {
				t.Fatalf("round-trip corrupted values: (%#v, %q, %#v, %#v, %#v, %#v)", data, gotLabel, again, absent, empty, seq)
			}
		})
	}
}

func TestScopedIdentifiers(t *testing.T) {
	const sqlitePrefix = "wa_70333c612fdb2c10430153f7fd557f17_"
	longName := "inbox_" + strings.Repeat("shared_", 12)
	names := []string{"inbox_messages", "inbox_chat_order", longName + "a", longName + "b"}
	for _, d := range driverCases {
		t.Run(d.name, func(t *testing.T) {
			scopes := [][4]string{{"one", "cfg", "session:a", "inbox"}, {"two", "cfg", "session:a", "inbox"}, {"one", "alt", "session:a", "inbox"}, {"one", "cfg", "session:b", "inbox"}, {"one", "cfg", "session:a", "device"}}
			seen := make(map[string]bool)
			for scopeIndex, scope := range scopes {
				visit := func() []string {
					prefix := Prefix(scope[0], scope[1], scope[2], scope[3])
					var actual []string
					call := func(_ context.Context, _ string, req any) (json.RawMessage, error) {
						p := req.(map[string]any)
						sql := p["sql"].(string)
						if !strings.HasPrefix(sql, "PRAGMA ") {
							if !reflect.DeepEqual(p["params"], []any{}) {
								t.Fatalf("statement without parameters sent %v", p["params"])
							}
							actual = append(actual, strings.Fields(sql)[2])
						}
						return json.RawMessage(`{"affected_rows":0}`), nil
					}
					db := Open(call, "whatsapp", prefix, time.Second, d.dialect)
					defer db.Close()
					for _, sql := range []string{"CREATE TABLE " + names[0] + "(id INTEGER)", "CREATE INDEX " + names[1] + " ON " + names[0] + "(id)", "CREATE TABLE " + names[2] + "(id INTEGER)", "CREATE TABLE " + names[3] + "(id INTEGER)"} {
						if _, err := db.Exec(sql); err != nil {
							t.Fatal(err)
						}
					}
					return actual
				}
				actual := visit()
				if len(actual) != len(names) || !reflect.DeepEqual(actual, visit()) {
					t.Fatalf("identifiers changed on reopen: %v", actual)
				}
				limit := 63
				if d.dialect == MySQL {
					limit = 64
				}
				for i, physical := range actual {
					physical = strings.Split(physical, "(")[0]
					if (d.dialect != SQLite && len(physical) > limit) || seen[physical] {
						t.Fatalf("oversized or colliding name: %s", physical)
					}
					if d.dialect == SQLite && scopeIndex == 0 && physical != sqlitePrefix+names[i] {
						t.Fatalf("SQLite name changed: %s", physical)
					}
					seen[physical] = true
				}
			}
		})
	}
}

func TestTransactionsDoNotRetryUnknownCommitOrLeakErrors(t *testing.T) {
	for _, d := range driverCases {
		t.Run(d.name, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(context.Background(), time.Second)
			defer cancel()
			sensitive := errors.New("synthetic secret identity key and token")
			var handles int
			var mutations, queries, commits, rollbacks []string
			call := func(_ context.Context, id string, req any) (json.RawMessage, error) {
				p := req.(map[string]any)
				if strings.HasPrefix(strings.TrimSpace(fmt.Sprint(p["sql"])), "PRAGMA ") {
					if d.dialect != SQLite {
						t.Fatalf("SQLite setup sent to %s", d.name)
					}
					return json.RawMessage(`{"affected_rows":0}`), nil
				}
				handle, _ := p["transaction_id"].(string)
				if handle != "" && p["db"] != nil {
					t.Fatal("transaction call supplied a pool name")
				}
				switch id {
				case "database::beginTransaction":
					if p["db"] != "whatsapp" || p["isolation"] != "serializable" {
						t.Fatalf("invalid begin: %v", p)
					}
					handles++
					return json.RawMessage(fmt.Sprintf(`{"transaction":{"id":"tx-%d"}}`, handles)), nil
				case "database::transactionExecute":
					mutations = append(mutations, handle)
					return json.RawMessage(`{"affected_rows":1,"last_insert_id":"42"}`), nil
				case "database::transactionQuery":
					queries = append(queries, handle)
					return json.RawMessage(`{"columns":[{"name":"n"}],"rows":[{"n":1}]}`), nil
				case "database::commitTransaction":
					commits = append(commits, handle)
					return nil, sensitive
				case "database::rollbackTransaction":
					rollbacks = append(rollbacks, handle)
					return json.RawMessage(`{"rolled_back":true}`), nil
				default:
					return nil, sensitive
				}
			}
			db := Open(call, "whatsapp", "wa_test_", time.Second, d.dialect)
			defer db.Close()
			tx, err := db.BeginTx(ctx, nil)
			if err != nil {
				t.Fatal(err)
			}
			defer tx.Rollback()
			var other *sql.Tx
			if d.dialect != SQLite {
				other, err = db.BeginTx(ctx, nil)
				if err != nil {
					t.Fatal(err)
				}
				defer other.Rollback()
			}
			result, err := tx.ExecContext(ctx, "INSERT INTO inbox_meta(id) VALUES(?)", 42)
			if err != nil {
				t.Fatal(err)
			}
			if id, err := result.LastInsertId(); id != 42 || err != nil {
				t.Fatal(id, err)
			}
			err = tx.Commit()
			if err == nil || !strings.Contains(err.Error(), "outcome may be unknown") || strings.Contains(err.Error(), "synthetic") {
				t.Fatal(err)
			}
			if other == nil {
				other, err = db.BeginTx(ctx, nil)
				if err != nil {
					t.Fatal(err)
				}
				defer other.Rollback()
			}
			var n int
			if err := other.QueryRowContext(ctx, "SELECT 1 AS n").Scan(&n); err != nil || n != 1 {
				t.Fatal(n, err)
			}
			if err := other.Rollback(); err != nil {
				t.Fatal(err)
			}
			if !reflect.DeepEqual(mutations, []string{"tx-1"}) || !reflect.DeepEqual(queries, []string{"tx-2"}) || !reflect.DeepEqual(commits, []string{"tx-1"}) || !reflect.DeepEqual(rollbacks, []string{"tx-1", "tx-2"}) {
				t.Fatalf("incorrect transaction routing or retry: mutations=%v queries=%v commits=%v rollbacks=%v", mutations, queries, commits, rollbacks)
			}
			_, err = db.ExecContext(ctx, "DELETE FROM inbox_meta")
			if err == nil || strings.Contains(err.Error(), "synthetic") {
				t.Fatalf("unsafe storage error: %v", err)
			}
		})
	}
}

func TestCancellationAfterPreparationStopsDatabaseMutation(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	mutated := false
	call := func(_ context.Context, _ string, req any) (json.RawMessage, error) {
		query := req.(map[string]any)["sql"].(string)
		if strings.HasPrefix(query, "PRAGMA ") {
			cancel()
			return json.RawMessage(`{"affected_rows":0}`), nil
		}
		mutated = true
		return json.RawMessage(`{"affected_rows":1}`), nil
	}
	c := &connection{connector: &connector{call: call, db: "whatsapp", prefix: "wa_test_", timeout: time.Second}}
	_, err := c.ExecContext(ctx, "DELETE FROM inbox_messages", nil)
	if mutated || !errors.Is(err, context.Canceled) {
		t.Fatalf("canceled preparation dispatched mutation=%v and returned %v", mutated, err)
	}
}

func TestTransactionLeaseUsesCallerDeadline(t *testing.T) {
	var lease int64
	call := func(_ context.Context, id string, req any) (json.RawMessage, error) {
		switch id {
		case "database::beginTransaction":
			lease = req.(map[string]any)["timeout_ms"].(int64)
			return json.RawMessage(`{"transaction":{"id":"deadline-tx"}}`), nil
		case "database::rollbackTransaction":
			return json.RawMessage(`{"rolled_back":true}`), nil
		default:
			return json.RawMessage(`{"affected_rows":0}`), nil
		}
	}
	db := Open(call, "whatsapp", "wa_test_", 5*time.Second, SQLite)
	defer db.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	_ = tx.Rollback()
	if lease < 1 || lease > 100 {
		t.Fatalf("100ms operation opened a remote transaction lease of %dms", lease)
	}
}

func TestCanceledTransactionRollbackHasBoundedCleanup(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	cleanup := make(chan context.Context, 1)
	call := func(callCtx context.Context, id string, req any) (json.RawMessage, error) {
		if p, ok := req.(map[string]any); ok && strings.HasPrefix(strings.TrimSpace(fmt.Sprint(p["sql"])), "PRAGMA ") {
			return json.RawMessage(`{"affected_rows":0}`), nil
		}
		switch id {
		case "database::beginTransaction":
			return json.RawMessage(`{"transaction":{"id":"canceled-tx"}}`), nil
		case "database::transactionExecute":
			cancel()
			return nil, ctx.Err()
		case "database::rollbackTransaction":
			cleanup <- callCtx
			return json.RawMessage(`{"rolled_back":true}`), nil
		default:
			return nil, errors.New("unexpected operation")
		}
	}
	db := Open(call, "whatsapp", "wa_test_", 5*time.Second, SQLite)
	defer db.Close()
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	_, err = tx.ExecContext(ctx, "DELETE FROM inbox_messages")
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("canceled mutation returned %v", err)
	}
	_ = tx.Rollback()
	select {
	case callCtx := <-cleanup:
		deadline, ok := callCtx.Deadline()
		if !ok || time.Until(deadline) > 1050*time.Millisecond {
			t.Fatal("rollback cleanup retained the five-second storage timeout")
		}
	case <-time.After(time.Second):
		t.Fatal("canceled transaction was not rolled back")
	}
}

func TestConnections(t *testing.T) {
	ctx := context.Background()
	problem := func(s string) *string { return &s }
	list := func(t *testing.T, reply string) []Connection {
		t.Helper()
		calls := 0
		call := func(_ context.Context, id string, input any) (json.RawMessage, error) {
			calls++
			if id != "database::listDatabases" {
				t.Fatalf("Connections dispatched %s; it must not probe a pool", id)
			}
			return json.RawMessage(reply), nil
		}
		got, err := Connections(ctx, call, time.Second)
		if err != nil {
			t.Fatalf("Connections: %v", err)
		}
		if calls != 1 {
			t.Fatalf("Connections made %d calls, want 1", calls)
		}
		return got
	}
	for _, tc := range []struct {
		name, reply string
		want        []Connection
	}{
		{"sqlite_pool", `{"databases":[{"name":"whatsapp","driver":"sqlite","pool":{"max":1}},{"name":"shared","driver":"sqlite","pool":{"max":4}}]}`, []Connection{
			{Name: "whatsapp", Driver: "sqlite", Usable: true},
			{Name: "shared", Driver: "sqlite", Problem: problem("sqlite_pool")},
		}},
		{"server_drivers", `{"databases":[{"name":"pg","driver":"postgres","pool":{"max":10}},{"name":"my","driver":"mysql","pool":{"max":10}}]}`, []Connection{
			{Name: "pg", Driver: "postgres", Usable: true},
			{Name: "my", Driver: "mysql", Usable: true},
		}},
		{"unavailable", `{"databases":[{"name":"pg","driver":"postgres","pool":{"max":10},"error":"connection refused"},{"name":"lite","driver":"sqlite","pool":{"max":1},"error":"disk I/O error"}]}`, []Connection{
			{Name: "pg", Driver: "postgres", Problem: problem("unavailable")},
			{Name: "lite", Driver: "sqlite", Problem: problem("unavailable")},
		}},
		{"unsupported_driver", `{"databases":[{"name":"ora","driver":"oracle","pool":{"max":1}},{"name":"caps","driver":"SQLite","pool":{"max":1}}]}`, []Connection{
			{Name: "ora", Driver: "oracle", Problem: problem("unsupported_driver")},
			{Name: "caps", Driver: "SQLite", Problem: problem("unsupported_driver")},
		}},
		{"rule_order", `{"databases":[{"name":"ora","driver":"oracle","pool":{"max":4},"error":"down"},{"name":"lite","driver":"sqlite","pool":{"max":4},"error":"down"}]}`, []Connection{
			{Name: "ora", Driver: "oracle", Problem: problem("unsupported_driver")},
			{Name: "lite", Driver: "sqlite", Problem: problem("sqlite_pool")},
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := list(t, tc.reply)
			if !reflect.DeepEqual(got, tc.want) {
				gotJSON, _ := json.Marshal(got)
				wantJSON, _ := json.Marshal(tc.want)
				t.Fatalf("Connections = %s, want %s", gotJSON, wantJSON)
			}
		})
	}
	t.Run("empty_list", func(t *testing.T) {
		for _, reply := range []string{`{"databases":[]}`, `{"databases":null}`, `{}`} {
			got := list(t, reply)
			encoded, err := json.Marshal(got)
			if err != nil || string(encoded) != "[]" {
				t.Fatalf("reply %s: Connections encodes as %s (%v), want []", reply, encoded, err)
			}
		}
	})
	t.Run("list_failure", func(t *testing.T) {
		call := func(context.Context, string, any) (json.RawMessage, error) {
			return nil, errors.New("synthetic password and connection string")
		}
		got, err := Connections(ctx, call, time.Second)
		if !errors.Is(err, ErrUnavailable) || got != nil || strings.Contains(err.Error(), "synthetic") {
			t.Fatalf("Connections = (%v, %v), want no list and a sanitized ErrUnavailable", got, err)
		}
	})
}
