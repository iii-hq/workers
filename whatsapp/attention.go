package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"
	"unicode"
	"unicode/utf8"

	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
	"go.mau.fi/whatsmeow"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"
)

// WhatsApp as an attention channel (company view §1.7): what needs the person
// goes to their number, and their answer comes back through the platform's own
// authenticated entry.
//
// The control plane decides when to deliver and what goes (a closed item).
// This worker only carries it. Only the chat it sends to answers, an old message
// too (D-81); the worker says who answered and in which chat, and whether the
// platform proved it:
//
//   - Cloud API: an interactive message (buttons, or a list for more than three
//     options) whose button ids carry the item_ref and the action. The webhook's
//     HMAC is checked before anything is read; the sender is the message's wa_id.
//   - Native (whatsmeow): text with numbered options; the person answers with a
//     number quoting the message. The sender is the sender's JID.
//   - Destination: the chat of the first message the number receives while the
//     channel has no destination yet. The worker tells the control plane
//     (channels::pair) and keeps it in its own state. From then on only the
//     person changes it, in the Console: /start from another chat asks them.
//
// Every function here answers only the control plane.

const (
	attentionChannel   = "whatsapp"
	attentionPairFn    = "control-plane::channels::pair"
	attentionReplyFn   = "control-plane::channels::reply"
	attentionReference = "control-plane::status"
	attentionRemembers = 256
	attentionCallLimit = 15 * time.Second
	attentionButtonTag = "iii:"
	// What a chat that asked to receive is told while the channel sends
	// somewhere else, and what whoever answers from there is told.
	attentionAcceptFirst  = "The owner of this machine has to accept this chat first."
	attentionCannotAnswer = "Nothing was changed: this chat can't answer that."
	// attentionMoved is the outcome of an item that went to another chat, and
	// where it was resolved: nowhere yet.
	attentionMoved = "moved"
)

// Wire shapes of the channel contract (crates/activity/src/channel.rs).

type attentionAction struct {
	ID    string `json:"id"`
	Label string `json:"label"`
}
type attentionQuestion struct {
	Text     string   `json:"text"`
	Options  []string `json:"options"`
	Multiple bool     `json:"multiple"`
}
type attentionAsks struct {
	Title   string   `json:"title"`
	Changes []string `json:"changes,omitempty"`
}
type attentionItem struct {
	Contract   int                `json:"contract"`
	ItemRef    string             `json:"item_ref"`
	Machine    string             `json:"machine"`
	Project    *string            `json:"project"`
	Kind       string             `json:"kind"`
	Severity   string             `json:"severity"`
	Who        string             `json:"who"`
	FunctionID string             `json:"function_id,omitempty"`
	Asks       *attentionAsks     `json:"asks,omitempty"`
	Question   *attentionQuestion `json:"question,omitempty"`
	Actions    []attentionAction  `json:"actions"`
	CreatedAt  int64              `json:"created_at"`
}
type attentionDeliverRequest struct {
	Item attentionItem `json:"item"`
	To   struct {
		SenderID string `json:"sender_id"`
	} `json:"to"`
}
type attentionDeliverResponse struct {
	Delivered bool   `json:"delivered"`
	Reason    string `json:"reason,omitempty"`
}
type attentionWithdrawRequest struct {
	ItemRef string `json:"item_ref"`
	Outcome string `json:"outcome"`
	Where   string `json:"where"`
	Answer  string `json:"answer,omitempty"`
}
type attentionWithdrawResponse struct{}
type attentionStatusRequest struct{}
type attentionWindow struct {
	Open  bool  `json:"open"`
	Until int64 `json:"until,omitempty"`
}
type attentionStatusResponse struct {
	Ready   bool             `json:"ready"`
	Account string           `json:"account,omitempty"`
	Window  *attentionWindow `json:"window,omitempty"`
	// Person is the person's name as this channel shows them to others.
	Person string `json:"person,omitempty"`
	// ReadSince (Unix ms): nothing that arrived after it is missing.
	ReadSince int64 `json:"read_since,omitempty"`
}
type attentionSender struct {
	ID    string  `json:"id"`
	Label *string `json:"label,omitempty"`
}
type attentionPairRequest struct {
	Channel string          `json:"channel"`
	Sender  attentionSender `json:"sender"`
	// By is what makes the worker say it: a message, or a request (/start).
	By string `json:"by,omitempty"`
	// Text is that message: the person reads it with who the channel sends to.
	Text string `json:"text,omitempty"`
}

// attentionConnectRequest: the person connected or disconnected the channel in
// the Console.
type attentionConnectRequest struct {
	Connected bool `json:"connected"`
	// SendsTo is where the channel sends, by the person's word. With Check they
	// typed it, and it may be nowhere this worker reaches (unknown_destination);
	// with MachineName it is news to that chat.
	SendsTo     string `json:"sends_to,omitempty"`
	Check       bool   `json:"check,omitempty"`
	MachineName string `json:"machine_name,omitempty"`
}
type attentionConnectResponse struct {
	SendsTo *attentionSender `json:"sends_to,omitempty"`
}
type attentionPairResponse struct {
	Paired      bool   `json:"paired"`
	MachineName string `json:"machine_name,omitempty"`
	// SendsTo is where the channel already sent. When it is not paired it still
	// does.
	SendsTo string `json:"sends_to,omitempty"`
	// Pending: the person was asked and has to accept this chat first.
	Pending bool `json:"pending,omitempty"`
}
type attentionReplyInput struct {
	Option      *string `json:"option,omitempty"`
	Text        *string `json:"text,omitempty"`
	OptionIndex *int    `json:"option_index,omitempty"`
}
type attentionReplySender struct {
	ID       string  `json:"id"`
	Verified bool    `json:"verified"`
	Label    *string `json:"label,omitempty"`
}
type attentionReplyRequest struct {
	Channel  string               `json:"channel"`
	ItemRef  string               `json:"item_ref"`
	ActionID string               `json:"action_id"`
	Input    *attentionReplyInput `json:"input,omitempty"`
	Sender   attentionReplySender `json:"sender"`
	// GivenIn is the chat it was given in: only where the channel sends answers.
	GivenIn string `json:"given_in"`
}
type attentionReplyResponse struct {
	Result string `json:"result"`
	Reason string `json:"reason,omitempty"`
	// Standing is the decision that came first, when the item is closed and it is known.
	Standing string `json:"standing,omitempty"`
}

