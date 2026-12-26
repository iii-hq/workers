package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/coder/websocket"
	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
	"go.mau.fi/whatsmeow/types"
)

// What arrives while the machine, or only its control plane, is off (D-83).

// standInControlPlane is an engine whose control plane comes and goes.
type standInControlPlane struct {
	url string

	mu sync.Mutex
	// refuse is the error code every control-plane call gets; empty is up.
	refuse   string
	conn     *websocket.Conn
	calls    int
	offered  []string
	reported []string
	replies  int
	// sendsTo is where it already sends: another chat does not take it.
	sendsTo string
	// off: the person disconnected the channel.
	off   bool
	pairs []attentionPairRequest
}

func startControlPlane(t *testing.T) *standInControlPlane {
	t.Helper()
	p := &standInControlPlane{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, err := websocket.Accept(w, r, nil)
		if err != nil {
			return
		}
		defer conn.CloseNow()
		conn.SetReadLimit(-1)
		for {
			_, body, err := conn.Read(r.Context())
			if err != nil {
				return
			}
			var frame struct {
				Type         string          `json:"type"`
				FunctionID   string          `json:"function_id"`
				InvocationID json.RawMessage `json:"invocation_id"`
				Data         json.RawMessage `json:"data"`
			}
			if json.Unmarshal(body, &frame) != nil {
				continue
			}
			if frame.Type == "registerfunction" {
				// The SDK's telemetry has a connection of its own, which takes no call.
				p.mu.Lock()
				p.conn = conn
				p.mu.Unlock()
			}
			if frame.Type != "invokefunction" {
				continue
			}
			reply := map[string]any{"type": "invocationresult", "function_id": frame.FunctionID, "invocation_id": frame.InvocationID}
			if result, code := p.answer(frame.FunctionID, frame.Data); code != "" {
				reply["error"] = map[string]any{"code": code, "message": code}
			} else {
				reply["result"] = result
			}
			encoded, _ := json.Marshal(reply)
			if conn.Write(r.Context(), websocket.MessageText, encoded) != nil {
				return
			}
		}
	}))
	t.Cleanup(server.Close)
	p.url = "ws" + strings.TrimPrefix(server.URL, "http")
	return p
}

func (p *standInControlPlane) answer(function string, data json.RawMessage) (any, string) {
	var said struct {
		Text string `json:"text"`
	}
	_ = json.Unmarshal(data, &said)
	text := said.Text
	p.mu.Lock()
	defer p.mu.Unlock()
	if function == "engine::workers::info" {
		return map[string]any{"worker": map[string]any{"id": "w1", "name": "control-plane"}, "functions": []any{map[string]any{"function_id": attentionReference, "namespace": "default"}}}, ""
	}
	if !strings.HasPrefix(function, "control-plane::") {
		return map[string]any{}, ""
	}
	p.calls++
	if function == inboundReceivedFn {
		p.offered = append(p.offered, text)
	}
	if p.refuse != "" {
		return nil, p.refuse
	}
	switch function {
	case attentionPairFn:
		var request attentionPairRequest
		_ = json.Unmarshal(data, &request)
		p.pairs = append(p.pairs, request)
		if p.off {
			return map[string]any{"paired": false}, ""
		}
		answer := map[string]any{"paired": p.sendsTo == "" || p.sendsTo == request.Sender.ID, "machine_name": "Work laptop"}
		if p.sendsTo != "" {
			answer["sends_to"] = p.sendsTo
		}
		return answer, ""
	case attentionReplyFn:
		p.replies++
		return map[string]any{"result": "applied"}, ""
	case inboundReceivedFn:
		p.reported = append(p.reported, text)
		return map[string]any{"accepted": true, "thread_id": "th_1"}, ""
	}
	return nil, "function_not_found"
}
func (p *standInControlPlane) set(refuse string) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.refuse = refuse
}

