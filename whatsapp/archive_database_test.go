package main

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/iii-hq/workers/whatsapp/internal/databasestore"
)

const archiveTestChat = "15551234567@s.whatsapp.net"

func TestArchiveDB(t *testing.T) {
	for _, driver := range archiveDatabaseDrivers {
		t.Run(driver.name, func(t *testing.T) {
			f := startArchiveWorker(t, driver.name)
			storage := f.storage(t)
			if storage.dialect != driver.dialect {
				t.Fatalf("configured driver %s resolved as %v", driver.name, storage.dialect)
			}
			// Archive-only cases create session directories without manager metadata.
			// Keep them outside the manager's data directory for the replay case.
			archiveOnly := *storage
			archiveOnly.root = filepath.Join(f.dir, "archive-cases")
			for _, tc := range []struct {
				name string
				run  func(*testing.T, context.Context, *databaseStorage)
			}{
				{"legacy_refusal", archiveLegacyRefusal},
				{"reopen", archiveReopen},
				{"cursor", archiveCursor},
				{"receipt", archiveReceipt},
				{"cloud_rollback", archiveCloudRollback},
				{"literal_search", archiveLiteralSearch},
				{"retention", archiveRetention},
				{"view_once_after_edit", archiveViewOnceAfterEdit},
				{"redaction_kept", archiveRedactionKept},
				{"title_search_accent", archiveTitleSearchAccent},
				{"nul_text", archiveNULText},
				{"nul_names", archiveNULNames},
			} {
				t.Run(tc.name, func(t *testing.T) {
					ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
					defer cancel()
					tc.run(t, ctx, &archiveOnly)
				})
			}
			t.Run("cloud_replay", func(t *testing.T) { archiveCloudReplay(t, f, storage) })
			if driver.dialect == databasestore.MySQL {
				t.Run("resume_schema", func(t *testing.T) {
					ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
					defer cancel()
					archiveResumeMySQL(t, ctx, &archiveOnly)
				})
			}
		})
	}
}

func openArchiveForTest(t *testing.T, ctx context.Context, storage *databaseStorage, session string, limit int) *Inbox {
	t.Helper()
	box, err := newInbox(ctx, storage, filepath.Join(storage.root, session), limit)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { box.Close() })
	return box
}

func archiveMessage(id string, ts int64) MessageView {
	return MessageView{ChatID: archiveTestChat, SenderID: archiveTestChat, MessageID: id, TimestampMS: ts, Kind: "text", Text: "synthetic " + id, Source: "live"}
}

func archiveExists(t *testing.T, ctx context.Context, db *sql.DB, query string, args ...any) bool {
	t.Helper()
	var exists bool
	if err := db.QueryRowContext(ctx, query, args...).Scan(&exists); err != nil {
		t.Fatal(err)
	}
	return exists
}

func archiveLegacyRefusal(t *testing.T, ctx context.Context, storage *databaseStorage) {
	dir := filepath.Join(storage.root, "legacy-refusal")
	legacy, err := NewInbox(dir, 5)
	if err != nil {
		t.Fatal(err)
	}
	err = legacy.RecordContext(ctx, []MessageView{archiveMessage("legacy", 1)})
	legacy.Close()
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, "inbox.db")
	before, err := os.ReadFile(path)
	if err != nil || len(before) == 0 {
		t.Fatalf("legacy fixture is not a nonempty file: %v", err)
	}
	if box, err := newInbox(ctx, storage, dir, 5); err == nil {
		box.Close()
		t.Fatal("unmigrated legacy archive was replaced")
	} else if !strings.Contains(err.Error(), "legacy SQLite") {
		t.Fatal(err)
	}
	after, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatalf("legacy file was changed: %v", err)
	}
	prefix, err := storage.prefix(dir, "inbox")
	if err != nil {
		t.Fatal(err)
	}
	db := databasestore.Open(storage.call, storage.db, "", storage.timeout, storage.dialect)
	defer db.Close()
	query := "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)"
	switch storage.dialect {
	case databasestore.Postgres:
		query = "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=current_schema() AND table_name=?)"
	case databasestore.MySQL:
		query = "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_schema=DATABASE() AND table_name=?)"
	}
	for _, table := range []string{"inbox_meta", "inbox_chats", "inbox_messages", "inbox_external_receipts", "inbox_cloud_event_markers"} {
		if archiveExists(t, ctx, db, query, storage.dialect.PhysicalName(prefix, table)) {
			t.Fatalf("legacy refusal created %s", table)
		}
	}
}

