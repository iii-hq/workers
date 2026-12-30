package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/types"
	"go.mau.fi/whatsmeow/types/events"
	"google.golang.org/protobuf/proto"
)

type fakeDesk struct {
	mu       sync.Mutex
	messages []inboundMessage
	accepted bool
	// err is what a control plane that is away, or has just started, answers.
	err error
}

func (d *fakeDesk) Received(_ context.Context, message inboundMessage) (inboundReceived, error) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.err != nil {
		return inboundReceived{}, d.err
	}
	d.messages = append(d.messages, message)
	return inboundReceived{Accepted: d.accepted, ThreadID: "t1"}, nil
}
func (d *fakeDesk) reported() []inboundMessage {
	d.mu.Lock()
	defer d.mu.Unlock()
	return append([]inboundMessage(nil), d.messages...)
}

type inboundNativeSend struct {
	Session string
	Chat    types.JID
	Text    string
	Quote   *inboundQuote
}

type inboundFixture struct {
	service   *inboundService
	desk      *fakeDesk
	clock     time.Time
	itemsChat string
	cloudOn   bool
	mu        sync.Mutex
	earlier   []inboundEarlier
	quotes    map[string]*inboundQuote
	native    []inboundNativeSend
	cloud     []sentCloud
}

const (
	inboundOwnJID   = "5511999990000@s.whatsapp.net"
	inboundBobJID   = "5511888880000@s.whatsapp.net"
	inboundGroupJID = "120363000000000001@g.us"
)

func inboundJID(t *testing.T, raw string) types.JID {
	t.Helper()
	jid, err := types.ParseJID(raw)
	if err != nil {
		t.Fatal(err)
	}
	return jid
}

func newInboundFixture() *inboundFixture {
	f := &inboundFixture{desk: &fakeDesk{accepted: true}, clock: time.Date(2026, 12, 21, 12, 0, 0, 0, time.UTC), cloudOn: true, quotes: map[string]*inboundQuote{}}
	f.service = &inboundService{
		desk: f.desk,
		config: func(context.Context) (Config, error) {
			config := cloudTestConfig()
			config.Cloud.Enabled = f.cloudOn
			return config, nil
		},
		isItemsChat: func(chat string) bool { return f.itemsChat != "" && chat == f.itemsChat },
		isDelivery:  func(id string) bool { return id == "wamid.ITEM" },
		groupName:   func(context.Context, string, types.JID) string { return "Family" },
		earlier: func(context.Context, string, types.JID, string) []inboundEarlier {
			return f.earlier
		},
		quoteOf: func(_ context.Context, _ string, _ types.JID, id string) *inboundQuote { return f.quotes[id] },
		nativeSend: func(_ context.Context, session string, chat types.JID, text string, quote *inboundQuote) (string, error) {
			f.mu.Lock()
			defer f.mu.Unlock()
			f.native = append(f.native, inboundNativeSend{session, chat, text, quote})
			return "NATIVEOUT", nil
		},
		cloudSend: func(_ context.Context, _ Config, to string, message cloudOutbound) (string, error) {
			f.mu.Lock()
			defer f.mu.Unlock()
			f.cloud = append(f.cloud, sentCloud{to, message})
			return "wamid.OUT", nil
		},
		now: func() time.Time { return f.clock },
	}
	return f
}

// liveMessage is a synthetic whatsmeow message event.
func liveMessage(t *testing.T, chat, sender string, fromMe bool, text string, ci *waE2E.ContextInfo) *events.Message {
	t.Helper()
	chatJID := inboundJID(t, chat)
	return &events.Message{
		Info: types.MessageInfo{
			MessageSource: types.MessageSource{Chat: chatJID, Sender: inboundJID(t, sender), IsFromMe: fromMe, IsGroup: chatJID.Server == types.GroupServer},
			ID:            "MSG" + text,
			PushName:      "Bob",
			Timestamp:     time.Date(2026, 12, 21, 11, 0, 0, 0, time.UTC),
		},
		Message: &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String(text), ContextInfo: ci}},
	}
}

func (f *inboundFixture) native_(t *testing.T, e *events.Message) {
	t.Helper()
	view := nativeMessageView(e, "live")
	_ = f.service.onNative(context.Background(), nativeInboundOf("main", e, view, inboundJID(t, inboundOwnJID), types.EmptyJID))
}

