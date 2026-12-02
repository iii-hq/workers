package mysqlstore

import (
	"errors"
	"fmt"
	"strconv"
	"strings"
)

// statement accepts only the pinned SQLStore's known statements. Reuse the
// library's scanning, caching and transaction logic, not its dialect syntax.
// Unrecognized operations fail before reaching the database worker.
func statement(query string, argc int) (string, error) {
	query = compact(query)
	switch query {
	case selectDevice,
		selectDevice + " WHERE jid=$1",
		"DELETE FROM whatsmeow_device WHERE jid=$1",
		"SELECT identity FROM whatsmeow_identity_keys WHERE our_jid=$1 AND their_id=$2",
		"DELETE FROM whatsmeow_identity_keys WHERE our_jid=$1 AND their_id LIKE $2",
		"DELETE FROM whatsmeow_identity_keys WHERE our_jid=$1 AND their_id=$2",
		"SELECT session FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id=$2",
		"SELECT true FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id=$2",
		"DELETE FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id LIKE $2",
		"DELETE FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id=$2",
		"DELETE FROM whatsmeow_sender_keys WHERE our_jid=$1 AND sender_id LIKE $2",
		"SELECT MAX(key_id) FROM whatsmeow_pre_keys WHERE jid=$1",
		"DELETE FROM whatsmeow_pre_keys WHERE jid=$1 AND key_id=$2",
		"UPDATE whatsmeow_pre_keys SET uploaded=true WHERE jid=$1 AND key_id<=$2",
		"SELECT COUNT(*) FROM whatsmeow_pre_keys WHERE jid=$1 AND uploaded=true",
		"SELECT sender_key FROM whatsmeow_sender_keys WHERE our_jid=$1 AND chat_id=$2 AND sender_id=$3",
		"SELECT key_data, timestamp, fingerprint FROM whatsmeow_app_state_sync_keys WHERE jid=$1 ORDER BY timestamp DESC",
		"SELECT key_data, timestamp, fingerprint FROM whatsmeow_app_state_sync_keys WHERE jid=$1 AND key_id=$2",
		"SELECT key_id FROM whatsmeow_app_state_sync_keys WHERE jid=$1 ORDER BY timestamp DESC LIMIT 1",
		"SELECT version, hash FROM whatsmeow_app_state_version WHERE jid=$1 AND name=$2",
		"DELETE FROM whatsmeow_app_state_version WHERE jid=$1 AND name=$2",
		"SELECT value_mac FROM whatsmeow_app_state_mutation_macs WHERE jid=$1 AND name=$2 AND index_mac=$3 ORDER BY version DESC LIMIT 1",
		"SELECT first_name, full_name, push_name, business_name, redacted_phone FROM whatsmeow_contacts WHERE our_jid=$1 AND their_jid=$2",
		"SELECT their_jid, first_name, full_name, push_name, business_name, redacted_phone FROM whatsmeow_contacts WHERE our_jid=$1",
		"SELECT wasa_root_secret_id FROM whatsmeow_chat_settings WHERE our_jid=$1 AND chat_jid=$2",
		"SELECT muted_until, pinned, archived FROM whatsmeow_chat_settings WHERE our_jid=$1 AND chat_jid=$2",
		"DELETE FROM whatsmeow_privacy_tokens WHERE our_jid=$1 AND timestamp < $2",
		"SELECT salt FROM whatsmeow_nct_salt WHERE our_jid=$1",
		"DELETE FROM whatsmeow_nct_salt WHERE our_jid=$1",
		"SELECT plaintext, server_timestamp, insert_timestamp FROM whatsmeow_event_buffer WHERE our_jid = $1 AND ciphertext_hash = $2",
		"INSERT INTO whatsmeow_event_buffer (our_jid, ciphertext_hash, plaintext, server_timestamp, insert_timestamp) VALUES ($1, $2, $3, $4, $5)",
		"UPDATE whatsmeow_event_buffer SET plaintext = NULL WHERE our_jid = $1 AND ciphertext_hash = $2",
		"DELETE FROM whatsmeow_event_buffer WHERE insert_timestamp < $1",
		"SELECT format, plaintext FROM whatsmeow_retry_buffer WHERE our_jid=$1 AND (chat_jid=$2 OR chat_jid=$3) AND message_id=$4",
		"DELETE FROM whatsmeow_retry_buffer WHERE our_jid=$1 AND timestamp < $2",
		"DELETE FROM whatsmeow_lid_map WHERE (lid<>$1 AND pn=$2)",
		"SELECT lid FROM whatsmeow_lid_map WHERE pn=$1",
		"SELECT pn FROM whatsmeow_lid_map WHERE lid=$1",
		"SELECT lid, pn FROM whatsmeow_lid_map":
		return query, nil
	case "SELECT key_id, key FROM whatsmeow_pre_keys WHERE jid=$1 AND uploaded=false ORDER BY key_id LIMIT $2":
		return "SELECT key_id, `key` FROM whatsmeow_pre_keys WHERE jid=$1 AND uploaded=false ORDER BY key_id LIMIT $2", nil
	case "SELECT key_id, key FROM whatsmeow_pre_keys WHERE jid=$1 AND key_id=$2":
		return "SELECT key_id, `key` FROM whatsmeow_pre_keys WHERE jid=$1 AND key_id=$2", nil
	case "INSERT INTO whatsmeow_pre_keys (jid, key_id, key, uploaded) VALUES ($1, $2, $3, $4)":
		return "INSERT INTO whatsmeow_pre_keys (jid, key_id, `key`, uploaded) VALUES ($1, $2, $3, $4)", nil
	case selectMessageSecret:
		return "SELECT `key`, sender_jid FROM whatsmeow_message_secrets WHERE our_jid=$1 AND (chat_jid=$2 OR chat_jid=(" +
			mysqlAlternateJID("$2", false) + ")) AND message_id=$4 AND (sender_jid=$3 OR sender_jid=(" + mysqlAlternateJID("$3", false) + "))", nil
	case selectPrivacyToken:
		return "SELECT token, timestamp, sender_timestamp FROM whatsmeow_privacy_tokens WHERE our_jid=$1 AND (their_jid=$2 OR their_jid=(" +
			mysqlAlternateJID("$2", true) + ")) ORDER BY timestamp DESC LIMIT 1", nil
	}
	if sql, ok := migrations[query]; ok {
		return sql, nil
	}
	for _, op := range upserts {
		if sql, ok := op.match(query, argc); ok {
			return sql, nil
		}
	}
	for _, list := range inLists {
		if argc <= list.fixed || !strings.HasPrefix(query, list.query) {
			continue
		}
		if query == list.query+"("+numbered(list.fixed+1, argc, ",")+")" {
			return query, nil
		}
	}
	if argc > 3 && (argc-3)%2 == 0 && strings.HasPrefix(query, insertMACs) && query == insertMACs+tuples(argc, 3, 2) {
		return query, nil
	}
	return "", errors.New("unsupported pinned native MySQL statement")
}

