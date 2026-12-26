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
	"go.mau.fi/whatsmeow/types"
)

type fakeLink struct {
	mu       sync.Mutex
	pairs    []attentionPairRequest
	replies  []attentionReplyRequest
	paired   bool
	applied  bool
	reason   string
	standing string
	// sendsTo is where the control plane says the channel sends already.
	sendsTo  string
	notified chan struct{}
	// err is what a control plane that is away answers.
	err error
}

func (l *fakeLink) Pair(_ context.Context, request attentionPairRequest) (attentionPairResponse, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.err != nil {
		return attentionPairResponse{}, l.err
	}
	l.pairs = append(l.pairs, request)
	l.signal()
	if l.sendsTo != "" && l.sendsTo != request.Sender.ID {
		return attentionPairResponse{SendsTo: l.sendsTo, Pending: request.By == "request"}, nil
	}
	return attentionPairResponse{Paired: l.paired, MachineName: "Work laptop"}, nil
}
func (l *fakeLink) Reply(_ context.Context, request attentionReplyRequest) (attentionReplyResponse, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.err != nil {
		return attentionReplyResponse{}, l.err
	}
	l.replies = append(l.replies, request)
	l.signal()
	if l.sendsTo != "" && l.sendsTo != request.GivenIn {
		return attentionReplyResponse{Result: "refused", Reason: "not_destination"}, nil
	}
	if l.applied {
		return attentionReplyResponse{Result: "applied"}, nil
	}
	if l.reason != "" {
		return attentionReplyResponse{Result: "refused", Reason: l.reason, Standing: l.standing}, nil
	}
	return attentionReplyResponse{Result: "refused", Reason: "not_open"}, nil
}
func (l *fakeLink) signal() {
	if l.notified != nil {
		select {
		case l.notified <- struct{}{}:
		default:
		}
	}
}

type sentCloud struct {
	To      string
	Message cloudOutbound
}
type sentNative struct {
	Session string
	To      types.JID
	Text    string
}

type attentionFixture struct {
	service *attentionService
	link    *fakeLink
	clock   time.Time
	mu      sync.Mutex
	cloud   []sentCloud
	native  []sentNative
}

func newAttentionFixture(applied, paired bool) *attentionFixture {
	f := &attentionFixture{link: &fakeLink{applied: applied, paired: paired, notified: make(chan struct{}, 16)}, clock: time.Date(2026, 12, 20, 12, 0, 0, 0, time.UTC)}
	f.service = &attentionService{
		link:   f.link,
		config: func(context.Context) (Config, error) { return cloudTestConfig(), nil },
		cloudSend: func(_ context.Context, _ Config, to string, message cloudOutbound) (string, error) {
			f.mu.Lock()
			defer f.mu.Unlock()
			f.cloud = append(f.cloud, sentCloud{to, message})
			return "wamid.OUT" + string(rune('A'+len(f.cloud))), nil
		},
		nativeSessions: func() []string { return []string{"main"} },
		nativeSend: func(_ context.Context, session string, to types.JID, text string) (string, error) {
			f.mu.Lock()
			defer f.mu.Unlock()
			f.native = append(f.native, sentNative{session, to, text})
			return "NATIVE" + string(rune('A'+len(f.native))), nil
		},
		nativeAccount: func(string) string { return "5511999990000" },
		nativeName:    func(string) string { return "Ada" },
		now:           func() time.Time { return f.clock },
	}
	f.service.nativeAlias = func(context.Context, string, types.JID) types.JID { return types.EmptyJID }
	// The person wrote to the Cloud number just now: the window is open.
	f.service.lastSeen.put("15551234567", f.clock)
	return f
}

func approvalItem(ref string) attentionItem {
	project := "my-app"
	return attentionItem{Contract: 1, ItemRef: ref, Machine: "Work laptop", Project: &project, Kind: "approval", Severity: "warning", Who: "Agent session", FunctionID: "github::pr::create",
		Actions: []attentionAction{{ID: "approve", Label: "Approve"}, {ID: "deny", Label: "Deny"}}}
}

// D-201: whoever decides reads what the fix sends, and not the name of a function.
func TestAFixThatAsksToBeSentSaysWhatItChanges(t *testing.T) {
	item := approvalItem("r_1")
	item.Asks = &attentionAsks{Title: "Send Fix #10 to GitHub", Changes: []string{"Adds the comma · brindes.py · Not tested"}}
	text, _ := attentionText(item)
	if text != "Approval needed: Send Fix #10 to GitHub.\nWork laptop / my-app\nAdds the comma · brindes.py · Not tested" {
		t.Fatalf("card: %q", text)
	}
}

func questionItem(ref string, options ...string) attentionItem {
	return attentionItem{Contract: 1, ItemRef: ref, Machine: "Work laptop", Kind: "question", Severity: "info", Who: "Agent session",
		Question: &attentionQuestion{Text: "Which branch?", Options: options}, Actions: []attentionAction{{ID: "answer", Label: "Answer"}}}
}

// Several questions asked at once are answered in the Console or in iii cloud, and their text says so.
func TestSeveralQuestionsAtOnceAskForNoAnswerHere(t *testing.T) {
	item := questionItem("r_1")
	item.Question.Text = "2 questions: Runner, Name\n\nAnswer them in the Console or in iii cloud."
	item.Actions = []attentionAction{{ID: "dismiss", Label: "Dismiss"}}
	text, choices := attentionText(item)
	if len(choices) != 0 || !strings.HasSuffix(text, "\n"+item.Question.Text) {
		t.Fatalf("card: %q %v", text, choices)
	}
	if native := attentionNativeText(text, item, choices); native != text {
		t.Fatalf("native: %q", native)
	}
	if message := attentionCloudMessage(item, text, choices); message.Text != text || len(message.Buttons) != 0 {
		t.Fatalf("cloud: %+v", message)
	}
}

