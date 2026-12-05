package main

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"path/filepath"
	"strings"
	"time"

	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
)

type storageBackend interface {
	Open(context.Context, string, string) (*sql.DB, error)
	ClearDevice(context.Context, string) error
}
type databaseStorage struct {
	call                          databasestore.Call
	db, root, namespace, configID string
	timeout                       time.Duration
	dialect                       databasestore.Dialect
}

func databaseCall(client *iii.Client, namespace string, timeout time.Duration) databasestore.Call {
	return func(ctx context.Context, id string, value any) (json.RawMessage, error) {
		payload, err := json.Marshal(value)
		if err != nil {
			return nil, errors.New("invalid database request")
		}
		return client.Call(ctx, iii.CallRequest{FunctionID: id, Namespace: namespace, Payload: payload, Timeout: timeout})
	}
}
func newDatabaseStorage(ctx context.Context, client *iii.Client, config Config) (*databaseStorage, error) {
	namespace := config.Database.Namespace
	if namespace == "" {
		namespace = Namespace()
	}
	timeout := time.Duration(config.OperationTimeoutSecs) * time.Second
	call := databaseCall(client, namespace, timeout)
	dialect, err := databasestore.Discover(ctx, call, config.Database.Name, timeout)
	if err != nil {
		return nil, err
	}
	return &databaseStorage{call: call, db: config.Database.Name, root: config.DataDir, namespace: Namespace(), configID: ConfigID(), timeout: timeout, dialect: dialect}, nil
}
func (s *databaseStorage) prefix(dir, kind string) (string, error) {
	rel, err := filepath.Rel(s.root, dir)
	if err != nil || rel == "." || strings.HasPrefix(rel, "..") || filepath.IsAbs(rel) {
		return "", errors.New("storage path is outside data_dir")
	}
	parts := strings.Split(filepath.ToSlash(rel), "/")
	scope := ""
	if len(parts) == 1 && validSessionID(parts[0]) == nil {
		scope = "session:" + parts[0]
	}
	if len(parts) == 2 && parts[0] == ".cloud" && parts[1] != "" && strings.Trim(parts[1], "0123456789") == "" && kind == "inbox" {
		scope = "cloud:" + parts[1]
	}
	if scope == "" || (kind != "inbox" && kind != "device") {
		return "", errors.New("invalid storage scope")
	}
	return databasestore.Prefix(s.namespace, s.configID, scope, kind), nil
}
func (s *databaseStorage) Open(ctx context.Context, dir, kind string) (*sql.DB, error) {
	prefix, err := s.prefix(dir, kind)
	if err != nil {
		return nil, err
	}
	if err = privateInboxDirectory(dir); err != nil {
		return nil, err
	}
	db := databasestore.Open(s.call, s.db, prefix, s.timeout, s.dialect)
	if err = databasestore.CheckLegacy(ctx, db, filepath.Join(dir, kind+".db")); err != nil {
		db.Close()
		if s.dialect != databasestore.SQLite {
			return nil, legacyServerError{err}
		}
		return nil, err
	}
	if s.dialect != databasestore.SQLite {
		return db, nil
	}
	// These statements target the database worker's single SQLite connection.
	if _, err = db.ExecContext(ctx, "PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000; PRAGMA secure_delete=ON"); err != nil {
		db.Close()
		return nil, err
	}
	var probe string
	if err = db.QueryRowContext(ctx, "SELECT hex(unhex(?))", "00FF").Scan(&probe); err != nil || probe != "00FF" {
		db.Close()
		return nil, errors.New("database worker requires SQLite 3.41 or later with unhex support")
	}
	return db, nil
}

// legacyServerError marks a store refused because a legacy SQLite file remains
// beside a PostgreSQL or MySQL connection. Its message is the refusal itself.
type legacyServerError struct{ err error }

func (e legacyServerError) Error() string { return e.err.Error() }

// clearRefusedArchive deletes the server archive rows of a session whose
// legacy inbox.db keeps the archive itself refused. The legacy file is not
// read or changed, and the handle is closed before returning.
func (s *databaseStorage) clearRefusedArchive(ctx context.Context, dir string) error {
	if s.dialect == databasestore.SQLite {
		return errors.New("a refused archive can only be cleared on a server connection")
	}
	prefix, err := s.prefix(dir, "inbox")
	if err != nil {
		return err
	}
	// Every row is deleted next, so the widest retention limit trims nothing.
	box, err := initializeInboxContext(ctx, databasestore.Open(s.call, s.db, prefix, s.timeout, s.dialect), 100000)
	if err != nil {
		return err
	}
	return errors.Join(box.ClearContext(ctx), box.Close())
}
