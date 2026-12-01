package databasestore

import (
	"context"
	"database/sql"
)

// The pinned server stores have these tables. Keep children before parents,
// including independent tables that are not cleared by a device FK cascade.
var deviceCleanupOrder = [...]string{
	"whatsmeow_app_state_mutation_macs",
	"whatsmeow_app_state_version",
	"whatsmeow_app_state_sync_keys",
	"whatsmeow_chat_settings",
	"whatsmeow_contacts",
	"whatsmeow_event_buffer",
	"whatsmeow_identity_keys",
	"whatsmeow_lid_map",
	"whatsmeow_message_secrets",
	"whatsmeow_nct_salt",
	"whatsmeow_pre_keys",
	"whatsmeow_privacy_tokens",
	"whatsmeow_retry_buffer",
	"whatsmeow_sender_keys",
	"whatsmeow_sessions",
	"whatsmeow_device",
}

// ClearDeviceRows does not open or initialize a device. A session that has
// never paired may have no native tables, or only an interrupted setup.
func ClearDeviceRows(ctx context.Context, db *sql.DB) error {
	dialect, prefix := ConnectionScope(db)
	if dialect == SQLite {
		return Clear(ctx, db, prefix, "whatsmeow_")
	}
	catalog := "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name=?)"
	if dialect == MySQL {
		catalog = "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=DATABASE() AND table_type='BASE TABLE' AND table_name=?)"
	}
	var tables []string
	for _, table := range deviceCleanupOrder {
		var exists bool
		if err := db.QueryRowContext(ctx, catalog, dialect.PhysicalName(prefix, table)).Scan(&exists); err != nil {
			return err
		}
		if exists {
			tables = append(tables, table)
		}
	}
	if len(tables) == 0 {
		return nil
	}
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, table := range tables {
		if _, err := tx.ExecContext(ctx, "DELETE FROM "+table); err != nil {
			return err
		}
	}
	return tx.Commit()
}