func deliverTo(item attentionItem, to string) attentionDeliverRequest {
	request := attentionDeliverRequest{Item: item}
	request.To.SenderID = to
	return request
}

func TestAttentionGateAcceptsOnlyTheControlPlane(t *testing.T) {
	lookups := 0
	controlPlane := `{"worker":{"id":"w1","name":"control-plane"},"functions":[{"function_id":"control-plane::status","namespace":"default"}]}`
	gate := &controlPlaneGate{namespace: "default", trusted: map[string]bool{}, lookup: func(_ context.Context, payload any) (json.RawMessage, error) {
		lookups++
		if payload.(map[string]any)["name"] == "no-reference" {
			return json.RawMessage(`{"worker":{"id":"w1"},"functions":[{"function_id":"other::fn"}]}`), nil
		}
		return json.RawMessage(controlPlane), nil
	}}
	caller := func(id, name string) iii.Invocation {
		return iii.Invocation{Caller: &iii.Caller{WorkerID: id, WorkerName: name}}
	}
	ctx := context.Background()
	for name, refused := range map[string]struct {
		invocation iii.Invocation
		known      bool
	}{
		"outside any handler":     {iii.Invocation{}, false},
		"no caller":               {iii.Invocation{}, true},
		"an observer activation":  {iii.Invocation{Caller: &iii.Caller{WorkerID: "w1", WorkerName: "control-plane"}, Activation: &iii.Activation{ObserverID: "o"}}, true},
		"a caller without a name": {caller("w1", ""), true},
		"another connection":      {caller("w2", "control-plane"), true},
		"no reference function":   {caller("w1", "no-reference"), true},
	} {
		if gate.allowed(ctx, refused.invocation, refused.known) {
			t.Fatalf("%s was accepted", name)
		}
	}
	if !gate.allowed(ctx, caller("w1", "control-plane"), true) {
		t.Fatal("the control plane was refused")
	}
	before := lookups
	if !gate.allowed(ctx, caller("w1", "control-plane"), true) || lookups != before {
		t.Fatal("a trusted connection was looked up again")
	}
	if registersReference(json.RawMessage(controlPlane), "w1", "team", attentionReference) {
		t.Fatal("another namespace was accepted")
	}
}

func TestAttentionGateRefusesWithForbiddenOutsideAnInvocation(t *testing.T) {
	gate := &controlPlaneGate{namespace: "default", trusted: map[string]bool{}, lookup: func(context.Context, any) (json.RawMessage, error) {
		t.Fatal("no lookup without a caller")
		return nil, nil
	}}
	err := gate.require(context.Background())
	invocationErr, ok := err.(*iii.InvocationError)
	if !ok || invocationErr.Code != "FORBIDDEN" {
		t.Fatalf("want FORBIDDEN, got %v", err)
	}
}

func TestAttentionMetadataIsTheDocumentedManifest(t *testing.T) {
	var metadata map[string]any
	if err := json.Unmarshal(attentionMetadata("person"), &metadata); err != nil {
		t.Fatal(err)
	}
	manifest := metadata["iii.attention_channel"].(map[string]any)
	if metadata["internal"] != true || manifest["contract"] != float64(1) || manifest["channel"] != "whatsapp" || manifest["label"] != "WhatsApp" ||
		manifest["deliver"] != "whatsapp::attention::deliver" || manifest["withdraw"] != "whatsapp::attention::withdraw" || manifest["status"] != "whatsapp::attention::status" || manifest["connect"] != "whatsapp::attention::connect" || manifest["pairing"] != "message" || len(manifest) != 9 {
		t.Fatalf("unexpected manifest: %v", metadata)
	}
	inbound, _ := manifest["inbound"].(map[string]any)
	if inbound["reply"] != "whatsapp::inbound::reply" || inbound["sends_as"] != "person" || len(inbound) != 2 {
		t.Fatalf("unexpected inbound manifest: %v", manifest["inbound"])
	}
}

func TestCloudDeliveryUsesButtonsWhoseIdsCarryTheItemAndTheAction(t *testing.T) {
	f := newAttentionFixture(true, true)
	response := f.service.deliver(context.Background(), deliverTo(approvalItem("r_abc123"), "15551234567"))
	if !response.Delivered || len(f.cloud) != 1 {
		t.Fatalf("not delivered: %+v", response)
	}
	message := f.cloud[0].Message
	if len(message.Buttons) != 2 || message.Buttons[0].ID != "iii:r_abc123:approve" || message.Buttons[1].ID != "iii:r_abc123:deny" {
		t.Fatalf("unexpected buttons: %+v", message.Buttons)
	}
	if !strings.Contains(message.Text, "github::pr::create") || !strings.Contains(message.Text, "Work laptop / my-app") {
		t.Fatalf("unexpected text: %q", message.Text)
	}
	body, err := cloudOutboundPayload("15551234567", message)
	if err != nil || body["type"] != "interactive" {
		t.Fatalf("the message does not build: %v", err)
	}
}

