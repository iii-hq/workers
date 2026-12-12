package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
	"go.mau.fi/whatsmeow/proto/waAdv"
	"go.mau.fi/whatsmeow/store"
	"go.mau.fi/whatsmeow/store/sqlstore"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/util/keys"
)

func TestNativeDB(t *testing.T) {
	for _, driver := range archiveDatabaseDrivers {
		t.Run(driver.name, func(t *testing.T) {
			f := startArchiveWorker(t, driver.name)
			storage := f.storage(t)
			if storage.dialect != driver.dialect {
				t.Fatalf("configured driver %s resolved as %v", driver.name, storage.dialect)
			}
			for _, tc := range []struct {
				name string
				run  func(*testing.T, context.Context, *databaseStorage, Config, string)
			}{
				{"keys_reopen", nativeKeysReopen},
				{"store_operations", nativeStoreOperations},
				{"stop", nativeLifecycle(false, false)},
				{"logout_scope", nativeLifecycle(true, false)},
				{"delete_scope", nativeLifecycle(false, true)},
				{"previous_format", nativePreviousSQLite},
				{"upgrade_resume", nativeResumeMySQL},
				{"delete_with_legacy_files", nativeLegacyFiles(true)},
				{"logout_with_legacy_files", nativeLegacyFiles(false)},
				{"backup_path_rejected", nativeBackupRejected},
				{"backup_mode_0644", nativeBackupMode},
			} {
				serverOnly := tc.name == "delete_with_legacy_files" || tc.name == "logout_with_legacy_files"
				sqliteOnly := tc.name == "backup_path_rejected" || tc.name == "backup_mode_0644"
				if (serverOnly && driver.dialect == databasestore.SQLite) || (sqliteOnly && driver.dialect != databasestore.SQLite) {
					continue
				}
				if (tc.name == "previous_format" && driver.dialect != databasestore.SQLite) ||
					(tc.name == "upgrade_resume" && driver.dialect != databasestore.MySQL) {
					continue
				}
				t.Run(tc.name, func(t *testing.T) {
					ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
					defer cancel()
					config := f.config
					config.DataDir = filepath.Join(f.dir, tc.name)
					isolated := *storage
					isolated.root = config.DataDir
					// The database is shared by cases; data_dir is not part of the
					// scope, so vary the config ID except for the historical fixture.
					if tc.name != "previous_format" {
						isolated.configID += "-" + tc.name
					}
					tc.run(t, ctx, &isolated, config, filepath.Join(config.DataDir, "one"))
				})
			}
			if driver.dialect == databasestore.Postgres {
				// These run last: they change the role's search_path for the
				// rest of this disposable database.
				nativeSearchPath(t, f, storage)
			}
		})
	}
}

var nativeNoise = [32]byte{0, 255, 42, 49, 40, 33, 12, 99}
var nativeIdentity = [32]byte{255, 0, 19, 50, 88, 37, 16, 90}
var nativePeer = []byte{0, 255, 42}

const nativeAddr = "synthetic-peer:1"

func nativeMust(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func nativeResult[T any](t *testing.T) func(T, error) T {
	return func(value T, err error) T {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		return value
	}
}

func nativeCheck(t *testing.T, valid bool, operation string) {
	t.Helper()
	if !valid {
		t.Fatalf("%s: unexpected native store result", operation)
	}
}

func nativeOpen(t *testing.T, ctx context.Context, storage *databaseStorage, dir string) *sqlstore.Container {
	t.Helper()
	c := nativeResult[*sqlstore.Container](t)(openStoredDevice(ctx, dir, storage))
	t.Cleanup(func() { c.Close() })
	return c
}

func nativeSeed(t *testing.T, ctx context.Context, c *sqlstore.Container, user string, peer []byte) *store.Device {
	t.Helper()
	d := c.NewDevice()
	id := types.NewJID(user, types.DefaultUserServer)
	d.ID = &id
	d.NoiseKey = keys.NewKeyPairFromPrivateKey(nativeNoise)
	d.IdentityKey = keys.NewKeyPairFromPrivateKey(nativeIdentity)
	d.SignedPreKey = d.IdentityKey.CreateSignedPreKey(1)
	d.RegistrationID = 4294967290
	d.AdvSecretKey = bytes.Repeat([]byte{0, 255}, 16)
	d.Account = &waAdv.ADVSignedDeviceIdentity{Details: nativePeer, AccountSignature: bytes.Repeat([]byte{2}, 64), AccountSignatureKey: bytes.Repeat([]byte{3}, 32), DeviceSignature: bytes.Repeat([]byte{4}, 64)}
	nativeMust(t, d.Save(ctx))
	nativeMust(t, d.Sessions.PutSession(ctx, nativeAddr, peer))
	return d
}

func nativeAssertKeys(t *testing.T, ctx context.Context, c *sqlstore.Container, user string, peer []byte) *store.Device {
	t.Helper()
	d := nativeResult[*store.Device](t)(c.GetFirstDevice(ctx))
	nativeCheck(t, d.ID != nil && *d.ID == types.NewJID(user, types.DefaultUserServer), "device ID on reopen")
	nativeCheck(t, *d.IdentityKey.Priv == nativeIdentity && *d.NoiseKey.Priv == nativeNoise, "identity and Noise keys on reopen")
	nativeCheck(t, bytes.Equal(nativeResult[[]byte](t)(d.Sessions.GetSession(ctx, nativeAddr)), peer), "peer key on reopen")
	return d
}

func nativeKeysReopen(t *testing.T, ctx context.Context, storage *databaseStorage, _ Config, dir string) {
	c := nativeOpen(t, ctx, storage, dir)
	nativeCheck(t, nativeResult[*store.Device](t)(c.GetFirstDevice(ctx)).ID == nil, "unpaired store starts empty")
	nativeMust(t, c.Close())
	c = nativeOpen(t, ctx, storage, dir)
	const user = "15550000001"
	d := nativeSeed(t, ctx, c, user, nativePeer)
	d.PushName, d.CompanionMetaNonce = "offline update", "synthetic nonce"
	nativeMust(t, d.Save(ctx))
	nativeMust(t, c.Close())
	d = nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, dir), user, nativePeer)
	nativeCheck(t, d.PushName == "offline update" && d.CompanionMetaNonce == "synthetic nonce" && d.RegistrationID == 4294967290 && bytes.Equal(d.AdvSecretKey, bytes.Repeat([]byte{0, 255}, 16)), "persisted metadata and binary ADV material")
}