// tells is the control plane calling a function of the worker, in the frame
// the engine sends.
func (p *standInControlPlane) tells(t *testing.T, function string, data any) {
	t.Helper()
	p.mu.Lock()
	defer p.mu.Unlock()
	frame, _ := json.Marshal(map[string]any{"type": "invokefunction", "function_id": function, "invocation_id": "11111111-1111-4111-8111-111111111111", "data": data,
		"caller": map[string]any{"worker_id": "w1", "worker_name": "control-plane"}})
	if err := p.conn.Write(context.Background(), websocket.MessageText, frame); err != nil {
		t.Fatal(err)
	}
}
func (p *standInControlPlane) disconnect(off bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.off = off
}
func (p *standInControlPlane) seen() (offered, reported []string) {
	p.mu.Lock()
	defer p.mu.Unlock()
	return slices.Clone(p.offered), slices.Clone(p.reported)
}

func eventually(t *testing.T, what string, check func() bool) {
	t.Helper()
	for range 300 {
		if check() {
			return
		}
		time.Sleep(50 * time.Millisecond)
	}
	t.Fatalf("%s did not happen in time", what)
}

// channelWorker is the worker on config.DataDir, with what it said in WhatsApp.
type channelWorker struct {
	manager *Manager
	stop    func()
	mu      sync.Mutex
	said    []string
}

func startChannelWorker(t *testing.T, p *standInControlPlane, config Config) *channelWorker {
	t.Helper()
	manager, err := newTestManager(config)
	if err != nil {
		t.Fatal(err)
	}
	client := iii.New(p.url, iii.WithName("whatsapp"))
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := client.Connect(ctx); err != nil {
		t.Fatal(err)
	}
	if err := registerAttention(client, manager); err != nil {
		t.Fatal(err)
	}
	w := &channelWorker{manager: manager}
	say := func(text string) string {
		w.mu.Lock()
		defer w.mu.Unlock()
		w.said = append(w.said, text)
		return fmt.Sprintf("SENT%d", len(w.said))
	}
	manager.attention.cloudSend = func(_ context.Context, _ Config, _ string, message cloudOutbound) (string, error) {
		return say(message.Text), nil
	}
	manager.attention.nativeSend = func(_ context.Context, _ string, _ types.JID, text string) (string, error) {
		return say(text), nil
	}
	w.stop = sync.OnceFunc(func() {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		if err := manager.Shutdown(ctx); err != nil {
			t.Errorf("shutdown: %v", err)
		}
		_ = client.Close()
	})
	t.Cleanup(w.stop)
	return w
}

func (w *channelWorker) heard() []string {
	w.mu.Lock()
	defer w.mu.Unlock()
	return slices.Clone(w.said)
}

// receives is WhatsApp giving messages to the session, once each.
func (w *channelWorker) receives(t *testing.T, chat string, texts ...string) {
	t.Helper()
	s, err := w.manager.session("test")
	if err != nil {
		if _, err = w.manager.Create("test"); err != nil {
			t.Fatal(err)
		}
		if s, err = w.manager.session("test"); err != nil {
			t.Fatal(err)
		}
	}
	client := testOfflineNativeClient(t, s)
	for _, text := range texts {
		if !w.manager.handleNativeEvent(s, client, s.inbox.Capture(), liveMessage(t, chat, chat, false, text, nil)) {
			t.Fatalf("%q was not taken from WhatsApp", text)
		}
	}
}

const adaChat = "5511999990001@s.whatsapp.net"