func TestCloudDeliverySendsAtMostThreeButtonsAndNumbersTheRest(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(questionItem("r_q0", "main", "staging", "hotfix"), "15551234567"))
	if got := f.cloud[0].Message; len(got.Buttons) != 3 || got.Buttons[2].ID != "iii:r_q0:answer:2" {
		t.Fatalf("three options are buttons: %+v", got)
	}
	f.service.deliver(ctx, deliverTo(questionItem("r_q1", "main", "staging", "release/2", "hotfix"), "15551234567"))
	message := f.cloud[1].Message
	if len(message.Buttons) != 0 || !strings.Contains(message.Text, "1. main") || !strings.Contains(message.Text, "4. hotfix") || !strings.Contains(message.Text, "replying to this message with a number") {
		t.Fatalf("more than three options are numbered text: %+v", message)
	}
	f.service.deliver(ctx, deliverTo(questionItem("r_q2", "main", "a very long option title for a button"), "15551234567"))
	if len(f.cloud[2].Message.Buttons) != 0 || !strings.Contains(f.cloud[2].Message.Text, "2. a very long") {
		t.Fatalf("a long title cannot be a button: %+v", f.cloud[2].Message)
	}
	f.service.deliver(ctx, deliverTo(questionItem("r_q3"), "15551234567"))
	if len(f.cloud[3].Message.Buttons) != 0 || !strings.Contains(f.cloud[3].Message.Text, "replying") {
		t.Fatalf("a free question is text: %+v", f.cloud[3].Message)
	}
	for _, sent := range f.cloud {
		if _, err := cloudOutboundPayload("15551234567", sent.Message); err != nil {
			t.Fatalf("the message does not build: %v", err)
		}
	}
	// A number quoting the numbered message picks the option by its place.
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "3", QuotedID: "wamid.OUTC"})
	got := f.link.replies[0]
	if got.ItemRef != "r_q1" || got.ActionID != "answer" || got.Input == nil || got.Input.OptionIndex == nil || *got.Input.OptionIndex != 2 || got.Input.Option != nil || got.Input.Text != nil {
		t.Fatalf("unexpected reply: %+v", got)
	}
}

func TestDeliveryRefusesWhatIsNotAnAddressOrAnItem(t *testing.T) {
	f := newAttentionFixture(true, true)
	for to, reason := range map[string]string{"not a number": "bad_address", "12@s.whatsapp.net@x": "bad_address", "123": "bad_address"} {
		if got := f.service.deliver(context.Background(), deliverTo(approvalItem("r_1"), to)); got.Delivered || got.Reason != reason {
			t.Fatalf("%q: %+v", to, got)
		}
	}
	if got := f.service.deliver(context.Background(), deliverTo(approvalItem("r 1"), "15551234567")); got.Reason != "bad_item" {
		t.Fatalf("bad item: %+v", got)
	}
	if len(f.cloud)+len(f.native) != 0 {
		t.Fatal("something was sent")
	}
}

func TestNativeDeliveryNumbersTheOptionsAndAnAnswerQuotesTheMessage(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	if got := f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "5511999990000@s.whatsapp.net")); !got.Delivered {
		t.Fatalf("not delivered: %+v", got)
	}
	text := f.native[0].Text
	if !strings.Contains(text, "1. Approve") || !strings.Contains(text, "2. Deny") || strings.Contains(text, "r_abc123") {
		t.Fatalf("unexpected text: %q", text)
	}
	person := types.NewJID("5511999990000", types.DefaultUserServer)
	other := types.NewJID("5511888880000", types.DefaultUserServer)

	// Without quoting the message, a number is not an answer.
	f.service.onNative(ctx, "main", person, person, "", false, "2", "")
	// Who answers and in which chat both go: the control plane says whether it counts.
	f.service.onNative(ctx, "main", other, other, "", false, "1", "NATIVEB")
	if len(f.link.replies) != 1 || f.link.replies[0].ActionID != "approve" || f.link.replies[0].Sender.ID != "5511888880000@s.whatsapp.net" || f.link.replies[0].Sender.Label == nil || *f.link.replies[0].Sender.Label != "+5511888880000" {
		t.Fatalf("a stranger's answer: replies=%+v", f.link.replies)
	}
	if f.link.replies[0].GivenIn != "5511888880000@s.whatsapp.net" {
		t.Fatalf("given in: %+v", f.link.replies[0])
	}
	f.link.replies = nil
	f.service.onNative(ctx, "main", person, person, "", true, "2", "NATIVEB")
	f.service.onNative(ctx, "main", person, person, "", false, "2", "NATIVEB")
	if len(f.link.replies) != 1 {
		t.Fatalf("the quoted number was not sent: %+v", f.link.replies)
	}
	reply := f.link.replies[0]
	if reply.Sender.Label == nil || *reply.Sender.Label != "+5511999990000" {
		t.Fatalf("label: %+v", reply.Sender)
	}
	if reply.Channel != "whatsapp" || reply.ItemRef != "r_abc123" || reply.ActionID != "deny" || reply.Sender.ID != "5511999990000@s.whatsapp.net" || !reply.Sender.Verified || reply.Input != nil {
		t.Fatalf("unexpected reply: %+v", reply)
	}
	if last := f.native[len(f.native)-1]; last.Text != attentionApplied || last.To != person {
		t.Fatalf("unexpected confirmation: %+v", last)
	}
}