func compact(sql string) string { return strings.Join(strings.Fields(sql), " ") }

const selectDevice = "SELECT jid, lid, registration_id, noise_key, identity_key, signed_pre_key, signed_pre_key_id, signed_pre_key_sig, adv_key, adv_details, adv_account_sig, adv_account_sig_key, adv_device_sig, platform, business_name, push_name, facebook_uuid, lid_migration_ts, companion_meta_nonce FROM whatsmeow_device"
const insertMACs = "INSERT INTO whatsmeow_app_state_mutation_macs (jid, name, version, index_mac, value_mac) VALUES "

var inLists = []struct {
	query string
	fixed int
}{
	{"SELECT their_id, session FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id IN ", 1},
	{"SELECT lid, pn FROM whatsmeow_lid_map WHERE pn IN ", 0},
	{"DELETE FROM whatsmeow_app_state_mutation_macs WHERE jid=$1 AND name=$2 AND index_mac IN ", 2},
}

func numbered(from, to int, sep string) string {
	var b strings.Builder
	for i := from; i <= to; i++ {
		if i > from {
			b.WriteString(sep)
		}
		b.WriteByte('$')
		b.WriteString(strconv.Itoa(i))
	}
	return b.String()
}

func tuples(argc, fixed, width int) string {
	rows := make([]string, 0, (argc-fixed)/width)
	for i := fixed + 1; i <= argc; i += width {
		static := ""
		if fixed > 0 {
			static = numbered(1, fixed, ", ") + ", "
		}
		rows = append(rows, "("+static+numbered(i, i+width-1, ", ")+")")
	}
	return strings.Join(rows, ",")
}

