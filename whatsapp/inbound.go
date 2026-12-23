package main

import (
	"context"
	"encoding/json"
	"errors"
	"log"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
	"go.mau.fi/whatsmeow/proto/waE2E"
	"go.mau.fi/whatsmeow/types"
	"google.golang.org/protobuf/proto"
)

// Messages people send the person (stage 4): the worker reports each one that
// is addressed to them to control-plane::messages::received and sends their
// answer back through whatsapp::inbound::reply. The control plane decides what
// to do with it; this worker only carries (crates/activity/src/channel.rs).
//
//   - Native (whatsmeow): the session is the person's own phone. A 1:1 chat is
//     a dm; in a group only a mention of the person or a quote of their message
//     counts. The person's own message in a thread already reported is theirs
//     (from.me). The chat the channel sends items to is where the person
//     answers items, so it is never reported, and neither is status@broadcast.
//   - Cloud API: the number is the person's, so everything written to it is a dm,
//     except from the chat that receives items. Answers go out from the number,
//     with the quote the contact's message gives (context.message_id), and only
//     while the contact has written in the last 24 hours.
//
// The thread_ref is `<session>:<chat JID>` natively and `cloud:<wa_id>` on the
// Cloud API.

const (
	inboundChannel    = "whatsapp"
	inboundReceivedFn = "control-plane::messages::received"
	inboundReplyFn    = "whatsapp::inbound::reply"
	inboundContract   = 1
	inboundMaxText    = 24 * 1024
	inboundMaxEarlier = 10
	// inboundRemembers is how many threads and contacts the worker keeps.
	inboundRemembers = 1024
	inboundWindow    = 24 * time.Hour
	// inboundQuoteScan is how many recent messages of a chat are searched for
	// the one a group answer quotes.
	inboundQuoteScan = 100
)

// Wire shapes (crates/activity/src/channel.rs): `me`, `where`, `attachments`
// and `earlier` are left out when empty.

type inboundFrom struct {
	ID    string `json:"id"`
	Label string `json:"label"`
	Me    bool   `json:"me,omitempty"`
}
type inboundWhere struct {
	Kind  string `json:"kind"`
	Label string `json:"label,omitempty"`
}
type inboundAttachment struct {
	Name string `json:"name"`
	Kind string `json:"kind"`
}
type inboundEarlier struct {
	MessageRef string      `json:"message_ref"`
	From       inboundFrom `json:"from"`
	Text       string      `json:"text"`
	At         int64       `json:"at"`
}
type inboundMessage struct {
	Contract    int                 `json:"contract"`
	Channel     string              `json:"channel"`
	Account     string              `json:"account,omitempty"`
	ThreadRef   string              `json:"thread_ref"`
	MessageRef  string              `json:"message_ref"`
	From        inboundFrom         `json:"from"`
	Why         string              `json:"why,omitempty"`
	Where       *inboundWhere       `json:"where,omitempty"`
	Text        string              `json:"text"`
	Attachments []inboundAttachment `json:"attachments,omitempty"`
	At          int64               `json:"at"`
	Earlier     []inboundEarlier    `json:"earlier,omitempty"`
}
type inboundReceived struct {
	Accepted bool   `json:"accepted"`
	ThreadID string `json:"thread_id,omitempty"`
}
type inboundReplyRequest struct {
	ThreadRef string `json:"thread_ref"`
	Text      string `json:"text"`
	InReplyTo string `json:"in_reply_to,omitempty"`
}
type inboundRefusal struct {
	Reason string `json:"reason"`
}

// inboundReplyResponse is {message_ref, at} when sent, {refused: {reason}} when not.
type inboundReplyResponse struct {
	MessageRef string          `json:"message_ref,omitempty"`
	At         int64           `json:"at,omitempty"`
	Refused    *inboundRefusal `json:"refused,omitempty"`
}

func refusedReply(reason string) inboundReplyResponse {
	return inboundReplyResponse{Refused: &inboundRefusal{Reason: reason}}
}

// inboundDesk is the control plane, from the channel's side.
type inboundDesk interface {
	Received(ctx context.Context, message inboundMessage) (inboundReceived, error)
}

func (l engineLink) Received(ctx context.Context, message inboundMessage) (response inboundReceived, err error) {
	err = l.call(ctx, inboundReceivedFn, message, &response)
	return
}

// inboundQuote is the message a group answer quotes.
type inboundQuote struct {
	MessageID string
	Sender    types.JID
	Text      string
}