func TestNativeAnswersToAQuestionAreOptionsOrText(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(questionItem("r_q1", "main", "staging"), "5511999990000@s.whatsapp.net"))
	person := types.NewJID("5511999990000", types.DefaultUserServer)
	f.service.onNative(ctx, "main", person, person, "", false, "2", "NATIVEB")
	f.service.onNative(ctx, "main", person, person, "", false, "release/2", "NATIVEB")
	f.service.onNative(ctx, "main", person, person, "", false, "approve", "NATIVEB")
	if len(f.link.replies) != 3 {
		t.Fatalf("replies: %+v", f.link.replies)
	}
	if got := f.link.replies[0]; got.ActionID != "answer" || got.Input == nil || got.Input.OptionIndex == nil || *got.Input.OptionIndex != 1 || got.Input.Option != nil {
		t.Fatalf("number: %+v", got)
	}
	if got := f.link.replies[1]; got.Input == nil || got.Input.Text == nil || *got.Input.Text != "release/2" {
		t.Fatalf("text: %+v", got)
	}
}

func TestARefusalSaysWhyWithoutNamingTheItem(t *testing.T) {
	for reason, want := range map[string]string{
		"item_closed":   "This was already resolved.",
		"invalid_input": "That answer does not fit this item. Nothing was changed.",
		"failed":        "That could not be applied. Try again.",
		"no_answer":     "The machine did not respond in time: your answer may or may not have counted. Answer again to be sure.",
	} {
		f := newAttentionFixture(false, true)
		f.link.reason = reason
		ctx := context.Background()
		f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "5511999990000@s.whatsapp.net"))
		person := types.NewJID("5511999990000", types.DefaultUserServer)
		f.service.onNative(ctx, "main", person, person, "", false, "1", "NATIVEB")
		last := f.native[len(f.native)-1]
		if last.Text != want || strings.Contains(last.Text, "r_abc123") {
			t.Fatalf("%s: unexpected answer: %q", reason, last.Text)
		}
	}
}

func TestAnAnswerThatCameSecondIsToldTheOneThatStands(t *testing.T) {
	for standing, want := range map[string]string{
		"approved": "It was already approved.",
		"ran":      "It was already approved, and it ran.",
		"denied":   "It was already denied.",
		"other":    "This was already resolved.",
	} {
		f := newAttentionFixture(false, true)
		f.link.reason, f.link.standing = "item_closed", standing
		ctx := context.Background()
		f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "5511999990000@s.whatsapp.net"))
		person := types.NewJID("5511999990000", types.DefaultUserServer)
		f.service.onNative(ctx, "main", person, person, "", false, "1", "NATIVEB")
		if last := f.native[len(f.native)-1]; last.Text != want {
			t.Fatalf("%s: unexpected answer: %q", standing, last.Text)
		}
	}
}

func TestAWithdrawnItemIsAnsweredWithWhereItWasResolved(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "15551234567"))
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_abc123", Outcome: "approved", Where: "console"})
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", ButtonID: "iii:r_abc123:approve", QuotedID: "wamid.OUTB"})
	if len(f.link.replies) != 0 {
		t.Fatal("a resolved item was answered")
	}
	if got := f.cloud[len(f.cloud)-1].Message.Text; got != "This was already resolved in the Console." {
		t.Fatalf("unexpected text: %q", got)
	}
}

func TestTheFirstMessageWithNoDestinationSaysWhereTheChannelSends(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "hello"})
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15559999999", Text: "me too"})
	if len(f.link.pairs) != 1 {
		t.Fatalf("pairs: %+v", f.link.pairs)
	}
	cloud := f.link.pairs[0]
	if cloud.Channel != "whatsapp" || cloud.Sender.ID != "15551234567" || cloud.Sender.Label == nil || *cloud.Sender.Label != "+15551234567" {
		t.Fatalf("cloud pair: %+v", cloud)
	}
	if got := f.cloud[0].Message.Text; !strings.Contains(got, "from Work laptop") {
		t.Fatalf("confirmation: %q", got)
	}
	if len(f.cloud) != 1 {
		t.Fatalf("the second message was answered: %+v", f.cloud)
	}
	// A native chat is paired by its JID.
	n := newAttentionFixture(true, true)
	person := types.NewJID("5511999990000", types.DefaultUserServer)
	n.service.onNative(ctx, "main", person, person, "", false, "hi", "")
	if len(n.link.pairs) != 1 || n.link.pairs[0].Sender.ID != "5511999990000@s.whatsapp.net" {
		t.Fatalf("native pair: %+v", n.link.pairs)
	}
	// A delivery tells the worker where the channel already sends.
	d := newAttentionFixture(true, true)
	d.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "15551234567"))
	d.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15550000000", Text: "hello"})
	if len(d.link.pairs) != 0 {
		t.Fatalf("paired although the channel has a destination: %+v", d.link.pairs)
	}
	// The person disconnected it: who writes hears nothing, and the next message
	// asks again, for they may have connected it.
	r := newAttentionFixture(true, false)
	r.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "hello"})
	r.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "hello"})
	if len(r.link.pairs) != 2 || len(r.cloud) != 0 {
		t.Fatalf("disconnected: pairs=%d cloud=%+v", len(r.link.pairs), r.cloud)
	}
	r.link.err = &iii.InvocationError{Code: "database_error"}
	r.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "hello"})
	if len(r.cloud) != 1 || !strings.Contains(r.cloud[0].Message.Text, "could not be linked") {
		t.Fatalf("failed: %+v", r.cloud)
	}
}