// Each entry describes a specific pinned INSERT operation, its exact
// upstream conflict clause and its explicit MySQL duplicate-key behavior.
type upsert struct {
	table, columns, conflict, update string
	fixed, batchWidth                int
}

func (op upsert) match(query string, argc int) (string, bool) {
	base := "INSERT INTO " + op.table + " (" + op.columns + ") VALUES "
	if !strings.HasPrefix(query, base) {
		return "", false
	}
	width := strings.Count(op.columns, ",") + 1
	values := "(" + numbered(1, width, ", ") + ")"
	if op.batchWidth != 0 {
		if argc <= op.fixed || (argc-op.fixed)%op.batchWidth != 0 {
			return "", false
		}
		values = tuples(argc, op.fixed, op.batchWidth)
	} else if argc != width {
		return "", false
	}
	if strings.ReplaceAll(query, "), (", "),(") != base+values+" ON CONFLICT "+op.conflict {
		return "", false
	}
	if op.table == "whatsmeow_message_secrets" {
		base = "INSERT INTO whatsmeow_message_secrets (our_jid, chat_jid, sender_jid, message_id, `key`) VALUES "
	}
	return base + values + " AS incoming ON DUPLICATE KEY UPDATE " + op.update, true
}

var upserts = []upsert{
	{table: "whatsmeow_device", columns: "jid, lid, registration_id, noise_key, identity_key, signed_pre_key, signed_pre_key_id, signed_pre_key_sig, adv_key, adv_details, adv_account_sig, adv_account_sig_key, adv_device_sig, platform, business_name, push_name, facebook_uuid, lid_migration_ts, companion_meta_nonce",
		conflict: "(jid) DO UPDATE SET lid=excluded.lid, platform=excluded.platform, business_name=excluded.business_name, push_name=excluded.push_name, lid_migration_ts=excluded.lid_migration_ts, companion_meta_nonce=excluded.companion_meta_nonce",
		update:   "lid=incoming.lid, platform=incoming.platform, business_name=incoming.business_name, push_name=incoming.push_name, lid_migration_ts=incoming.lid_migration_ts, companion_meta_nonce=incoming.companion_meta_nonce"},
	{table: "whatsmeow_identity_keys", columns: "our_jid, their_id, identity", conflict: "(our_jid, their_id) DO UPDATE SET identity=excluded.identity", update: "identity=incoming.identity"},
	{table: "whatsmeow_sessions", columns: "our_jid, their_id, session", conflict: "(our_jid, their_id) DO UPDATE SET session=excluded.session", update: "session=incoming.session"},
	{table: "whatsmeow_sender_keys", columns: "our_jid, chat_id, sender_id, sender_key", conflict: "(our_jid, chat_id, sender_id) DO UPDATE SET sender_key=excluded.sender_key", update: "sender_key=incoming.sender_key"},
	{table: "whatsmeow_app_state_sync_keys", columns: "jid, key_id, key_data, timestamp, fingerprint",
		conflict: "(jid, key_id) DO UPDATE SET key_data=excluded.key_data, timestamp=excluded.timestamp, fingerprint=excluded.fingerprint WHERE excluded.timestamp > whatsmeow_app_state_sync_keys.timestamp",
		update:   "key_data=IF(incoming.timestamp > whatsmeow_app_state_sync_keys.timestamp, incoming.key_data, whatsmeow_app_state_sync_keys.key_data), fingerprint=IF(incoming.timestamp > whatsmeow_app_state_sync_keys.timestamp, incoming.fingerprint, whatsmeow_app_state_sync_keys.fingerprint), timestamp=GREATEST(incoming.timestamp, whatsmeow_app_state_sync_keys.timestamp)"},
	{table: "whatsmeow_app_state_version", columns: "jid, name, version, hash", conflict: "(jid, name) DO UPDATE SET version=excluded.version, hash=excluded.hash", update: "version=incoming.version, hash=incoming.hash"},
	{table: "whatsmeow_contacts", columns: "our_jid, their_jid, first_name, full_name", conflict: "(our_jid, their_jid) DO UPDATE SET first_name=excluded.first_name, full_name=excluded.full_name", update: "first_name=incoming.first_name, full_name=incoming.full_name", fixed: 1, batchWidth: 3},
	{table: "whatsmeow_contacts", columns: "our_jid, their_jid, redacted_phone", conflict: "(our_jid, their_jid) DO UPDATE SET redacted_phone=excluded.redacted_phone", update: "redacted_phone=incoming.redacted_phone", fixed: 1, batchWidth: 2},
	{table: "whatsmeow_contacts", columns: "our_jid, their_jid, push_name", conflict: "(our_jid, their_jid) DO UPDATE SET push_name=excluded.push_name", update: "push_name=incoming.push_name"},
	{table: "whatsmeow_contacts", columns: "our_jid, their_jid, business_name", conflict: "(our_jid, their_jid) DO UPDATE SET business_name=excluded.business_name", update: "business_name=incoming.business_name"},
	chatSetting("muted_until"), chatSetting("pinned"), chatSetting("archived"), chatSetting("wasa_root_secret_id"),
	{table: "whatsmeow_message_secrets", columns: "our_jid, chat_jid, sender_jid, message_id, key",
		conflict: "(our_jid, chat_jid, sender_jid, message_id) DO NOTHING", update: "`key`=whatsmeow_message_secrets.`key`"},
	{table: "whatsmeow_privacy_tokens", columns: "our_jid, their_jid, token, timestamp, sender_timestamp", fixed: 1, batchWidth: 4,
		conflict: "(our_jid, their_jid) DO UPDATE SET token=EXCLUDED.token, timestamp=EXCLUDED.timestamp, sender_timestamp=COALESCE(EXCLUDED.sender_timestamp, whatsmeow_privacy_tokens.sender_timestamp) WHERE EXCLUDED.timestamp >= whatsmeow_privacy_tokens.timestamp",
		update:   "token=IF(incoming.timestamp >= whatsmeow_privacy_tokens.timestamp, incoming.token, whatsmeow_privacy_tokens.token), sender_timestamp=IF(incoming.timestamp >= whatsmeow_privacy_tokens.timestamp, COALESCE(incoming.sender_timestamp, whatsmeow_privacy_tokens.sender_timestamp), whatsmeow_privacy_tokens.sender_timestamp), timestamp=GREATEST(incoming.timestamp, whatsmeow_privacy_tokens.timestamp)"},
	{table: "whatsmeow_nct_salt", columns: "our_jid, salt", conflict: "(our_jid) DO UPDATE SET salt=excluded.salt", update: "salt=incoming.salt"},
	{table: "whatsmeow_lid_map", columns: "lid, pn", conflict: "(lid) DO UPDATE SET pn=excluded.pn WHERE whatsmeow_lid_map.pn<>excluded.pn", update: "pn=incoming.pn"},
	{table: "whatsmeow_retry_buffer", columns: "our_jid, chat_jid, message_id, format, plaintext, timestamp", conflict: "(our_jid, chat_jid, message_id) DO UPDATE SET format=excluded.format, plaintext=excluded.plaintext, timestamp=excluded.timestamp", update: "format=incoming.format, plaintext=incoming.plaintext, timestamp=incoming.timestamp"},
}