func nativeLifecycle(logout, deleting bool) func(*testing.T, context.Context, *databaseStorage, Config, string) {
	return func(t *testing.T, ctx context.Context, storage *databaseStorage, config Config, dir string) {
		m := nativeResult[*Manager](t)(NewManager(config, storage))
		t.Cleanup(func() { m.Shutdown(context.Background()) })
		for _, id := range []string{"one", "two"} {
			nativeCheck(t, nativeResult[SessionSummary](t)(m.CreateContext(ctx, id)).Status == "stopped", "create stopped account")
		}
		peerTwo := []byte{255, 0, 79}
		for i, id := range []string{"one", "two"} {
			box := nativeResult[*Inbox](t)(m.InboxContext(ctx, id))
			nativeMust(t, box.RecordContext(ctx, []MessageView{archiveMessage(id+"-message", int64(100+i))}))
			c := nativeOpen(t, ctx, storage, filepath.Join(config.DataDir, id))
			peer := [][]byte{nativePeer, peerTwo}[i]
			d := nativeSeed(t, ctx, c, fmt.Sprintf("1555000000%d", i+1), peer)
			// LIDs and privacy tokens have no device foreign key.
			pn := types.NewJID("15550001000", types.DefaultUserServer)
			lid := types.NewJID("123456789", types.HiddenUserServer)
			nativeMust(t, d.LIDs.PutLIDMapping(ctx, lid, pn))
			nativeMust(t, d.PrivacyTokens.PutPrivacyTokens(ctx, store.PrivacyToken{User: pn, Token: peer, Timestamp: time.Unix(100, 0)}))
			nativeMust(t, d.NCTSalt.PutNCTSalt(ctx, peer))
			var hash [128]byte
			mac := bytes.Repeat(peer[:1], 32)
			nativeMust(t, d.AppState.PutAppStateVersion(ctx, "regular", 1, hash))
			nativeMust(t, d.AppState.PutAppStateMutationMACs(ctx, "regular", 1, []store.AppStateMutationMAC{{IndexMAC: mac, ValueMAC: mac}}))
			nativeMust(t, c.Close())
		}
		if deleting {
			nativeResult[SessionSummary](t)(m.Delete(ctx, "one"))
			nativeResult[SessionSummary](t)(m.CreateContext(ctx, "one"))
		} else {
			want := "stopped"
			if logout {
				want = "logged_out"
			}
			nativeCheck(t, nativeResult[SessionSummary](t)(m.Stop(ctx, "one", logout)).Status == want, "offline session stop status")
		}
		nativeMust(t, m.Shutdown(ctx))
		m = nativeResult[*Manager](t)(NewManager(config, storage))
		t.Cleanup(func() { m.Shutdown(context.Background()) })
		nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, filepath.Join(config.DataDir, "two")), "15550000002", peerTwo)
		nativeAssertArchive(t, ctx, m, "two", "two-message")
		c := nativeOpen(t, ctx, storage, dir)
		if !logout && !deleting {
			nativeAssertKeys(t, ctx, c, "15550000001", nativePeer)
			nativeAssertArchive(t, ctx, m, "one", "one-message")
			return
		}
		nativeCheck(t, nativeResult[*store.Device](t)(c.GetFirstDevice(ctx)).ID == nil, "only the targeted device was removed")
		nativeAssertArchive(t, ctx, m, "one", "")
		db := nativeResult[*sql.DB](t)(storage.Open(ctx, dir, "device"))
		defer db.Close()
		for _, table := range []string{"whatsmeow_sessions", "whatsmeow_lid_map", "whatsmeow_privacy_tokens", "whatsmeow_nct_salt", "whatsmeow_app_state_mutation_macs"} {
			var count int
			nativeMust(t, db.QueryRowContext(ctx, "SELECT COUNT(*) FROM "+table).Scan(&count))
			nativeCheck(t, count == 0, "clear auxiliary rows in "+table)
		}
	}
}

// nativeTwoAccounts creates sessions one and two, each with an archived
// message and a seeded device, and returns the manager and two's peer key.
func nativeTwoAccounts(t *testing.T, ctx context.Context, storage *databaseStorage, config Config) (*Manager, []byte) {
	t.Helper()
	m := nativeResult[*Manager](t)(NewManager(config, storage))
	t.Cleanup(func() { m.Shutdown(context.Background()) })
	peerTwo := []byte{255, 0, 79}
	for i, id := range []string{"one", "two"} {
		nativeResult[SessionSummary](t)(m.CreateContext(ctx, id))
		box := nativeResult[*Inbox](t)(m.InboxContext(ctx, id))
		nativeMust(t, box.RecordContext(ctx, []MessageView{archiveMessage(id+"-message", int64(100+i))}))
		c := nativeOpen(t, ctx, storage, filepath.Join(config.DataDir, id))
		nativeSeed(t, ctx, c, fmt.Sprintf("1555000000%d", i+1), [][]byte{nativePeer, peerTwo}[i])
		nativeMust(t, c.Close())
	}
	return m, peerTwo
}

// nativeRowCount counts the rows of a logical table in one session's scope
// without the legacy-file check, so it reads beside a refused legacy file.
func nativeRowCount(t *testing.T, ctx context.Context, storage *databaseStorage, dir, kind, table string) int {
	t.Helper()
	prefix := nativeResult[string](t)(storage.prefix(dir, kind))
	db := databasestore.Open(storage.call, storage.db, prefix, storage.timeout, storage.dialect)
	defer db.Close()
	var count int
	nativeMust(t, db.QueryRowContext(ctx, "SELECT COUNT(*) FROM "+table).Scan(&count))
	return count
}