// D-81: the Console shows who receives, with the name they give themselves.
func TestWhoReceivesIsSaidByName(t *testing.T) {
	for _, tc := range []struct{ name, id, want string }{
		{"Bob", "5511999990002", "Bob (+5511999990002)"},
		{"Bob", "5511999990002@s.whatsapp.net", "Bob (+5511999990002)"},
		{"", "5511999990002", "+5511999990002"},
		{" Bob\n", "123456789@lid", "Bob"},
	} {
		if got := attentionReceiver(tc.name, tc.id); got != tc.want {
			t.Errorf("%q %q: %q", tc.name, tc.id, got)
		}
	}
	f := newAttentionFixture(true, true)
	config := CloudConfig{BusinessAccountID: "waba", PhoneNumberID: "phone"}
	raw := []byte(`{"entry":[{"id":"waba","changes":[{"field":"messages","value":{"metadata":{"phone_number_id":"phone"},
		"contacts":[{"wa_id":"5511999990002","profile":{"name":"Bob"}}],
		"messages":[{"id":"wamid.1","from":"5511999990002","type":"text","text":{"body":"Found the page."}}]}}]}]}`)
	if err := f.service.onCloudDelivery(context.Background(), config, raw); err != nil {
		t.Fatal(err)
	}
	if len(f.link.pairs) != 1 || *f.link.pairs[0].Sender.Label != "Bob (+5511999990002)" || f.link.pairs[0].Text != "Found the page." {
		t.Fatalf("pairs: %+v", f.link.pairs)
	}
}

func cloudButtonDelivery(id, title string) []byte {
	message := map[string]any{"id": "wamid.IN", "from": "15551234567", "timestamp": "1700000000", "type": "interactive",
		"context":     map[string]any{"id": "wamid.OUTB"},
		"interactive": map[string]any{"type": "button_reply", "button_reply": map[string]any{"id": id, "title": title}}}
	raw, _ := json.Marshal(cloudTestPayload(cloudTestChange(message)))
	return raw
}

// serveChannel stands in for the engine's stream channel carrying raw.
func serveChannel(t *testing.T, raw []byte) (*iii.Client, *iii.StreamChannelRef) {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, err := websocket.Accept(w, r, nil)
		if err != nil {
			return
		}
		defer conn.CloseNow()
		ctx, cancel := context.WithTimeout(r.Context(), 3*time.Second)
		defer cancel()
		_ = conn.Write(ctx, websocket.MessageBinary, raw)
		_ = conn.Close(websocket.StatusNormalClosure, "done")
	}))
	t.Cleanup(server.Close)
	client := iii.New("ws" + strings.TrimPrefix(server.URL, "http"))
	t.Cleanup(func() { _ = client.Close() })
	return client, &iii.StreamChannelRef{ChannelID: "test-channel", AccessKey: "test-key", Direction: iii.ChannelRead}
}

func TestCloudButtonAnswerNeedsTheSignedWebhookAndReadsTheButtonId(t *testing.T) {
	config := cloudTestConfig()
	config.DataDir = t.TempDir()
	manager, err := newTestManager(config)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = manager.Shutdown(context.Background()) })
	f := newAttentionFixture(true, true)
	manager.attention = f.service
	f.service.deliver(context.Background(), deliverTo(approvalItem("r_abc123"), "15551234567"))

	raw := cloudButtonDelivery("iii:r_abc123:approve", "Approve")
	client, ref := serveChannel(t, raw)
	forged := cloudReceiveRequest{Headers: map[string]string{"X-Hub-Signature-256": "sha256=" + strings.Repeat("0", 64)}, RequestBody: ref}
	if status := receiveCloudWebhook(context.Background(), manager, client, forged).StatusCode; status != 403 {
		t.Fatalf("a false HMAC was accepted: %d", status)
	}
	select {
	case <-f.link.notified:
		t.Fatal("a false HMAC reached the control plane")
	case <-time.After(300 * time.Millisecond):
	}

	client, ref = serveChannel(t, raw)
	signed := cloudReceiveRequest{Headers: map[string]string{"X-Hub-Signature-256": cloudTestSignature(raw)}, RequestBody: ref}
	if status := receiveCloudWebhook(context.Background(), manager, client, signed).StatusCode; status != 200 {
		t.Fatalf("a signed delivery was refused: %d", status)
	}
	select {
	case <-f.link.notified:
	case <-time.After(5 * time.Second):
		t.Fatal("the signed button reached no one")
	}
	f.link.mu.Lock()
	defer f.link.mu.Unlock()
	if len(f.link.replies) != 1 {
		t.Fatalf("replies: %+v", f.link.replies)
	}
	reply := f.link.replies[0]
	if reply.ItemRef != "r_abc123" || reply.ActionID != "approve" || reply.Sender.ID != "15551234567" || !reply.Sender.Verified {
		t.Fatalf("unexpected reply: %+v", reply)
	}
}

// D-81: an answer from a chat the channel does not send to changes nothing.
func TestAnAnswerFromAnotherChatIsRefused(t *testing.T) {
	f := newAttentionFixture(true, true)
	f.link.sendsTo = "15551234567"
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "15551234567"))
	last := func() sentCloud { return f.cloud[len(f.cloud)-1] }
	for _, in := range []attentionInbound{
		{ButtonID: "iii:r_abc123:approve", QuotedID: "wamid.OUTB"},
		{Text: "approve", QuotedID: "wamid.OUTB"},
	} {
		in.Transport, in.Sender = "cloud", "15550000000"
		f.service.onInbound(ctx, in)
		if last().To != "15550000000" || last().Message.Text != attentionCannotAnswer {
			t.Fatalf("a stranger's answer: %+v", last())
		}
	}
	if len(f.link.replies) != 2 || f.link.replies[0].GivenIn != "15550000000" || f.link.replies[0].Sender.ID != "15550000000" {
		t.Fatalf("replies: %+v", f.link.replies)
	}
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", ButtonID: "iii:r_abc123:approve"})
	if last().Message.Text != attentionApplied {
		t.Fatalf("the person's own answer: %+v", last())
	}
	// Where it was resolved is the person's business.
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_abc123", Outcome: "approved", Where: "whatsapp"})
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15550000000", ButtonID: "iii:r_abc123:deny"})
	if last().Message.Text != attentionCannotAnswer {
		t.Fatalf("a stranger was told where: %+v", last())
	}
}