func archiveReopen(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "reopen", 10)
	// The timestamp is not exactly representable in a float64.
	const stamp = int64(9007199254740993)
	want := archiveMessage("persisted", stamp)
	if err := box.RecordContext(ctx, []MessageView{archiveMessage("older", stamp-1), want}); err != nil {
		t.Fatal(err)
	}
	before, err := box.ListMessagesContext(ctx, want.ChatID, "", 1)
	if err != nil || len(before.Messages) != 1 || before.NextCursor == nil || before.Messages[0].TimestampMS != stamp {
		t.Fatalf("initial page: %+v, %v", before, err)
	}
	box.Close()
	for range 2 {
		box = openArchiveForTest(t, ctx, storage, "reopen", 10)
		after, err := box.ListMessagesContext(ctx, want.ChatID, "", 1)
		if err != nil || len(after.Messages) != 1 || after.Messages[0].MessageID != want.MessageID || after.Messages[0].Text != want.Text || after.Messages[0].TimestampMS != stamp || after.Messages[0].Sequence != before.Messages[0].Sequence || after.NextCursor == nil || *after.NextCursor != *before.NextCursor || after.Coverage.CaptureStartedAtMS != before.Coverage.CaptureStartedAtMS {
			t.Fatalf("reopened page: %+v, %v", after, err)
		}
		older, err := box.ListMessagesContext(ctx, want.ChatID, *before.NextCursor, 1)
		if err != nil || len(older.Messages) != 1 || older.Messages[0].MessageID != "older" || older.NextCursor != nil {
			t.Fatalf("previous cursor did not survive reopen: %+v, %v", older, err)
		}
		box.Close()
	}
	if storage.dialect == databasestore.SQLite {
		const previousPrefix = "wa_493ed9a5836f8c0006c3f71fa3957b7c_"
		inspect := databasestore.Open(storage.call, storage.db, "", storage.timeout, databasestore.SQLite)
		defer inspect.Close()
		for _, object := range []string{"inbox_meta", "inbox_chats", "inbox_messages", "inbox_external_receipts", "inbox_cloud_event_markers", "inbox_chat_order", "inbox_retention_order", "inbox_expiration"} {
			if !archiveExists(t, ctx, inspect, "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?)", previousPrefix+object) {
				t.Fatalf("pre-change SQLite object %s is missing", object)
			}
		}
		var persisted string
		if err := inspect.QueryRowContext(ctx, "SELECT text FROM "+previousPrefix+"inbox_messages WHERE message_id=?", want.MessageID).Scan(&persisted); err != nil || persisted != want.Text {
			t.Fatalf("message not in pre-change physical table: %q, %v", persisted, err)
		}
	}
}

func archiveCursor(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "cursor", 10)
	if err := box.RecordContext(ctx, []MessageView{archiveMessage("A", 3), archiveMessage("a", 3), archiveMessage("B", 3)}); err != nil {
		t.Fatal(err)
	}
	replay := archiveMessage("B", 3)
	replay.Text = "updated preview"
	if err := box.RecordContext(ctx, []MessageView{replay}); err != nil {
		t.Fatal(err)
	}
	cursor := ""
	for index, want := range []string{"B", "a", "A"} {
		page, err := box.ListMessagesContext(ctx, archiveTestChat, cursor, 1)
		if err != nil || len(page.Messages) != 1 || page.Messages[0].MessageID != want || (page.NextCursor == nil) != (index == 2) {
			t.Fatalf("page %d: %+v, %v; want %s", index, page, err, want)
		}
		if index == 0 && page.Messages[0].Text != replay.Text {
			t.Fatal("duplicate did not update the stored preview")
		}
		if page.NextCursor != nil {
			cursor = *page.NextCursor
		}
	}
}