// attentionManifest is what the control plane finds in the metadata of
// whatsapp::attention::deliver.
//
// sendsAs is who answers to reported messages go out as (inboundSendsAs).
func attentionMetadata(sendsAs string) json.RawMessage {
	raw, _ := json.Marshal(map[string]any{
		"internal": true,
		"iii.attention_channel": map[string]any{
			"contract": 1, "channel": attentionChannel, "label": "WhatsApp",
			"deliver":  "whatsapp::attention::deliver",
			"withdraw": "whatsapp::attention::withdraw",
			"status":   "whatsapp::attention::status",
			"connect":  "whatsapp::attention::connect",
			"pairing":  "message",
			"inbound":  map[string]any{"reply": inboundReplyFn, "sends_as": sendsAs},
		},
	})
	return raw
}

// controlPlaneGate accepts only the worker that registers control-plane::status:
// the engine stamps the caller's worker id and name, the gate asks
// engine::workers::info for that name in this worker's namespace, and accepts
// when it is the same connection and it registers the reference. A name alone
// proves nothing, and an observer's activation is never the worker's own call.
type controlPlaneGate struct {
	namespace string
	lookup    func(ctx context.Context, payload any) (json.RawMessage, error)
	mu        sync.Mutex
	trusted   map[string]bool
}

func newControlPlaneGate(client *iii.Client) *controlPlaneGate {
	return &controlPlaneGate{
		namespace: Namespace(),
		lookup: func(ctx context.Context, payload any) (json.RawMessage, error) {
			return controlCall(ctx, client, "engine::workers::info", payload)
		},
		trusted: map[string]bool{},
	}
}

func (g *controlPlaneGate) require(ctx context.Context) error {
	invocation, ok := iii.InvocationFromContext(ctx)
	if g.allowed(ctx, invocation, ok) {
		return nil
	}
	return &iii.InvocationError{Code: "FORBIDDEN", Message: "only the worker that registers " + attentionReference + " may call this"}
}

func (g *controlPlaneGate) allowed(ctx context.Context, invocation iii.Invocation, ok bool) bool {
	if !ok || invocation.Activation != nil || invocation.Caller == nil {
		return false
	}
	id, name := invocation.Caller.WorkerID, invocation.Caller.WorkerName
	if id == "" || name == "" {
		return false
	}
	g.mu.Lock()
	known := g.trusted[id]
	g.mu.Unlock()
	if known {
		return true
	}
	lookupCtx, cancel := context.WithTimeout(ctx, 1500*time.Millisecond)
	defer cancel()
	info, err := g.lookup(lookupCtx, map[string]any{"name": name, "namespace": g.namespace})
	if err != nil || !registersReference(info, id, g.namespace, attentionReference) {
		return false
	}
	g.mu.Lock()
	if len(g.trusted) >= 64 {
		g.trusted = map[string]bool{}
	}
	g.trusted[id] = true
	g.mu.Unlock()
	return true
}

// registersReference reports whether an engine::workers::info answer is the
// connection workerID and it registers reference in namespace.
func registersReference(info json.RawMessage, workerID, namespace, reference string) bool {
	var answer struct {
		Worker struct {
			ID string `json:"id"`
		} `json:"worker"`
		Functions []struct {
			FunctionID string  `json:"function_id"`
			Namespace  *string `json:"namespace"`
		} `json:"functions"`
	}
	if json.Unmarshal(info, &answer) != nil || answer.Worker.ID != workerID {
		return false
	}
	for _, function := range answer.Functions {
		if function.FunctionID == reference && (function.Namespace == nil || *function.Namespace == namespace) {
			return true
		}
	}
	return false
}

// attentionLink is the control plane, from the channel's side.
type attentionLink interface {
	Pair(ctx context.Context, request attentionPairRequest) (attentionPairResponse, error)
	Reply(ctx context.Context, request attentionReplyRequest) (attentionReplyResponse, error)
}

type engineLink struct {
	client *iii.Client
	// answered is told of each call the control plane answered.
	answered func()
}

func (l engineLink) call(ctx context.Context, function string, request any, out any) error {
	ctx, cancel := context.WithTimeout(ctx, attentionCallLimit)
	defer cancel()
	raw, err := controlCall(ctx, l.client, function, request)
	if err != nil {
		return err
	}
	if l.answered != nil {
		l.answered()
	}
	return json.Unmarshal(raw, out)
}
func (l engineLink) Pair(ctx context.Context, request attentionPairRequest) (response attentionPairResponse, err error) {
	err = l.call(ctx, attentionPairFn, request, &response)
	return
}
func (l engineLink) Reply(ctx context.Context, request attentionReplyRequest) (response attentionReplyResponse, err error) {
	err = l.call(ctx, attentionReplyFn, request, &response)
	return
}

// attentionChoice is one answer an item offers.
type attentionChoice struct {
	Title  string
	Action string // approve, deny or answer
	Index  int    // the option's place, for an answer
}

// attentionEntry is what the worker keeps of a delivery, keyed by the id of the
// message it sent, to read the answer.
type attentionEntry struct {
	ItemRef string
	Kind    string
	To      string
	Choices []attentionChoice
	Session string // native only: the session that sent it
}

type attentionLedger[T any] struct {
	order []string
	items map[string]T
	// limit is how many entries are kept; zero keeps attentionRemembers.
	limit int
}

func (l *attentionLedger[T]) put(key string, value T) {
	if l.items == nil {
		l.items = map[string]T{}
	}
	if _, exists := l.items[key]; !exists {
		l.order = append(l.order, key)
	}
	l.items[key] = value
	keep := l.limit
	if keep == 0 {
		keep = attentionRemembers
	}
	for len(l.order) > keep {
		delete(l.items, l.order[0])
		l.order = l.order[1:]
	}
}
func (l *attentionLedger[T]) get(key string) (T, bool) {
	value, ok := l.items[key]
	return value, ok
}

// cloudOutbound is a message the Cloud API sends.
type cloudOutbound struct {
	Text    string
	Buttons []CloudReplyButton
	ReplyTo string
}

// attentionService is the channel's state and its two transports.
type attentionService struct {
	link attentionLink
	// config is the worker's current configuration.
	config func(ctx context.Context) (Config, error)
	// cloudSend sends through the Cloud API and returns the message id.
	cloudSend func(ctx context.Context, config Config, to string, message cloudOutbound) (string, error)
	// nativeSessions lists the ids of the sessions that are connected, sorted.
	nativeSessions func() []string
	// nativeSend sends text from a native session.
	nativeSend func(ctx context.Context, session string, to types.JID, text string) (string, error)
	// nativeAccount is the number a native session is linked to.
	nativeAccount func(session string) string
	// nativeName is the push name of a native session's account.
	nativeName func(session string) string
	// nativeAlias is the other address WhatsApp gives a person, empty when unknown.
	nativeAlias func(ctx context.Context, session string, person types.JID) types.JID
	// nativeFind is the chat of a phone number, empty when it has no WhatsApp.
	nativeFind func(ctx context.Context, session, phone string) (types.JID, error)
	// now is the clock; tests move it.
	now func() time.Time
	// started is when this worker started.
	started time.Time

	mu sync.Mutex
	// destination is the chat the channel sends to (a wa_id or a JID), once
	// known; pairing is set while the first message's pair call is running.
	destination string
	pairing     bool
	lastSeen    attentionLedger[time.Time]
	deliveries  attentionLedger[attentionEntry]
	resolved    attentionLedger[string]
	// handled are the ids of the Cloud messages already handled.
	handled attentionLedger[bool]
}