func nativeLegacyFiles(deleting bool) func(*testing.T, context.Context, *databaseStorage, Config, string) {
	return func(t *testing.T, ctx context.Context, storage *databaseStorage, config Config, dir string) {
		m, peerTwo := nativeTwoAccounts(t, ctx, storage, config)
		nativeMust(t, m.Shutdown(ctx))
		legacy := map[string][]byte{"device.db": []byte("synthetic legacy device"), "inbox.db": []byte("synthetic legacy inbox")}
		for name, content := range legacy {
			nativeMust(t, os.WriteFile(filepath.Join(dir, name), content, 0600))
		}
		m = nativeResult[*Manager](t)(NewManager(config, storage))
		t.Cleanup(func() { m.Shutdown(context.Background()) })
		if deleting {
			nativeResult[SessionSummary](t)(m.Delete(ctx, "one"))
			_, err := os.Lstat(dir)
			nativeCheck(t, os.IsNotExist(err), "session directory removed")
		} else {
			nativeCheck(t, nativeResult[SessionSummary](t)(m.Stop(ctx, "one", true)).Status == "logged_out", "logout status")
			for _, table := range []string{"whatsmeow_device", "whatsmeow_sessions"} {
				nativeCheck(t, nativeRowCount(t, ctx, storage, dir, "device", table) == 0, "no device row in "+table)
			}
			nativeCheck(t, nativeRowCount(t, ctx, storage, dir, "inbox", "inbox_messages") == 0, "no archive row")
			for name, content := range legacy {
				got, err := os.ReadFile(filepath.Join(dir, name))
				nativeCheck(t, err == nil && bytes.Equal(got, content), name+" keeps its bytes")
			}
		}
		nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, filepath.Join(config.DataDir, "two")), "15550000002", peerTwo)
	}
}

func nativeBackupRejected(t *testing.T, ctx context.Context, storage *databaseStorage, config Config, dir string) {
	m, _ := nativeTwoAccounts(t, ctx, storage, config)
	target := filepath.Join(t.TempDir(), "target")
	nativeMust(t, os.WriteFile(target, []byte("synthetic target"), 0600))
	nativeMust(t, os.Symlink(target, filepath.Join(dir, "device.db-shm")))
	_, err := m.Stop(ctx, "one", true)
	nativeCheck(t, err != nil, "symlink backup path stops logout")
	nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, dir), "15550000001", nativePeer)
	got, err := os.ReadFile(target)
	nativeCheck(t, err == nil && string(got) == "synthetic target", "symlink target untouched")
	// The second case uses the other account, so the first refusal cannot
	// leave state behind for it.
	two := filepath.Join(config.DataDir, "two")
	nativeMust(t, os.Mkdir(filepath.Join(two, "device.db-journal"), 0700))
	_, err = m.Stop(ctx, "two", true)
	nativeCheck(t, err != nil, "directory backup path stops logout")
	nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, two), "15550000002", []byte{255, 0, 79})
}

func nativeBackupMode(t *testing.T, ctx context.Context, storage *databaseStorage, config Config, dir string) {
	m, _ := nativeTwoAccounts(t, ctx, storage, config)
	wal := filepath.Join(dir, "device.db-wal")
	nativeMust(t, os.WriteFile(wal, nil, 0600))
	nativeMust(t, os.Chmod(wal, 0644))
	nativeCheck(t, nativeResult[SessionSummary](t)(m.Stop(ctx, "one", true)).Status == "logged_out", "logout with a 0644 backup")
	nativeCheck(t, nativeRowCount(t, ctx, storage, dir, "device", "whatsmeow_device") == 0, "no device row remains")
	_, err := os.Lstat(wal)
	nativeCheck(t, os.IsNotExist(err), "device.db-wal removed")
}

// nativeSearchPath sets search_path to public, wa_other for new connections
// and restarts the database worker so its pool uses it.
func nativeSearchPath(t *testing.T, f *archiveWorkerFixture, storage *databaseStorage) {
	for _, tc := range []struct {
		name string
		both bool
	}{{"search_path_cleanup", false}, {"search_path_both_schemas", true}} {
		t.Run(tc.name, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
			defer cancel()
			config := f.config
			config.DataDir = filepath.Join(f.dir, tc.name)
			isolated := *storage
			isolated.root = config.DataDir
			isolated.configID += "-" + tc.name
			dir := filepath.Join(config.DataDir, "one")
			m, _ := nativeTwoAccounts(t, ctx, &isolated, config)
			prefix := nativeResult[string](t)(isolated.prefix(dir, "device"))
			db := databasestore.Open(isolated.call, isolated.db, prefix, isolated.timeout, isolated.dialect)
			defer db.Close()
			for _, stmt := range []string{"CREATE SCHEMA IF NOT EXISTS wa_other", "ALTER ROLE CURRENT_USER SET search_path = public, wa_other"} {
				_, err := db.ExecContext(ctx, stmt)
				nativeMust(t, err)
			}
			for _, table := range []string{"whatsmeow_device", "whatsmeow_sessions"} {
				stmts := []string{"ALTER TABLE public." + table + " SET SCHEMA wa_other"}
				if tc.both {
					stmts = []string{"CREATE TABLE wa_other." + table + " (LIKE public." + table + " INCLUDING ALL)", "INSERT INTO wa_other." + table + " SELECT * FROM public." + table}
				}
				for _, stmt := range stmts {
					_, err := db.ExecContext(ctx, stmt)
					nativeMust(t, err)
				}
			}
			f.restart(t)
			nativeCheck(t, nativeResult[SessionSummary](t)(m.Stop(ctx, "one", true)).Status == "logged_out", "logout status")
			count := func(schema, table string) int {
				var n int
				nativeMust(t, db.QueryRowContext(ctx, "SELECT COUNT(*) FROM "+schema+"."+table).Scan(&n))
				return n
			}
			for _, table := range []string{"whatsmeow_device", "whatsmeow_sessions"} {
				nativeCheck(t, count("wa_other", table) == map[bool]int{false: 0, true: 1}[tc.both], "wa_other rows in "+table)
				if tc.both {
					nativeCheck(t, count("public", table) == 0, "public rows cleared in "+table)
				}
			}
		})
	}
}

func nativeAssertArchive(t *testing.T, ctx context.Context, m *Manager, id, want string) {
	t.Helper()
	box := nativeResult[*Inbox](t)(m.InboxContext(ctx, id))
	page, err := box.ListMessagesContext(ctx, archiveTestChat, "", 10)
	nativeMust(t, err)
	if want == "" {
		nativeCheck(t, len(page.Messages) == 0, "clear only the target archive")
	} else {
		nativeCheck(t, len(page.Messages) == 1 && page.Messages[0].MessageID == want && page.Messages[0].Text == "synthetic "+want, "reopen exact archive row")
	}
}

