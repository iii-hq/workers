package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
)

func TestMain(m *testing.M) {
	// macOS keeps its temp dir under /var, a symlink, and the inbox refuses any
	// symlink in its path; resolve it once so every t.TempDir() is accepted.
	if dir, err := filepath.EvalSymlinks(os.TempDir()); err == nil {
		os.Setenv("TMPDIR", dir)
	}
	os.Exit(m.Run())
}

func captureStartupLog(t *testing.T) *bytes.Buffer {
	t.Helper()
	var output bytes.Buffer
	original := log.Writer()
	log.SetOutput(&output)
	t.Cleanup(func() { log.SetOutput(original) })
	return &output
}

func TestAcquireManagerWaitsForDataDirRelease(t *testing.T) {
	output := captureStartupLog(t)
	holder, _ := testSessionManager(t)
	cfg := holder.Config()
	type result struct {
		manager *Manager
		err     error
	}
	done := make(chan result, 1)
	go func() {
		manager, err := acquireManager(context.Background(), cfg, localStorage{}, 5*time.Second, 5*time.Millisecond)
		done <- result{manager, err}
	}()
	select {
	case got := <-done:
		if got.manager != nil {
			got.manager.Shutdown(context.Background())
		}
		t.Fatalf("returned while data_dir was held: %v", got.err)
	case <-time.After(50 * time.Millisecond):
	}
	if err := holder.Shutdown(context.Background()); err != nil {
		t.Fatal(err)
	}
	select {
	case got := <-done:
		if got.err != nil {
			t.Fatal(got.err)
		}
		defer got.manager.Shutdown(context.Background())
		if _, err := got.manager.session("test"); err != nil {
			t.Fatalf("existing session not loaded: %v", err)
		}
		if _, err := got.manager.Create("second"); err != nil {
			t.Fatalf("manager does not work: %v", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("did not return after data_dir was released")
	}
	logged := output.String()
	if strings.Count(logged, "data_dir is in use by another WhatsApp Go worker; waiting up to 5s for it to stop") != 1 || strings.Count(logged, "data_dir released after ") != 1 || strings.Contains(logged, cfg.DataDir) {
		t.Fatalf("unexpected startup log: %q", logged)
	}
}

func TestAcquireManagerFailsWhenDataDirStaysInUse(t *testing.T) {
	output := captureStartupLog(t)
	holder, _ := testSessionManager(t)
	cfg := holder.Config()
	if _, err := newTestManager(cfg); err != errDataDirInUse {
		t.Fatalf("NewManager: %v", err)
	}
	started := time.Now()
	manager, err := acquireManager(context.Background(), cfg, localStorage{}, 40*time.Millisecond, 5*time.Millisecond)
	if manager != nil {
		manager.Shutdown(context.Background())
	}
	if !errors.Is(err, errDataDirInUse) || err.Error() != "data_dir is already in use by another WhatsApp Go worker" {
		t.Fatalf("acquire: %v", err)
	}
	if waited := time.Since(started); waited < 40*time.Millisecond || waited > 3*time.Second {
		t.Fatalf("waited %s for a 40ms limit", waited)
	}
	if logged := output.String(); strings.Count(logged, "waiting up to 40ms for it to stop") != 1 || strings.Contains(logged, "released") || strings.Contains(logged, cfg.DataDir) {
		t.Fatalf("unexpected startup log: %q", logged)
	}
}

func TestAcquireManagerStopsCleanlyWhenContextEnds(t *testing.T) {
	output := captureStartupLog(t)
	holder, _ := testSessionManager(t)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	time.AfterFunc(20*time.Millisecond, cancel)
	started := time.Now()
	manager, err := acquireManager(ctx, holder.Config(), localStorage{}, 5*time.Second, 5*time.Second)
	if manager != nil {
		manager.Shutdown(context.Background())
	}
	if !errors.Is(err, context.Canceled) || time.Since(started) > 3*time.Second {
		t.Fatalf("acquire: %v after %s", err, time.Since(started))
	}
	if err = startupError(ctx, err); err != nil {
		t.Fatalf("stop while waiting reported as a failure: %v", err)
	}
	if startupError(ctx, errDataDirInUse) != errDataDirInUse || startupError(context.Background(), context.Canceled) != context.Canceled {
		t.Fatal("startup failure reported as a clean stop")
	}
	output.Reset()
	if _, err = acquireManager(ctx, holder.Config(), localStorage{}, 5*time.Second, 5*time.Second); !errors.Is(err, context.Canceled) || output.Len() != 0 {
		t.Fatalf("acquire after the stop: %v, log %q", err, output.String())
	}
}

func TestAcquireManagerLogsNothingForFreeDataDir(t *testing.T) {
	output := captureStartupLog(t)
	cfg := DefaultConfig()
	cfg.DataDir = filepath.Join(t.TempDir(), "sessions")
	manager, err := acquireManager(context.Background(), cfg, localStorage{}, 5*time.Second, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer manager.Shutdown(context.Background())
	if output.Len() != 0 {
		t.Fatalf("unexpected startup log: %q", output.String())
	}
}

func TestAcquireManagerReturnsOtherErrorsAtOnce(t *testing.T) {
	output := captureStartupLog(t)
	invalid := DefaultConfig()
	invalid.DataDir = filepath.Join(t.TempDir(), "sessions")
	invalid.MaxEvents = 0
	unsafe := DefaultConfig()
	unsafe.DataDir = filepath.Join(t.TempDir(), "sessions")
	if err := os.MkdirAll(filepath.Join(unsafe.DataDir, ".worker.lock"), 0700); err != nil {
		t.Fatal(err)
	}
	for _, cfg := range []Config{invalid, unsafe} {
		_, want := newTestManager(cfg)
		started := time.Now()
		manager, err := acquireManager(context.Background(), cfg, localStorage{}, 5*time.Second, 5*time.Second)
		if manager != nil {
			manager.Shutdown(context.Background())
		}
		if want == nil || err == nil || err.Error() != want.Error() || errors.Is(err, errDataDirInUse) {
			t.Fatalf("acquire: %v, want %v", err, want)
		}
		if waited := time.Since(started); waited > 3*time.Second {
			t.Fatalf("waited %s on an error that is not the lock", waited)
		}
	}
	if output.Len() != 0 {
		t.Fatalf("unexpected startup log: %q", output.String())
	}
}

func TestStartupDatabaseCheckRetriesOnlyWhileUnavailable(t *testing.T) {
	unavailable := fmt.Errorf("%w: database worker request failed", databasestore.ErrUnavailable)
	t.Run("recovers", func(t *testing.T) {
		output := captureStartupLog(t)
		want, attempts, started := &databaseStorage{}, 0, time.Now()
		got, err := retryDatabaseStorage(context.Background(), func(context.Context) (*databaseStorage, error) {
			if attempts++; attempts < 3 {
				return nil, unavailable
			}
			return want, nil
		}, 5*time.Second, 20*time.Millisecond, time.Second)
		if err != nil || got != want || attempts != 3 {
			t.Fatalf("retry = (%v, %v) after %d attempts", got, err, attempts)
		}
		// 20ms, then doubled to 40ms.
		if waited := time.Since(started); waited < 60*time.Millisecond || waited > 3*time.Second {
			t.Fatalf("waited %s between three attempts", waited)
		}
		if logged := output.String(); strings.Count(logged, "configured WhatsApp database is unavailable; retrying for up to 5s") != 1 || strings.Contains(logged, "request failed") {
			t.Fatalf("unexpected startup log: %q", logged)
		}
	})
	t.Run("configuration", func(t *testing.T) {
		output := captureStartupLog(t)
		configuration, attempts := fmt.Errorf("%w: named connection is missing", databasestore.ErrConfiguration), 0
		got, err := retryDatabaseStorage(context.Background(), func(context.Context) (*databaseStorage, error) {
			attempts++
			return nil, configuration
		}, 5*time.Second, 5*time.Second, 5*time.Second)
		if err != configuration || got != nil || attempts != 1 || output.Len() != 0 {
			t.Fatalf("retry = (%v, %v) after %d attempts, log %q", got, err, attempts, output.String())
		}
	})
	t.Run("budget", func(t *testing.T) {
		captureStartupLog(t)
		attempts, started := 0, time.Now()
		got, err := retryDatabaseStorage(context.Background(), func(context.Context) (*databaseStorage, error) {
			attempts++
			return nil, unavailable
		}, 400*time.Millisecond, time.Millisecond, 2*time.Millisecond)
		// Uncapped doubling fits about 10 attempts in this budget.
		if err != unavailable || !errors.Is(err, databasestore.ErrUnavailable) || got != nil || attempts < 20 {
			t.Fatalf("retry = (%v, %v) after %d attempts", got, err, attempts)
		}
		if waited := time.Since(started); waited < 400*time.Millisecond || waited > 3*time.Second {
			t.Fatalf("waited %s for a 400ms budget", waited)
		}
	})
	t.Run("cancelled", func(t *testing.T) {
		output := captureStartupLog(t)
		ctx, cancel := context.WithCancel(context.Background())
		defer cancel()
		attempts, started := 0, time.Now()
		got, err := retryDatabaseStorage(ctx, func(context.Context) (*databaseStorage, error) {
			attempts++
			cancel()
			return nil, unavailable
		}, 5*time.Second, 5*time.Second, 5*time.Second)
		if !errors.Is(err, context.Canceled) || got != nil || attempts != 1 || time.Since(started) > 3*time.Second || output.Len() != 0 {
			t.Fatalf("retry = (%v, %v) after %d attempts and %s, log %q", got, err, attempts, time.Since(started), output.String())
		}
		if startupError(ctx, err) != nil {
			t.Fatal("stop while retrying reported as a failure")
		}
	})
}