// nativeInbound is one message a native session received, as the event says it.
type nativeInbound struct {
	Session     string
	Chat        types.JID
	Sender      types.JID
	IsGroup     bool
	FromMe      bool
	MentionsMe  bool
	QuotedMe    bool
	MessageID   string
	Kind        string
	Text        string
	FileName    string
	PushName    string
	TimestampMS int64
}

// inboundService is the inbound side of the channel.
type inboundService struct {
	desk inboundDesk
	// config is the worker's current configuration.
	config func(ctx context.Context) (Config, error)
	// isItemsChat reports whether chat is where the channel sends items.
	isItemsChat func(chat string) bool
	// isDelivery reports whether a message id is one of the items the channel sent.
	isDelivery func(id string) bool
	// groupName is the title of a group, empty when unknown.
	groupName func(ctx context.Context, session string, chat types.JID) string
	// earlier lists up to inboundMaxEarlier messages of a chat before messageID,
	// oldest first.
	earlier func(ctx context.Context, session string, chat types.JID, messageID string) []inboundEarlier
	// quoteOf finds the message a group answer quotes.
	quoteOf func(ctx context.Context, session string, chat types.JID, messageID string) *inboundQuote
	// nativeSend sends text from a native session, quoting when asked.
	nativeSend func(ctx context.Context, session string, chat types.JID, text string, quote *inboundQuote) (string, error)
	// cloudSend sends through the Cloud API and returns the message id.
	cloudSend func(ctx context.Context, config Config, to string, message cloudOutbound) (string, error)
	now       func() time.Time

	mu sync.Mutex
	// threads says, of each thread_ref the control plane was told about, whether
	// it has it: the person's own message there is their answer.
	threads attentionLedger[bool]
	// lastWrote is when each Cloud contact last wrote, for the 24-hour window.
	lastWrote attentionLedger[time.Time]
}

func newInboundService(client *iii.Client, manager *Manager, attention *attentionService) *inboundService {
	service := &inboundService{
		desk:   engineLink{client, manager.arrivals.begin},
		config: manager.ConfigContext,
		isItemsChat: func(chat string) bool {
			ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
			defer cancel()
			return attention != nil && attention.isDestination(ctx, chat)
		},
		isDelivery: func(id string) bool {
			return attention != nil && attention.isDelivery(id)
		},
		groupName: func(ctx context.Context, session string, chat types.JID) string {
			native, err := manager.ClientContext(ctx, session)
			if err != nil {
				return ""
			}
			info, err := native.GetGroupInfo(ctx, chat)
			if err != nil || info == nil {
				return ""
			}
			return info.Name
		},
		earlier: manager.inboundEarlier,
		quoteOf: manager.inboundQuoteOf,
		nativeSend: func(ctx context.Context, session string, chat types.JID, text string, quote *inboundQuote) (string, error) {
			return manager.sendInbound(ctx, session, chat, text, quote)
		},
		now: time.Now,
	}
	if attention != nil {
		service.cloudSend = attention.cloudSend
	}
	service.threads.limit = inboundRemembers
	service.lastWrote.limit = inboundRemembers
	return service
}

// inboundSendsAs is who answers go out as: the business number when the
// Cloud API is on (as for attention, it wins), else the person's own phone.
func inboundSendsAs(config Config) string {
	if config.Cloud.Enabled {
		return "number"
	}
	return "person"
}

func inboundClip(text string) string {
	if len(text) <= inboundMaxText {
		return text
	}
	end := inboundMaxText
	for end > 0 && !utf8.RuneStart(text[end]) {
		end--
	}
	return text[:end]
}

// reported says whether the control plane has this thread, and whether that is
// known: a worker that just started has to ask.
func (s *inboundService) reported(threadRef string) (has, known bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.threads.get(threadRef)
}

// send reports a message and remembers what the control plane said of its
// thread. An error means that nobody took the report: it is to be made again.
func (s *inboundService) send(ctx context.Context, message inboundMessage) error {
	response, err := s.desk.Received(ctx, message)
	if err != nil {
		// The code says why (function_not_found, FORBIDDEN, ...) without the
		// message's text, which never goes to the log.
		reason := "no answer"
		var remote *iii.InvocationError
		if errors.As(err, &remote) {
			reason = remote.Code
		}
		log.Printf("WhatsApp inbound report failed: %s", reason)
		if reportAgain(err) {
			return err
		}
		return nil
	}
	s.mu.Lock()
	s.threads.put(message.ThreadRef, response.Accepted)
	s.mu.Unlock()
	return nil
}