func TestNativeDirectMessageFromSomeoneElseIsADm(t *testing.T) {
	f := newInboundFixture()
	f.earlier = []inboundEarlier{{MessageRef: "OLD1", From: inboundFrom{ID: inboundBobJID, Label: "Bob"}, Text: "hi", At: 1}}
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, "Lunch?", nil))
	got := f.desk.reported()
	if len(got) != 1 {
		t.Fatalf("reported %d messages", len(got))
	}
	m := got[0]
	if m.Why != "dm" || m.ThreadRef != "main:"+inboundBobJID || m.MessageRef != "MSGLunch?" || m.Text != "Lunch?" || m.Channel != "whatsapp" || m.Account != "main" || m.Contract != 1 {
		t.Fatalf("unexpected message: %+v", m)
	}
	if m.From.ID != inboundBobJID || m.From.Label != "Bob" || m.From.Me || m.Where == nil || m.Where.Kind != "dm" || m.Where.Label != "" {
		t.Fatalf("unexpected sender or place: %+v", m)
	}
	if m.At != time.Date(2026, 12, 21, 11, 0, 0, 0, time.UTC).UnixMilli() {
		t.Fatalf("at = %d", m.At)
	}
	if len(m.Earlier) != 1 || m.Earlier[0].MessageRef != "OLD1" {
		t.Fatalf("the first message of a thread carries what came before: %+v", m.Earlier)
	}
	// A second message in the same thread carries no history.
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, "Hello?", nil))
	if second := f.desk.reported()[1]; len(second.Earlier) != 0 {
		t.Fatalf("a later message carried history: %+v", second.Earlier)
	}
}

func TestNativeGroupMessagesCountOnlyWhenTheyMentionOrQuoteThePerson(t *testing.T) {
	f := newInboundFixture()
	mention := &waE2E.ContextInfo{MentionedJID: []string{inboundOwnJID}}
	quoteMe := &waE2E.ContextInfo{StanzaID: proto.String("MINE"), Participant: proto.String(inboundOwnJID), QuotedMessage: &waE2E.Message{Conversation: proto.String("my text")}}
	quoteOther := &waE2E.ContextInfo{StanzaID: proto.String("THEIRS"), Participant: proto.String("5511777770000@s.whatsapp.net"), QuotedMessage: &waE2E.Message{Conversation: proto.String("their text")}}
	f.native_(t, liveMessage(t, inboundGroupJID, inboundBobJID, false, "noise", nil))
	f.native_(t, liveMessage(t, inboundGroupJID, inboundBobJID, false, "to someone else", &waE2E.ContextInfo{MentionedJID: []string{"5511777770000@s.whatsapp.net"}}))
	f.native_(t, liveMessage(t, inboundGroupJID, inboundBobJID, false, "quote of another", quoteOther))
	if got := f.desk.reported(); len(got) != 0 {
		t.Fatalf("group chatter was reported: %+v", got)
	}
	f.native_(t, liveMessage(t, inboundGroupJID, inboundBobJID, false, "hey ada", mention))
	f.native_(t, liveMessage(t, inboundGroupJID, inboundBobJID, false, "about your point", quoteMe))
	got := f.desk.reported()
	if len(got) != 2 || got[0].Why != "mention" || got[1].Why != "reply" {
		t.Fatalf("unexpected reports: %+v", got)
	}
	if got[0].Where == nil || got[0].Where.Kind != "group" || got[0].Where.Label != "Family" || got[0].ThreadRef != "main:"+inboundGroupJID {
		t.Fatalf("unexpected place: %+v", got[0])
	}
}

func TestNativeMessageMentioningTheLinkedAccountByItsLID(t *testing.T) {
	f := newInboundFixture()
	e := liveMessage(t, inboundGroupJID, inboundBobJID, false, "hey", &waE2E.ContextInfo{MentionedJID: []string{"9999@lid"}})
	view := nativeMessageView(e, "live")
	in := nativeInboundOf("main", e, view, inboundJID(t, inboundOwnJID), inboundJID(t, "9999@lid"))
	f.service.onNative(context.Background(), in)
	if got := f.desk.reported(); len(got) != 1 || got[0].Why != "mention" {
		t.Fatalf("a mention by LID was missed: %+v", got)
	}
}