func newAttentionService(client *iii.Client, manager *Manager) *attentionService {
	cloud := newCloudClient()
	return &attentionService{
		link:   engineLink{client, manager.arrivals.begin},
		config: manager.ConfigContext,
		cloudSend: func(ctx context.Context, config Config, to string, message cloudOutbound) (string, error) {
			body, err := cloudOutboundPayload(to, message)
			if err != nil {
				return "", err
			}
			sent, err := cloud.send(ctx, config, to, body)
			return sent.MessageID, err
		},
		nativeSessions: func() []string {
			manager.mu.RLock()
			ids := make([]string, 0, len(manager.sessions))
			for id := range manager.sessions {
				ids = append(ids, id)
			}
			manager.mu.RUnlock()
			sort.Strings(ids)
			return ids
		},
		nativeSend: func(ctx context.Context, session string, to types.JID, text string) (string, error) {
			native, err := manager.ClientContext(ctx, session)
			if err != nil {
				return "", err
			}
			return sendNativeText(ctx, native, to, text)
		},
		nativeAccount: func(session string) string {
			native, err := manager.Client(session)
			if err != nil || native.Store == nil || native.Store.ID == nil {
				return ""
			}
			return native.Store.ID.User
		},
		nativeName: func(session string) string {
			native, err := manager.Client(session)
			if err != nil || native.Store == nil {
				return ""
			}
			return native.Store.PushName
		},
		nativeAlias: func(ctx context.Context, session string, person types.JID) types.JID {
			native, err := manager.ClientContext(ctx, session)
			if err != nil || native.Store == nil || native.Store.LIDs == nil {
				return types.EmptyJID
			}
			alias, err := native.Store.GetAltJID(ctx, person)
			if err != nil {
				return types.EmptyJID
			}
			return alias.ToNonAD()
		},
		nativeFind: func(ctx context.Context, session, phone string) (types.JID, error) {
			native, err := manager.ClientContext(ctx, session)
			if err != nil {
				return types.EmptyJID, err
			}
			found, err := native.IsOnWhatsApp(ctx, []string{phone})
			if err != nil || len(found) == 0 || !found[0].IsIn {
				return types.EmptyJID, err
			}
			if !found[0].PhoneNumber.IsEmpty() {
				return found[0].PhoneNumber.ToNonAD(), nil
			}
			return found[0].JID.ToNonAD(), nil
		},
		now:     time.Now,
		started: time.Now(),
	}
}

func sendNativeText(ctx context.Context, native *whatsmeow.Client, to types.JID, text string) (string, error) {
	response, err := native.SendMessage(ctx, to, &waE2E.Message{Conversation: proto.String(text)})
	return response.ID, err
}

func cloudOutboundPayload(to string, message cloudOutbound) (map[string]any, error) {
	base := CloudInteractiveBase{ChatID: to, Text: message.Text, ReplyToMessageID: message.ReplyTo}
	switch {
	case len(message.Buttons) > 0:
		buttons, err := cloudButtonsPayload(message.Buttons, "reply")
		if err != nil {
			return nil, err
		}
		return cloudInteractivePayload(base, "button", 1024, map[string]any{"buttons": buttons})
	}
	return cloudTextPayload(CloudTextRequest{ChatID: to, Text: message.Text, ReplyToMessageID: message.ReplyTo})
}

// registerAttention registers the channel's two functions. Both answer only
// the control plane.
func registerAttention(client *iii.Client, manager *Manager) error {
	gate := newControlPlaneGate(client)
	var service *attentionService
	if !manager.interfaceOnly {
		manager.arrivals = newArrivals(filepath.Join(manager.Config().DataDir, ".arrivals"), manager.takeArrival)
		service = newAttentionService(client, manager)
		manager.attention = service
	}
	deliver := iii.RegisterFunctionOptions{Metadata: attentionMetadata(inboundSendsAs(manager.Config())), Description: "Delivers an item that needs the person to the WhatsApp chat the channel sends to; only the control plane may call it."}
	if _, err := iii.RegisterFunctionTyped(client, "whatsapp::attention::deliver", func(ctx context.Context, request attentionDeliverRequest) (attentionDeliverResponse, error) {
		if err := gate.require(ctx); err != nil {
			return attentionDeliverResponse{}, err
		}
		if service == nil {
			return attentionDeliverResponse{Reason: "unavailable"}, nil
		}
		return service.deliver(ctx, request), nil
	}, deliver); err != nil {
		return err
	}
	status := iii.RegisterFunctionOptions{Metadata: json.RawMessage(`{"internal":true}`), Description: "Says whether the channel can deliver now; only the control plane may call it."}
	if _, err := iii.RegisterFunctionTyped(client, "whatsapp::attention::status", func(ctx context.Context, _ attentionStatusRequest) (attentionStatusResponse, error) {
		if err := gate.require(ctx); err != nil {
			return attentionStatusResponse{}, err
		}
		if service == nil {
			return attentionStatusResponse{}, nil
		}
		return service.status(ctx), nil
	}, status); err != nil {
		return err
	}
	connect := iii.RegisterFunctionOptions{Metadata: json.RawMessage(`{"internal":true}`), Description: "The person connected or disconnected the channel; only the control plane may call it."}
	if _, err := iii.RegisterFunctionTyped(client, "whatsapp::attention::connect", func(ctx context.Context, request attentionConnectRequest) (attentionConnectResponse, error) {
		if err := gate.require(ctx); err != nil {
			return attentionConnectResponse{}, err
		}
		if service == nil {
			return attentionConnectResponse{}, nil
		}
		return service.connect(ctx, request)
	}, connect); err != nil {
		return err
	}
	withdraw := iii.RegisterFunctionOptions{Metadata: json.RawMessage(`{"internal":true}`), Description: "Marks a delivered item as resolved elsewhere; only the control plane may call it."}
	if _, err := iii.RegisterFunctionTyped(client, "whatsapp::attention::withdraw", func(ctx context.Context, request attentionWithdrawRequest) (attentionWithdrawResponse, error) {
		if err := gate.require(ctx); err != nil {
			return attentionWithdrawResponse{}, err
		}
		if service != nil {
			service.withdraw(ctx, request)
		}
		return attentionWithdrawResponse{}, nil
	}, withdraw); err != nil {
		return err
	}
	var inbound *inboundService
	if service != nil {
		inbound = newInboundService(client, manager, service)
		manager.inbound = inbound
		ctx, cancel := context.WithCancel(context.Background())
		manager.stopArrivals = cancel
		go manager.arrivals.run(ctx)
	}
	return registerInbound(client, gate, inbound)
}