func archiveReceipt(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "receipt", 10)
	native := archiveMessage("outbound", 1)
	native.FromMe = true
	if err := box.RecordContext(ctx, []MessageView{native}); err != nil {
		t.Fatal(err)
	}
	for _, status := range []string{"read", "delivered"} {
		if err := box.RecordReceiptContext(ctx, native.ChatID, []string{native.MessageID}, status); err != nil {
			t.Fatal(err)
		}
	}
	assertArchiveStatus(t, ctx, box, native.ChatID, "read")
	cloud, receipt, _ := archiveCloudFixture()
	if _, err := box.RecordCloudDeliveryContext(ctx, []MessageView{cloud}, []ExternalReceipt{receipt}, nil); err != nil {
		t.Fatal(err)
	}
	receipt.Status = "delivered"
	if _, err := box.RecordCloudDeliveryContext(ctx, nil, []ExternalReceipt{receipt}, nil); err != nil {
		t.Fatal(err)
	}
	assertArchiveStatus(t, ctx, box, cloud.ChatID, "read")
	query := "SELECT status,rank FROM inbox_external_receipts WHERE message_id=?"
	if storage.dialect == databasestore.MySQL {
		query = "SELECT status,`rank` FROM inbox_external_receipts WHERE message_id=?"
	}
	var status string
	var rank int
	if err := box.db.QueryRowContext(ctx, query, receipt.MessageID).Scan(&status, &rank); err != nil || status != "read" || rank != 4 {
		t.Fatalf("late delivered receipt changed the stored row: %q rank %d, %v", status, rank, err)
	}
}

// archiveFind lists the test chat and returns the message with the given ID.
func archiveFind(t *testing.T, ctx context.Context, box *Inbox, id string) MessageView {
	t.Helper()
	page, err := box.ListMessagesContext(ctx, archiveTestChat, "", 50)
	if err != nil {
		t.Fatal(err)
	}
	for _, m := range page.Messages {
		if m.MessageID == id {
			return m
		}
	}
	t.Fatalf("message %s is not listed in %+v", id, page)
	return MessageView{}
}

func archiveViewOnceAfterEdit(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "view-once-after-edit", 10)
	edited := archiveMessage("edited", 1)
	edited.Text, edited.Edited = "edited text", true
	viewOnce := archiveMessage("edited", 1)
	viewOnce.Kind, viewOnce.Text = "view_once", ""
	for _, step := range []MessageView{edited, viewOnce, edited} {
		if err := box.RecordContext(ctx, []MessageView{step}); err != nil {
			t.Fatal(err)
		}
	}
	if got := archiveFind(t, ctx, box, "edited"); got.Kind != "view_once" || got.Text != "" {
		t.Fatalf("edited message lost its view-once redaction: kind %q text %q", got.Kind, got.Text)
	}
}

func archiveRedactionKept(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "redaction-kept", 10)
	for _, tc := range []struct{ id, first, second string }{{"deleted-first", "deleted", "expired"}, {"view-once-first", "view_once", "deleted"}} {
		for _, kind := range []string{tc.first, tc.second} {
			msg := archiveMessage(tc.id, 10)
			msg.Kind = kind
			if err := box.RecordContext(ctx, []MessageView{msg}); err != nil {
				t.Fatal(err)
			}
		}
		if got := archiveFind(t, ctx, box, tc.id); got.Kind != tc.first || got.Text != "" {
			t.Fatalf("%s: kind %q text %q, want %q with empty text", tc.id, got.Kind, got.Text, tc.first)
		}
	}
}

func archiveTitleSearchAccent(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "title-search-accent", 10)
	name := "Équipe"
	msg := archiveMessage("titled", 1)
	msg.SenderName, msg.Text = &name, "synthetic text"
	if err := box.RecordContext(ctx, []MessageView{msg}); err != nil {
		t.Fatal(err)
	}
	page, err := box.ListChatsContext(ctx, "Équipe", "", 10)
	if err != nil || len(page.Chats) != 1 || page.Chats[0].ChatID != archiveTestChat || page.Chats[0].Title != name {
		t.Fatalf("accented title search found %+v, %v", page, err)
	}
}

func archiveNULText(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "nul-text", 10)
	inner, only := archiveMessage("inner-nul", 1), archiveMessage("only-nul", 2)
	inner.Text, only.Text = "a\x00b", "\x00"
	if err := box.RecordContext(ctx, []MessageView{inner, only}); err != nil {
		t.Fatal(err)
	}
	if got := archiveFind(t, ctx, box, "inner-nul"); got.Text != "ab" {
		t.Fatalf("text with NUL stored as %q", got.Text)
	}
	if got := archiveFind(t, ctx, box, "only-nul"); got.Text != "" {
		t.Fatalf("NUL-only text stored as %q", got.Text)
	}
}