func TestNativeOwnMessageIsTheirsOnlyInAReportedThread(t *testing.T) {
	f := newInboundFixture()
	// The worker does not know the thread yet: the control plane says it has none.
	f.desk.accepted = false
	f.native_(t, liveMessage(t, inboundBobJID, inboundOwnJID, true, "unprompted", nil))
	f.native_(t, liveMessage(t, inboundBobJID, inboundOwnJID, true, "again", nil))
	if got := f.desk.reported(); len(got) != 1 {
		t.Fatalf("the control plane was asked %d times about a thread it does not have", len(got))
	}
	f.desk.accepted = true
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, "Lunch?", nil))
	f.native_(t, liveMessage(t, inboundBobJID, inboundOwnJID, true, "Noon works", nil))
	got := f.desk.reported()
	if len(got) != 3 {
		t.Fatalf("reported %d messages", len(got))
	}
	own := got[2]
	if !own.From.Me || own.Why != "" || own.Text != "Noon works" || own.ThreadRef != "main:"+inboundBobJID {
		t.Fatalf("unexpected own message: %+v", own)
	}
	encoded, _ := json.Marshal(own)
	if strings.Contains(string(encoded), `"why"`) || !strings.Contains(string(encoded), `"me":true`) {
		t.Fatalf("wire shape: %s", encoded)
	}
}

func TestNativeThreadTheControlPlaneRefusedIsNotRemembered(t *testing.T) {
	f := newInboundFixture()
	f.desk.accepted = false
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, "Lunch?", nil))
	f.native_(t, liveMessage(t, inboundBobJID, inboundOwnJID, true, "Noon works", nil))
	if got := f.desk.reported(); len(got) != 1 {
		t.Fatalf("an answer in an unreported thread was reported: %+v", got)
	}
}

func TestNativeStatusBroadcastAndTheItemsChatAreLeftOut(t *testing.T) {
	f := newInboundFixture()
	f.native_(t, liveMessage(t, "status@broadcast", inboundBobJID, false, "my status", nil))
	f.native_(t, liveMessage(t, "120363000000000002@newsletter", inboundBobJID, false, "news", nil))
	f.itemsChat = inboundBobJID
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, "1", nil))
	if got := f.desk.reported(); len(got) != 0 {
		t.Fatalf("left-out chats were reported: %+v", got)
	}
	f.itemsChat = ""
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, "1", nil))
	if got := f.desk.reported(); len(got) != 1 {
		t.Fatalf("the same chat was not reported once it is not the items chat: %+v", got)
	}
}

func TestNativeMediaIsReportedByNameAndReactionsAreNot(t *testing.T) {
	f := newInboundFixture()
	e := liveMessage(t, inboundBobJID, inboundBobJID, false, "", nil)
	e.Message = &waE2E.Message{DocumentMessage: &waE2E.DocumentMessage{FileName: proto.String("menu.pdf"), Caption: proto.String("the menu")}}
	f.native_(t, e)
	e = liveMessage(t, inboundBobJID, inboundBobJID, false, "", nil)
	e.Info.ID = "REACT"
	e.Message = &waE2E.Message{ReactionMessage: &waE2E.ReactionMessage{Text: proto.String("👍")}}
	f.native_(t, e)
	got := f.desk.reported()
	if len(got) != 1 || got[0].Text != "the menu" || len(got[0].Attachments) != 1 || got[0].Attachments[0].Name != "menu.pdf" || got[0].Attachments[0].Kind != "file" {
		t.Fatalf("unexpected reports: %+v", got)
	}
}

func TestNativeTextIsClippedTo24KiB(t *testing.T) {
	f := newInboundFixture()
	f.native_(t, liveMessage(t, inboundBobJID, inboundBobJID, false, strings.Repeat("é", inboundMaxText), nil))
	got := f.desk.reported()
	if len(got) != 1 || len(got[0].Text) != inboundMaxText || strings.ContainsRune(got[0].Text, '\uFFFD') {
		t.Fatalf("text length %d", len(got[0].Text))
	}
}