func notDelivered(reason string) attentionDeliverResponse {
	return attentionDeliverResponse{Reason: reason}
}

// isToken reports whether text is a safe item reference: it rides in a button
// id and a map key.
func isToken(text string) bool {
	if text == "" || len(text) > 64 {
		return false
	}
	for _, c := range text {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_' || c == '-') {
			return false
		}
	}
	return true
}

// isDestination reports whether chat (a wa_id or a JID) is where the channel
// sends items, and so where the person answers them.
func (s *attentionService) isDestination(ctx context.Context, chat string) bool {
	return s.same(ctx, s.sendsTo(), chat)
}

func (s *attentionService) sendsTo() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.destination
}

// same reports whether two chats are one person's: WhatsApp knows a person by
// their number and by a hidden id, and may write to us from either.
func (s *attentionService) same(ctx context.Context, one, other string) bool {
	if one == other || one == "" || other == "" {
		return one != "" && one == other
	}
	if !strings.Contains(one, "@") || !strings.Contains(other, "@") || s.nativeAlias == nil {
		return false
	}
	person, err := parseJID(one)
	if err != nil || !nativePerson(person) {
		return false
	}
	for _, session := range s.nativeSessions() {
		if alias := s.nativeAlias(ctx, session, person); !alias.IsEmpty() && alias.String() == other {
			return true
		}
	}
	return false
}

// givenIn is where a message was written, by the name the control plane knows
// the destination by when it is there.
func (s *attentionService) givenIn(ctx context.Context, in attentionInbound) string {
	chat := in.place()
	if to := s.sendsTo(); s.same(ctx, to, chat) {
		return to
	}
	return chat
}

// connect: the person connected or disconnected the channel, or said where it
// sends. A chat they accepted is taken as it is; one they typed is looked up.
func (s *attentionService) connect(ctx context.Context, request attentionConnectRequest) (attentionConnectResponse, error) {
	if !request.Connected {
		s.disconnect()
		return attentionConnectResponse{}, nil
	}
	to := request.SendsTo
	if to == "" {
		// As a new channel: the next message says where it sends.
		s.disconnect()
		return attentionConnectResponse{}, nil
	}
	if request.Check {
		found, err := s.named(ctx, to)
		if err != nil {
			return attentionConnectResponse{}, err
		}
		to = found
	}
	if request.MachineName != "" && !s.same(ctx, s.sendsTo(), to) {
		if err := s.write(ctx, to, "", attentionLinkedLine(request.MachineName)); err != nil {
			log.Print("WhatsApp attention confirmation was not sent")
			if request.Check {
				return attentionConnectResponse{}, unknownDestination("WhatsApp did not send a message there. Try again in a minute.")
			}
		}
	}
	s.mu.Lock()
	s.destination = to
	s.mu.Unlock()
	label := attentionLabel(to)
	return attentionConnectResponse{SendsTo: &attentionSender{ID: to, Label: &label}}, nil
}

func unknownDestination(message string) error {
	return &iii.InvocationError{Code: "unknown_destination", Message: message}
}

// named is the chat of what the person typed: a phone number, or a chat's id.
func (s *attentionService) named(ctx context.Context, typed string) (string, error) {
	config, err := s.config(ctx)
	if err != nil {
		return "", unknownDestination("WhatsApp is not set up. Check its configuration, then try again.")
	}
	if jid, err := parseJID(strings.TrimSpace(typed)); err == nil && strings.Contains(typed, "@") && nativePerson(jid) && !config.Cloud.Enabled {
		return jid.ToNonAD().String(), nil
	}
	number, err := normalizeCloudChatID(typed)
	if err != nil {
		return "", unknownDestination("Write a phone number with its country code, like +55 11 99999-0000.")
	}
	if config.Cloud.Enabled {
		number = strings.TrimPrefix(number, "+")
		if open, _ := s.window(number); !open {
			return "", unknownDestination("WhatsApp lets this number write only to who wrote to it in the last 24 hours. Send it a message from there, then try again.")
		}
		return number, nil
	}
	session := s.nativeSession("")
	if session == "" {
		return "", unknownDestination("WhatsApp is not connected. Link the phone, then try again.")
	}
	jid, err := s.nativeFind(ctx, session, number)
	if err != nil {
		return "", unknownDestination("WhatsApp did not answer. Try again in a minute.")
	}
	if jid.IsEmpty() {
		return "", unknownDestination("That number has no WhatsApp. Check it and its country code.")
	}
	return jid.String(), nil
}

// write sends a line to a chat, from the session that already talks to it.
func (s *attentionService) write(ctx context.Context, to, session, text string) error {
	if strings.Contains(to, "@") {
		jid, err := parseJID(to)
		if err != nil {
			return err
		}
		_, err = s.nativeSend(ctx, s.nativeSession(session), jid, text)
		return err
	}
	config, err := s.config(ctx)
	if err != nil {
		return err
	}
	_, err = s.cloudSend(ctx, config, to, cloudOutbound{Text: text})
	return err
}

// disconnect: the person disconnected the channel, so it sends nowhere until the
// next message to the number connects its chat.
func (s *attentionService) disconnect() {
	s.mu.Lock()
	s.destination = ""
	s.mu.Unlock()
}

// isDelivery reports whether id is a message the channel sent as an item.
func (s *attentionService) isDelivery(id string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	_, known := s.deliveries.get(id)
	return known
}