func TestWhatArrivesWhileTheControlPlaneIsAwayIsReportedOnceAndInOrder(t *testing.T) {
	p := startControlPlane(t)
	config := DefaultConfig()
	config.DataDir = t.TempDir()
	first := startChannelWorker(t, p, config)
	first.receives(t, adaChat, "hello")
	eventually(t, "the link", func() bool { return first.manager.attention.isDestination(context.Background(), adaChat) })
	first.receives(t, inboundBobJID, "while on")
	eventually(t, "the live report", func() bool { _, reported := p.seen(); return len(reported) == 1 })

	// The control plane goes away; the worker receives, and restarts.
	p.set("function_not_found")
	first.receives(t, inboundBobJID, "one", "two", "three")
	eventually(t, "a report nobody took", func() bool { offered, _ := p.seen(); return len(offered) >= 2 })
	first.stop()
	second := startChannelWorker(t, p, config)
	second.manager.attention.deliver(context.Background(), deliverTo(approvalItem("r_1"), adaChat))
	second.receives(t, inboundBobJID, "four")
	// Back, a control plane does not know its channels in its first seconds.
	p.set("forbidden")
	time.Sleep(300 * time.Millisecond)
	p.set("")
	eventually(t, "the reports", func() bool { _, reported := p.seen(); return len(reported) >= 5 })
	second.stop()

	third := startChannelWorker(t, p, config)
	time.Sleep(500 * time.Millisecond)
	third.stop()
	if _, reported := p.seen(); !slices.Equal(reported, []string{"while on", "one", "two", "three", "four"}) {
		t.Fatalf("reported: %q", reported)
	}
}

func TestWithoutAControlPlaneNothingIsKeptAndNobodyIsAnswered(t *testing.T) {
	p := startControlPlane(t)
	p.set("function_not_found")
	config := DefaultConfig()
	config.DataDir = t.TempDir()
	worker := startChannelWorker(t, p, config)
	worker.receives(t, inboundBobJID, "one", "two")
	calls := func() int { p.mu.Lock(); defer p.mu.Unlock(); return p.calls }
	eventually(t, "one try for each", func() bool { return calls() >= 2 })
	time.Sleep(1200 * time.Millisecond)
	before := calls()
	worker.stop()
	p.set("")
	again := startChannelWorker(t, p, config)
	time.Sleep(300 * time.Millisecond)
	if _, reported := p.seen(); len(reported) != 0 || before > 4 || calls() != before {
		t.Fatalf("%d calls, then %d; reported %q", before, calls(), reported)
	}
	if len(worker.said)+len(again.said) != 0 {
		t.Fatalf("somebody was answered: %q %q", worker.said, again.said)
	}
}

func TestMetaIsToldThatADeliveryArrivedOnlyWhenTheControlPlaneTookIt(t *testing.T) {
	p := startControlPlane(t)
	config := cloudTestConfig()
	config.DataDir = t.TempDir()
	worker := startChannelWorker(t, p, config)
	deliver := func(message map[string]any) int {
		raw, _ := json.Marshal(cloudTestPayload(cloudTestChange(message)))
		client, ref := serveChannel(t, raw)
		return receiveCloudWebhook(context.Background(), worker.manager, client, cloudReceiveRequest{Headers: map[string]string{"X-Hub-Signature-256": cloudTestSignature(raw)}, RequestBody: ref}).StatusCode
	}
	if status := deliver(cloudTestMessage("wamid.LINK")); status != 200 {
		t.Fatalf("the first message: %d", status)
	}
	eventually(t, "the link", func() bool { return worker.manager.attention.isDestination(context.Background(), "15551234567") })

	bob := map[string]any{"id": "wamid.BOB", "from": "15557654321", "timestamp": "1700000000", "type": "text", "text": map[string]any{"body": "Lunch?"}}
	press := map[string]any{"id": "wamid.PRESS", "from": "15551234567", "timestamp": "1700000000", "type": "interactive",
		"interactive": map[string]any{"type": "button_reply", "button_reply": map[string]any{"id": "iii:r_abc123:approve", "title": "Approve"}}}
	p.set("function_not_found")
	for name, message := range map[string]map[string]any{"message": bob, "answer": press} {
		if status := deliver(message); status != 503 {
			t.Fatalf("a %s nobody took was confirmed to Meta: %d", name, status)
		}
	}
	p.set("")
	// Meta sends both again; and once more, as when it does not get the answer.
	for range 2 {
		if first, second := deliver(bob), deliver(press); first != 200 || second != 200 {
			t.Fatalf("delivered: %d, %d", first, second)
		}
	}
	_, reported := p.seen()
	p.mu.Lock()
	replies := p.replies
	p.mu.Unlock()
	if len(reported) == 0 || reported[0] != "Lunch?" || replies != 1 {
		t.Fatalf("reported %q, %d answers", reported, replies)
	}
}