func nativePreviousSQLite(t *testing.T, ctx context.Context, storage *databaseStorage, _ Config, dir string) {
	// Seed the previous worker's physical scope independently of the current
	// scoping helper. This v14 subset contains the persisted device and peer,
	// plus the chat settings table that later SQLStore upgrades alter.
	sum := sha256.Sum256([]byte(smokeNamespace + "\x00storage-test-whatsapp\x00session:one\x00device"))
	prefix := fmt.Sprintf("wa_%x_", sum[:16])
	db := databasestore.Open(storage.call, storage.db, "", storage.timeout, databasestore.SQLite)
	defer db.Close()
	ddl := `CREATE TABLE historical_whatsmeow_version(version INTEGER, compat INTEGER);
		INSERT INTO historical_whatsmeow_version VALUES (14, 8);
		CREATE TABLE historical_whatsmeow_device(jid TEXT PRIMARY KEY, lid TEXT, facebook_uuid uuid, registration_id BIGINT NOT NULL,
			noise_key bytea NOT NULL, identity_key bytea NOT NULL, signed_pre_key bytea NOT NULL, signed_pre_key_id INTEGER NOT NULL,
			signed_pre_key_sig bytea NOT NULL, adv_key bytea NOT NULL, adv_details bytea NOT NULL, adv_account_sig bytea NOT NULL,
			adv_account_sig_key bytea NOT NULL, adv_device_sig bytea NOT NULL, platform TEXT DEFAULT '', business_name TEXT DEFAULT '',
			push_name TEXT DEFAULT '', lid_migration_ts BIGINT NOT NULL DEFAULT 0);
		CREATE TABLE historical_whatsmeow_chat_settings(our_jid TEXT, chat_jid TEXT, muted_until BIGINT, pinned BOOLEAN, archived BOOLEAN, PRIMARY KEY(our_jid, chat_jid));
		CREATE TABLE historical_whatsmeow_sessions(our_jid TEXT, their_id TEXT, session bytea, PRIMARY KEY(our_jid,their_id),
			FOREIGN KEY(our_jid) REFERENCES historical_whatsmeow_device(jid) ON DELETE CASCADE ON UPDATE CASCADE);`
	_, err := db.ExecContext(ctx, strings.ReplaceAll(ddl, "historical_", prefix))
	nativeMust(t, err)
	const user = "15550000023"
	jid := types.NewJID(user, types.DefaultUserServer).String()
	_, err = db.ExecContext(ctx, "INSERT INTO "+prefix+"whatsmeow_device(jid, registration_id, noise_key, identity_key, signed_pre_key, signed_pre_key_id, signed_pre_key_sig, adv_key, adv_details, adv_account_sig, adv_account_sig_key, adv_device_sig) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
		jid, 42, nativeNoise[:], nativeIdentity[:], nativeIdentity[:], 1, bytes.Repeat([]byte{5}, 64), nativeIdentity[:], nativePeer, bytes.Repeat([]byte{2}, 64), bytes.Repeat([]byte{3}, 32), bytes.Repeat([]byte{4}, 64))
	nativeMust(t, err)
	_, err = db.ExecContext(ctx, "INSERT INTO "+prefix+"whatsmeow_sessions VALUES (?, ?, ?)", jid, nativeAddr, nativePeer)
	nativeMust(t, err)
	d := nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, dir), user, nativePeer)
	nativeCheck(t, d.CompanionMetaNonce == "", "upgrade adds companion metadata default")
	var version int
	nativeMust(t, db.QueryRowContext(ctx, "SELECT version FROM "+prefix+"whatsmeow_version").Scan(&version))
	nativeCheck(t, version == 16, "old SQLite scope upgraded in place")
	_, err = os.Stat(filepath.Join(dir, "device.db"))
	nativeCheck(t, os.IsNotExist(err), "no local database or migration was needed")
}

func nativeResumeMySQL(t *testing.T, ctx context.Context, storage *databaseStorage, _ Config, dir string) {
	const user = "15550000024"
	c := nativeOpen(t, ctx, storage, dir)
	nativeSeed(t, ctx, c, user, nativePeer)
	nativeMust(t, c.Close())
	db := nativeResult[*sql.DB](t)(storage.Open(ctx, dir, "device"))
	defer db.Close()
	for _, stmt := range []string{
		"UPDATE whatsmeow_version SET version=11",
		"ALTER TABLE whatsmeow_privacy_tokens DROP INDEX idx_whatsmeow_privacy_tokens_our_jid_timestamp",
		"ALTER TABLE whatsmeow_privacy_tokens DROP COLUMN sender_timestamp",
		"DROP TABLE whatsmeow_retry_buffer",
		"ALTER TABLE whatsmeow_chat_settings DROP COLUMN wasa_root_secret_id",
	} {
		_, err := db.ExecContext(ctx, stmt)
		nativeMust(t, err)
	}
	interrupted := *storage
	var didInterrupt bool
	interrupted.call = func(ctx context.Context, id string, payload any) (json.RawMessage, error) {
		out, err := storage.call(ctx, id, payload)
		request, _ := payload.(map[string]any)
		query, _ := request["sql"].(string)
		if id == "database::execute" && err == nil && strings.Contains(query, "ADD COLUMN sender_timestamp") {
			didInterrupt = true
			return nil, errors.New("synthetic interruption after MySQL committed DDL")
		}
		return out, err
	}
	c, err := openStoredDevice(ctx, dir, &interrupted)
	if c != nil {
		c.Close()
	}
	nativeCheck(t, err != nil && didInterrupt, "interrupt after committed MySQL DDL")
	var version int
	nativeMust(t, db.QueryRowContext(ctx, "SELECT version FROM whatsmeow_version").Scan(&version))
	nativeCheck(t, version == 11, "incomplete DDL keeps the previous version marker")
	_, prefix := databasestore.ConnectionScope(db)
	table := databasestore.MySQL.PhysicalName(prefix, "whatsmeow_privacy_tokens")
	index := databasestore.MySQL.PhysicalName(prefix, "idx_whatsmeow_privacy_tokens_our_jid_timestamp")
	const hasIndex = "SELECT EXISTS(SELECT 1 FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name=? AND index_name=?)"
	const hasColumn = "SELECT EXISTS(SELECT 1 FROM information_schema.columns WHERE table_schema=DATABASE() AND table_name=? AND column_name=?)"
	nativeCheck(t, archiveExists(t, ctx, db, hasColumn, table, "sender_timestamp") && !archiveExists(t, ctx, db, hasIndex, table, index), "only committed upgrade steps survived")
	d := nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, dir), user, nativePeer)
	nativeMust(t, db.QueryRowContext(ctx, "SELECT version FROM whatsmeow_version").Scan(&version))
	nativeCheck(t, version == 16 && archiveExists(t, ctx, db, hasIndex, table, index), "resume completes and stamps v16")
	chat := types.NewJID("15550001000", types.DefaultUserServer)
	nativeMust(t, d.ChatSettings.PutWASARootSecretID(ctx, chat, "recovered"))
	nativeCheck(t, nativeResult[string](t)(d.ChatSettings.GetWASARootSecretID(ctx, chat)) == "recovered", "resumed v16 field is writable")
	nativeMust(t, d.EventBuffer.AddOutgoingEvent(ctx, chat, "retry", "synthetic", nativePeer))
}