func (s *attentionService) deliver(ctx context.Context, request attentionDeliverRequest) attentionDeliverResponse {
	item := request.Item
	to := strings.TrimSpace(request.To.SenderID)
	if !isToken(item.ItemRef) {
		return notDelivered("bad_item")
	}
	config, err := s.config(ctx)
	if err != nil {
		return notDelivered("unavailable")
	}
	text, choices := attentionText(item)
	entry := attentionEntry{ItemRef: item.ItemRef, Kind: item.Kind, To: to, Choices: choices}
	var messageID string
	if strings.Contains(to, "@") {
		jid, err := parseJID(to)
		if err != nil || !nativePerson(jid) {
			return notDelivered("bad_address")
		}
		session := s.nativeSession("")
		if session == "" {
			return notDelivered("no_session")
		}
		entry.Session = session
		messageID, err = s.nativeSend(ctx, session, jid, attentionNativeText(text, item, choices))
		if err != nil {
			log.Print("WhatsApp attention delivery failed")
			return notDelivered("send_failed")
		}
	} else {
		if !config.Cloud.Enabled {
			return notDelivered("no_account")
		}
		if _, err := normalizeCloudChatID(to); err != nil {
			return notDelivered("bad_address")
		}
		if open, _ := s.window(to); !open {
			return notDelivered("window_closed")
		}
		messageID, err = s.cloudSend(ctx, config, to, attentionCloudMessage(item, text, choices))
		if err != nil {
			log.Print("WhatsApp attention delivery failed")
			return notDelivered("send_failed")
		}
	}
	s.mu.Lock()
	if s.destination == "" {
		// The control plane knows where this channel sends: after a restart,
		// that is the destination until it changes.
		s.destination = to
	}
	if messageID != "" {
		s.deliveries.put(messageID, entry)
	}
	s.mu.Unlock()
	return attentionDeliverResponse{Delivered: true}
}

// withdraw: a message cannot be taken back, so its buttons stay. When the item
// was resolved elsewhere, a closing line says how ("You answered X" or
// "Answered on Y"); a later answer is told where it was resolved.
func (s *attentionService) withdraw(ctx context.Context, request attentionWithdrawRequest) {
	s.mu.Lock()
	_, already := s.resolved.get(request.ItemRef)
	if request.Outcome == attentionMoved {
		// It is open, for somebody else: this chat hears nothing about it.
		s.resolved.put(request.ItemRef, attentionMoved)
		s.mu.Unlock()
		return
	}
	s.resolved.put(request.ItemRef, request.Where)
	var entries []attentionEntry
	for _, entry := range s.deliveries.items {
		if entry.ItemRef == request.ItemRef {
			entries = append(entries, entry)
		}
	}
	s.mu.Unlock()
	// What the person answered here was already confirmed here.
	if already || request.Where == attentionChannel {
		return
	}
	line := "Answered on " + attentionPlaceName(request.Where) + "."
	if strings.TrimSpace(request.Where) == "" {
		// Nobody answered: the item closed on its own.
		line = "Closed."
	}
	if answer := attentionLine(request.Answer, 200); answer != "" {
		line = "You answered " + answer + "."
	}
	for _, entry := range entries {
		if err := s.write(ctx, entry.To, entry.Session, line); err != nil {
			log.Print("WhatsApp attention closing line was not sent")
		}
	}
}

// window reports whether the 24-hour customer-service window of a Cloud API
// recipient is open, and when it closes (Unix milliseconds): it opens with the
// person's last message.
func (s *attentionService) window(to string) (bool, int64) {
	s.mu.Lock()
	last, ok := s.lastSeen.get(to)
	s.mu.Unlock()
	if !ok {
		return false, 0
	}
	until := last.Add(24 * time.Hour)
	return s.now().Before(until), until.UnixMilli()
}

// status says whether the channel can deliver now. In Cloud API mode it also
// carries the window of the person who wrote last; the native mode has none.
func (s *attentionService) status(ctx context.Context) attentionStatusResponse {
	config, err := s.config(ctx)
	if err != nil {
		return attentionStatusResponse{}
	}
	if config.Cloud.Enabled {
		response := attentionStatusResponse{Ready: config.Cloud.PhoneNumberID != "" && config.Cloud.AccessToken != "", Account: config.Cloud.PhoneNumberID, Window: &attentionWindow{}, ReadSince: s.readSince(cloudResends)}
		s.mu.Lock()
		var latest time.Time
		for _, seen := range s.lastSeen.items {
			if seen.After(latest) {
				latest = seen
			}
		}
		s.mu.Unlock()
		if !latest.IsZero() {
			until := latest.Add(24 * time.Hour)
			response.Window = &attentionWindow{Open: s.now().Before(until), Until: until.UnixMilli()}
		}
		return response
	}
	if session := s.nativeSession(""); session != "" {
		response := attentionStatusResponse{Ready: true, Account: s.nativeAccount(session), Person: s.nativeName(session)}
		if response.Account != "" {
			// Connected: WhatsApp gives a linked device what it missed.
			response.ReadSince = s.readSince(nativeResends)
		}
		return response
	}
	return attentionStatusResponse{}
}

// For how long WhatsApp keeps what a linked device that is off has not got, and
// Meta sends again a delivery that was not confirmed.
const (
	nativeResends = 14 * 24 * time.Hour
	cloudResends  = 7 * 24 * time.Hour
)

// readSince is since when nothing is missing: everything that was still kept
// for this worker when it started reached it, and is handed over.
func (s *attentionService) readSince(resends time.Duration) int64 {
	if s.started.IsZero() {
		return 0
	}
	return s.started.Add(-resends).UnixMilli()
}

// nativeSession picks the session that sends: the one that already talks to
// this person, else the first connected one.
func (s *attentionService) nativeSession(prefer string) string {
	ids := s.nativeSessions()
	for _, id := range ids {
		if id == prefer {
			return id
		}
	}
	if len(ids) > 0 {
		return ids[0]
	}
	return ""
}

func attentionPhrase(kind string) string {
	switch kind {
	case "approval":
		return "asks for your approval"
	case "question":
		return "has a question"
	case "action_required":
		return "needs your action"
	case "failure":
		return "failed"
	case "orphan":
		return "stopped reporting"
	case "terminal_wait":
		return "is waiting for you"
	case "test":
		return "sent a test"
	}
	return "needs you"
}

// attentionLine is one line of printable text: control characters and line
// breaks become spaces.
func attentionLine(text string, limit int) string {
	flat := strings.Map(func(r rune) rune {
		if unicode.IsControl(r) {
			return ' '
		}
		return r
	}, text)
	return attentionClip(strings.Join(strings.Fields(flat), " "), limit)
}

func attentionClip(text string, limit int) string {
	if utf8.RuneCountInString(text) <= limit {
		return text
	}
	runes := []rune(text)
	return string(runes[:limit])
}