// nativeAttachments names what a media message carries, by name only.
func nativeAttachments(in nativeInbound) []inboundAttachment {
	switch in.Kind {
	case "image", "video", "audio", "document", "sticker":
		name, kind := in.FileName, in.Kind
		if name == "" {
			name = kind
		}
		if kind == "document" {
			kind = "file"
		}
		return []inboundAttachment{{Name: attentionLine(name, 128), Kind: kind}}
	}
	return nil
}

// nativeReportable: only messages with something to read, in a person's chat
// or a group (never status@broadcast or a newsletter).
func nativeReportable(in nativeInbound) bool {
	chat := in.Chat.ToNonAD()
	if !nativeChat(chat) || in.MessageID == "" {
		return false
	}
	switch in.Kind {
	case "text", "image", "video", "audio", "document", "sticker", "contact", "location", "poll":
	default:
		return false
	}
	return strings.TrimSpace(in.Text) != "" || len(nativeAttachments(in)) > 0
}

// onNative handles one message a native session received.
func (s *inboundService) onNative(ctx context.Context, in nativeInbound) error {
	if !nativeReportable(in) {
		return nil
	}
	chat := in.Chat.ToNonAD()
	if s.isItemsChat(chat.String()) || !in.FromMe && !in.IsGroup && attentionStart(in.Text) {
		return nil
	}
	threadRef := in.Session + ":" + chat.String()
	has, known := s.reported(threadRef)
	label := in.PushName
	if label == "" {
		label = attentionLabel(in.Sender.ToNonAD().String())
	}
	message := inboundMessage{
		Contract:    inboundContract,
		Channel:     inboundChannel,
		Account:     in.Session,
		ThreadRef:   threadRef,
		MessageRef:  in.MessageID,
		From:        inboundFrom{ID: in.Sender.ToNonAD().String(), Label: label},
		Text:        inboundClip(in.Text),
		Attachments: nativeAttachments(in),
		At:          in.TimestampMS,
	}
	switch {
	case in.FromMe:
		// The person answering from their phone: it matters only where a
		// message was already reported, which the control plane knows.
		if known && !has {
			return nil
		}
		message.From.Me = true
	case !in.IsGroup:
		message.Why = "dm"
	case in.MentionsMe:
		message.Why = "mention"
	case in.QuotedMe:
		message.Why = "reply"
	default:
		return nil
	}
	message.Where = &inboundWhere{Kind: "dm"}
	if in.IsGroup {
		message.Where = &inboundWhere{Kind: "group", Label: attentionLine(s.groupName(ctx, in.Session, chat), 120)}
	}
	if !has && !in.FromMe {
		message.Earlier = s.earlier(ctx, in.Session, chat, in.MessageID)
	}
	return s.send(ctx, message)
}

// cloudInbound is one message the number received.
type cloudInbound struct {
	Sender      string
	Name        string
	ID          string
	Text        string
	QuotedID    string
	Attachments []inboundAttachment
	At          time.Time
}

// parseCloudInbound reads, from a verified delivery, what each contact wrote
// to the number. Group messages and button presses are left out: a button is an
// answer to an item.
func parseCloudInbound(config CloudConfig, raw []byte) []cloudInbound {
	type media struct {
		Caption  string `json:"caption"`
		Filename string `json:"filename"`
	}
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
						ID         string                `json:"id"`
						From       string                `json:"from"`
						FromUserID string                `json:"from_user_id"`
						GroupID    string                `json:"group_id"`
						Timestamp  string                `json:"timestamp"`
						Type       string                `json:"type"`
						Text       struct{ Body string } `json:"text"`
						Context    struct{ ID string }   `json:"context"`
						Image      media                 `json:"image"`
						Video      media                 `json:"video"`
						Audio      media                 `json:"audio"`
						Document   media                 `json:"document"`
						Sticker    media                 `json:"sticker"`
					} `json:"messages"`
				} `json:"value"`
			} `json:"changes"`
		} `json:"entry"`
	}
	if json.Unmarshal(raw, &body) != nil {
		return nil
	}
	var inbound []cloudInbound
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
				if sender == "" || message.GroupID != "" || message.ID == "" {
					continue
				}
				in := cloudInbound{Sender: sender, Name: names[sender], ID: message.ID, QuotedID: message.Context.ID}
				if seconds, err := strconv.ParseInt(message.Timestamp, 10, 64); err == nil && seconds > 0 {
					in.At = time.Unix(seconds, 0)
				}
				var file media
				switch message.Type {
				case "text":
					in.Text = message.Text.Body
				case "image":
					file = message.Image
				case "video":
					file = message.Video
				case "audio":
					file = message.Audio
				case "document":
					file = message.Document
				case "sticker":
					file = message.Sticker
				default:
					continue
				}
				if message.Type != "text" {
					in.Text = file.Caption
					name, kind := file.Filename, message.Type
					if name == "" {
						name = kind
					}
					if kind == "document" {
						kind = "file"
					}
					in.Attachments = []inboundAttachment{{Name: attentionLine(name, 128), Kind: kind}}
				}
				if strings.TrimSpace(in.Text) == "" && len(in.Attachments) == 0 {
					continue
				}
				inbound = append(inbound, in)
			}
		}
	}
	return inbound
}