func TestNativeReplySendsTextAndQuotesInAGroup(t *testing.T) {
	f := newInboundFixture()
	response := f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "main:" + inboundBobJID, Text: "Noon works", InReplyTo: "MSG1"})
	if response.Refused != nil || response.MessageRef != "NATIVEOUT" || response.At != f.clock.UnixMilli() {
		t.Fatalf("unexpected response: %+v", response)
	}
	if len(f.native) != 1 || f.native[0].Session != "main" || f.native[0].Chat.String() != inboundBobJID || f.native[0].Text != "Noon works" || f.native[0].Quote != nil {
		t.Fatalf("a 1:1 answer is plain text: %+v", f.native)
	}
	quote := &inboundQuote{MessageID: "MSG2", Sender: inboundJID(t, inboundBobJID), Text: "hey ada"}
	f.quotes["MSG2"] = quote
	response = f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "main:" + inboundGroupJID, Text: "On it", InReplyTo: "MSG2"})
	if response.Refused != nil || len(f.native) != 2 || f.native[1].Quote != quote || f.native[1].Chat.String() != inboundGroupJID {
		t.Fatalf("a group answer quotes the message: %+v / %+v", response, f.native)
	}
	// A quote the archive no longer has is a plain message, not a failure.
	f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "main:" + inboundGroupJID, Text: "On it", InReplyTo: "GONE"})
	if len(f.native) != 3 || f.native[2].Quote != nil {
		t.Fatalf("unexpected send: %+v", f.native[2])
	}
	encoded, _ := json.Marshal(response)
	if string(encoded) != `{"message_ref":"NATIVEOUT","at":`+strings.TrimSpace(string(encoded[strings.Index(string(encoded), `"at":`)+5:len(encoded)-1]))+`}` {
		t.Fatalf("wire shape: %s", encoded)
	}
}

func TestReplyRefusesWhatItCannotSend(t *testing.T) {
	f := newInboundFixture()
	for name, request := range map[string]inboundReplyRequest{
		"no text":        {ThreadRef: "main:" + inboundBobJID, Text: "  "},
		"no chat":        {ThreadRef: "main", Text: "hi"},
		"a bad chat":     {ThreadRef: "main:not a jid", Text: "hi"},
		"a broadcast":    {ThreadRef: "main:status@broadcast", Text: "hi"},
		"cloud disabled": {ThreadRef: "cloud:15551234567", Text: "hi"},
	} {
		f.cloudOn = name != "cloud disabled"
		if name == "cloud disabled" {
			f.cloudOn = false
		}
		response := f.service.reply(context.Background(), request)
		if response.Refused == nil || response.Refused.Reason != "failed" {
			t.Fatalf("%s: %+v", name, response)
		}
	}
	f.service.nativeSend = func(context.Context, string, types.JID, string, *inboundQuote) (string, error) {
		return "", errors.New("offline")
	}
	response := f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "main:" + inboundBobJID, Text: "hi"})
	encoded, _ := json.Marshal(response)
	if string(encoded) != `{"refused":{"reason":"failed"}}` {
		t.Fatalf("wire shape: %s", encoded)
	}
}

func cloudWebhook(messages ...map[string]any) []byte {
	raw, _ := json.Marshal(cloudTestPayload(cloudTestChange(messages...)))
	return raw
}

func TestCloudEverythingToTheNumberIsADmExceptTheItemsChat(t *testing.T) {
	f := newInboundFixture()
	config := cloudTestConfig().Cloud
	other := cloudTestMessage("wamid.A")
	f.service.onCloudDelivery(context.Background(), config, cloudWebhook(other))
	got := f.desk.reported()
	if len(got) != 1 {
		t.Fatalf("reported %d messages", len(got))
	}
	m := got[0]
	if m.Why != "dm" || m.ThreadRef != "cloud:15551234567" || m.MessageRef != "wamid.A" || m.Text != "Local test café" || m.From.ID != "15551234567" || m.From.Label != "Test sender" || m.Where == nil || m.Where.Kind != "dm" || m.At != 1700000000000 {
		t.Fatalf("unexpected message: %+v", m)
	}
	// The items chat, a button press and a quote of an item are answers, not messages.
	f.itemsChat = "15551234567"
	f.service.onCloudDelivery(context.Background(), config, cloudWebhook(cloudTestMessage("wamid.B")))
	f.itemsChat = ""
	quoting := cloudTestMessage("wamid.C")
	quoting["context"] = map[string]any{"id": "wamid.ITEM"}
	button := map[string]any{"id": "wamid.D", "from": "15551234567", "timestamp": "1700000000", "type": "interactive", "interactive": map[string]any{"button_reply": map[string]any{"id": "iii:r_1:approve", "title": "Approve"}}}
	group := cloudTestMessage("wamid.E")
	group["group_id"] = "G1"
	f.service.onCloudDelivery(context.Background(), config, cloudWebhook(quoting, button, group))
	if got := f.desk.reported(); len(got) != 1 {
		t.Fatalf("answers to items or group messages were reported: %+v", got)
	}
	// Another number's webhook is not this account's.
	foreign := cloudTestConfig().Cloud
	foreign.PhoneNumberID = "999"
	f.service.onCloudDelivery(context.Background(), foreign, cloudWebhook(cloudTestMessage("wamid.F")))
	if got := f.desk.reported(); len(got) != 1 {
		t.Fatalf("another number's message was reported")
	}
}

