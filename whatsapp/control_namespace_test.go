package main

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/coder/websocket"
	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
)

// A namespaced machine runs the control plane in the worker's own namespace,
// and the engine's builtins in default. Every call the worker makes through
// controlCall lands where its function lives: the control plane's in the
// worker's namespace, configuration::* and engine::* in default.
func TestControlCallsReachTheWorkersNamespace(t *testing.T) {
	var mu sync.Mutex
	namespaces := map[string]string{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, err := websocket.Accept(w, r, nil)
		if err != nil {
			return
		}
		defer conn.CloseNow()
		if r.URL.Path == "/otel" {
			for {
				if _, _, err := conn.Read(r.Context()); err != nil {
					return
				}
			}
		}
		for {
			_, body, err := conn.Read(r.Context())
			if err != nil {
				return
			}
			var frame map[string]json.RawMessage
			if json.Unmarshal(body, &frame) != nil || string(frame["type"]) != `"invokefunction"` {
				continue
			}
			var id, namespace string
			_ = json.Unmarshal(frame["function_id"], &id)
			_ = json.Unmarshal(frame["namespace"], &namespace)
			mu.Lock()
			namespaces[id] = namespace
			mu.Unlock()
			reply := map[string]any{"type": "invocationresult", "function_id": frame["function_id"], "invocation_id": frame["invocation_id"], "result": map[string]any{"accepted": true, "value": map[string]any{}}}
			encoded, _ := json.Marshal(reply)
			if conn.Write(r.Context(), websocket.MessageText, encoded) != nil {
				return
			}
		}
	}))
	defer server.Close()

	client := iii.New("ws"+strings.TrimPrefix(server.URL, "http"), iii.WithName("whatsapp"), iii.WithNamespace("maquina-a"))
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := client.Connect(ctx); err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	link := engineLink{client: client}
	if _, err := link.Received(ctx, inboundMessage{}); err != nil {
		t.Fatalf("messages::received: %v", err)
	}
	if _, err := link.Pair(ctx, attentionPairRequest{}); err != nil {
		t.Fatalf("channels::pair: %v", err)
	}
	if _, err := controlCall(ctx, client, "configuration::get", map[string]any{"id": "whatsapp"}); err != nil {
		t.Fatalf("configuration::get: %v", err)
	}
	if _, err := controlCall(ctx, client, "engine::workers::info", map[string]any{"name": "control-plane"}); err != nil {
		t.Fatalf("engine::workers::info: %v", err)
	}

	mu.Lock()
	defer mu.Unlock()
	want := map[string]string{
		inboundReceivedFn:       "maquina-a",
		attentionPairFn:         "maquina-a",
		"configuration::get":    "default",
		"engine::workers::info": "default",
	}
	for id, namespace := range want {
		if got := namespaces[id]; got != namespace {
			t.Errorf("%s went to namespace %q, want %q", id, got, namespace)
		}
	}
}