// Each group asserts method effects through the same pinned interfaces on all
// three backends. The method inventory makes a newly added interface method
// require an explicit test decision before upgrading the pin.
var nativeOperationInventory = []struct {
	name, methods string
	run           func(*testing.T, context.Context, *store.Device, func(*testing.T) *store.Device, *sql.DB)
}{
	{"sessions_identity_sender", "GetSession HasSession GetManySessions PutSession PutManySessions DeleteAllSessions DeleteSession MigratePNToLID PutIdentity DeleteAllIdentities DeleteIdentity IsTrustedIdentity PutSenderKey GetSenderKey", nativeSignalOperations},
	{"prekeys", "GetOrGenPreKeys GenOnePreKey GetPreKey RemovePreKey MarkPreKeysAsUploaded UploadedPreKeyCount", nativePreKeyOperations},
	{"app_state", "PutAppStateSyncKey GetAppStateSyncKey GetLatestAppStateSyncKeyID GetAllAppStateSyncKeys PutAppStateVersion GetAppStateVersion DeleteAppStateVersion PutAppStateMutationMACs DeleteAppStateMutationMACs GetAppStateMutationMAC", nativeAppStateOperations},
	{"contacts_and_settings", "PutPushName PutBusinessName PutContactName PutAllContactNames PutManyRedactedPhones GetContact GetAllContacts PutMutedUntil PutPinned PutArchived PutWASARootSecretID GetWASARootSecretID GetChatSettings", nativeContactOperations},
	{"lids_secrets_tokens_salt", "PutManyLIDMappings PutLIDMapping GetPNForLID GetLIDForPN GetManyLIDsForPNs PutMessageSecrets PutMessageSecret GetMessageSecret PutPrivacyTokens GetPrivacyToken DeleteExpiredPrivacyTokens PutNCTSalt GetNCTSalt DeleteNCTSalt", nativeAuxOperations},
	{"event_buffers", "GetBufferedEvent PutBufferedEvent DoDecryptionTxn ClearBufferedEventPlaintext DeleteOldBufferedHashes GetOutgoingEvent AddOutgoingEvent DeleteOldOutgoingEvents", nativeBufferOperations},
}

func nativeStoreOperations(t *testing.T, ctx context.Context, storage *databaseStorage, _ Config, dir string) {
	inventory := make(map[string]bool)
	for _, group := range nativeOperationInventory {
		for _, method := range strings.Fields(group.methods) {
			if inventory[method] {
				t.Fatalf("duplicate native operation: %s", method)
			}
			inventory[method] = true
		}
	}
	for method := range reflect.TypeFor[store.AllStores]().Methods() {
		if !inventory[method.Name] {
			t.Fatalf("add a behavioral check for pinned operation %s", method.Name)
		}
		delete(inventory, method.Name)
	}
	if len(inventory) != 0 {
		t.Fatalf("obsolete native operation inventory: %v", inventory)
	}
	const user = "15550000001"
	c := nativeOpen(t, ctx, storage, dir)
	d := nativeSeed(t, ctx, c, user, nativePeer)
	for _, group := range nativeOperationInventory {
		t.Run(group.name, func(t *testing.T) {
			db := nativeResult[*sql.DB](t)(storage.Open(ctx, dir, "device"))
			defer db.Close()
			reopen := func(t *testing.T) *store.Device {
				return nativeAssertKeys(t, ctx, nativeOpen(t, ctx, storage, dir), user, nativePeer)
			}
			group.run(t, ctx, d, reopen, db)
		})
	}
	jid := *d.ID
	nativeCheck(t, nativeResult[*store.Device](t)(c.GetDevice(ctx, jid)) != nil, "GetDevice by JID")
	nativeMust(t, d.Delete(ctx))
	nativeCheck(t, nativeResult[*store.Device](t)(c.GetDevice(ctx, jid)) == nil, "Device.Delete removes the stored device")
}

