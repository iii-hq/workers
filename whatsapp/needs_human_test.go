package main

import (
	"context"
	"encoding/json"
	"testing"
	"time"
)

// needsNoHuman lists the operations that need no person's yes.
var needsNoHuman = []string{
	"whatsapp::chats::archive",
	"whatsapp::chats::list",
	"whatsapp::chats::lock",
	"whatsapp::chats::mute",
	"whatsapp::chats::pin",
	"whatsapp::chats::unarchive",
	"whatsapp::chats::unlock",
	"whatsapp::chats::unmute",
	"whatsapp::chats::unpin",
	"whatsapp::cloud::analytics::get",
	"whatsapp::cloud::blocking::list",
	"whatsapp::cloud::calls::permissions::get",
	"whatsapp::cloud::calls::settings::get",
	"whatsapp::cloud::chats::list",
	"whatsapp::cloud::check_connection",
	"whatsapp::cloud::commerce::get",
	"whatsapp::cloud::conversational_components::get",
	"whatsapp::cloud::flows::assets::download",
	"whatsapp::cloud::flows::assets::list",
	"whatsapp::cloud::flows::encryption::get",
	"whatsapp::cloud::flows::endpoint::status",
	"whatsapp::cloud::flows::get",
	"whatsapp::cloud::flows::list",
	"whatsapp::cloud::groups::get",
	"whatsapp::cloud::groups::join_requests::list",
	"whatsapp::cloud::groups::list",
	"whatsapp::cloud::identity::get",
	"whatsapp::cloud::media::download",
	"whatsapp::cloud::media::get",
	"whatsapp::cloud::media::upload",
	"whatsapp::cloud::media::upload_document",
	"whatsapp::cloud::media::upload_voicemail_announcement",
	"whatsapp::cloud::messages::list",
	"whatsapp::cloud::phone_numbers::get",
	"whatsapp::cloud::phone_numbers::list",
	"whatsapp::cloud::profile::get",
	"whatsapp::cloud::qr_codes::get",
	"whatsapp::cloud::qr_codes::list",
	"whatsapp::cloud::status",
	"whatsapp::cloud::subscriptions::list",
	"whatsapp::cloud::templates::get",
	"whatsapp::cloud::templates::list",
	"whatsapp::cloud::tunnel::status",
	"whatsapp::communities::get_subgroup",
	"whatsapp::communities::list",
	"whatsapp::communities::participants",
	"whatsapp::communities::subgroup_counts",
	"whatsapp::communities::subgroups",
	"whatsapp::contacts::blocked",
	"whatsapp::contacts::check",
	"whatsapp::contacts::info",
	"whatsapp::contacts::is_blocked",
	"whatsapp::contacts::picture",
	"whatsapp::contacts::pictures",
	"whatsapp::contacts::resolve_phone",
	"whatsapp::events::poll",
	"whatsapp::groups::get",
	"whatsapp::groups::invite_info",
	"whatsapp::groups::list",
	"whatsapp::groups::membership_requests",
	"whatsapp::groups::picture",
	"whatsapp::labels::add_chat",
	"whatsapp::labels::add_message",
	"whatsapp::labels::remove_chat",
	"whatsapp::labels::remove_message",
	"whatsapp::media::download",
	"whatsapp::media::upload",
	"whatsapp::messages::list",
	"whatsapp::messages::request_history",
	"whatsapp::messages::star",
	"whatsapp::messages::unstar",
	"whatsapp::newsletters::get",
	"whatsapp::newsletters::get_by_invite",
	"whatsapp::newsletters::list",
	"whatsapp::newsletters::messages",
	"whatsapp::newsletters::mute_updates",
	"whatsapp::newsletters::subscribe_updates",
	"whatsapp::privacy::get",
	"whatsapp::sessions::get",
	"whatsapp::sessions::list",
	"whatsapp::sessions::stop",
}

// undecided lists the operations nobody decided about yet.
var undecided = []string{
	"whatsapp::chats::mark_read",
	"whatsapp::chats::presence",
	"whatsapp::chats::state",
	"whatsapp::chats::subscribe_presence",
	"whatsapp::cloud::flows::preview",
	"whatsapp::cloud::messages::mark_read",
	"whatsapp::cloud::messages::typing",
	"whatsapp::cloud::tunnel::stop",
	"whatsapp::contacts::save",
	"whatsapp::labels::set",
	"whatsapp::messages::mark_played",
	"whatsapp::messages::mark_read",
}

// Every operation carries exactly its mark (metadata.needs_human) in the
// registration the engine receives. One that is in neither list needs a person.
func TestOperationsCarryExactlyTheirMark(t *testing.T) {
	expected := map[string]string{}
	for _, entry := range NewRegistry(nil).Catalog() {
		expected[entry.ID] = "true"
	}
	for mark, ids := range map[string][]string{"false": needsNoHuman, "": undecided} {
		for _, id := range ids {
			if expected[id] != "true" {
				t.Fatalf("%s is listed twice or is no operation", id)
			}
			expected[id] = mark
		}
	}
	peer := newCallbackPeer(t, nil)
	// The credential operations are not observable, which the SDK registers
	// only with an observe.v2 engine.
	peer.registerWorker(t)
	if err := NewRegistry(nil).Install(peer.client); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	for remaining := len(expected); remaining > 0; {
		select {
		case frame := <-peer.frames:
			if string(frame["type"]) != `"registerfunction"` {
				continue
			}
			var id string
			var metadata struct {
				Description string          `json:"description"`
				NeedsHuman  json.RawMessage `json:"needs_human"`
			}
			if err := json.Unmarshal(frame["id"], &id); err != nil {
				t.Fatal(err)
			}
			if err := json.Unmarshal(frame["metadata"], &metadata); err != nil {
				t.Fatal(err)
			}
			if want, ok := expected[id]; !ok || string(metadata.NeedsHuman) != want {
				t.Errorf("%s: needs_human is %q, want %q", id, metadata.NeedsHuman, want)
			}
			if metadata.Description == "" {
				t.Errorf("%s lost its description", id)
			}
			remaining--
		case <-ctx.Done():
			t.Fatalf("missing %d registrations: %v", remaining, ctx.Err())
		}
	}
}