// D-81: only /start asks for the channel, once it sends somewhere; the chat
// hears one line, the same each time, and nothing else changes.
func TestStartFromAnotherChatAsksThePerson(t *testing.T) {
	ctx := context.Background()
	for name, restarted := range map[string]bool{"a worker that knows": false, "a worker that restarted": true} {
		f := newAttentionFixture(true, true)
		f.link.sendsTo = "15551234567"
		if !restarted {
			f.service.destination = "15551234567"
		}
		f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15550000000", Text: "hello"})
		if len(f.cloud) != 0 {
			t.Fatalf("%s: a message was answered: %+v", name, f.cloud)
		}
		for n := 0; n < 2; n++ {
			f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15550000000", Name: "Bob", Text: " /start "})
			if len(f.cloud) != n+1 || f.cloud[n].To != "15550000000" || f.cloud[n].Message.Text != attentionAcceptFirst {
				t.Fatalf("%s: %+v", name, f.cloud)
			}
		}
		asked := f.link.pairs[len(f.link.pairs)-1]
		if asked.By != "request" || asked.Sender.ID != "15550000000" || *asked.Sender.Label != "Bob (+15550000000)" {
			t.Fatalf("%s: %+v", name, asked)
		}
		if f.service.sendsTo() != "15551234567" {
			t.Fatalf("%s: it sends to %q", name, f.service.sendsTo())
		}
		// Where it already sends, there is nothing to ask.
		before := len(f.link.pairs)
		f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "/start"})
		if len(f.link.pairs) != before {
			t.Fatalf("%s: the destination asked for itself", name)
		}
	}
	// A control plane that is away hears it later.
	f := newAttentionFixture(true, true)
	f.service.destination = "15551234567"
	f.link.err = &iii.InvocationError{Code: "function_not_found"}
	if err := f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15550000000", Text: "/start"}); err == nil {
		t.Fatal("the request was lost")
	}
}

// WhatsApp names one person by their number and by a hidden id: both are the
// chat the channel sends to.
func TestThePersonsHiddenIdIsTheirChatToo(t *testing.T) {
	f := newAttentionFixture(true, true)
	number, hidden := types.NewJID("5511999990000", types.DefaultUserServer), types.NewJID("123456789", types.HiddenUserServer)
	f.service.nativeAlias = func(_ context.Context, _ string, person types.JID) types.JID {
		if person == number {
			return hidden
		}
		return types.EmptyJID
	}
	f.link.sendsTo = number.String()
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), number.String()))
	f.service.onNative(ctx, "main", hidden, hidden, "Ada", false, "1", "NATIVEB")
	if len(f.link.replies) != 1 || f.link.replies[0].GivenIn != number.String() || f.native[len(f.native)-1].Text != attentionApplied {
		t.Fatalf("replies=%+v native=%+v", f.link.replies, f.native)
	}
	f.service.onNative(ctx, "main", hidden, hidden, "Ada", false, "/start", "")
	if len(f.link.pairs) != 0 || !f.service.isDestination(ctx, hidden.String()) {
		t.Fatalf("the person asked for their own chat: %+v", f.link.pairs)
	}
	other := types.NewJID("987", types.HiddenUserServer)
	f.service.onNative(ctx, "main", other, other, "", false, "2", "NATIVEB")
	if f.native[len(f.native)-1].Text != attentionCannotAnswer {
		t.Fatalf("another hidden id: %+v", f.native)
	}
}