func nativeSignalOperations(t *testing.T, ctx context.Context, d *store.Device, reopen func(*testing.T) *store.Device, _ *sql.DB) {
	sessions, identities, sender := d.Sessions, d.Identities, d.SenderKeys
	pn := types.NewJID("15550001300", types.DefaultUserServer)
	lid := types.NewJID("41100", types.HiddenUserServer)
	pnAddr, lidAddr := pn.SignalAddressUser()+":1", lid.SignalAddressUser()+":1"
	alt := []byte{255, 0, 17}
	nativeMust(t, sessions.PutManySessions(ctx, map[string][]byte{pnAddr: nativePeer, lidAddr: alt, "drop:1": alt, "drop:2": nativePeer}))
	nativeMust(t, sessions.PutSession(ctx, pnAddr, alt))
	nativeCheck(t, nativeResult[bool](t)(sessions.HasSession(ctx, pnAddr)), "HasSession")
	many := nativeResult[map[string][]byte](t)(sessions.GetManySessions(ctx, []string{pnAddr, "drop:2", "missing"}))
	nativeCheck(t, len(many) == 3 && bytes.Equal(many[pnAddr], alt) && bytes.Equal(many["drop:2"], nativePeer) && many["missing"] == nil, "GetManySessions")
	nativeMust(t, sessions.DeleteSession(ctx, "drop:1"))
	nativeCheck(t, !nativeResult[bool](t)(sessions.HasSession(ctx, "drop:1")) && nativeResult[bool](t)(sessions.HasSession(ctx, "drop:2")), "DeleteSession targets one peer")
	nativeMust(t, sessions.DeleteAllSessions(ctx, "drop"))
	nativeCheck(t, !nativeResult[bool](t)(sessions.HasSession(ctx, "drop:2")), "DeleteAllSessions")

	a, b := [32]byte{0, 255, 10}, [32]byte{255, 0, 12}
	nativeMust(t, identities.PutIdentity(ctx, pnAddr, a))
	nativeMust(t, identities.PutIdentity(ctx, pnAddr, b))
	nativeMust(t, identities.PutIdentity(ctx, lidAddr, a))
	nativeCheck(t, !nativeResult[bool](t)(identities.IsTrustedIdentity(ctx, pnAddr, a)) && nativeResult[bool](t)(identities.IsTrustedIdentity(ctx, pnAddr, b)), "identity replacement")
	nativeMust(t, identities.PutIdentity(ctx, "remove:1", a))
	nativeMust(t, identities.PutIdentity(ctx, "remove:2", a))
	nativeMust(t, identities.DeleteIdentity(ctx, "remove:1"))
	nativeCheck(t, nativeResult[bool](t)(identities.IsTrustedIdentity(ctx, "remove:1", b)) && !nativeResult[bool](t)(identities.IsTrustedIdentity(ctx, "remove:2", b)), "DeleteIdentity targets one peer")
	nativeMust(t, identities.DeleteAllIdentities(ctx, "remove"))
	nativeCheck(t, nativeResult[bool](t)(identities.IsTrustedIdentity(ctx, "remove:2", b)), "DeleteAllIdentities")

	const group = "synthetic-group@g.us"
	nativeMust(t, sender.PutSenderKey(ctx, group, pnAddr, nativePeer))
	nativeMust(t, sender.PutSenderKey(ctx, group, pnAddr, alt))
	nativeMust(t, sender.PutSenderKey(ctx, group, lidAddr, nativePeer))
	nativeMust(t, sessions.MigratePNToLID(ctx, pn, lid))
	d = reopen(t)
	nativeCheck(t, bytes.Equal(nativeResult[[]byte](t)(d.Sessions.GetSession(ctx, lidAddr)), alt) && !nativeResult[bool](t)(d.Sessions.HasSession(ctx, pnAddr)), "PN session moved to LID")
	nativeCheck(t, nativeResult[bool](t)(d.Identities.IsTrustedIdentity(ctx, lidAddr, b)) && !nativeResult[bool](t)(d.Identities.IsTrustedIdentity(ctx, lidAddr, a)) && nativeResult[bool](t)(d.Identities.IsTrustedIdentity(ctx, pnAddr, a)), "PN identity moved to LID")
	nativeCheck(t, bytes.Equal(nativeResult[[]byte](t)(d.SenderKeys.GetSenderKey(ctx, group, lidAddr)), alt) && nativeResult[[]byte](t)(d.SenderKeys.GetSenderKey(ctx, group, pnAddr)) == nil, "PN sender key moved to LID")
}

func nativePreKeyOperations(t *testing.T, ctx context.Context, d *store.Device, reopen func(*testing.T) *store.Device, _ *sql.DB) {
	first := nativeResult[*keys.PreKey](t)(d.PreKeys.GenOnePreKey(ctx))
	nativeCheck(t, nativeResult[int](t)(d.PreKeys.UploadedPreKeyCount(ctx)) == 1, "generated uploaded prekey count")
	batch := nativeResult[[]*keys.PreKey](t)(d.PreKeys.GetOrGenPreKeys(ctx, 2))
	nativeCheck(t, len(batch) == 2 && batch[0].KeyID > first.KeyID && batch[1].KeyID > batch[0].KeyID, "generate unuploaded prekeys")
	d = reopen(t)
	stored := nativeResult[[]*keys.PreKey](t)(d.PreKeys.GetOrGenPreKeys(ctx, 2))
	loaded := nativeResult[*keys.PreKey](t)(d.PreKeys.GetPreKey(ctx, first.KeyID))
	nativeCheck(t, len(stored) == 2 && stored[0].KeyID == batch[0].KeyID && *stored[0].Priv == *batch[0].Priv && stored[1].KeyID == batch[1].KeyID && *stored[1].Priv == *batch[1].Priv, "reopen unuploaded prekeys")
	nativeCheck(t, loaded != nil && *loaded.Priv == *first.Priv, "prekey private bytes after reopen")
	nativeMust(t, d.PreKeys.MarkPreKeysAsUploaded(ctx, batch[0].KeyID))
	nativeCheck(t, nativeResult[int](t)(d.PreKeys.UploadedPreKeyCount(ctx)) == 2, "mark up to the supplied prekey ID")
	nativeMust(t, d.PreKeys.RemovePreKey(ctx, first.KeyID))
	nativeCheck(t, nativeResult[*keys.PreKey](t)(d.PreKeys.GetPreKey(ctx, first.KeyID)) == nil && nativeResult[int](t)(d.PreKeys.UploadedPreKeyCount(ctx)) == 1, "prekey consumption")
}

func nativeAppStateOperations(t *testing.T, ctx context.Context, d *store.Device, reopen func(*testing.T) *store.Device, _ *sql.DB) {
	id, older := []byte{0, 255, 1}, []byte{0, 255, 2}
	key := store.AppStateSyncKey{Data: nativePeer, Timestamp: 200, Fingerprint: []byte{255, 0, 40}}
	stale := store.AppStateSyncKey{Data: older, Timestamp: 100, Fingerprint: id}
	nativeMust(t, d.AppStateKeys.PutAppStateSyncKey(ctx, id, stale))
	nativeMust(t, d.AppStateKeys.PutAppStateSyncKey(ctx, id, key))
	nativeMust(t, d.AppStateKeys.PutAppStateSyncKey(ctx, id, stale))
	nativeMust(t, d.AppStateKeys.PutAppStateSyncKey(ctx, older, stale))
	const name = "regular"
	hash := [128]byte{255, 0, 23}
	version := uint64(1<<54 + 42)
	nativeMust(t, d.AppState.PutAppStateVersion(ctx, name, 1, [128]byte{}))
	nativeMust(t, d.AppState.PutAppStateVersion(ctx, name, version, hash))
	index := bytes.Repeat([]byte{0, 255}, 16)
	value := bytes.Repeat([]byte{255, 0}, 16)
	index2 := bytes.Repeat([]byte{45}, 32)
	nativeMust(t, d.AppState.PutAppStateMutationMACs(ctx, name, 1, []store.AppStateMutationMAC{{IndexMAC: index, ValueMAC: index}}))
	nativeMust(t, d.AppState.PutAppStateMutationMACs(ctx, name, version, []store.AppStateMutationMAC{{IndexMAC: index, ValueMAC: value}, {IndexMAC: index2, ValueMAC: value}}))
	d = reopen(t)
	got := nativeResult[*store.AppStateSyncKey](t)(d.AppStateKeys.GetAppStateSyncKey(ctx, id))
	nativeCheck(t, got != nil && got.Timestamp == key.Timestamp && bytes.Equal(got.Data, key.Data) && bytes.Equal(got.Fingerprint, key.Fingerprint), "newer app-state key wins")
	all := nativeResult[[]*store.AppStateSyncKey](t)(d.AppStateKeys.GetAllAppStateSyncKeys(ctx))
	nativeCheck(t, len(all) == 2 && bytes.Equal(all[0].Data, key.Data) && bytes.Equal(all[1].Data, stale.Data), "all app-state keys")
	nativeCheck(t, bytes.Equal(nativeResult[[]byte](t)(d.AppStateKeys.GetLatestAppStateSyncKeyID(ctx)), id), "latest app-state key ID")
	gotVersion, gotHash, err := d.AppState.GetAppStateVersion(ctx, name)
	nativeMust(t, err)
	nativeCheck(t, gotVersion == version && gotHash == hash, "app-state version and hash round-trip")
	nativeCheck(t, bytes.Equal(nativeResult[[]byte](t)(d.AppState.GetAppStateMutationMAC(ctx, name, index)), value), "latest mutation MAC")
	nativeMust(t, d.AppState.DeleteAppStateMutationMACs(ctx, name, [][]byte{index, index2}))
	nativeCheck(t, nativeResult[[]byte](t)(d.AppState.GetAppStateMutationMAC(ctx, name, index)) == nil, "delete all versions of named mutation MAC")
	nativeMust(t, d.AppState.PutAppStateMutationMACs(ctx, name, version, []store.AppStateMutationMAC{{IndexMAC: index, ValueMAC: value}}))
	nativeMust(t, d.AppState.DeleteAppStateVersion(ctx, name))
	gotVersion, gotHash, err = d.AppState.GetAppStateVersion(ctx, name)
	nativeMust(t, err)
	nativeCheck(t, gotVersion == 0 && gotHash == [128]byte{} && nativeResult[[]byte](t)(d.AppState.GetAppStateMutationMAC(ctx, name, index)) == nil, "version deletion cascades to mutation MACs")
}