func TestCloudMediaIsReportedByName(t *testing.T) {
	f := newInboundFixture()
	image := map[string]any{"id": "wamid.IMG", "from": "15551234567", "timestamp": "1700000000", "type": "image", "image": map[string]any{"caption": "look", "id": "m1"}}
	document := map[string]any{"id": "wamid.DOC", "from": "15551234567", "timestamp": "1700000000", "type": "document", "document": map[string]any{"filename": "menu.pdf", "id": "m2"}}
	f.service.onCloudDelivery(context.Background(), cloudTestConfig().Cloud, cloudWebhook(image, document))
	got := f.desk.reported()
	if len(got) != 2 || got[0].Text != "look" || got[0].Attachments[0].Name != "image" || got[0].Attachments[0].Kind != "image" || got[1].Attachments[0].Name != "menu.pdf" || got[1].Attachments[0].Kind != "file" {
		t.Fatalf("unexpected reports: %+v", got)
	}
}

func TestCloudReplyQuotesTheContactsMessageAndRespectsTheWindow(t *testing.T) {
	f := newInboundFixture()
	f.service.onCloudDelivery(context.Background(), cloudTestConfig().Cloud, cloudWebhook(cloudTestMessage("wamid.A")))
	f.clock = time.Unix(1700000000, 0).Add(23 * time.Hour)
	response := f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "cloud:15551234567", Text: "Thanks!", InReplyTo: "wamid.A"})
	if response.Refused != nil || response.MessageRef != "wamid.OUT" {
		t.Fatalf("unexpected response: %+v", response)
	}
	if len(f.cloud) != 1 || f.cloud[0].To != "15551234567" || f.cloud[0].Message.Text != "Thanks!" || f.cloud[0].Message.ReplyTo != "wamid.A" {
		t.Fatalf("unexpected send: %+v", f.cloud)
	}
	body, err := cloudOutboundPayload("15551234567", f.cloud[0].Message)
	if err != nil {
		t.Fatal(err)
	}
	if context, _ := body["context"].(map[string]any); context["message_id"] != "wamid.A" {
		t.Fatalf("the payload does not carry context.message_id: %v", body)
	}
	f.clock = time.Unix(1700000000, 0).Add(24*time.Hour + time.Second)
	response = f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "cloud:15551234567", Text: "Thanks!", InReplyTo: "wamid.A"})
	if response.Refused == nil || response.Refused.Reason != "window_closed" || len(f.cloud) != 1 {
		t.Fatalf("a closed window sent or did not say so: %+v", response)
	}
	// A contact who writes again reopens it.
	f.service.onCloudDelivery(context.Background(), cloudTestConfig().Cloud, cloudWebhook(map[string]any{"id": "wamid.B", "from": "15551234567", "timestamp": "1700090000", "type": "text", "text": map[string]any{"body": "again"}}))
	f.clock = time.Unix(1700090000, 0).Add(time.Hour)
	if response = f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "cloud:15551234567", Text: "Hi", InReplyTo: "wamid.B"}); response.Refused != nil {
		t.Fatalf("a new message did not reopen the window: %+v", response)
	}
	// A cloud send error is a failure, not a closed window.
	f.service.cloudSend = func(context.Context, Config, string, cloudOutbound) (string, error) {
		return "", errors.New("meta said no")
	}
	if response = f.service.reply(context.Background(), inboundReplyRequest{ThreadRef: "cloud:15551234567", Text: "Hi"}); response.Refused == nil || response.Refused.Reason != "failed" {
		t.Fatalf("unexpected response: %+v", response)
	}
}