// D-81: the person says where it sends. The new chat hears it once, the one of
// before nothing, and its old messages answer nothing.
func TestThePersonMakesItSendSomewhereElse(t *testing.T) {
	ctx := context.Background()
	unknown := func(err error) bool {
		invocation, ok := err.(*iii.InvocationError)
		return ok && invocation.Code == "unknown_destination" && invocation.Message != ""
	}
	typed := func(to string) attentionConnectRequest {
		return attentionConnectRequest{Connected: true, SendsTo: to, Check: true, MachineName: "Work laptop"}
	}
	f := newAttentionFixture(true, true)
	f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "15551234567"))
	f.service.lastSeen.put("15550000000", f.clock)
	for _, wrong := range []string{"bob", "+1 555 999 9999"} {
		if _, err := f.service.connect(ctx, typed(wrong)); !unknown(err) {
			t.Fatalf("%q: %v", wrong, err)
		}
	}
	for n := 0; n < 2; n++ {
		answer, err := f.service.connect(ctx, typed("+1 (555) 000-0000"))
		if err != nil || answer.SendsTo == nil || answer.SendsTo.ID != "15550000000" || *answer.SendsTo.Label != "+15550000000" {
			t.Fatalf("%+v %v", answer, err)
		}
	}
	if len(f.cloud) != 2 || f.cloud[1].To != "15550000000" || !strings.Contains(f.cloud[1].Message.Text, "from Work laptop") {
		t.Fatalf("confirmation: %+v", f.cloud)
	}
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_abc123", Outcome: attentionMoved})
	if len(f.cloud) != 2 {
		t.Fatalf("the old chat heard of it: %+v", f.cloud)
	}
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", ButtonID: "iii:r_abc123:approve"})
	if len(f.link.replies) != 0 || f.cloud[2].Message.Text != attentionCannotAnswer {
		t.Fatalf("an old button: replies=%+v cloud=%+v", f.link.replies, f.cloud)
	}
	// Whom the person accepted is taken as it is, whenever they last wrote.
	if _, err := f.service.connect(ctx, attentionConnectRequest{Connected: true, SendsTo: "15557777777", MachineName: "Work laptop"}); err != nil || f.service.sendsTo() != "15557777777" {
		t.Fatalf("accepted: %q %v", f.service.sendsTo(), err)
	}
	// Disconnected, and connected with nobody to send to: as a new channel.
	for _, connected := range []bool{false, true} {
		f.service.destination = "15557777777"
		if _, err := f.service.connect(ctx, attentionConnectRequest{Connected: connected}); err != nil || f.service.sendsTo() != "" {
			t.Fatalf("connected %t: %q %v", connected, f.service.sendsTo(), err)
		}
	}

	// A linked phone: the number is the one WhatsApp knows.
	n := newAttentionFixture(true, true)
	n.service.config = func(context.Context) (Config, error) { return DefaultConfig(), nil }
	n.service.nativeFind = func(_ context.Context, _ string, phone string) (types.JID, error) {
		if phone == "+5511999990000" {
			return types.NewJID("551199990000", types.DefaultUserServer), nil
		}
		return types.EmptyJID, nil
	}
	if _, err := n.service.connect(ctx, typed("+55 11 88888-0000")); !unknown(err) {
		t.Fatalf("a number without WhatsApp: %v", err)
	}
	answer, err := n.service.connect(ctx, typed("+55 11 99999-0000"))
	if err != nil || answer.SendsTo.ID != "551199990000@s.whatsapp.net" || len(n.native) != 1 {
		t.Fatalf("%+v %v %+v", answer, err, n.native)
	}
}

func TestCloudButtonAnswersAQuestionByTheOptionsPlace(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", ButtonID: "iii:r_q1:answer:1", ButtonRow: "staging"})
	got := f.link.replies[0]
	if got.ActionID != "answer" || got.Input == nil || got.Input.OptionIndex == nil || *got.Input.OptionIndex != 1 || got.Input.Option != nil || got.Input.Text != nil {
		t.Fatalf("unexpected reply: %+v", got)
	}
}

func TestParseCloudAttentionReadsOnlyOurNumberAndPrivateChats(t *testing.T) {
	config := cloudTestConfig().Cloud
	text := cloudTestMessage("t1")
	group := cloudTestMessage("g1")
	group["group_id"] = "120363000000000000"
	other := cloudTestChange(cloudTestMessage("w1"))
	other["value"].(map[string]any)["metadata"] = map[string]any{"phone_number_id": "999"}
	raw, _ := json.Marshal(cloudTestPayload(cloudTestChange(text, group), other))
	got := parseCloudAttention(config, raw)
	if len(got) != 1 || got[0].Sender != "15551234567" || got[0].Text != "Local test café" || got[0].Transport != "cloud" {
		t.Fatalf("unexpected messages: %+v", got)
	}
	if parseCloudAttention(config, []byte("not json")) != nil {
		t.Fatal("garbage was read")
	}
}

func TestTheLabelIsTheNumber(t *testing.T) {
	for id, want := range map[string]string{"15551234567": "+15551234567", "5511999990000@s.whatsapp.net": "+5511999990000", "ana@lid": "ana", "": ""} {
		if got := attentionLabel(id); got != want {
			t.Fatalf("%q: got %q want %q", id, got, want)
		}
	}
}

func TestTheLedgerForgetsTheOldestFirst(t *testing.T) {
	var ledger attentionLedger[int]
	for n := 0; n < attentionRemembers+5; n++ {
		ledger.put("k"+string(rune('a'+n%26))+strings.Repeat("x", n/26), n)
	}
	if _, ok := ledger.get("ka"); ok {
		t.Fatal("the oldest was kept")
	}
	if len(ledger.items) != attentionRemembers {
		t.Fatalf("size %d", len(ledger.items))
	}
}

func TestAQuestionAlwaysCarriesItsTextAndTerminalWaitAndTestHaveNoButtons(t *testing.T) {
	ctx := context.Background()
	f := newAttentionFixture(false, true)
	f.service.deliver(ctx, deliverTo(questionItem("r_n1", "main", "staging"), "15551234567"))
	if text := f.cloud[0].Message.Text; !strings.Contains(text, "Question: ") || strings.Contains(text, "Turn on answers") || len(f.cloud[0].Message.Buttons) != 2 {
		t.Fatalf("unexpected question: %+v", f.cloud[0])
	}
	// terminal_wait and test have no buttons.
	for _, kind := range []string{"terminal_wait", "test"} {
		item := approvalItem("r_" + kind)
		item.Kind, item.FunctionID, item.Actions = kind, "", nil
		before := len(f.cloud)
		if !f.service.deliver(ctx, deliverTo(item, "15551234567")).Delivered {
			t.Fatalf("%s was not delivered", kind)
		}
		if message := f.cloud[before].Message; len(message.Buttons) != 0 || !strings.Contains(message.Text, attentionPhrase(kind)) {
			t.Fatalf("%s: %+v", kind, message)
		}
	}
}

