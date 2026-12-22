package main

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math"
	"strconv"
	"strings"
	"time"
	"unicode"

	iii "github.com/iii-hq/iii/sdk/packages/go/iii"
)

const cloudWebhookMaxBody = 3 * 1024 * 1024

type cloudHTTPResponse struct {
	StatusCode int               `json:"status_code"`
	Headers    map[string]string `json:"headers"`
	Body       string            `json:"body"`
}

func cloudHTTPText(code int, body string) cloudHTTPResponse {
	return cloudHTTPResponse{code, map[string]string{"content-type": "text/plain; charset=utf-8"}, body}
}

type cloudVerifyRequest struct {
	QueryParams map[string]string `json:"query_params"`
}
type cloudReceiveRequest struct {
	Headers     map[string]string     `json:"headers"`
	RequestBody *iii.StreamChannelRef `json:"request_body"`
}

func registerCloudWebhooks(client *iii.Client, manager *Manager, engineURL string) error {
	metadata := iii.RegisterFunctionOptions{Metadata: json.RawMessage(`{"internal":true,"trace_hidden":true}`)}
	// Meta's verification request carries the configured verify token in hub.verify_token.
	verify := metadata
	verify.Observable = notObservable()
	if _, err := iii.RegisterFunctionTyped(client, "whatsapp::cloud::webhook::verify", cloudVerificationHandler(manager), verify); err != nil {
		return err
	}
	if _, err := iii.RegisterFunctionTyped(client, "whatsapp::cloud::webhook::receive", func(ctx context.Context, input callbackRequest[cloudReceiveRequest]) (cloudHTTPResponse, error) {
		if manager.interfaceOnly {
			return cloudHTTPText(503, "Interface capture does not execute callbacks"), nil
		}
		var req cloudReceiveRequest
		if err := json.Unmarshal(input.Raw, &req); err != nil {
			return cloudHTTPText(400, "Invalid webhook request"), nil
		}
		return receiveCloudWebhook(ctx, manager, client, req), nil
	}, metadata); err != nil {
		return err
	}
	for _, route := range []struct{ method, function string }{{"GET", "whatsapp::cloud::webhook::verify"}, {"POST", "whatsapp::cloud::webhook::receive"}} {
		if err := observeHTTPRoute(client, route.method, cloudWebhookPath(), route.function); err != nil {
			return err
		}
	}
	return nil
}
func verifyCloudWebhook(config CloudConfig, query map[string]string) cloudHTTPResponse {
	if !config.Enabled || strings.TrimSpace(config.VerifyToken) == "" {
		return cloudHTTPText(503, "Webhook verification is not configured")
	}
	if query["hub.mode"] != "subscribe" || len(query["hub.verify_token"]) > 16384 || subtle.ConstantTimeCompare([]byte(query["hub.verify_token"]), []byte(config.VerifyToken)) != 1 {
		return cloudHTTPText(403, "Invalid verification token or mode")
	}
	challenge := query["hub.challenge"]
	if challenge == "" || len(challenge) > 4096 {
		return cloudHTTPText(400, "Missing or invalid verification challenge")
	}
	return cloudHTTPText(200, challenge)
}
func cloudHeader(headers map[string]string, name string) string {
	for key, value := range headers {
		if strings.EqualFold(key, name) {
			return value
		}
	}
	return ""
}
func cloudSignatureBytes(signature string) ([]byte, error) {
	if !strings.HasPrefix(signature, "sha256=") || len(signature) != 71 {
		return nil, errors.New("invalid signature")
	}
	return hex.DecodeString(signature[7:])
}
func verifyCloudSignature(secret string, raw []byte, signature string) bool {
	expected, err := cloudSignatureBytes(signature)
	if err != nil {
		return false
	}
	mac := hmac.New(sha256.New, []byte(secret))
	_, _ = mac.Write(raw)
	return hmac.Equal(mac.Sum(nil), expected)
}