// attentionText is the body every transport shows, and the answers the item
// offers.
func attentionText(item attentionItem) (string, []attentionChoice) {
	first := attentionLine(item.Who, 80) + " " + attentionPhrase(item.Kind) + "."
	if item.Asks != nil {
		first = "Approval needed: " + attentionLine(item.Asks.Title, 200) + "."
	}
	lines := []string{first}
	place := attentionLine(item.Machine, 80)
	if item.Project != nil {
		place += " / " + attentionLine(*item.Project, 80)
	}
	lines = append(lines, place)
	if item.Asks != nil {
		for _, change := range item.Asks.Changes {
			lines = append(lines, attentionLine(change, 300))
		}
	} else if item.FunctionID != "" {
		lines = append(lines, "Function: "+attentionLine(item.FunctionID, 120))
	}
	can := func(id string) bool {
		for _, action := range item.Actions {
			if action.ID == id {
				return true
			}
		}
		return false
	}
	var choices []attentionChoice
	switch {
	case item.Kind == "approval" && can("approve"):
		choices = []attentionChoice{{Title: "Approve", Action: "approve"}, {Title: "Deny", Action: "deny"}}
	case item.Kind == "question" && can("answer") && item.Question != nil:
		lines = append(lines, "Question: "+attentionClip(strings.TrimSpace(item.Question.Text), 800))
		for n, option := range item.Question.Options {
			option = attentionLine(option, 200)
			if option != "" {
				choices = append(choices, attentionChoice{Title: option, Action: "answer", Index: n})
			}
		}
	case item.Kind == "question" && item.Question != nil:
		// Several at once: the text says where they are answered.
		lines = append(lines, attentionClip(strings.TrimSpace(item.Question.Text), 800))
	case item.Kind == "terminal_wait" && (can("approve") || can("deny") || can("answer")):
		if can("approve") {
			choices = append(choices, attentionChoice{Title: "Approve", Action: "approve"})
		}
		if can("deny") {
			choices = append(choices, attentionChoice{Title: "Deny", Action: "deny"})
		}
		if can("answer") {
			lines = append(lines, "Reply to this message to answer in your own words.")
		}
	case item.Kind == "test":
		lines = append(lines, "This is a test from iii. There is nothing to answer.")
	default:
		lines = append(lines, "There is nothing to answer here. Open iii on that machine to see it.")
	}
	return strings.Join(lines, "\n"), choices
}

// attentionNativeText adds the numbered options and how to answer.
func attentionNativeText(text string, item attentionItem, choices []attentionChoice) string {
	lines := []string{text}
	if len(choices) > 0 {
		lines = append(lines, "")
		for n, choice := range choices {
			lines = append(lines, fmt.Sprintf("%d. %s", n+1, choice.Title))
		}
		lines = append(lines, "")
		if item.Kind == "question" {
			lines = append(lines, "Answer by replying to this message with a number, or with your own answer.")
		} else {
			lines = append(lines, "Answer by replying to this message with a number.")
		}
	} else if item.Kind == "question" && item.Question != nil && slices.ContainsFunc(item.Actions, func(a attentionAction) bool { return a.ID == "answer" }) {
		lines = append(lines, "", "Answer by replying to this message with your answer.")
	}
	return strings.Join(lines, "\n")
}

// attentionCloudMessage sends at most three buttons (short, distinct titles).
// More options, or a title too long for a button, go as numbered text, and the
// person answers with the number quoting the message.
func attentionCloudMessage(item attentionItem, text string, choices []attentionChoice) cloudOutbound {
	titles := map[string]bool{}
	fitsButtons := len(choices) >= 1 && len(choices) <= 3
	for _, choice := range choices {
		if utf8.RuneCountInString(choice.Title) > 20 || titles[choice.Title] {
			fitsButtons = false
		}
		titles[choice.Title] = true
	}
	if !fitsButtons {
		return cloudOutbound{Text: attentionClip(attentionNativeText(text, item, choices), 4096)}
	}
	message := cloudOutbound{Text: attentionClip(text, 1024)}
	for _, choice := range choices {
		id := attentionButtonTag + item.ItemRef + ":" + choice.Action
		if choice.Action == "answer" {
			id = fmt.Sprintf("%s%s:answer:%d", attentionButtonTag, item.ItemRef, choice.Index)
		}
		message.Buttons = append(message.Buttons, CloudReplyButton{ID: id, Title: choice.Title})
	}
	return message
}

// attentionInbound is one message the person sent, as the platform proved it.
type attentionInbound struct {
	Transport string // cloud or native
	MessageID string // Cloud: the message's id
	Sender    string // wa_id, or the sender's JID
	Name      string // what the person calls themselves
	Chat      types.JID
	Session   string
	Text      string
	QuotedID  string // the id of the message it replies to
	ButtonID  string // Cloud: interactive.button_reply.id or list_reply.id
	ButtonRow string // Cloud: the title of the button or row pressed
}

// place is the chat a message was written in, by the name the channel sends to.
func (in attentionInbound) place() string {
	if in.Transport == "cloud" {
		return in.Sender
	}
	return in.Chat.String()
}

// attentionStart: /start asks to receive, as with a Telegram bot. A lone "start"
// may be what a friend wrote.
func attentionStart(text string) bool {
	return strings.EqualFold(strings.TrimSpace(text), "/start")
}

func attentionLinkedLine(machine string) string {
	if machine = attentionLine(machine, 80); machine != "" {
		return "This chat now receives what needs you from " + machine + ". Answer its messages here."
	}
	return "This chat now receives what needs you. Answer its messages here."
}

// attentionLabel is how the channel shows a person: their number.
func attentionLabel(id string) string {
	user, _, _ := strings.Cut(id, "@")
	user, _, _ = strings.Cut(user, ":")
	if user == "" {
		return ""
	}
	for _, c := range user {
		if c < '0' || c > '9' {
			return user
		}
	}
	return "+" + user
}

// attentionReceiver is how the Console shows who receives: "Bob (+5511...)". A
// hidden number (a LID) says nothing to the person.
func attentionReceiver(name, id string) string {
	name, label := attentionLine(name, 80), attentionLabel(id)
	if name == "" {
		return label
	}
	if label == "" || strings.HasSuffix(id, "@"+types.HiddenUserServer) {
		return name
	}
	return name + " (" + label + ")"
}

// attentionResolvedLine tells a later answer where the item was resolved; with
// no place it closed on its own.
func attentionResolvedLine(place string) string {
	if place == attentionMoved {
		return attentionCannotAnswer
	}
	if strings.TrimSpace(place) == "" {
		return "This was already closed."
	}
	return "This was already resolved in " + attentionPlaceName(place) + "."
}

func attentionPlaceName(place string) string {
	switch place {
	case "console":
		return "the Console"
	case "iii_cloud":
		return "iii cloud"
	}
	clean := attentionLine(place, 32)
	for _, c := range clean {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == ' ' || c == '_') {
			return "another place"
		}
	}
	return strings.ReplaceAll(clean, "_", " ")
}

