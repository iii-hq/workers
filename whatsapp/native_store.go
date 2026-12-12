package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"

	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
	"github.com/iii-hq/workers/whatsapp/internal/mysqlstore"
	"go.mau.fi/whatsmeow/store/sqlstore"
	waLog "go.mau.fi/whatsmeow/util/log"
)

func openStoredDevice(ctx context.Context, dir string, storage storageBackend) (*sqlstore.Container, error) {
	db, err := storage.Open(ctx, dir, "device")
	if err != nil {
		return nil, err
	}
	dialect, _ := databasestore.ConnectionScope(db)
	if dialect == databasestore.MySQL {
		defer db.Close()
		return mysqlstore.Open(ctx, db)
	}
	sqlDialect := "sqlite3"
	if dialect == databasestore.Postgres {
		sqlDialect = "postgres"
	}
	container := sqlstore.NewWithDB(db, sqlDialect, waLog.Noop)
	if err := container.Upgrade(ctx); err != nil {
		container.Close()
		return nil, err
	}
	return container, nil
}

func (s *databaseStorage) ClearDevice(ctx context.Context, dir string) error {
	prefix, err := s.prefix(dir, "device")
	if err != nil {
		return err
	}
	db := databasestore.Open(s.call, s.db, prefix, s.timeout, s.dialect)
	defer db.Close()
	if s.dialect != databasestore.SQLite {
		// A legacy file left by an earlier SQLite migration does not hold
		// this connection's credentials and stays untouched; its rows here are
		// cleared all the same.
		return databasestore.ClearDeviceRows(ctx, db)
	}

	// Only SQLite can own a migrated local credential backup. Validate every
	// path as a regular file before any row is deleted; never follow symlinks.
	var backups []string
	for _, suffix := range []string{"", "-journal", "-wal", "-shm"} {
		path := filepath.Join(dir, "device.db") + suffix
		if _, err := os.Lstat(path); os.IsNotExist(err) {
			continue
		} else if err != nil {
			return errors.New("cannot inspect legacy credential backup")
		}
		if err := regularPrivateFile(path); err != nil {
			return err
		}
		backups = append(backups, path)
	}
	if err := databasestore.CheckLegacy(ctx, db, filepath.Join(dir, "device.db")); err != nil {
		return err
	}
	if err := databasestore.ClearDeviceRows(ctx, db); err != nil {
		return err
	}
	for _, path := range backups {
		if err := os.Remove(path); err != nil {
			return errors.New("cannot remove legacy credential backup")
		}
	}
	return nil
}