// observeHTTPRoute serves method and path on the HTTP worker's restricted
// webhook listener with function: its observer of http::on-request receives
// each request, and its result is the HTTP response.
func observeHTTPRoute(client *iii.Client, method, path, function string) error {
	return observeFunction(client, iii.Source{
		FunctionID: "http::on-request",
		Args:       iii.Args{"method": method, "path": path, "public_webhook": true},
	}, function)
}

// readCloudChannel reads an HTTP request's original body up to limit bytes. A
// non-zero status is 400 (no readable channel), 413 (too large) or 503 (read failed).
func readCloudChannel(ctx context.Context, client *iii.Client, ref *iii.StreamChannelRef, limit int) ([]byte, int) {
	if ref == nil || ref.Direction != iii.ChannelRead || ref.ChannelID == "" || ref.AccessKey == "" {
		return nil, 400
	}
	// 0.27: a read ref unmarshals to the InputStream it stands for.
	data, err := json.Marshal(ref)
	if err != nil {
		return nil, 400
	}
	var body iii.InputStream
	if err := json.Unmarshal(data, &body); err != nil {
		return nil, 400
	}
	// The client names the engine the stream dials.
	if client != nil {
		body.Bind(client)
	}
	raw := []byte{}
	// Leaving the loop early (413) cancels the stream.
	for frame, err := range body.Frames(ctx) {
		if err != nil {
			return nil, 503
		}
		if frame.Type != iii.FrameBinary {
			continue
		}
		if len(frame.Data) > limit-len(raw) {
			return nil, 413
		}
		raw = append(raw, frame.Data...)
	}
	return raw, 0
}
func receiveCloudWebhook(parent context.Context, manager *Manager, client *iii.Client, req cloudReceiveRequest) cloudHTTPResponse {
	ctx, cancel := context.WithTimeout(parent, 8*time.Second)
	defer cancel()
	select {
	case manager.cloudDeliverySlots <- struct{}{}:
		defer func() { <-manager.cloudDeliverySlots }()
	default:
		return cloudHTTPText(503, "Webhook delivery is busy; retry later")
	}
	config, err := manager.ConfigContext(ctx)
	if err != nil {
		return cloudHTTPText(503, "Webhook delivery is unavailable; retry later")
	}
	if !config.Cloud.Enabled || strings.TrimSpace(config.Cloud.AppSecret) == "" {
		return cloudHTTPText(503, "Webhook delivery is not configured")
	}
	signature := cloudHeader(req.Headers, "x-hub-signature-256")
	if _, err := cloudSignatureBytes(signature); err != nil {
		return cloudHTTPText(403, "Invalid signature")
	}
	if size, err := strconv.ParseInt(cloudHeader(req.Headers, "content-length"), 10, 64); err == nil && size > cloudWebhookMaxBody {
		return cloudHTTPText(413, "Payload too large")
	}
	raw, status := readCloudChannel(ctx, client, req.RequestBody, cloudWebhookMaxBody)
	if status != 0 {
		return cloudHTTPText(status, map[int]string{400: "Original request body is required", 413: "Payload too large", 503: "Unable to read delivery; retry later"}[status])
	}
	if !verifyCloudSignature(config.Cloud.AppSecret, raw, signature) {
		return cloudHTTPText(403, "Invalid signature")
	}
	batch, err := parseCloudDelivery(config.Cloud, raw)
	if err != nil {
		return cloudHTTPText(400, "Invalid webhook delivery")
	}
	if len(batch.messages)+len(batch.receipts)+len(batch.events) == 0 {
		return cloudHTTPText(200, "Accepted")
	}
	// Storage shares the delivery deadline. Synchronous processing leaves no
	// archive goroutine waiting to write after a timeout response.
	if err = manager.storeCloudDeliveryContext(ctx, config, batch); err != nil {
		if ctx.Err() != nil {
			return cloudHTTPText(503, "Delivery timed out; retry later")
		}
		return cloudHTTPText(503, "Unable to store delivery; retry later")
	}
	// The signature is verified and the delivery stored: only now may a
	// message act as an answer, once, however often Meta retries before this.
	if manager.attention == nil {
		return cloudHTTPText(200, "Accepted")
	}
	if !manager.arrivals.linked() {
		// No control plane ever answered this worker: nobody waits for this.
		go func() {
			attentionCtx, cancel := attentionContext()
			defer cancel()
			_ = manager.takeCloudDelivery(attentionCtx, config.Cloud, raw)
		}()
		return cloudHTTPText(200, "Accepted")
	}
	// Meta sends again, for days, what is not confirmed: the delivery is
	// confirmed once the control plane took it (D-83).
	if manager.takeCloudDelivery(ctx, config.Cloud, raw) != nil {
		return cloudHTTPText(503, "The control plane is away; retry later")
	}
	return cloudHTTPText(200, "Accepted")
}