// answerFromText reads a text answer to a delivery: a number picks a choice,
// the words approve/deny answer an approval, and anything else on a question
// is the person's own answer.
func answerFromText(text string, entry attentionEntry) (string, *attentionReplyInput, bool) {
	line := strings.TrimSpace(text)
	if line == "" {
		return "", nil, false
	}
	word := strings.ToLower(strings.TrimRight(line, ".!"))
	var number int
	if _, err := fmt.Sscanf(word, "%d", &number); err == nil && fmt.Sprint(number) == word && number >= 1 && number <= len(entry.Choices) {
		return choiceAnswer(entry.Choices[number-1])
	}
	for _, choice := range entry.Choices {
		if choice.Action != "answer" && strings.EqualFold(word, choice.Action) {
			return choiceAnswer(choice)
		}
	}
	if entry.Kind == "question" || entry.Kind == "terminal_wait" {
		return "answer", &attentionReplyInput{Text: &line}, true
	}
	return "", nil, false
}

func choiceAnswer(choice attentionChoice) (string, *attentionReplyInput, bool) {
	if choice.Action == "answer" {
		index := choice.Index
		return "answer", &attentionReplyInput{OptionIndex: &index}, true
	}
	return choice.Action, nil, true
}

// onInbound handles one message the person sent. Nothing here ever names an
// item in a message sent back to someone. An error means that the control plane
// is away and nothing was done: the message is to be handled again.
func (s *attentionService) onInbound(ctx context.Context, in attentionInbound) error {
	if in.Transport == "cloud" {
		// The 24-hour window opens with the person's message.
		s.mu.Lock()
		s.lastSeen.put(in.Sender, s.now())
		s.mu.Unlock()
	}
	if strings.HasPrefix(in.ButtonID, attentionButtonTag) {
		return s.onButton(ctx, in)
	}
	if in.QuotedID != "" {
		s.mu.Lock()
		entry, known := s.deliveries.get(in.QuotedID)
		s.mu.Unlock()
		if known {
			return s.onQuoted(ctx, in, entry)
		}
	}
	return s.onFirstMessage(ctx, in)
}

func (s *attentionService) say(ctx context.Context, in attentionInbound, text string) {
	var err error
	if in.Transport == "cloud" {
		var config Config
		if config, err = s.config(ctx); err == nil {
			_, err = s.cloudSend(ctx, config, in.Sender, cloudOutbound{Text: text})
		}
	} else {
		_, err = s.nativeSend(ctx, in.Session, in.Chat, text)
	}
	if err != nil {
		log.Print("WhatsApp attention answer was not sent")
	}
}

const attentionApplied = "Your answer was applied."

// attentionRefusal says why an answer was refused, without naming the item: by the decision that came
// first when it is known (the words of iii_activity::channel::decided_before).
func attentionRefusal(response attentionReplyResponse) string {
	switch response.Standing {
	case "approved":
		return "It was already approved."
	case "ran":
		return "It was already approved, and it ran."
	case "denied":
		return "It was already denied."
	}
	switch response.Reason {
	case "item_closed":
		return "This was already resolved."
	case "invalid_input", "action_not_allowed":
		return "That answer does not fit this item. Nothing was changed."
	case "not_destination":
		return attentionCannotAnswer
	case "no_answer":
		// Its worker did not say (iii_activity::channel::NO_ANSWER): neither yes nor no.
		return "The machine did not respond in time: your answer may or may not have counted. Answer again to be sure."
	}
	return "That could not be applied. Try again."
}

// onFirstMessage: while the channel has no destination, the chat of a message
// that answers nothing becomes it. The worker says so to the control plane.
// Once it has one, /start from another chat asks the person, and nothing else
// a chat writes does anything here. A channel the person disconnected takes
// nobody until they connect it, which the control plane says each time.
func (s *attentionService) onFirstMessage(ctx context.Context, in attentionInbound) error {
	chat := in.place()
	if chat == "" {
		return nil
	}
	s.mu.Lock()
	if s.pairing {
		s.mu.Unlock()
		return nil
	}
	if s.destination != "" {
		s.mu.Unlock()
		return s.ask(ctx, in)
	}
	s.pairing = true
	s.mu.Unlock()
	label := attentionReceiver(in.Name, chat)
	response, err := s.link.Pair(ctx, attentionPairRequest{Channel: attentionChannel, Sender: attentionSender{ID: chat, Label: &label}, By: "message", Text: attentionLine(in.Text, 200)})
	s.mu.Lock()
	s.pairing = false
	switch {
	case err == nil && response.Paired:
		s.destination = chat
	case err == nil:
		s.destination = response.SendsTo
	}
	s.mu.Unlock()
	switch {
	case err == nil && response.SendsTo != "":
		// This worker had restarted and the control plane had not: nothing
		// changed for this chat, whether or not it is the one.
		return s.ask(ctx, in)
	case controlPlaneAway(err):
		// With no control plane this channel has nothing to say to anybody.
		return err
	case err == nil && !response.Paired:
		if attentionStart(in.Text) {
			s.say(ctx, in, attentionAcceptFirst)
		}
	case err != nil:
		s.say(ctx, in, "This chat could not be linked. Write again to try again.")
	default:
		s.say(ctx, in, attentionLinkedLine(response.MachineName))
	}
	return nil
}

// ask: /start from a chat the channel does not send to. The control plane asks
// the person once; the chat hears the same each time.
func (s *attentionService) ask(ctx context.Context, in attentionInbound) error {
	chat := in.place()
	if !attentionStart(in.Text) || s.isDestination(ctx, chat) {
		return nil
	}
	label := attentionReceiver(in.Name, chat)
	response, err := s.link.Pair(ctx, attentionPairRequest{Channel: attentionChannel, Sender: attentionSender{ID: chat, Label: &label}, By: "request"})
	switch {
	case controlPlaneAway(err):
		return err
	case err != nil:
		log.Print("WhatsApp attention request was not taken")
	case response.Pending:
		s.say(ctx, in, attentionAcceptFirst)
	case response.Paired:
		// The person disconnected the channel and connected it again meanwhile.
		s.mu.Lock()
		s.destination = chat
		s.mu.Unlock()
		s.say(ctx, in, attentionLinkedLine(response.MachineName))
	case response.SendsTo == "":
		// The person disconnected it meanwhile.
		s.disconnect()
		s.say(ctx, in, attentionAcceptFirst)
	}
	return nil
}

// resolvedHere says to who answered late where the item was resolved: the
// person's business, so another chat hears only that it cannot answer.
func (s *attentionService) resolvedHere(ctx context.Context, in attentionInbound, place string) {
	if to := s.sendsTo(); to != "" && !s.same(ctx, to, in.place()) {
		place = attentionMoved
	}
	s.say(ctx, in, attentionResolvedLine(place))
}