func chatSetting(column string) upsert {
	return upsert{table: "whatsmeow_chat_settings", columns: "our_jid, chat_jid, " + column,
		conflict: "(our_jid, chat_jid) DO UPDATE SET " + column + "=excluded." + column, update: column + "=incoming." + column}
}

// PN-to-LID copies use the projected alias for the new value. The pinned
// library deletes the old PN rows in the same transaction after each copy.
var migrations = map[string]string{
	"INSERT INTO whatsmeow_sessions (our_jid, their_id, session) SELECT our_jid, replace(their_id, $2, $3), session FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id LIKE $2 || ':%' ON CONFLICT (our_jid, their_id) DO UPDATE SET session=excluded.session":                                                  "INSERT INTO whatsmeow_sessions (our_jid, their_id, session) SELECT own, peer, payload FROM (SELECT our_jid AS own, REPLACE(their_id, $2, $3) AS peer, session AS payload FROM whatsmeow_sessions WHERE our_jid=$1 AND their_id LIKE CONCAT($2, ':%')) AS incoming ON DUPLICATE KEY UPDATE session=incoming.payload",
	"INSERT INTO whatsmeow_identity_keys (our_jid, their_id, identity) SELECT our_jid, replace(their_id, $2, $3), identity FROM whatsmeow_identity_keys WHERE our_jid=$1 AND their_id LIKE $2 || ':%' ON CONFLICT (our_jid, their_id) DO UPDATE SET identity=excluded.identity":                                    "INSERT INTO whatsmeow_identity_keys (our_jid, their_id, identity) SELECT own, peer, payload FROM (SELECT our_jid AS own, REPLACE(their_id, $2, $3) AS peer, identity AS payload FROM whatsmeow_identity_keys WHERE our_jid=$1 AND their_id LIKE CONCAT($2, ':%')) AS incoming ON DUPLICATE KEY UPDATE identity=incoming.payload",
	"INSERT INTO whatsmeow_sender_keys (our_jid, chat_id, sender_id, sender_key) SELECT our_jid, chat_id, replace(sender_id, $2, $3), sender_key FROM whatsmeow_sender_keys WHERE our_jid=$1 AND sender_id LIKE $2 || ':%' ON CONFLICT (our_jid, chat_id, sender_id) DO UPDATE SET sender_key=excluded.sender_key": "INSERT INTO whatsmeow_sender_keys (our_jid, chat_id, sender_id, sender_key) SELECT own, group_id, peer, payload FROM (SELECT our_jid AS own, chat_id AS group_id, REPLACE(sender_id, $2, $3) AS peer, sender_key AS payload FROM whatsmeow_sender_keys WHERE our_jid=$1 AND sender_id LIKE CONCAT($2, ':%')) AS incoming ON DUPLICATE KEY UPDATE sender_key=incoming.payload",
}