// onCloudDelivery handles the messages of a webhook delivery whose HMAC and
// business account were already checked.
func (s *inboundService) onCloudDelivery(ctx context.Context, config CloudConfig, raw []byte) error {
	for _, in := range parseCloudInbound(config, raw) {
		if err := s.onCloud(ctx, in); err != nil {
			return err
		}
	}
	return nil
}

func (s *inboundService) onCloud(ctx context.Context, in cloudInbound) error {
	wrote := in.At
	if wrote.IsZero() {
		wrote = s.now()
	}
	s.mu.Lock()
	s.lastWrote.put(in.Sender, wrote)
	s.mu.Unlock()
	// The chat that receives items is where the person answers them, and a
	// message quoting one is that answer.
	if s.isItemsChat(in.Sender) || attentionStart(in.Text) || (in.QuotedID != "" && s.isDelivery(in.QuotedID)) {
		return nil
	}
	label := in.Name
	if label == "" {
		label = attentionLabel(in.Sender)
	}
	return s.send(ctx, inboundMessage{
		Contract:    inboundContract,
		Channel:     inboundChannel,
		Account:     "cloud",
		ThreadRef:   "cloud:" + in.Sender,
		MessageRef:  in.ID,
		From:        inboundFrom{ID: in.Sender, Label: label},
		Why:         "dm",
		Where:       &inboundWhere{Kind: "dm"},
		Text:        inboundClip(in.Text),
		Attachments: in.Attachments,
		At:          wrote.UnixMilli(),
	})
}

// windowOpen reports whether a Cloud contact may be answered now. A contact the
// worker has not seen since it started is tried: Meta refuses what it must.
func (s *inboundService) windowOpen(wa string) bool {
	s.mu.Lock()
	last, seen := s.lastWrote.get(wa)
	s.mu.Unlock()
	return !seen || s.now().Before(last.Add(inboundWindow))
}

// reply sends the person's answer in a thread this worker reported.
func (s *inboundService) reply(ctx context.Context, request inboundReplyRequest) inboundReplyResponse {
	text := strings.TrimSpace(request.Text)
	if text == "" {
		return refusedReply("failed")
	}
	if wa, cloud := strings.CutPrefix(request.ThreadRef, "cloud:"); cloud {
		return s.replyCloud(ctx, wa, text, request.InReplyTo)
	}
	session, rawChat, found := strings.Cut(request.ThreadRef, ":")
	if !found {
		return refusedReply("failed")
	}
	chat, err := parseJID(rawChat)
	if err != nil || !nativeChat(chat) {
		return refusedReply("failed")
	}
	if nativeText(text, "text", 65536, false) != nil {
		return refusedReply("failed")
	}
	var quote *inboundQuote
	if chat.Server == types.GroupServer && request.InReplyTo != "" {
		// A group answer quotes the message it answers, so the group sees to whom.
		quote = s.quoteOf(ctx, session, chat, request.InReplyTo)
	}
	id, err := s.nativeSend(ctx, session, chat, text, quote)
	if err != nil {
		log.Print("WhatsApp inbound reply was not sent")
		return refusedReply("failed")
	}
	return inboundReplyResponse{MessageRef: id, At: s.now().UnixMilli()}
}

func (s *inboundService) replyCloud(ctx context.Context, wa, text, inReplyTo string) inboundReplyResponse {
	config, err := s.config(ctx)
	if err != nil || !config.Cloud.Enabled || s.cloudSend == nil {
		return refusedReply("failed")
	}
	if !s.windowOpen(wa) {
		return refusedReply("window_closed")
	}
	id, err := s.cloudSend(ctx, config, wa, cloudOutbound{Text: text, ReplyTo: inReplyTo})
	if err != nil {
		log.Print("WhatsApp inbound reply was not sent")
		return refusedReply("failed")
	}
	return inboundReplyResponse{MessageRef: id, At: s.now().UnixMilli()}
}