func nativeContactOperations(t *testing.T, ctx context.Context, d *store.Device, reopen func(*testing.T) *store.Device, _ *sql.DB) {
	a := types.NewJID("15550001001", types.DefaultUserServer)
	b := types.NewJID("15550001002", types.DefaultUserServer)
	nativeMust(t, d.Contacts.PutContactName(ctx, a, "old", "Old Name"))
	nativeMust(t, d.Contacts.PutAllContactNames(ctx, []store.ContactEntry{{JID: a, FirstName: "new", FullName: "New Name"}, {JID: b, FirstName: "other"}}))
	changed, old, err := d.Contacts.PutPushName(ctx, a, "first push")
	nativeMust(t, err)
	nativeCheck(t, changed && old == "", "insert push name")
	changed, old, err = d.Contacts.PutPushName(ctx, a, "new push")
	nativeMust(t, err)
	nativeCheck(t, changed && old == "first push", "update push name")
	changed, old, err = d.Contacts.PutBusinessName(ctx, a, "first company")
	nativeMust(t, err)
	nativeCheck(t, changed && old == "", "insert business name")
	changed, old, err = d.Contacts.PutBusinessName(ctx, a, "new company")
	nativeMust(t, err)
	nativeCheck(t, changed && old == "first company", "update business name")
	nativeMust(t, d.Contacts.PutManyRedactedPhones(ctx, []store.RedactedPhoneEntry{{JID: a, RedactedPhone: "***1"}, {JID: b, RedactedPhone: "***2"}}))
	nativeMust(t, d.ChatSettings.PutMutedUntil(ctx, a, store.MutedForever))
	nativeMust(t, d.ChatSettings.PutPinned(ctx, a, true))
	nativeMust(t, d.ChatSettings.PutArchived(ctx, a, true))
	nativeMust(t, d.ChatSettings.PutWASARootSecretID(ctx, a, "old root"))
	nativeMust(t, d.ChatSettings.PutWASARootSecretID(ctx, a, "new root"))
	nativeMust(t, d.ChatSettings.PutPinned(ctx, a, false))
	d = reopen(t)
	contact := nativeResult[types.ContactInfo](t)(d.Contacts.GetContact(ctx, a))
	nativeCheck(t, contact.Found && contact.FirstName == "new" && contact.FullName == "New Name" && contact.PushName == "new push" && contact.BusinessName == "new company" && contact.RedactedPhone == "***1", "contact fields persisted independently")
	all := nativeResult[map[types.JID]types.ContactInfo](t)(d.Contacts.GetAllContacts(ctx))
	nativeCheck(t, len(all) == 2 && all[a] == contact && all[b].FirstName == "other" && all[b].RedactedPhone == "***2", "bulk contacts after reopen")
	settings := nativeResult[types.LocalChatSettings](t)(d.ChatSettings.GetChatSettings(ctx, a))
	nativeCheck(t, settings.Found && settings.MutedUntil == store.MutedForever && !settings.Pinned && settings.Archived, "chat settings persisted independently")
	nativeCheck(t, nativeResult[string](t)(d.ChatSettings.GetWASARootSecretID(ctx, a)) == "new root", "WASA root ID")
}