const selectMessageSecret = "SELECT key, sender_jid FROM whatsmeow_message_secrets WHERE our_jid=$1 AND (chat_jid=$2 OR chat_jid=( CASE WHEN $2 LIKE '%@lid' THEN (SELECT pn || '@s.whatsapp.net' FROM whatsmeow_lid_map WHERE lid=replace($2, '@lid', '')) WHEN $2 LIKE '%@s.whatsapp.net' THEN (SELECT lid || '@lid' FROM whatsmeow_lid_map WHERE pn=replace($2, '@s.whatsapp.net', '')) END )) AND message_id=$4 AND (sender_jid=$3 OR sender_jid=( CASE WHEN $3 LIKE '%@lid' THEN (SELECT pn || '@s.whatsapp.net' FROM whatsmeow_lid_map WHERE lid=replace($3, '@lid', '')) WHEN $3 LIKE '%@s.whatsapp.net' THEN (SELECT lid || '@lid' FROM whatsmeow_lid_map WHERE pn=replace($3, '@s.whatsapp.net', '')) END ))"
const selectPrivacyToken = "SELECT token, timestamp, sender_timestamp FROM whatsmeow_privacy_tokens WHERE our_jid=$1 AND (their_jid=$2 OR their_jid=( CASE WHEN $2 LIKE '%@lid' THEN (SELECT pn || '@s.whatsapp.net' FROM whatsmeow_lid_map WHERE lid=replace($2, '@lid', '')) WHEN $2 LIKE '%@s.whatsapp.net' THEN (SELECT lid || '@lid' FROM whatsmeow_lid_map WHERE pn=replace($2, '@s.whatsapp.net', '')) ELSE $2 END )) ORDER BY timestamp DESC LIMIT 1"

func mysqlAlternateJID(param string, fallback bool) string {
	otherwise := ""
	if fallback {
		otherwise = " ELSE " + param
	}
	return fmt.Sprintf(`CASE
		WHEN %[1]s LIKE '%%@lid' THEN (SELECT CONCAT(pn, '@s.whatsapp.net') FROM whatsmeow_lid_map WHERE lid=REPLACE(%[1]s, '@lid', ''))
		WHEN %[1]s LIKE '%%@s.whatsapp.net' THEN (SELECT CONCAT(lid, '@lid') FROM whatsmeow_lid_map WHERE pn=REPLACE(%[1]s, '@s.whatsapp.net', ''))%[2]s END`, param, otherwise)
}