// registerInbound registers whatsapp::inbound::reply, which answers only the
// control plane.
func registerInbound(client *iii.Client, gate *controlPlaneGate, service *inboundService) error {
	options := iii.RegisterFunctionOptions{Metadata: json.RawMessage(`{"internal":true}`), Description: "Sends the person's answer in a conversation this worker reported; only the control plane may call it."}
	_, err := iii.RegisterFunctionTyped(client, inboundReplyFn, func(ctx context.Context, request inboundReplyRequest) (inboundReplyResponse, error) {
		if err := gate.require(ctx); err != nil {
			return inboundReplyResponse{}, err
		}
		if service == nil {
			return refusedReply("failed"), nil
		}
		return service.reply(ctx, request), nil
	}, options)
	return err
}

// inboundEarlier lists up to inboundMaxEarlier messages of a native chat that
// came before messageID, oldest first, from the session's archive.
func (m *Manager) inboundEarlier(ctx context.Context, session string, chat types.JID, messageID string) []inboundEarlier {
	m.mu.RLock()
	s := m.sessions[session]
	m.mu.RUnlock()
	if s == nil || s.inbox == nil {
		return nil
	}
	page, err := s.inbox.ListMessagesContext(ctx, chat.ToNonAD().String(), "", inboundMaxEarlier+1)
	if err != nil {
		return nil
	}
	var earlier []inboundEarlier
	// Newest first in the page: walking it backwards puts the oldest first.
	for i := len(page.Messages) - 1; i >= 0; i-- {
		message := page.Messages[i]
		if message.MessageID == messageID || strings.TrimSpace(message.Text) == "" || len(earlier) == inboundMaxEarlier {
			continue
		}
		label := attentionLabel(message.SenderID)
		if message.SenderName != nil && *message.SenderName != "" {
			label = *message.SenderName
		}
		earlier = append(earlier, inboundEarlier{MessageRef: message.MessageID, From: inboundFrom{ID: message.SenderID, Label: label, Me: message.FromMe}, Text: inboundClip(message.Text), At: message.TimestampMS})
	}
	return earlier
}

// inboundQuoteOf finds, in the recent messages of a chat, the one a group
// answer quotes; nil when the archive no longer has it.
func (m *Manager) inboundQuoteOf(ctx context.Context, session string, chat types.JID, messageID string) *inboundQuote {
	m.mu.RLock()
	s := m.sessions[session]
	m.mu.RUnlock()
	if s == nil || s.inbox == nil {
		return nil
	}
	page, err := s.inbox.ListMessagesContext(ctx, chat.ToNonAD().String(), "", inboundQuoteScan)
	if err != nil {
		return nil
	}
	for _, message := range page.Messages {
		if message.MessageID != messageID {
			continue
		}
		sender, err := parseJID(message.SenderID)
		if err != nil || !nativePerson(sender) {
			return nil
		}
		return &inboundQuote{MessageID: messageID, Sender: sender, Text: message.Text}
	}
	return nil
}

// sendInbound sends text from a native session and records it in the archive,
// quoting a message when asked.
func (m *Manager) sendInbound(ctx context.Context, session string, chat types.JID, text string, quote *inboundQuote) (string, error) {
	native, err := m.ClientContext(ctx, session)
	if err != nil {
		return "", err
	}
	payload := &waE2E.Message{Conversation: proto.String(text)}
	if quote != nil {
		payload = &waE2E.Message{ExtendedTextMessage: &waE2E.ExtendedTextMessage{Text: proto.String(text), ContextInfo: &waE2E.ContextInfo{StanzaID: proto.String(quote.MessageID), Participant: proto.String(quote.Sender.String()), RemoteJID: proto.String(chat.String()), QuotedMessage: &waE2E.Message{Conversation: proto.String(quote.Text)}}}}
	}
	result, err := native.SendMessage(ctx, chat, payload)
	if err != nil {
		return "", err
	}
	// The answer is out: a failure to keep a copy must not make the control plane send it again.
	if err = nativeRecordSentContext(ctx, m, session, native, result, chat, text, "text"); err != nil {
		log.Print("WhatsApp inbound reply was sent but not saved locally")
	}
	return result.ID, nil
}
