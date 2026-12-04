// Package mysqlstore provides the native MySQL schema and statements for the
// pinned whatsmeow SQLStore (1fbae988179a, schema v16). It uses only the remote
// database worker; SQLStore retains the device and transaction semantics.
package mysqlstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"

	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
	"go.mau.fi/whatsmeow/store/sqlstore"
	waLog "go.mau.fi/whatsmeow/util/log"
)

const schemaVersion = 16

func Open(ctx context.Context, db *sql.DB) (*sqlstore.Container, error) {
	if err := upgrade(ctx, db); err != nil {
		return nil, fmt.Errorf("upgrade native MySQL store: %w", err)
	}
	adapted, err := databasestore.WithStatementAdapter(db, statement)
	if err != nil {
		return nil, err
	}
	// Use the non-SQLite parameter form for the library's bulk operations.
	// Do not call SQLStore.Upgrade; MySQL DDL commits implicitly, and must be
	// reconciled against the catalog before recording a new schema version.
	return sqlstore.NewWithDB(adapted, "postgres", waLog.Noop), nil
}

const tableOptions = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin"

// Keys are binary for byte-exact comparisons and are sized to fit InnoDB's
// composite-index limit. Unindexed variable credentials and payloads are blobs.
const deviceFK = ", FOREIGN KEY (our_jid) REFERENCES whatsmeow_device(jid) ON DELETE CASCADE ON UPDATE CASCADE"
const jidFK = ", FOREIGN KEY (jid) REFERENCES whatsmeow_device(jid) ON DELETE CASCADE ON UPDATE CASCADE"

type schemaTable struct{ name, columns string }

