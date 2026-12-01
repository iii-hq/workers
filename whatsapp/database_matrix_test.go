package main

import (
	"context"
	"crypto/rand"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
)

var archiveDatabaseDrivers = []struct {
	name    string
	dialect databasestore.Dialect
}{
	{"sqlite", databasestore.SQLite},
	{"postgres", databasestore.Postgres},
	{"mysql", databasestore.MySQL},
}

func archivePrerequisite(t *testing.T, format string, args ...any) {
	t.Helper()
	if os.Getenv("WA_DB_REQUIRED") == "1" {
		t.Fatalf(format, args...)
	}
	t.Skipf(format, args...)
}

// Database URLs are built only from the fixture's own temporary file or a
// fresh local container. An operator's application URLs are never read.
func disposableArchiveDatabase(t *testing.T, dir, driver string) (string, int) {
	t.Helper()
	if driver == "sqlite" {
		return "sqlite:" + filepath.Join(dir, "whatsapp.db"), 1
	}
	if os.Getenv("WA_DB_REQUIRED") != "1" && os.Getenv("WA_DB_CONTAINERS") != "1" {
		archivePrerequisite(t, "%s requires opting into local Docker fixtures with WA_DB_CONTAINERS=1", driver)
	}
	docker, err := exec.LookPath("docker")
	if err != nil {
		archivePrerequisite(t, "%s requires local Docker: %v", driver, err)
	}
	// Pin Docker to a Unix socket rather than following an ambient Docker
	// context that could start a container on someone else's host.
	var socket string
	for _, path := range []string{filepath.Join(os.Getenv("XDG_RUNTIME_DIR"), "docker.sock"), filepath.Join(os.Getenv("HOME"), ".docker/run/docker.sock"), "/var/run/docker.sock"} {
		if !filepath.IsAbs(path) {
			continue
		}
		if stat, err := os.Stat(path); err == nil && stat.Mode()&os.ModeSocket != 0 {
			socket = path
			break
		}
	}
	if socket == "" {
		archivePrerequisite(t, "%s requires a running Docker daemon on a local Unix socket", driver)
	}
	dockerCall := func(args ...string) (string, error) {
		ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		cmd := exec.CommandContext(ctx, docker, append([]string{"--host", "unix://" + socket}, args...)...)
		for _, env := range os.Environ() {
			if !strings.HasPrefix(env, "DOCKER_HOST=") && !strings.HasPrefix(env, "DOCKER_CONTEXT=") {
				cmd.Env = append(cmd.Env, env)
			}
		}
		out, err := cmd.CombinedOutput()
		return strings.TrimSpace(string(out)), err
	}
	const database = "archive_test"
	const user = "archive_user"
	const password = "disposable_storage_fixture"
	var image, port string
	var env, ready []string
	switch driver {
	case "postgres":
		image, port = "postgres:16-alpine", "5432/tcp"
		env = []string{"-e", "POSTGRES_DB=" + database, "-e", "POSTGRES_USER=" + user, "-e", "POSTGRES_PASSWORD=" + password}
		ready = []string{"pg_isready", "-h", "127.0.0.1", "-U", user, "-d", database}
	case "mysql":
		image, port = "mysql:8.4", "3306/tcp"
		env = []string{"-e", "MYSQL_DATABASE=" + database, "-e", "MYSQL_USER=" + user, "-e", "MYSQL_PASSWORD=" + password, "-e", "MYSQL_RANDOM_ROOT_PASSWORD=1"}
		ready = []string{"mysqladmin", "ping", "-h", "127.0.0.1"}
	default:
		t.Fatalf("unexpected database fixture driver %q", driver)
	}
	if out, err := dockerCall("image", "inspect", "--format", "{{.Id}}", image); err != nil {
		archivePrerequisite(t, "%s requires a pre-pulled local %s image: %v (%s)", driver, image, err, out)
	}
	container := "wa-archive-" + strings.ToLower(rand.Text())
	t.Cleanup(func() {
		if out, err := dockerCall("rm", "--force", "--volumes", container); err != nil && !strings.Contains(out, "No such container") {
			t.Errorf("remove disposable %s container: %v (%s)", driver, err, out)
		}
	})
	args := append([]string{"run", "--detach", "--pull=never", "--name", container, "--publish", "127.0.0.1::" + strings.TrimSuffix(port, "/tcp")}, env...)
	if out, err := dockerCall(append(args, image)...); err != nil {
		t.Fatalf("start disposable %s: %v (%s)", driver, err, out)
	}
	smokeWait(t, driver, func() bool {
		_, err := dockerCall(append([]string{"exec", container}, ready...)...)
		return err == nil
	})
	address, err := dockerCall("port", container, port)
	host, _, splitErr := net.SplitHostPort(address)
	if err != nil || splitErr != nil || host != "127.0.0.1" {
		t.Fatalf("disposable %s was not mapped to a loopback port: %q (%v, %v)", driver, address, err, splitErr)
	}
	return fmt.Sprintf("%s://%s:%s@%s/%s", driver, user, password, address, database), 4
}