func TestInboundSendsAsFollowsTheMode(t *testing.T) {
	config := DefaultConfig()
	if inboundSendsAs(config) != "person" {
		t.Fatal("native sends as the person")
	}
	config.Cloud.Enabled = true
	if inboundSendsAs(config) != "number" {
		t.Fatal("Cloud sends as the number")
	}
}

func TestInboundWireShapeMatchesTheContract(t *testing.T) {
	encoded, err := json.Marshal(inboundMessage{Contract: 1, Channel: "whatsapp", ThreadRef: "main:x", MessageRef: "m", From: inboundFrom{ID: "a", Label: "A"}, Why: "dm", Where: &inboundWhere{Kind: "dm"}, Text: "t", At: 5})
	if err != nil {
		t.Fatal(err)
	}
	want := `{"contract":1,"channel":"whatsapp","thread_ref":"main:x","message_ref":"m","from":{"id":"a","label":"A"},"why":"dm","where":{"kind":"dm"},"text":"t","at":5}`
	if string(encoded) != want {
		t.Fatalf("got  %s\nwant %s", encoded, want)
	}
}

func TestCloudAPIBaseGuard(t *testing.T) {
	for raw, want := range map[string]string{
		"":                             cloudDefaultBase,
		" https://graph.facebook.com/": cloudDefaultBase,
		"https://graph.facebook.com":   cloudDefaultBase,
	} {
		if got, err := cloudAPIBase(raw); err != nil || got != want {
			t.Fatalf("%q -> %q, %v", raw, got, err)
		}
	}
	loopback := []string{"http://127.0.0.1:18992", "http://localhost:18992/", "http://[::1]:18992"}
	for _, raw := range loopback {
		if _, err := cloudAPIBase(raw); err == nil {
			t.Fatalf("%q was accepted without %s", raw, cloudLoopbackEnv)
		}
	}
	t.Setenv(cloudLoopbackEnv, "1")
	for _, raw := range loopback {
		if got, err := cloudAPIBase(raw); err != nil || got != strings.TrimSuffix(raw, "/") {
			t.Fatalf("%q -> %q, %v", raw, got, err)
		}
	}
	for _, raw := range []string{
		"http://graph.facebook.com",       // not TLS
		"https://evil.example.com",        // not Meta
		"http://example.com:18992",        // http only on loopback
		"http://10.0.0.5:18992",           // private is not loopback
		"https://graph.facebook.com.evil", // a lookalike
		"https://graph.facebook.com/v26.0",
		"https://user:pass@graph.facebook.com",
		"https://graph.facebook.com?x=1",
		"http://127.0.0.1:1/x",
		"graph.facebook.com",
		"ftp://127.0.0.1",
	} {
		if got, err := cloudAPIBase(raw); err == nil {
			t.Fatalf("%q was accepted as %q", raw, got)
		}
	}
	t.Setenv(cloudLoopbackEnv, "true")
	if _, err := cloudAPIBase("http://127.0.0.1:1"); err == nil {
		t.Fatal("only 1 allows the loopback")
	}
}

func TestCloudAPIBaseURLValidatesAndRoutesRequests(t *testing.T) {
	var hits []string
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		hits = append(hits, r.URL.Path+" "+r.Header.Get("Authorization"))
		_, _ = w.Write([]byte(`{"messages":[{"id":"wamid.FAKE"}]}`))
	}))
	defer server.Close()
	config := cloudTestConfig()
	config.Cloud.APIBaseURL = server.URL
	if err := config.Validate(); err == nil || !strings.Contains(err.Error(), "cloud.api_base_url") {
		t.Fatalf("a loopback root without the env was accepted: %v", err)
	}
	client := newCloudClient()
	if _, err := client.send(context.Background(), config, "15551234567", map[string]any{"type": "text"}); err == nil || len(hits) != 0 {
		t.Fatalf("the token was sent to a root the guard refuses: %v %v", err, hits)
	}
	t.Setenv(cloudLoopbackEnv, "1")
	if err := config.Validate(); err != nil {
		t.Fatal(err)
	}
	sent, err := client.send(context.Background(), config, "15551234567", map[string]any{"type": "text"})
	if err != nil || sent.MessageID != "wamid.FAKE" {
		t.Fatalf("send: %+v, %v", sent, err)
	}
	if len(hits) != 1 || hits[0] != "/v26.0/456/messages Bearer test-access-secret" {
		t.Fatalf("unexpected requests: %v", hits)
	}
}