var schemaTables = []schemaTable{
	{"whatsmeow_device", `jid VARBINARY(512) PRIMARY KEY, lid VARBINARY(512), facebook_uuid CHAR(36),
		registration_id BIGINT NOT NULL CHECK (registration_id >= 0 AND registration_id < 4294967296),
		noise_key VARBINARY(32) NOT NULL CHECK (length(noise_key)=32),
		identity_key VARBINARY(32) NOT NULL CHECK (length(identity_key)=32),
		signed_pre_key VARBINARY(32) NOT NULL CHECK (length(signed_pre_key)=32),
		signed_pre_key_id INT NOT NULL CHECK (signed_pre_key_id >= 0 AND signed_pre_key_id < 16777216),
		signed_pre_key_sig VARBINARY(64) NOT NULL CHECK (length(signed_pre_key_sig)=64),
		adv_key LONGBLOB NOT NULL, adv_details LONGBLOB NOT NULL,
		adv_account_sig VARBINARY(64) NOT NULL CHECK (length(adv_account_sig)=64),
		adv_account_sig_key VARBINARY(32) NOT NULL CHECK (length(adv_account_sig_key)=32),
		adv_device_sig VARBINARY(64) NOT NULL CHECK (length(adv_device_sig)=64),
		platform TEXT NOT NULL DEFAULT (''), business_name TEXT NOT NULL DEFAULT (''), push_name TEXT NOT NULL DEFAULT (''),
		lid_migration_ts BIGINT NOT NULL DEFAULT 0, companion_meta_nonce TEXT NOT NULL DEFAULT ('')`},
	{"whatsmeow_identity_keys", `our_jid VARBINARY(512), their_id VARBINARY(512),
		identity VARBINARY(32) NOT NULL CHECK (length(identity)=32), PRIMARY KEY (our_jid, their_id)` + deviceFK},
	{"whatsmeow_pre_keys", "jid VARBINARY(512), key_id INT CHECK (key_id >= 0 AND key_id < 16777216), " +
		"`key` VARBINARY(32) NOT NULL CHECK (length(`key`)=32), uploaded BOOLEAN NOT NULL, PRIMARY KEY (jid, key_id)" + jidFK},
	{"whatsmeow_sessions", `our_jid VARBINARY(512), their_id VARBINARY(512), session LONGBLOB,
		PRIMARY KEY (our_jid, their_id)` + deviceFK},
	{"whatsmeow_sender_keys", `our_jid VARBINARY(512), chat_id VARBINARY(512), sender_id VARBINARY(512),
		sender_key LONGBLOB NOT NULL, PRIMARY KEY (our_jid, chat_id, sender_id)` + deviceFK},
	{"whatsmeow_app_state_sync_keys", `jid VARBINARY(512), key_id VARBINARY(512), key_data LONGBLOB NOT NULL,
		timestamp BIGINT NOT NULL, fingerprint LONGBLOB NOT NULL, PRIMARY KEY (jid, key_id)` + jidFK},
	{"whatsmeow_app_state_version", `jid VARBINARY(512), name VARBINARY(512), version BIGINT NOT NULL,
		hash VARBINARY(128) NOT NULL CHECK (length(hash)=128), PRIMARY KEY (jid, name)` + jidFK},
	{"whatsmeow_app_state_mutation_macs", `jid VARBINARY(512), name VARBINARY(512), version BIGINT,
		index_mac VARBINARY(32) CHECK (length(index_mac)=32), value_mac VARBINARY(32) NOT NULL CHECK (length(value_mac)=32),
		PRIMARY KEY (jid, name, version, index_mac), FOREIGN KEY (jid, name)
		REFERENCES whatsmeow_app_state_version(jid, name) ON DELETE CASCADE ON UPDATE CASCADE`},
	{"whatsmeow_contacts", `our_jid VARBINARY(512), their_jid VARBINARY(512), first_name TEXT, full_name TEXT,
		push_name TEXT, business_name TEXT, redacted_phone TEXT, PRIMARY KEY (our_jid, their_jid)` + deviceFK},
	{"whatsmeow_chat_settings", `our_jid VARBINARY(512), chat_jid VARBINARY(512), muted_until BIGINT NOT NULL DEFAULT 0,
		pinned BOOLEAN NOT NULL DEFAULT false, archived BOOLEAN NOT NULL DEFAULT false,
		wasa_root_secret_id TEXT NOT NULL DEFAULT (''), PRIMARY KEY (our_jid, chat_jid)` + deviceFK},
	{"whatsmeow_message_secrets", "our_jid VARBINARY(512), chat_jid VARBINARY(512), sender_jid VARBINARY(512), " +
		"message_id VARBINARY(512), `key` LONGBLOB NOT NULL, PRIMARY KEY (our_jid, chat_jid, sender_jid, message_id)" + deviceFK},
	{"whatsmeow_privacy_tokens", `our_jid VARBINARY(512), their_jid VARBINARY(512), token LONGBLOB NOT NULL,
		timestamp BIGINT NOT NULL, sender_timestamp BIGINT, PRIMARY KEY (our_jid, their_jid)`},
	{"whatsmeow_nct_salt", `our_jid VARBINARY(512) PRIMARY KEY, salt LONGBLOB NOT NULL` + deviceFK},
	{"whatsmeow_lid_map", `lid VARBINARY(512) PRIMARY KEY, pn VARBINARY(512) UNIQUE NOT NULL`},
	{"whatsmeow_event_buffer", `our_jid VARBINARY(512), ciphertext_hash VARBINARY(32) NOT NULL CHECK (length(ciphertext_hash)=32),
		plaintext LONGBLOB, server_timestamp BIGINT NOT NULL, insert_timestamp BIGINT NOT NULL,
		PRIMARY KEY (our_jid, ciphertext_hash)` + deviceFK},
	{"whatsmeow_retry_buffer", `our_jid VARBINARY(512), chat_jid VARBINARY(512), message_id VARBINARY(512),
		format TEXT NOT NULL, plaintext LONGBLOB NOT NULL, timestamp BIGINT NOT NULL,
		PRIMARY KEY (our_jid, chat_jid, message_id)` + deviceFK},
}

// Additive changes to existing tables in the pinned upgrade history. Tables
// themselves can be created at their newest shape, which is atomic per table.
var addedColumns = []struct{ table, name, definition string }{
	{"whatsmeow_device", "facebook_uuid", "CHAR(36)"},
	{"whatsmeow_device", "lid", "VARBINARY(512)"},
	{"whatsmeow_device", "lid_migration_ts", "BIGINT NOT NULL DEFAULT 0"},
	{"whatsmeow_contacts", "redacted_phone", "TEXT"},
	{"whatsmeow_privacy_tokens", "sender_timestamp", "BIGINT"},
	{"whatsmeow_device", "companion_meta_nonce", "TEXT NOT NULL DEFAULT ('')"},
	{"whatsmeow_chat_settings", "wasa_root_secret_id", "TEXT NOT NULL DEFAULT ('')"},
}

