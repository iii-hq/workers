package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"log"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
	"go.mau.fi/whatsmeow/proto/waCompanionReg"
	"go.mau.fi/whatsmeow/store"
)

var version = "0.1.0"

const whatsmeowRevision = "1fbae988179a"

const (
	dataDirWaitLimit      = 10 * time.Minute
	dataDirWaitInterval   = time.Second
	databaseRetryBudget   = time.Minute
	databaseRetryDelay    = time.Second
	databaseRetryMaxDelay = 5 * time.Second
)

func main() {
	// Pairing codes, tokens and message bodies must never become SDK telemetry.
	_ = os.Setenv("III_DISABLE_TRACE_PAYLOADS", "1")
	log.SetFlags(log.Ldate | log.Ltime)
	if err := run(); err != nil {
		log.Print(err)
		os.Exit(1)
	}
}
func run() error {
	configPath := flag.String("config", "", "Optional YAML seed; existing central configuration remains authoritative")
	defaultURL := os.Getenv("III_URL")
	if defaultURL == "" {
		defaultURL = "ws://127.0.0.1:49134"
	}
	url := flag.String("url", defaultURL, "iii engine WebSocket URL")
	local := flag.Bool("local-config", false, "Use local configuration only")
	manifest := flag.Bool("manifest", false, "Print package information without connections or storage access")
	catalog := flag.Bool("catalog", false, "Print supported function schemas without connections or storage access")
	collect := flag.Bool("collect-interface", false, "Register interface metadata without backend calls, account storage, or business execution")
	showVersion := flag.Bool("version", false, "Print worker version")
	flag.Parse()
	if flag.NArg() != 0 {
		return errors.New("unexpected positional arguments")
	}
	if *manifest && *catalog {
		return errors.New("choose either --manifest or --catalog")
	}
	if *showVersion {
		fmt.Println("whatsapp", version)
		return nil
	}
	if *manifest {
		return printJSON(map[string]any{"name": "whatsapp", "version": version, "description": "Native WhatsApp and Meta Cloud API worker", "default_config": DefaultConfig(), "native_client": map[string]string{"repository": "https://github.com/tulir/whatsmeow", "revision": whatsmeowRevision}, "runtime": "standalone Go binary; no Node, browser or sandbox required", "event_functions": []string{"whatsapp::on-events", "whatsapp::cloud::on-events"}, "console_ui": map[string]any{"scope": "whatsapp", "assets": []string{"whatsapp/page.js", "whatsapp/page-body.js", "whatsapp/styles.css"}}})
	}
	if *catalog {
		return printJSON(NewRegistry(nil).Catalog())
	}
	seed := DefaultConfig()
	if *configPath != "" {
		b, err := os.ReadFile(*configPath)
		if err == nil {
			seed, err = parseConfigYAML(b)
		}
		if err != nil {
			if *local || *collect {
				return errors.New("unable to read valid local WhatsApp configuration")
			}
			log.Print("Optional configuration seed unavailable; using central configuration or defaults")
			seed = DefaultConfig()
		}
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	client := iii.New(*url, iii.WithName("whatsapp"), iii.WithDescription("WhatsApp linked devices via whatsmeow and official Meta Cloud API"), iii.WithNamespace(Namespace()))
	defer client.Close()
	connectCtx, connectCancel := context.WithTimeout(ctx, 30*time.Second)
	err := client.Connect(connectCtx)
	connectCancel()
	if err != nil {
		return errors.New("unable to connect to iii engine")
	}
	config := seed
	if *local || *collect {
		config, err = runtimeConfig(seed)
	} else {
		config, err = ensureConfig(ctx, client, seed)
	}
	if err != nil {
		return err
	}
	if !*collect {
		config.Cloud = resolveCloudCredentials(ctx, busSecretResolver(client), config.Cloud, CloudConfig{}, "")
	}
	applyDeviceProps(config)
	if *collect {
		manager, err := newInterfaceManager(config)
		if err != nil {
			return err
		}
		if err := registerWorkerInterface(ctx, client, manager, *url, false); err != nil {
			return err
		}
		log.Print("WhatsApp interface registered; collection mode does not execute operations")
		<-ctx.Done()
		return nil
	}
	storage, err := retryDatabaseStorage(ctx, func(ctx context.Context) (*databaseStorage, error) { return newDatabaseStorage(ctx, client, config) }, databaseRetryBudget, databaseRetryDelay, databaseRetryMaxDelay)
	if err != nil {
		return startupError(ctx, err)
	}
	manager, err := acquireManager(ctx, config, storage, dataDirWaitLimit, dataDirWaitInterval)
	if err != nil {
		return startupError(ctx, err)
	}
	defer func() {
		shutdownCtx, shutdownCancel := context.WithTimeout(context.Background(), time.Duration(manager.Config().ShutdownTimeoutSecs)*time.Second)
		defer shutdownCancel()
		if err := manager.Shutdown(shutdownCtx); err != nil {
			log.Print("WhatsApp shutdown did not finish cleanly")
		}
	}()
	defer func() {
		if manager.tunnel == nil {
			return
		}
		shutdownCtx, shutdownCancel := context.WithTimeout(context.Background(), 15*time.Second)
		defer shutdownCancel()
		if manager.tunnel.Close(shutdownCtx) != nil {
			log.Print("Development tunnel shutdown did not finish cleanly; its lease will expire automatically")
		}
	}()
	if err = registerWorkerInterface(ctx, client, manager, *url, *local); err != nil {
		return err
	}
	log.Print("WhatsApp Go worker registered; sessions start only on explicit request")
	<-ctx.Done()
	return nil
}

// The database worker may not answer yet right after a deploy. Only this
// startup path retries; every other caller of the discovery fails fast.
func retryDatabaseStorage(ctx context.Context, open func(context.Context) (*databaseStorage, error), budget, delay, maxDelay time.Duration) (*databaseStorage, error) {
	deadline := time.Now().Add(budget)
	for first := true; ; first, delay = false, min(delay*2, maxDelay) {
		storage, err := open(ctx)
		if !errors.Is(err, databasestore.ErrUnavailable) {
			return storage, err
		}
		if first && ctx.Err() == nil {
			log.Printf("configured WhatsApp database is unavailable; retrying for up to %s", budget)
		}
		if err = startupPause(ctx, deadline, delay, err); err != nil {
			return nil, err
		}
	}
}

// During a rolling deploy the previous version still holds data_dir, and it
// is destroyed only after this process is connected: wait for it, registering
// nothing meanwhile, instead of exiting.
func acquireManager(ctx context.Context, config Config, storage storageBackend, limit, interval time.Duration) (*Manager, error) {
	started := time.Now()
	for waited := false; ; waited = true {
		manager, err := NewManager(config, storage)
		if !errors.Is(err, errDataDirInUse) {
			if err == nil && waited {
				log.Printf("data_dir released after %s", time.Since(started).Round(time.Second))
			}
			return manager, err
		}
		if !waited && ctx.Err() == nil {
			log.Printf("data_dir is in use by another WhatsApp Go worker; waiting up to %s for it to stop", limit)
		}
		if err = startupPause(ctx, started.Add(limit), interval, err); err != nil {
			return nil, err
		}
	}
}

// The context is checked before the deadline: a stop that lands during an
// attempt must end startup as a stop, not as that attempt's failure.
func startupPause(ctx context.Context, deadline time.Time, delay time.Duration, failure error) error {
	if ctx.Err() != nil {
		return ctx.Err()
	}
	remaining := time.Until(deadline)
	if remaining <= 0 {
		return failure
	}
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-time.After(min(delay, remaining)):
		return nil
	}
}

// A stop signal during a startup wait is a clean exit, not a failure.
func startupError(ctx context.Context, err error) error {
	if ctx.Err() != nil && errors.Is(err, ctx.Err()) {
		return nil
	}
	return err
}

// whatsmeow sends these process-wide values only when a new device pairs, so
// set them once before any session connects; an empty name keeps its defaults.
func applyDeviceProps(cfg Config) {
	if name := strings.TrimSpace(cfg.DeviceName); name != "" {
		store.DeviceProps.Os = &name
		store.DeviceProps.PlatformType = waCompanionReg.DeviceProps_PlatformType(waCompanionReg.DeviceProps_PlatformType_value[strings.ToUpper(cfg.DevicePlatform)]).Enum()
	}
}
func printJSON(value any) error {
	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")
	return enc.Encode(value)
}