func archiveNULNames(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "nul-names", 10)
	name := "a\x00b"
	msg := archiveMessage("named", 1)
	msg.SenderName = &name
	if err := box.RecordContext(ctx, []MessageView{msg}); err != nil {
		t.Fatal(err)
	}
	if got := archiveFind(t, ctx, box, "named"); got.SenderName == nil || *got.SenderName != "ab" {
		t.Fatalf("sender name with NUL stored as %v", got.SenderName)
	}
	page, err := box.ListChatsContext(ctx, "", "", 10)
	if err != nil || len(page.Chats) != 1 || page.Chats[0].Title != "ab" {
		t.Fatalf("chat title with NUL listed as %+v, %v", page, err)
	}
}

func assertArchiveStatus(t *testing.T, ctx context.Context, box *Inbox, chat, status string) {
	t.Helper()
	page, err := box.ListMessagesContext(ctx, chat, "", 2)
	if err != nil || len(page.Messages) != 1 || page.Messages[0].Status == nil || *page.Messages[0].Status != status {
		t.Fatalf("expected one message with %q, got %+v: %v", status, page, err)
	}
}

func archiveCloudFixture() (MessageView, ExternalReceipt, CloudEvent) {
	msg := archiveMessage("wamid.synthetic", 5)
	msg.ChatID = "cloud:+15551234567"
	msg.SenderID, msg.FromMe = "me", true
	return msg, ExternalReceipt{MessageID: msg.MessageID, ChatID: msg.ChatID, Status: "read"}, CloudEvent{
		BusinessAccountID: "123", PhoneNumberID: "456", Kind: "message.status", MessageID: msg.MessageID, Status: "read",
	}
}

func archiveCloudReplay(t *testing.T, f *archiveWorkerFixture, storage *databaseStorage) {
	msg, receipt, event := archiveCloudFixture()
	deliver := func(storage *databaseStorage) []CloudEvent {
		ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
		defer cancel()
		manager, err := NewManager(f.config, storage)
		if err != nil {
			t.Fatal(err)
		}
		defer func() {
			if err := manager.Shutdown(context.Background()); err != nil {
				t.Error(err)
			}
		}()
		box, err := manager.CloudInboxContext(ctx, f.config)
		if err != nil {
			t.Fatal(err)
		}
		fresh, err := box.RecordCloudDeliveryContext(ctx, []MessageView{msg}, []ExternalReceipt{receipt}, []CloudEvent{event})
		if err != nil {
			t.Fatal(err)
		}
		assertArchiveStatus(t, ctx, box, msg.ChatID, "read")
		return fresh
	}
	if fresh := deliver(storage); len(fresh) != 1 || fresh[0].MessageID != event.MessageID {
		t.Fatalf("first delivery returned %+v", fresh)
	}
	f.restart(t)
	if fresh := deliver(f.storage(t)); len(fresh) != 0 {
		t.Fatalf("restart emitted duplicates: %+v", fresh)
	}
}