// takeCloudDelivery hands a verified delivery over: first the answers to items,
// then what was written to the person. The first message may pick the chat items
// go to, and that chat is not reported.
func (m *Manager) takeCloudDelivery(ctx context.Context, config CloudConfig, raw []byte) error {
	if err := m.attention.onCloudDelivery(ctx, config, raw); err != nil {
		return err
	}
	if m.inbound == nil {
		return nil
	}
	return m.inbound.onCloudDelivery(ctx, config, raw)
}

type cloudDeliveryBatch struct {
	messages []MessageView
	receipts []ExternalReceipt
	events   []CloudEvent
}

func cloudObject(value any) (map[string]any, error) {
	object, ok := value.(map[string]any)
	if !ok {
		return nil, errors.New("invalid webhook object")
	}
	return object, nil
}
func cloudRequiredString(value any) (string, error) {
	s, ok := value.(string)
	if !ok || s == "" {
		return "", errors.New("missing webhook field")
	}
	return s, nil
}
func cloudNested(object map[string]any, key string) map[string]any {
	nested, _ := object[key].(map[string]any)
	return nested
}
func cloudString(object map[string]any, key string) string {
	value, _ := object[key].(string)
	return value
}
func cloudMessageID(object map[string]any) (string, error) {
	id, err := cloudRequiredString(object["id"])
	if err != nil || len(id) > 512 || strings.IndexFunc(id, unicode.IsControl) >= 0 {
		return "", errors.New("invalid message ID")
	}
	return id, nil
}
func cloudExternalIdentity(object map[string]any, phone, userID string) (string, error) {
	raw := object[phone]
	if raw == nil {
		raw = object[userID]
	}
	id, err := cloudRequiredString(raw)
	if err != nil {
		return "", err
	}
	return normalizeCloudChatID(id)
}
func parseCloudDelivery(config CloudConfig, raw []byte) (cloudDeliveryBatch, error) {
	batch := cloudDeliveryBatch{messages: []MessageView{}, receipts: []ExternalReceipt{}}
	if len(raw) > cloudWebhookMaxBody {
		return batch, errors.New("payload exceeds limit")
	}
	var body map[string]any
	if err := json.Unmarshal(raw, &body); err != nil {
		return batch, err
	}
	if body["object"] != "whatsapp_business_account" {
		return batch, errors.New("unexpected webhook object")
	}
	entries, err := cloudArray(body["entry"])
	if err != nil {
		return batch, err
	}
	for _, rawEntry := range entries {
		entry, err := cloudObject(rawEntry)
		if err != nil {
			return batch, err
		}
		account, err := cloudRequiredString(entry["id"])
		if err != nil {
			return batch, err
		}
		if account != config.BusinessAccountID {
			continue
		}
		changes, err := cloudArray(entry["changes"])
		if err != nil {
			return batch, err
		}
		for _, rawChange := range changes {
			change, err := cloudObject(rawChange)
			if err != nil {
				return batch, err
			}
			field, err := cloudRequiredString(change["field"])
			if err != nil {
				return batch, err
			}
			if field != "messages" {
				events, err := cloudAccountEvents(config, entry, change, field)
				if err != nil {
					return batch, err
				}
				batch.events = append(batch.events, events...)
				if len(batch.events) > 1000 {
					return batch, errors.New("delivery exceeds event limit")
				}
				continue
			}
			value, err := cloudObject(change["value"])
			if err != nil {
				return batch, err
			}
			phone, err := cloudRequiredString(cloudNested(value, "metadata")["phone_number_id"])
			if err != nil {
				return batch, err
			}
			if phone != config.PhoneNumberID {
				continue
			}
			if value["messaging_product"] != "whatsapp" {
				return batch, errors.New("unexpected messaging product")
			}
			names := map[string]string{}
			if rawContacts, exists := value["contacts"]; exists {
				contacts, err := cloudArray(rawContacts)
				if err != nil {
					return batch, err
				}
				for _, rawContact := range contacts {
					contact, err := cloudObject(rawContact)
					if err != nil {
						return batch, err
					}
					name, ok := cloudNested(contact, "profile")["name"].(string)
					if !ok {
						continue
					}
					for _, field := range []string{"wa_id", "user_id"} {
						if id, err := normalizeCloudChatID(cloudString(contact, field)); err == nil {
							names[id] = clipInboxText(name, 512)
						}
					}
				}
			}
			if rawMessages, exists := value["messages"]; exists {
				messages, err := cloudArray(rawMessages)
				if err != nil {
					return batch, err
				}
				for _, rawMessage := range messages {
					if len(batch.events) >= 1000 {
						return batch, errors.New("delivery exceeds item limit")
					}
					message, err := cloudObject(rawMessage)
					if err != nil {
						return batch, err
					}
					sender, err := cloudExternalIdentity(message, "from", "from_user_id")
					if err != nil {
						return batch, err
					}
					id, err := cloudMessageID(message)
					if err != nil {
						return batch, err
					}
					seconds, err := strconv.ParseInt(cloudString(message, "timestamp"), 10, 64)
					if err != nil || seconds < 0 || seconds > math.MaxInt64/1000 {
						return batch, errors.New("invalid message timestamp")
					}
					kind, text, err := cloudMessagePreview(message)
					if err != nil {
						return batch, err
					}
					if !cloudMessageTypePattern.MatchString(cloudString(message, "type")) {
						return batch, errors.New("invalid message type")
					}
					conversation := sender
					groupID := cloudString(message, "group_id")
					if groupID != "" {
						if !cloudGroupIDPattern.MatchString(groupID) {
							return batch, errors.New("invalid group identifier")
						}
						conversation = "group:" + groupID
					}
					chat, _ := cloudStorageChatID(conversation)
					view := MessageView{MessageID: id, ChatID: chat, SenderID: sender, TimestampMS: seconds * 1000, Kind: kind, Text: text, Source: "live"}
					if name, ok := names[sender]; ok {
						view.SenderName = &name
					}
					batch.messages = append(batch.messages, view)
					data, _ := json.Marshal(message)
					batch.events = append(batch.events, boundedCloudEvent(CloudEvent{
						Kind: "message.received", Field: "messages", BusinessAccountID: config.BusinessAccountID, PhoneNumberID: config.PhoneNumberID,
						MessageID: id, ChatID: conversation, GroupID: groupID, SenderID: sender, MessageType: cloudString(message, "type"),
						TimestampMS: seconds * 1000, Text: text, Data: data,
					}))
				}
			}
			if rawStatuses, exists := value["statuses"]; exists {
				statuses, err := cloudArray(rawStatuses)
				if err != nil {
					return batch, err
				}
				for _, rawStatus := range statuses {
					status, err := cloudObject(rawStatus)
					if err != nil {
						return batch, err
					}
					state, err := cloudRequiredString(status["status"])
					if err != nil {
						return batch, err
					}
					if externalStatusRank(state) == 0 {
						continue
					}
					if len(batch.events) >= 1000 {
						return batch, errors.New("delivery exceeds item limit")
					}
					recipient, err := cloudExternalIdentity(status, "recipient_id", "recipient_user_id")
					groupID, participant := "", ""
					if cloudString(status, "recipient_type") == "group" {
						groupID = cloudString(status, "recipient_id")
						if !cloudGroupIDPattern.MatchString(groupID) {
							return batch, errors.New("invalid group identifier")
						}
						recipient, err = "group:"+groupID, nil
						participant = cloudString(status, "recipient_participant_id")
						if participant == "" {
							participant = cloudString(status, "participant_recipient_id")
						}
						if participant != "" {
							participant, err = normalizeCloudChatID(participant)
						}
					}
					if err != nil {
						return batch, err
					}
					id, err := cloudMessageID(status)
					if err != nil {
						return batch, err
					}
					chat, _ := cloudStorageChatID(recipient)
					receipt := ExternalReceipt{MessageID: id, ChatID: chat, Status: state}
					seconds, err := strconv.ParseInt(cloudString(status, "timestamp"), 10, 64)
					if err != nil || seconds < 0 || seconds > math.MaxInt64/1000 {
						return batch, errors.New("invalid status timestamp")
					}
					if state == "sent" {
						milliseconds := seconds * 1000
						receipt.SentAtMS = &milliseconds
					}
					// A participant read receipt is not a group-wide delivery/read acknowledgement.
					if participant == "" {
						batch.receipts = append(batch.receipts, receipt)
					}
					data, _ := json.Marshal(status)
					batch.events = append(batch.events, boundedCloudEvent(CloudEvent{
						Kind: "message.status", Field: "messages", BusinessAccountID: config.BusinessAccountID, PhoneNumberID: config.PhoneNumberID,
						MessageID: id, ChatID: recipient, GroupID: groupID, ParticipantID: participant, Status: state, TimestampMS: seconds * 1000, Data: data,
					}))
				}
			}
		}
	}
	return batch, nil
}
func cloudMessagePreview(message map[string]any) (string, string, error) {
	kind, err := cloudRequiredString(message["type"])
	if err != nil {
		return "", "", err
	}
	text := ""
	switch kind {
	case "text":
		var ok bool
		text, ok = cloudNested(message, "text")["body"].(string)
		if !ok {
			return "", "", errors.New("missing message text")
		}
	case "image", "video", "audio", "document", "sticker":
		media, err := cloudObject(message[kind])
		if err != nil {
			return "", "", err
		}
		if caption, exists := media["caption"]; exists {
			var ok bool
			text, ok = caption.(string)
			if !ok {
				return "", "", errors.New("invalid caption")
			}
		}
	case "button":
		kind = "text"
		text = cloudString(cloudNested(message, "button"), "text")
		if text == "" {
			text = "Button reply"
		}
	case "interactive":
		kind = "text"
		interactive := cloudNested(message, "interactive")
		text = cloudString(cloudNested(interactive, "button_reply"), "title")
		if text == "" {
			text = cloudString(cloudNested(interactive, "list_reply"), "title")
		}
		if text == "" {
			text = "Interactive reply"
		}
	case "reaction":
		text = cloudString(cloudNested(message, "reaction"), "emoji")
		if text == "" {
			text = "Reaction removed"
		}
	case "location":
		text = cloudString(cloudNested(message, "location"), "name")
		if text == "" {
			text = "Location"
		}
	case "contacts":
		kind = "contact"
		text = "Shared contact"
	case "system":
		text = "Account update"
	default:
		kind = "unknown"
		text = "Unsupported message"
	}
	return kind, clipInboxText(text, 16384), nil
}