func nativeAuxOperations(t *testing.T, ctx context.Context, d *store.Device, reopen func(*testing.T) *store.Device, _ *sql.DB) {
	pn := types.NewJID("15550001101", types.DefaultUserServer)
	lid := types.NewJID("41201", types.HiddenUserServer)
	otherPN := types.NewJID("15550001102", types.DefaultUserServer)
	otherLID := types.NewJID("41202", types.HiddenUserServer)
	oldLID := types.NewJID("41203", types.HiddenUserServer)
	nativeMust(t, d.LIDs.PutLIDMapping(ctx, oldLID, pn))
	nativeMust(t, d.LIDs.PutManyLIDMappings(ctx, []store.LIDMapping{{LID: lid, PN: pn}, {LID: otherLID, PN: otherPN}}))
	d = reopen(t)
	nativeCheck(t, nativeResult[types.JID](t)(d.LIDs.GetPNForLID(ctx, oldLID)).IsEmpty(), "old LID removed on reassignment")
	mapped := nativeResult[map[types.JID]types.JID](t)(d.LIDs.GetManyLIDsForPNs(ctx, []types.JID{pn, otherPN}))
	nativeCheck(t, len(mapped) == 2 && mapped[pn] == lid && mapped[otherPN] == otherLID, "bulk LID lookup after reopen")
	d = reopen(t)
	nativeCheck(t, nativeResult[types.JID](t)(d.LIDs.GetLIDForPN(ctx, pn)) == lid && nativeResult[types.JID](t)(d.LIDs.GetPNForLID(ctx, otherLID)) == otherPN, "individual LID lookups after reopen")

	alt := []byte{255, 0, 49}
	nativeMust(t, d.MsgSecrets.PutMessageSecret(ctx, pn, otherPN, "msg-a", nativePeer))
	nativeMust(t, d.MsgSecrets.PutMessageSecrets(ctx, []store.MessageSecretInsert{{Chat: pn, Sender: otherPN, ID: "msg-a", Secret: alt}, {Chat: pn, Sender: otherPN, ID: "msg-b", Secret: alt}}))
	baseTime := time.Unix(200, 0)
	senderTime := time.Unix(100, 0)
	nativeMust(t, d.PrivacyTokens.PutPrivacyTokens(ctx, store.PrivacyToken{User: pn, Token: alt, Timestamp: baseTime, SenderTimestamp: senderTime}, store.PrivacyToken{User: otherPN, Token: alt, Timestamp: senderTime}))
	nativeMust(t, d.PrivacyTokens.PutPrivacyTokens(ctx, store.PrivacyToken{User: pn, Token: nativePeer, Timestamp: baseTime.Add(time.Second)}))
	nativeMust(t, d.PrivacyTokens.PutPrivacyTokens(ctx, store.PrivacyToken{User: pn, Token: alt, Timestamp: baseTime}))
	nativeMust(t, d.NCTSalt.PutNCTSalt(ctx, alt))
	nativeMust(t, d.NCTSalt.PutNCTSalt(ctx, nativePeer))
	d = reopen(t)
	secret, sender, err := d.MsgSecrets.GetMessageSecret(ctx, lid, otherLID, "msg-a")
	nativeMust(t, err)
	nativeCheck(t, bytes.Equal(secret, nativePeer) && sender == otherPN, "duplicate message secret does not overwrite; alternate JID resolves")
	secret, _, err = d.MsgSecrets.GetMessageSecret(ctx, pn, otherPN, "msg-b")
	nativeMust(t, err)
	nativeCheck(t, bytes.Equal(secret, alt), "bulk message secret persists")
	token := nativeResult[*store.PrivacyToken](t)(d.PrivacyTokens.GetPrivacyToken(ctx, lid))
	nativeCheck(t, token != nil && bytes.Equal(token.Token, nativePeer) && token.Timestamp.Equal(baseTime.Add(time.Second)) && token.SenderTimestamp.Equal(senderTime), "newer token wins and retains sender timestamp")
	nativeCheck(t, nativeResult[int64](t)(d.PrivacyTokens.DeleteExpiredPrivacyTokens(ctx, baseTime)) == 1 && nativeResult[*store.PrivacyToken](t)(d.PrivacyTokens.GetPrivacyToken(ctx, otherPN)) == nil, "expired token deleted")
	nativeCheck(t, bytes.Equal(nativeResult[[]byte](t)(d.NCTSalt.GetNCTSalt(ctx)), nativePeer), "NCT salt round-trip")
	nativeMust(t, d.NCTSalt.DeleteNCTSalt(ctx))
	nativeCheck(t, nativeResult[[]byte](t)(d.NCTSalt.GetNCTSalt(ctx)) == nil, "NCT salt deletion")
}

func nativeBufferOperations(t *testing.T, ctx context.Context, d *store.Device, reopen func(*testing.T) *store.Device, db *sql.DB) {
	hash, rolledBack := [32]byte{0, 255, 1}, [32]byte{0, 255, 2}
	when := time.Unix(42, 0)
	abort := errors.New("abort synthetic decryption")
	err := d.EventBuffer.DoDecryptionTxn(ctx, func(txctx context.Context) error {
		if err := d.EventBuffer.PutBufferedEvent(txctx, rolledBack, nativePeer, when); err != nil {
			return err
		}
		return abort
	})
	nativeCheck(t, errors.Is(err, abort) && nativeResult[*store.BufferedEvent](t)(d.EventBuffer.GetBufferedEvent(ctx, rolledBack)) == nil, "decryption transaction rolls back")
	nativeMust(t, d.EventBuffer.DoDecryptionTxn(ctx, func(txctx context.Context) error {
		return d.EventBuffer.PutBufferedEvent(txctx, hash, nativePeer, when)
	}))
	chat := types.NewJID("15550009999", types.DefaultUserServer)
	other := types.NewJID("41500", types.HiddenUserServer)
	nativeMust(t, d.EventBuffer.AddOutgoingEvent(ctx, chat, "retry", "old", []byte{255, 0, 2}))
	nativeMust(t, d.EventBuffer.AddOutgoingEvent(ctx, chat, "retry", "new", nativePeer))
	d = reopen(t)
	event := nativeResult[*store.BufferedEvent](t)(d.EventBuffer.GetBufferedEvent(ctx, hash))
	nativeCheck(t, event != nil && bytes.Equal(event.Plaintext, nativePeer) && event.ServerTime.Equal(when) && !event.InsertTime.IsZero(), "committed buffered event round-trip")
	nativeMust(t, d.EventBuffer.ClearBufferedEventPlaintext(ctx, hash))
	event = nativeResult[*store.BufferedEvent](t)(d.EventBuffer.GetBufferedEvent(ctx, hash))
	nativeCheck(t, event != nil && event.Plaintext == nil && event.ServerTime.Equal(when), "clear plaintext without clearing the hash")
	format, payload, err := d.EventBuffer.GetOutgoingEvent(ctx, other, chat, "retry")
	nativeMust(t, err)
	nativeCheck(t, format == "new" && bytes.Equal(payload, nativePeer), "replaced retry event via alternate chat")
	for _, stmt := range []string{"UPDATE whatsmeow_event_buffer SET insert_timestamp=0", "UPDATE whatsmeow_retry_buffer SET timestamp=0"} {
		_, err := db.ExecContext(ctx, stmt)
		nativeMust(t, err)
	}
	nativeMust(t, d.EventBuffer.DeleteOldBufferedHashes(ctx))
	nativeMust(t, d.EventBuffer.DeleteOldOutgoingEvents(ctx))
	_, _, err = d.EventBuffer.GetOutgoingEvent(ctx, chat, other, "retry")
	nativeCheck(t, errors.Is(err, sql.ErrNoRows) && nativeResult[*store.BufferedEvent](t)(d.EventBuffer.GetBufferedEvent(ctx, hash)) == nil, "expired buffer entries deleted")
}