func archiveCloudRollback(t *testing.T, ctx context.Context, storage *databaseStorage) {
	msg, receipt, event := archiveCloudFixture()
	fault := *storage
	var armed, injected, stagedMessage, stagedReceipt, stagedMarker bool
	fault.call = func(ctx context.Context, id string, input any) (json.RawMessage, error) {
		p := input.(map[string]any)
		sql, _ := p["sql"].(string)
		if armed && id == "database::transactionExecute" && strings.HasPrefix(sql, "DELETE FROM ") && strings.Contains(sql, "inbox_messages") {
			injected = true
			return nil, errors.New("synthetic interruption after message, receipt and marker")
		}
		out, err := storage.call(ctx, id, input)
		if armed && err == nil && id == "database::transactionExecute" && strings.HasPrefix(sql, "INSERT INTO ") {
			stagedMessage = stagedMessage || strings.Contains(sql, "inbox_messages")
			stagedReceipt = stagedReceipt || strings.Contains(sql, "inbox_external_receipts")
			stagedMarker = stagedMarker || strings.Contains(sql, "inbox_cloud_event_markers")
		}
		return out, err
	}
	box := openArchiveForTest(t, ctx, &fault, "cloud-rollback", 10)
	armed = true
	if fresh, err := box.RecordCloudDeliveryContext(ctx, []MessageView{msg}, []ExternalReceipt{receipt}, []CloudEvent{event}); err == nil || len(fresh) != 0 || !injected || !stagedMessage || !stagedReceipt || !stagedMarker {
		t.Fatalf("expected interruption after all writes, got events=%+v error=%v and stages=%v/%v/%v/%v", fresh, err, injected, stagedMessage, stagedReceipt, stagedMarker)
	}
	box.Close()
	box = openArchiveForTest(t, ctx, storage, "cloud-rollback", 10)
	page, err := box.ListMessagesContext(ctx, msg.ChatID, "", 10)
	if err != nil || len(page.Messages) != 0 {
		t.Fatalf("partial message survived rollback: %+v, %v", page, err)
	}
	for _, table := range []string{"inbox_external_receipts", "inbox_cloud_event_markers"} {
		var count int
		if err := box.db.QueryRowContext(ctx, "SELECT count(*) FROM "+table).Scan(&count); err != nil || count != 0 {
			t.Fatalf("partial %s survived rollback: %d, %v", table, count, err)
		}
	}
	for _, want := range []int{1, 0} {
		fresh, err := box.RecordCloudDeliveryContext(ctx, []MessageView{msg}, []ExternalReceipt{receipt}, []CloudEvent{event})
		if err != nil || len(fresh) != want {
			t.Fatalf("redelivery returned %+v, %v; want %d events", fresh, err, want)
		}
	}
	assertArchiveStatus(t, ctx, box, msg.ChatID, "read")
}

func archiveLiteralSearch(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "literal-search", 10)
	hit, miss := archiveMessage("hit", 1), archiveMessage("miss", 2)
	hit.Text = "Balance: 75%"
	miss.ChatID, miss.Text = "15550000001@s.whatsapp.net", "Other balance"
	if err := box.RecordContext(ctx, []MessageView{hit, miss}); err != nil {
		t.Fatal(err)
	}
	page, err := box.ListChatsContext(ctx, "%", "", 10)
	if err != nil || len(page.Chats) != 1 || page.Chats[0].ChatID != hit.ChatID || page.Chats[0].LastMessage == nil || page.Chats[0].LastMessage.Text != hit.Text {
		t.Fatalf("literal percent search found %+v, %v", page, err)
	}
}

func archiveRetention(t *testing.T, ctx context.Context, storage *databaseStorage) {
	box := openArchiveForTest(t, ctx, storage, "retention", 10)
	// Insert the older message last so retention must use time, not just the identity.
	if err := box.RecordContext(ctx, []MessageView{archiveMessage("newer", 2), archiveMessage("older", 1)}); err != nil {
		t.Fatal(err)
	}
	if err := box.SetLimitContext(ctx, 1); err != nil {
		t.Fatal(err)
	}
	page, err := box.ListMessagesContext(ctx, archiveTestChat, "", 10)
	if err != nil || len(page.Messages) != 1 || page.Messages[0].MessageID != "newer" || !page.Coverage.RetentionTruncated || page.Coverage.MessageLimit != 1 {
		t.Fatalf("retention did not preserve the newer message: %+v, %v", page, err)
	}
}