// onButton: a Cloud button or list row, whose id carries the item and the action.
func (s *attentionService) onButton(ctx context.Context, in attentionInbound) error {
	parts := strings.SplitN(strings.TrimPrefix(in.ButtonID, attentionButtonTag), ":", 3)
	if len(parts) < 2 || !isToken(parts[0]) {
		return nil
	}
	itemRef, action := parts[0], parts[1]
	s.mu.Lock()
	place, resolved := s.resolved.get(itemRef)
	s.mu.Unlock()
	if resolved {
		s.resolvedHere(ctx, in, place)
		return nil
	}
	request := attentionReplyRequest{Channel: attentionChannel, ItemRef: itemRef, Sender: attentionAnswerer(in)}
	switch action {
	case "approve", "deny":
		request.ActionID = action
	case "answer":
		if len(parts) != 3 {
			return nil
		}
		var n int
		if _, err := fmt.Sscanf(parts[2], "%d", &n); err != nil || n < 0 || n > 1000 {
			return nil
		}
		request.ActionID = "answer"
		request.Input = &attentionReplyInput{OptionIndex: &n}
	default:
		return nil
	}
	return s.finishReply(ctx, in, request)
}

// onQuoted: a text that quotes one of our messages.
func (s *attentionService) onQuoted(ctx context.Context, in attentionInbound, entry attentionEntry) error {
	s.mu.Lock()
	place, resolved := s.resolved.get(entry.ItemRef)
	s.mu.Unlock()
	if resolved {
		s.resolvedHere(ctx, in, place)
		return nil
	}
	action, input, ok := answerFromText(in.Text, entry)
	if !ok {
		s.say(ctx, in, "Reply with one of the numbers, or with your own answer when the message asks for one.")
		return nil
	}
	return s.finishReply(ctx, in, attentionReplyRequest{Channel: attentionChannel, ItemRef: entry.ItemRef, ActionID: action, Input: input, Sender: attentionAnswerer(in)})
}

func (s *attentionService) finishReply(ctx context.Context, in attentionInbound, request attentionReplyRequest) error {
	request.GivenIn = s.givenIn(ctx, in)
	response, err := s.link.Reply(ctx, request)
	switch {
	case controlPlaneAway(err):
		return err
	case err == nil && response.Result == "applied":
		s.say(ctx, in, attentionApplied)
	case err == nil && response.Reason == "unknown_item":
		// Another machine's item: nobody here answers it.
		log.Print("WhatsApp attention answer ignored: the item is another machine's")
	case err == nil:
		s.say(ctx, in, attentionRefusal(response))
	default:
		s.say(ctx, in, attentionRefusal(attentionReplyResponse{}))
	}
	return nil
}

// attentionAnswerer is who answered, as the platform proved it (`verified`:
// the webhook's HMAC, or the session's own authenticated stream).
func attentionAnswerer(in attentionInbound) attentionReplySender {
	label := attentionLabel(in.Sender)
	return attentionReplySender{ID: in.Sender, Verified: true, Label: &label}
}

// onCloudDelivery reads the messages of a webhook delivery whose HMAC was
// already verified and whose business account and number were already
// matched, and hands each to onInbound.
//
// Meta sends a delivery again until the worker confirms it: a message that was
// already handled is not handled twice.
func (s *attentionService) onCloudDelivery(ctx context.Context, config CloudConfig, raw []byte) error {
	for _, in := range parseCloudAttention(config, raw) {
		s.mu.Lock()
		_, done := s.handled.get(in.MessageID)
		s.mu.Unlock()
		if done && in.MessageID != "" {
			continue
		}
		if err := s.onInbound(ctx, in); err != nil {
			return err
		}
		s.mu.Lock()
		s.handled.put(in.MessageID, true)
		s.mu.Unlock()
	}
	return nil
}

// parseCloudAttention reads, from a verified delivery, who wrote what: the
// sender's wa_id, the text, the message it quotes and the id of a button or
// list row pressed.
func parseCloudAttention(config CloudConfig, raw []byte) []attentionInbound {
	var body struct {
		Entry []struct {
			ID      string `json:"id"`
			Changes []struct {
				Field string `json:"field"`
				Value struct {
					Metadata struct {
						PhoneNumberID string `json:"phone_number_id"`
					} `json:"metadata"`
					Contacts []struct {
						WaID    string `json:"wa_id"`
						Profile struct {
							Name string `json:"name"`
						} `json:"profile"`
					} `json:"contacts"`
					Messages []struct {
						ID          string                `json:"id"`
						From        string                `json:"from"`
						FromUserID  string                `json:"from_user_id"`
						GroupID     string                `json:"group_id"`
						Type        string                `json:"type"`
						Text        struct{ Body string } `json:"text"`
						Context     struct{ ID string }   `json:"context"`
						Interactive struct {
							ButtonReply struct{ ID, Title string } `json:"button_reply"`
							ListReply   struct{ ID, Title string } `json:"list_reply"`
						} `json:"interactive"`
					} `json:"messages"`
				} `json:"value"`
			} `json:"changes"`
		} `json:"entry"`
	}
	if json.Unmarshal(raw, &body) != nil {
		return nil
	}
	var inbound []attentionInbound
	for _, entry := range body.Entry {
		if entry.ID != config.BusinessAccountID {
			continue
		}
		for _, change := range entry.Changes {
			if change.Field != "messages" || change.Value.Metadata.PhoneNumberID != config.PhoneNumberID {
				continue
			}
			names := map[string]string{}
			for _, contact := range change.Value.Contacts {
				names[contact.WaID] = contact.Profile.Name
			}
			for _, message := range change.Value.Messages {
				sender := message.From
				if sender == "" {
					sender = message.FromUserID
				}
				if sender == "" || message.GroupID != "" {
					continue
				}
				in := attentionInbound{Transport: "cloud", MessageID: message.ID, Sender: sender, Name: names[sender], QuotedID: message.Context.ID}
				switch message.Type {
				case "text":
					in.Text = message.Text.Body
				case "interactive":
					reply := message.Interactive.ButtonReply
					if reply.ID == "" {
						reply = message.Interactive.ListReply
					}
					in.ButtonID, in.ButtonRow = reply.ID, reply.Title
				default:
					continue
				}
				inbound = append(inbound, in)
			}
		}
	}
	return inbound
}

// onNative handles a message a native session received. A message from the
// session's own account, from a group or without text is not an answer.
func (s *attentionService) onNative(ctx context.Context, session string, chat, sender types.JID, name string, fromMe bool, text, quotedID string) error {
	if fromMe || !nativePerson(chat) || text == "" {
		return nil
	}
	return s.onInbound(ctx, attentionInbound{Transport: "native", Sender: sender.ToNonAD().String(), Name: name, Chat: chat.ToNonAD(), Session: session, Text: text, QuotedID: quotedID})
}

// attentionContext bounds the work done for one inbound message.
func attentionContext() (context.Context, context.CancelFunc) {
	return context.WithTimeout(context.Background(), 45*time.Second)
}