// D-81: a number the person disconnected takes nobody until they press Connect,
// also after the worker restarts. What anybody writes is a message for the
// person, and /start hears that they have to accept it.
func TestADisconnectedNumberTakesNobodyUntilThePersonConnectsIt(t *testing.T) {
	p := startControlPlane(t)
	config := DefaultConfig()
	config.DataDir = t.TempDir()
	worker := startChannelWorker(t, p, config)
	bobReceives := func() bool {
		return worker.manager.attention.isDestination(context.Background(), inboundBobJID)
	}
	worker.receives(t, inboundBobJID, "hello")
	eventually(t, "the link", bobReceives)

	p.disconnect(true)
	p.tells(t, "whatsapp::attention::connect", map[string]any{"connected": false})
	eventually(t, "the disconnect", func() bool { return !bobReceives() })
	var want []string
	for _, restarted := range []bool{false, true} {
		if restarted {
			worker.stop()
			worker = startChannelWorker(t, p, config)
		}
		before := len(worker.heard())
		for asked, chat := range []string{adaChat, inboundBobJID} {
			worker.receives(t, chat, "hi from "+chat)
			want = append(want, "hi from "+chat)
			eventually(t, "the report", func() bool { _, reported := p.seen(); return slices.Equal(reported, want) })
			worker.receives(t, chat, "/start")
			eventually(t, "the answer to /start", func() bool { return len(worker.heard()) == before+asked+1 })
		}
		if to := worker.manager.attention.sendsTo(); to != "" {
			t.Fatalf("restarted %t: it sends to %q", restarted, to)
		}
		for _, text := range worker.heard()[before:] {
			if text != attentionAcceptFirst {
				t.Fatalf("restarted %t: said %q", restarted, text)
			}
		}
	}

	p.disconnect(false)
	p.tells(t, "whatsapp::attention::connect", map[string]any{"connected": true})
	eventually(t, "the new link", func() bool {
		worker.receives(t, adaChat, "it's me")
		return worker.manager.attention.isDestination(context.Background(), adaChat)
	})
}

// D-81: the control plane keeps where the channel sends, so after a restart who
// writes first does not take it: they are one more who writes to the person.
func TestAfterARestartWhoWritesFirstDoesNotTakeTheDestination(t *testing.T) {
	p := startControlPlane(t)
	p.sendsTo = adaChat
	config := DefaultConfig()
	config.DataDir = t.TempDir()
	worker := startChannelWorker(t, p, config)
	worker.receives(t, inboundBobJID, "Thanks! Found the page.")
	eventually(t, "the report", func() bool { _, reported := p.seen(); return len(reported) == 1 })
	if !worker.manager.attention.isDestination(context.Background(), adaChat) {
		t.Fatal("the channel does not send to Ada any more")
	}
	worker.receives(t, adaChat, "hi")
	worker.receives(t, inboundBobJID, "One more thing")
	eventually(t, "the second report", func() bool { _, reported := p.seen(); return len(reported) == 2 })
	if _, reported := p.seen(); !slices.Equal(reported, []string{"Thanks! Found the page.", "One more thing"}) {
		t.Fatalf("reported: %q", reported)
	}
	worker.mu.Lock()
	defer worker.mu.Unlock()
	if len(worker.said) != 0 {
		t.Fatalf("a chat that did not change was told: %q", worker.said)
	}
}

// D-81: when Ada writes first after a restart, nothing is new to her either.
func TestAfterARestartTheDestinationIsNotGreetedAgain(t *testing.T) {
	p := startControlPlane(t)
	p.sendsTo = adaChat
	config := DefaultConfig()
	config.DataDir = t.TempDir()
	worker := startChannelWorker(t, p, config)
	worker.receives(t, adaChat, "hi")
	eventually(t, "the link", func() bool { return worker.manager.attention.isDestination(context.Background(), adaChat) })
	worker.mu.Lock()
	defer worker.mu.Unlock()
	if len(worker.said) != 0 {
		t.Fatalf("said: %q", worker.said)
	}
}