func archiveResumeMySQL(t *testing.T, ctx context.Context, storage *databaseStorage) {
	const session = "resume-schema"
	dir := filepath.Join(storage.root, session)
	seed, err := storage.Open(ctx, dir, "inbox")
	if err != nil {
		t.Fatal(err)
	}
	defer seed.Close()
	// A prior receipts table is missing the sent timestamp column.
	if _, err := seed.ExecContext(ctx, "CREATE TABLE inbox_external_receipts(message_id VARBINARY(512) PRIMARY KEY,chat_id VARBINARY(268) NOT NULL,status TEXT NOT NULL,`rank` INTEGER NOT NULL,received_at_ms BIGINT NOT NULL) ENGINE=InnoDB"); err != nil {
		t.Fatal(err)
	}
	if _, err := seed.ExecContext(ctx, "INSERT INTO inbox_external_receipts(message_id,chat_id,status,`rank`,received_at_ms) VALUES(?,?,?,?,?)", "prior-receipt", archiveTestChat, "read", 4, 1); err != nil {
		t.Fatal(err)
	}
	fault := *storage
	interrupted := false
	fault.call = func(ctx context.Context, id string, input any) (json.RawMessage, error) {
		p := input.(map[string]any)
		query, _ := p["sql"].(string)
		if id == "database::execute" && strings.HasPrefix(query, "CREATE INDEX ") && strings.Contains(query, "inbox_retention_order") {
			interrupted = true
			return nil, errors.New("synthetic interruption after MySQL committed DDL")
		}
		return storage.call(ctx, id, input)
	}
	if box, err := newInbox(ctx, &fault, dir, 10); err == nil {
		box.Close()
		t.Fatal("interruption was ignored")
	} else if !interrupted {
		t.Fatalf("failed before reaching interrupted index: %v", err)
	}
	_, prefix := databasestore.ConnectionScope(seed)
	indexExists := func(name string) bool {
		return archiveExists(t, ctx, seed, "SELECT EXISTS(SELECT 1 FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name=? AND index_name=?)", prefix+"inbox_messages", prefix+name)
	}
	if !indexExists("inbox_chat_order") || indexExists("inbox_retention_order") || archiveExists(t, ctx, seed, "SELECT EXISTS(SELECT 1 FROM inbox_meta WHERE id=1)") {
		t.Fatal("expected the first DDL to commit without recording readiness")
	}
	if _, err := seed.ExecContext(ctx, "INSERT INTO inbox_messages(chat_id,sender_key,message_id,sender_id,from_me,timestamp_ms,kind,text,source) VALUES(?,?,?,?,?,?,?,?,?)", archiveTestChat, archiveTestChat, "before-reopen", archiveTestChat, 0, 1, "text", "survives", "live"); err != nil {
		t.Fatal(err)
	}
	box := openArchiveForTest(t, ctx, storage, session, 10)
	page, err := box.ListMessagesContext(ctx, archiveTestChat, "", 10)
	if err != nil || len(page.Messages) != 1 || page.Messages[0].MessageID != "before-reopen" || page.Messages[0].Text != "survives" || page.Coverage.CaptureStartedAtMS <= 0 {
		t.Fatalf("resume failed to recover seeded message and ready metadata: %+v, %v", page, err)
	}
	if !indexExists("inbox_chat_order") || !indexExists("inbox_retention_order") || !indexExists("inbox_expiration") {
		t.Fatal("missing indexes after resume")
	}
	var status string
	var sentTime sql.NullInt64
	if err := seed.QueryRowContext(ctx, "SELECT status,sent_at_ms FROM inbox_external_receipts WHERE message_id=?", "prior-receipt").Scan(&status, &sentTime); err != nil || status != "read" || sentTime.Valid {
		t.Fatalf("prior receipt not preserved through schema upgrade: %s %+v %v", status, sentTime, err)
	}
}

func TestArchiveSQLitePriorFormat(t *testing.T) {
	ctx := context.Background()
	db, err := sql.Open("sqlite", ":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	db.SetMaxOpenConns(1)
	if _, err := db.Exec(`CREATE TABLE inbox_external_receipts(message_id TEXT PRIMARY KEY,chat_id TEXT NOT NULL,status TEXT NOT NULL,rank INTEGER NOT NULL,received_at_ms BIGINT NOT NULL);
INSERT INTO inbox_external_receipts VALUES('wamid.synthetic','cloud:+15551234567','read',4,1)`); err != nil {
		t.Fatal(err)
	}
	box, err := initializeInboxContext(ctx, db, 10)
	if err != nil {
		t.Fatal(err)
	}
	msg, receipt, _ := archiveCloudFixture()
	sentAt := int64(2)
	receipt.Status, receipt.SentAtMS = "sent", &sentAt
	if _, err := box.RecordCloudDeliveryContext(ctx, []MessageView{msg}, []ExternalReceipt{receipt}, nil); err != nil {
		t.Fatal(err)
	}
	assertArchiveStatus(t, ctx, box, msg.ChatID, "read")
	page, err := box.ListMessagesContext(ctx, msg.ChatID, "", 1)
	if err != nil || len(page.Messages) != 1 || page.Messages[0].TimestampMS != sentAt {
		t.Fatalf("old receipt did not accept a sent timestamp: %+v, %v", page, err)
	}
}

// CI trial, not for merge.
// Second push.