var indexes = []struct{ table, name string }{
	{"whatsmeow_privacy_tokens", "idx_whatsmeow_privacy_tokens_our_jid_timestamp"},
	{"whatsmeow_retry_buffer", "whatsmeow_retry_buffer_timestamp_idx"},
}

const hasTable = "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=DATABASE() AND table_type='BASE TABLE' AND table_name=?)"
const hasColumn = "SELECT EXISTS(SELECT 1 FROM information_schema.columns WHERE table_schema=DATABASE() AND table_name=? AND column_name=?)"
const hasIndex = "SELECT EXISTS(SELECT 1 FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name=? AND index_name=?)"

func upgrade(ctx context.Context, db *sql.DB) error {
	dialect, prefix := databasestore.ConnectionScope(db)
	if dialect != databasestore.MySQL {
		return errors.New("expected a MySQL connection")
	}
	physical := func(name string) string { return dialect.PhysicalName(prefix, name) }
	exists := func(query string, args ...any) (bool, error) {
		var ok bool
		err := db.QueryRowContext(ctx, query, args...).Scan(&ok)
		return ok, err
	}
	if _, err := db.ExecContext(ctx, "CREATE TABLE IF NOT EXISTS whatsmeow_version (version INT NOT NULL, compat INT)"+tableOptions); err != nil {
		return err
	}
	if ok, err := exists(hasColumn, physical("whatsmeow_version"), "compat"); err != nil {
		return err
	} else if !ok {
		if _, err := db.ExecContext(ctx, "ALTER TABLE whatsmeow_version ADD COLUMN compat INT"); err != nil {
			return err
		}
	}
	var version int
	var compat sql.NullInt64
	err := db.QueryRowContext(ctx, "SELECT version, compat FROM whatsmeow_version LIMIT 1").Scan(&version, &compat)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	if version < 0 || version > schemaVersion || compat.Int64 > schemaVersion {
		return errors.New("unsupported native MySQL schema version")
	}
	// DDL can survive an error or lost acknowledgement. Check each object,
	// rather than assuming a previous attempt completed the whole upgrade.
	for _, table := range schemaTables {
		if ok, err := exists(hasTable, physical(table.name)); err != nil {
			return err
		} else if !ok {
			if _, err := db.ExecContext(ctx, "CREATE TABLE IF NOT EXISTS "+table.name+" ("+table.columns+")"+tableOptions); err != nil {
				return fmt.Errorf("create %s: %w", table.name, err)
			}
		}
	}
	for _, col := range addedColumns {
		if ok, err := exists(hasColumn, physical(col.table), col.name); err != nil {
			return err
		} else if !ok {
			if _, err := db.ExecContext(ctx, "ALTER TABLE "+col.table+" ADD COLUMN "+col.name+" "+col.definition); err != nil {
				return err
			}
		}
	}
	for _, index := range indexes {
		if ok, err := exists(hasIndex, physical(index.table), physical(index.name)); err != nil {
			return err
		} else if !ok {
			if _, err := db.ExecContext(ctx, "CREATE INDEX "+index.name+" ON "+index.table+" (our_jid, timestamp)"); err != nil {
				return err
			}
		}
	}
	if version == schemaVersion {
		return nil
	}
	// Keep the pre-v5 JID conversion and the version marker transactional.
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if version < 5 {
		if _, err := tx.ExecContext(ctx, `UPDATE whatsmeow_device SET jid=REPLACE(jid, '.0', '') WHERE jid LIKE '%.0%'`); err != nil {
			return err
		}
	}
	if _, err := tx.ExecContext(ctx, "DELETE FROM whatsmeow_version"); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, "INSERT INTO whatsmeow_version (version, compat) VALUES (?, ?)", schemaVersion, 8); err != nil {
		return err
	}
	return tx.Commit()
}