func TestATerminalWaitHasButtonsAndAQuotedTextIsAnAnswer(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	item := approvalItem("r_tw1")
	item.Kind, item.Who, item.FunctionID = "terminal_wait", "Claude Code", ""
	item.Actions = []attentionAction{{ID: "approve", Label: "Approve"}, {ID: "deny", Label: "Deny"}, {ID: "answer", Label: "Answer"}}
	if !f.service.deliver(ctx, deliverTo(item, "15551234567")).Delivered {
		t.Fatal("not delivered")
	}
	message := f.cloud[0].Message
	if len(message.Buttons) != 2 || message.Buttons[0].ID != "iii:r_tw1:approve" || message.Buttons[1].ID != "iii:r_tw1:deny" || !strings.Contains(message.Text, "in your own words") || !strings.Contains(message.Text, "Claude Code is waiting for you") {
		t.Fatalf("unexpected message: %+v", message)
	}
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", ButtonID: "iii:r_tw1:deny", QuotedID: "wamid.OUTB"})
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "use staging", QuotedID: "wamid.OUTB"})
	if len(f.link.replies) != 2 || f.link.replies[0].ActionID != "deny" || f.link.replies[0].Input != nil {
		t.Fatalf("replies: %+v", f.link.replies)
	}
	if got := f.link.replies[1]; got.ActionID != "answer" || got.Input == nil || got.Input.Text == nil || *got.Input.Text != "use staging" {
		t.Fatalf("text answer: %+v", got)
	}
}

func TestTheWindowClosesTwentyFourHoursAfterThePersonsLastMessage(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	status := f.service.status(ctx)
	wantUntil := f.clock.Add(24 * time.Hour).UnixMilli()
	if !status.Ready || status.Account != "456" || status.Window == nil || !status.Window.Open || status.Window.Until != wantUntil {
		t.Fatalf("open window: %+v", status)
	}
	f.clock = f.clock.Add(24*time.Hour + time.Second)
	if status = f.service.status(ctx); status.Window == nil || status.Window.Open {
		t.Fatalf("closed window: %+v", status)
	}
	got := f.service.deliver(ctx, deliverTo(approvalItem("r_w1"), "15551234567"))
	if got.Delivered || got.Reason != "window_closed" || len(f.cloud) != 0 {
		t.Fatalf("a closed window delivered: %+v", got)
	}
	// A new message from the person reopens it.
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", Text: "hello"})
	if got = f.service.deliver(ctx, deliverTo(approvalItem("r_w2"), "15551234567")); !got.Delivered {
		t.Fatalf("a reopened window did not deliver: %+v", got)
	}
	// Native mode has no window.
	native := newAttentionFixture(true, true)
	native.service.config = func(context.Context) (Config, error) { return DefaultConfig(), nil }
	if status = native.service.status(ctx); !status.Ready || status.Account != "5511999990000" || status.Person != "Ada" || status.Window != nil {
		t.Fatalf("native status: %+v", status)
	}
	if got = native.service.deliver(ctx, deliverTo(approvalItem("r_w3"), "5511999990000@s.whatsapp.net")); !got.Delivered {
		t.Fatalf("native delivery needs no window: %+v", got)
	}
}

func TestWithdrawingClosesTheConversationWithAShortLine(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(approvalItem("r_c1"), "15551234567"))
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_c1", Outcome: "answered", Where: "slack", Answer: "Ship it"})
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_c1", Outcome: "answered", Where: "slack", Answer: "Ship it"})
	if len(f.cloud) != 2 || f.cloud[1].Message.Text != "You answered Ship it." || f.cloud[1].To != "15551234567" {
		t.Fatalf("closing line: %+v", f.cloud)
	}
	f.service.deliver(ctx, deliverTo(approvalItem("r_c2"), "5511999990000@s.whatsapp.net"))
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_c2", Outcome: "approved", Where: "console"})
	if last := f.native[len(f.native)-1]; last.Text != "Answered on the Console." {
		t.Fatalf("native closing line: %+v", last)
	}
	// What was answered here is not repeated here.
	f.service.deliver(ctx, deliverTo(approvalItem("r_c3"), "15551234567"))
	before := len(f.cloud)
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_c3", Outcome: "approved", Where: "whatsapp"})
	if len(f.cloud) != before {
		t.Fatal("a closing line repeated the confirmation")
	}
}

func TestAnotherMachinesItemGetsNoAnswerBack(t *testing.T) {
	f := newAttentionFixture(false, true)
	f.link.reason = "unknown_item"
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(approvalItem("r_abc123"), "5511999990000@s.whatsapp.net"))
	before := len(f.native)
	person := types.NewJID("5511999990000", types.DefaultUserServer)
	f.service.onNative(ctx, "main", person, person, "", false, "1", "NATIVEB")
	if len(f.link.replies) != 1 || len(f.native) != before {
		t.Fatalf("replies %d, native %d -> %d", len(f.link.replies), before, len(f.native))
	}
}

func TestAnItemThatClosedOnItsOwnSaysOnlyClosed(t *testing.T) {
	f := newAttentionFixture(true, true)
	ctx := context.Background()
	f.service.deliver(ctx, deliverTo(approvalItem("r_c1"), "15551234567"))
	f.service.withdraw(ctx, attentionWithdrawRequest{ItemRef: "r_c1", Outcome: "dismissed", Where: ""})
	if last := f.cloud[len(f.cloud)-1]; last.Message.Text != "Closed." {
		t.Fatalf("closing line: %+v", last)
	}
	f.service.onInbound(ctx, attentionInbound{Transport: "cloud", Sender: "15551234567", ButtonID: "iii:r_c1:approve"})
	if got := f.cloud[len(f.cloud)-1].Message.Text; got != "This was already closed." {
		t.Fatalf("later answer: %q", got)
	}
}
