CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE pins (
  person TEXT PRIMARY KEY, genesis TEXT NOT NULL, len INTEGER NOT NULL, head TEXT NOT NULL,
  since INTEGER NOT NULL, verified INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE conversations (
  id TEXT PRIMARY KEY, state TEXT, trust TEXT, cursor INTEGER NOT NULL DEFAULT 0, seen INTEGER NOT NULL DEFAULT 0,
  told INTEGER NOT NULL DEFAULT 1, muted INTEGER NOT NULL DEFAULT 0, gone INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE TABLE threads (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, seen INTEGER NOT NULL, told INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE messages (
  n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, conversation TEXT NOT NULL, seq INTEGER NOT NULL,
  person TEXT NOT NULL, at INTEGER NOT NULL, text TEXT NOT NULL, thread TEXT, files TEXT NOT NULL,
  mentions TEXT NOT NULL, agent INTEGER NOT NULL, edited INTEGER, deleted INTEGER NOT NULL DEFAULT 0,
  change TEXT, doubt TEXT, edits TEXT NOT NULL DEFAULT '[]', also INTEGER NOT NULL DEFAULT 0, more TEXT NOT NULL DEFAULT '{}', previews TEXT NOT NULL DEFAULT '[]', previews_seq INTEGER NOT NULL DEFAULT 0);
CREATE INDEX message_order ON messages (conversation, seq);
CREATE INDEX message_threads ON messages (thread, seq) WHERE thread IS NOT NULL;
CREATE TABLE taken (
  conversation TEXT NOT NULL, id TEXT NOT NULL, PRIMARY KEY (conversation, id)) WITHOUT ROWID;
CREATE TABLE reactions (
  target TEXT NOT NULL, emoji TEXT NOT NULL, person TEXT NOT NULL, seq INTEGER NOT NULL,
  PRIMARY KEY (target, emoji, person)) WITHOUT ROWID;
CREATE TABLE waiting (
  conversation TEXT NOT NULL, seq INTEGER NOT NULL, stored TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY (conversation, seq)) WITHOUT ROWID;
CREATE TABLE outbox (
  n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, conversation TEXT NOT NULL, item TEXT NOT NULL,
  at INTEGER NOT NULL, error TEXT);
CREATE TABLE uploads (
  id TEXT PRIMARY KEY, conversation TEXT NOT NULL, file TEXT NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE VIRTUAL TABLE words USING fts5 (
  text, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2');
CREATE TABLE reactions_off (
  target TEXT NOT NULL, emoji TEXT NOT NULL, person TEXT NOT NULL, seq INTEGER NOT NULL,
  PRIMARY KEY (target, emoji, person)) WITHOUT ROWID;
CREATE TABLE pinned (
  conversation TEXT NOT NULL, target TEXT NOT NULL, person TEXT NOT NULL, seq INTEGER NOT NULL,
  off INTEGER NOT NULL, PRIMARY KEY (conversation, target)) WITHOUT ROWID;
CREATE INDEX pinned_messages ON pinned (target) WHERE NOT off;
CREATE TABLE bookmarks (
  conversation TEXT PRIMARY KEY, items TEXT NOT NULL, seq INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE emoji (
  name TEXT PRIMARY KEY, person TEXT NOT NULL, file TEXT, seq INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE personal (
  key TEXT PRIMARY KEY, value TEXT, seq INTEGER NOT NULL DEFAULT 0, entry TEXT,
  mine TEXT, out TEXT, due INTEGER) WITHOUT ROWID;
CREATE TABLE superseded (id TEXT PRIMARY KEY, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE unknown (
  conversation TEXT NOT NULL, seq INTEGER NOT NULL, id TEXT NOT NULL UNIQUE, person TEXT NOT NULL,
  stored TEXT NOT NULL, plain TEXT, at INTEGER NOT NULL, PRIMARY KEY (conversation, seq)) WITHOUT ROWID;
CREATE TABLE again (
  conversation TEXT PRIMARY KEY, after INTEGER NOT NULL DEFAULT 0, state TEXT, trust TEXT,
  met INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE again_taken (
  conversation TEXT NOT NULL, id TEXT NOT NULL, added INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (conversation, id)) WITHOUT ROWID;
CREATE TABLE reaction_times (
  target TEXT NOT NULL, emoji TEXT NOT NULL, person TEXT NOT NULL, at INTEGER NOT NULL,
  PRIMARY KEY (target, emoji, person)) WITHOUT ROWID;
CREATE INDEX reacted ON reaction_times (at);
CREATE INDEX message_times ON messages (at);
CREATE INDEX message_sent ON messages (at) WHERE files <> '[]' OR instr(text, 'http');
CREATE TABLE reminded (id TEXT PRIMARY KEY, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE copies (original TEXT NOT NULL, id TEXT NOT NULL, PRIMARY KEY (original, id)) WITHOUT ROWID;
CREATE TABLE taken_here (conversation TEXT PRIMARY KEY, seq INTEGER NOT NULL) WITHOUT ROWID;
INSERT INTO conversations VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '{"id":"c_NHg4cSxBrdHXMqV8Zb1tKd5c","kind":"private","name":"finance","topic":"the books","members":["ana","bia"],"ever":["ana","bia"],"main":false,"archived":false,"created_by":"ana","created_at":1798745173126,"last":"HvzAv6hSrNcxtToo1t8vdhkSuuuPM5DmUyWeE0b0tNw"}', '{"by":{"ana":{"person":"ana","genesis":"zJfWk9y56Mcuia3iS0l9Pyi5sA0LfucCQRCqVfs7PxQ","removed":false},"bia":{"person":"ana","genesis":"zJfWk9y56Mcuia3iS0l9Pyi5sA0LfucCQRCqVfs7PxQ","removed":false}},"out":0,"latest":1798745173138}', 10, 0, 1, 0, 0);
INSERT INTO conversations VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '{"id":"c_a4aHdclJJmvQyJvipaORxC5c","kind":"open","name":"general","topic":"For everyone on the team","members":["ana","bia"],"ever":["ana","bia"],"main":true,"archived":false,"created_by":"ana","created_at":1798745173121,"last":"bdtp07iOdmFCTP8ZSG60yfoYMac0Kxpj02WTAPC60bE"}', '{"by":{},"out":0,"latest":1798745173133}', 11, 0, 1, 0, 0);
INSERT INTO conversations VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '{"id":"d_2cFTlyiVPCkOVMc5p9N9CH39","kind":"direct","name":"","topic":"","members":["ana","bia"],"ever":["ana","bia"],"main":false,"archived":false,"created_by":"ana","created_at":1798745173127,"last":"HcJoXoGQK86Sd1Phhos38yXv1tkSGwoQi3mbtiS39yw"}', '{"by":{"ana":{"person":"ana","genesis":"zJfWk9y56Mcuia3iS0l9Pyi5sA0LfucCQRCqVfs7PxQ","removed":false},"bia":{"person":"ana","genesis":"zJfWk9y56Mcuia3iS0l9Pyi5sA0LfucCQRCqVfs7PxQ","removed":false}},"out":0,"latest":1798745173143}', 11, 0, 1, 0, 0);
INSERT INTO copies VALUES ('c886b7e2-39c8-4774-894c-a57608d76937', 'e2109de9-2a63-425c-8203-fd0dfb2ff35d');
INSERT INTO messages VALUES (1, 'f436f73e-e308-4782-b7cc-c78a3c65b14a', 'c_a4aHdclJJmvQyJvipaORxC5c', 1, 'ana', 1798745173121, '', NULL, '[]', '[]', 0, NULL, 0, '{"op":"create","kind":"open","name":"general","topic":"For everyone on the team","members":["ana"],"main":true,"salt":"00379ba5-66fe-402c-af33-d9dfbd3ac928"}', NULL, '[]', 0, '{"me":false,"here":false}', '[]', 1);
INSERT INTO messages VALUES (2, '863535f4-a506-49e5-9c99-eefff6dd6bf4', 'c_a4aHdclJJmvQyJvipaORxC5c', 2, 'bia', 1798745173125, '', NULL, '[]', '[]', 0, NULL, 0, '{"op":"join"}', NULL, '[]', 0, '{"me":false,"here":false}', '[]', 2);
INSERT INTO messages VALUES (3, 'c09b8aab-7015-45bd-9ba6-edb9a660fb9a', 'c_NHg4cSxBrdHXMqV8Zb1tKd5c', 1, 'ana', 1798745173126, '', NULL, '[]', '[]', 0, NULL, 0, '{"op":"create","kind":"private","name":"finance","topic":"the books","members":["ana","bia"],"main":false,"salt":"d3f401b6-5066-4c21-be40-6f9dbf335396"}', NULL, '[]', 0, '{"me":false,"here":false}', '[]', 1);
INSERT INTO messages VALUES (4, '9f48531f-5f66-47ba-81cb-cb0751c45d8a', 'd_2cFTlyiVPCkOVMc5p9N9CH39', 1, 'ana', 1798745173127, '', NULL, '[]', '[]', 0, NULL, 0, '{"op":"create","kind":"direct","name":"","topic":"","members":["ana","bia"],"main":false}', NULL, '[]', 0, '{"me":false,"here":false}', '[]', 1);
INSERT INTO messages VALUES (5, '3ac82108-995d-4347-9bb7-8e9951c35d38', 'c_a4aHdclJJmvQyJvipaORxC5c', 3, 'bia', 1798745173129, '1️⃣ or 2️⃣, @ana?', NULL, '[]', '["ana"]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false}', '[]', 3);
INSERT INTO messages VALUES (6, 'c178108b-1f34-4713-8feb-d3cc14b96156', 'c_a4aHdclJJmvQyJvipaORxC5c', 8, 'ana', 1798745173131, 'look again

When?
1️⃣ now', NULL, '[{"id":"e69acf57-5f53-452b-8dae-023b9c8b6be2","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0"}]', '[]', 0, 1798745173131, 0, NULL, NULL, '["b1ec0c61-c278-47cd-ad7d-44d5294d557a"]', 0, '{"me":false,"here":false,"app":{"name":"Deploys","icon":"🚀"}}', '[{"url":"https://iii.dev","title":"iii"}]', 8);
INSERT INTO messages VALUES (7, '716bf599-6eb5-44e1-a4d8-3f8464f20911', 'c_a4aHdclJJmvQyJvipaORxC5c', 11, 'bia', 1798745173133, 'an answer', 'c178108b-1f34-4713-8feb-d3cc14b96156', '[]', '[]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false}', '[]', 11);
INSERT INTO messages VALUES (8, '1ad3c16b-7861-421f-b40d-45e57f45be0b', 'c_NHg4cSxBrdHXMqV8Zb1tKd5c', 2, 'bia', 1798745173134, '1️⃣ or 2️⃣, @ana?', NULL, '[]', '["ana"]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false}', '[]', 2);
INSERT INTO messages VALUES (9, 'c886b7e2-39c8-4774-894c-a57608d76937', 'c_NHg4cSxBrdHXMqV8Zb1tKd5c', 7, 'ana', 1798745173136, 'look again

When?
1️⃣ now', NULL, '[{"id":"3a53625c-8a11-4bbf-95da-b7e068363402","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0","key":"2tTdA6O73TCRbnY3Rf3G-7QABNx7sIghyBB3VJ2s1T4"}]', '[]', 0, 1798745173136, 0, NULL, NULL, '["b2e40768-51c6-4b8e-9f20-c3f635ffaaef"]', 0, '{"me":false,"here":false,"app":{"name":"Deploys","icon":"🚀"}}', '[{"url":"https://iii.dev","title":"iii"}]', 7);
INSERT INTO messages VALUES (10, 'c18df975-cff5-4155-95a9-9bc17b530005', 'c_NHg4cSxBrdHXMqV8Zb1tKd5c', 10, 'bia', 1798745173138, 'an answer', 'c886b7e2-39c8-4774-894c-a57608d76937', '[]', '[]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false}', '[]', 10);
INSERT INTO messages VALUES (11, 'e77a597d-8f78-465e-8312-a8c42f89de28', 'd_2cFTlyiVPCkOVMc5p9N9CH39', 2, 'bia', 1798745173138, '1️⃣ or 2️⃣, @ana?', NULL, '[]', '["ana"]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false}', '[]', 2);
INSERT INTO messages VALUES (12, '76fe2380-b144-405e-9ffa-e46bb96084ed', 'd_2cFTlyiVPCkOVMc5p9N9CH39', 7, 'ana', 1798745173140, 'look again

When?
1️⃣ now', NULL, '[{"id":"afb81621-4fd6-462c-965b-7a07ac46eea2","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0","key":"7o_y496DaQsimoQPeNfA7pUteeNFNg3-DwaulfLoIdk"}]', '[]', 0, 1798745173141, 0, NULL, NULL, '["e9ada89e-ec30-4739-ab32-03d6ee141861"]', 0, '{"me":false,"here":false,"app":{"name":"Deploys","icon":"🚀"}}', '[{"url":"https://iii.dev","title":"iii"}]', 7);
INSERT INTO messages VALUES (13, '10505379-a617-4da1-ac33-e23ba0dffd8b', 'd_2cFTlyiVPCkOVMc5p9N9CH39', 10, 'bia', 1798745173142, 'an answer', '76fe2380-b144-405e-9ffa-e46bb96084ed', '[]', '[]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false}', '[]', 10);
INSERT INTO messages VALUES (14, 'e2109de9-2a63-425c-8203-fd0dfb2ff35d', 'd_2cFTlyiVPCkOVMc5p9N9CH39', 11, 'ana', 1798745173143, 'from the books

> look again
>
> When?
> 1️⃣ now', NULL, '[{"id":"e12ec6a2-d273-472c-8e6d-242d9cb986fd","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0","key":"CP937uvylGQPxoGR5nVWh9GHDAurCLPKaEUiqFD38xE"}]', '[]', 0, NULL, 0, NULL, NULL, '[]', 0, '{"me":false,"here":false,"forward":{"conversation":"","message":"c886b7e2-39c8-4774-894c-a57608d76937","person":"ana","at":1798745173136}}', '[{"url":"https://iii.dev","title":"iii"}]', 11);
INSERT INTO meta VALUES ('code_not_kept', '1');
INSERT INTO meta VALUES ('features', '["unknown","people"]');
INSERT INTO meta VALUES ('known_machines', '["m_kLYjgmuVSexIciP5HZ18"]');
INSERT INTO meta VALUES ('people', '[{"person":"ana","chains":[[{"payload":"{\"v\":1,\"person\":\"ana\",\"seq\":0,\"prev\":null,\"by\":\"m_kLYjgmuVSexIciP5HZ18\",\"at\":1798745173120,\"body\":{\"type\":\"create\",\"machine\":{\"id\":\"m_kLYjgmuVSexIciP5HZ18\",\"name\":\"ana''s machine\",\"kind\":\"machine\",\"sign_key\":\"v_oP4Xwc8nfO7fSO9KrVOaRSmBtvVZ_dQadFfdzcChE\",\"seal_key\":\"QJ3sQykZwTvLg_gsauBJ4ZxccVRK0-PRGln_tASFX0Q\"},\"recovery\":{\"id\":\"m_NRZWjM4jPVInJMsMUP2Z\",\"name\":\"Recovery code\",\"kind\":\"recovery\",\"sign_key\":\"yEej6Z00uGx3MlByLwZoFy8J0xVrsaPNOKNzFI8OqFg\",\"seal_key\":\"MBMRstJaPl1DGcic3m41PlyeAqmErgpHWJ-63afmcA0\"},\"person_key\":{\"epoch\":1,\"public\":\"cS4j_8Ytl7InaLzz4D-Sy6g-h08TrPc5TeFyJON6KTg\"}}}","signature":"X8ozmOIdNaaXHwW5y5xiS5ZrnsfB64n2qLy8AxJR-hYEpo5Xc-XtuB0BNdLQt6ZSqjqgc9wUF28TJbyD5wJRBQ"},{"payload":"{\"v\":1,\"person\":\"ana\",\"seq\":1,\"prev\":\"zJfWk9y56Mcuia3iS0l9Pyi5sA0LfucCQRCqVfs7PxQ\",\"by\":\"m_NRZWjM4jPVInJMsMUP2Z\",\"at\":1798745173120,\"body\":{\"type\":\"confirm\"}}","signature":"K6qTsc-8YWv2D4pPf2kIRekWTofBX1rLPE4mOMhAYnKLvGPkZwHlCYIo-xFCtbhZIsL70nsEenxFWV3dvevsBw"}]]},{"person":"bia","chains":[[{"payload":"{\"v\":1,\"person\":\"bia\",\"seq\":0,\"prev\":null,\"by\":\"m_bzp7JINM18uwaRKA351f\",\"at\":1798745173124,\"body\":{\"type\":\"create\",\"machine\":{\"id\":\"m_bzp7JINM18uwaRKA351f\",\"name\":\"bia''s machine\",\"kind\":\"machine\",\"sign_key\":\"RvvpFIPqMcw47iMc_6sKTvoS9Ixa8BXtiyLxW70Vh34\",\"seal_key\":\"BnSvaZpsM6QHrTfql87gsdm2CGXfeEz2lqEh_6YkfCI\"},\"recovery\":{\"id\":\"m_RLlGSF01ykTcYPvrRPtm\",\"name\":\"Recovery code\",\"kind\":\"recovery\",\"sign_key\":\"_6NqNixJYLcU_oCxvKUqiWuB_won6VtVxS4UyktQe6w\",\"seal_key\":\"buu0_LYEKQ4x1TXTzRL6aFRplAJPraNEDZ4u4evxXHA\"},\"person_key\":{\"epoch\":1,\"public\":\"zgBNnJYnfAR6ZUnfI6-qyHDqfsad3Wbc6DwWLpde5CY\"}}}","signature":"lT8waZC_p8oh6pnu6tghbA046A9H3vPuH6faBEZgqt42PDyLIfOHz2Ax2uUNe_Ws265nfzS2r8os-rwvdhdICA"},{"payload":"{\"v\":1,\"person\":\"bia\",\"seq\":1,\"prev\":\"FnXvk1nZx_7aYIlv9OXS2x9Eiqw7m8C2gaNciqfddV0\",\"by\":\"m_RLlGSF01ykTcYPvrRPtm\",\"at\":1798745173124,\"body\":{\"type\":\"confirm\"}}","signature":"fkKSLarmwiE5oVyssDash2MGhPcFHH76skWAPuaFAaaPlTtstICb9D2K2OwZUCBPLCCQ_YfYJR-I_bn_ffbqDA"}]]}]');
INSERT INTO meta VALUES ('read_by', '0.1.2 vEwXjcussEmF1WAcaB95xaJAJ49rjBuiOjDQXVrbW2U');
INSERT INTO meta VALUES ('ready', '1798745173121');
INSERT INTO meta VALUES ('team', '[{"name":"ana","display_name":"Ana","avatar_url":null,"active":true,"admin":false},{"name":"bia","display_name":"Bia","avatar_url":null,"active":true,"admin":false},{"name":"caio","display_name":"Caio","avatar_url":null,"active":true,"admin":false},{"name":"dani","display_name":"Dani","avatar_url":null,"active":true,"admin":false}]');
INSERT INTO outbox VALUES (1, 'a4e551bc-22d1-4487-80be-adeca29ea646', 'c_a4aHdclJJmvQyJvipaORxC5c', '{"is":"content","content":{"type":"text","text":"written on the way"}}', 1798745173144, NULL);
INSERT INTO personal VALUES ('draft:c_NHg4cSxBrdHXMqV8Zb1tKd5c', NULL, 0, NULL, '{"at":1798745173138,"text":"begun here"}', '8a4bbd93-ee06-4ea3-8654-37a9298ddeb2', 1798745174138);
INSERT INTO personal VALUES ('draft:c_a4aHdclJJmvQyJvipaORxC5c', NULL, 0, NULL, '{"at":1798745173133,"text":"begun here"}', 'e93f765a-e622-4f00-bad3-91c52765a551', 1798745174133);
INSERT INTO personal VALUES ('draft:d_2cFTlyiVPCkOVMc5p9N9CH39', NULL, 0, NULL, '{"at":1798745173143,"text":"begun here"}', 'd3da9933-bf2b-431c-b725-b38fbbc0bc83', 1798745174143);
INSERT INTO personal VALUES ('prefs', NULL, 0, NULL, '{"keywords":["books"],"level":"mentions"}', '7cc9be4c-ad78-44e2-ad77-16b622f9ddf5', 1798745174144);
INSERT INTO personal VALUES ('saved:76fe2380-b144-405e-9ffa-e46bb96084ed', NULL, 0, NULL, '{"at":1798745173143,"conversation":"d_2cFTlyiVPCkOVMc5p9N9CH39","done":false}', '648bc750-2f97-4d04-8d22-b7a9dfe48b1f', 1798745174143);
INSERT INTO personal VALUES ('saved:c178108b-1f34-4713-8feb-d3cc14b96156', NULL, 0, NULL, '{"at":1798745173133,"conversation":"c_a4aHdclJJmvQyJvipaORxC5c","done":false}', '0211d9f6-06cf-44cc-baf1-9182efadadba', 1798745174133);
INSERT INTO personal VALUES ('saved:c886b7e2-39c8-4774-894c-a57608d76937', NULL, 0, NULL, '{"at":1798745173138,"conversation":"c_NHg4cSxBrdHXMqV8Zb1tKd5c","done":false}', '54b53361-4f28-4206-b35d-17491c0b1a2d', 1798745174138);
INSERT INTO personal VALUES ('star:c_a4aHdclJJmvQyJvipaORxC5c', NULL, 0, NULL, 'true', '73a52e16-168e-4ce4-ada3-cd380d914871', 1798745174144);
INSERT INTO pinned VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', 'c886b7e2-39c8-4774-894c-a57608d76937', 'ana', 9, 0);
INSERT INTO pinned VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 'c178108b-1f34-4713-8feb-d3cc14b96156', 'ana', 10, 0);
INSERT INTO pinned VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '76fe2380-b144-405e-9ffa-e46bb96084ed', 'ana', 9, 0);
INSERT INTO pins VALUES ('ana', 'zJfWk9y56Mcuia3iS0l9Pyi5sA0LfucCQRCqVfs7PxQ', 2, 'KgVt-YS8jQ6S9N2gcac0XTZxU6FRypj7tNbWBgkT6hw', 0, 0);
INSERT INTO pins VALUES ('bia', 'FnXvk1nZx_7aYIlv9OXS2x9Eiqw7m8C2gaNciqfddV0', 2, 'eLH5-jDV32PkzdZq7UTkUA98nVhtu6XsLQFcJ3WPXTA', 0, 0);
INSERT INTO reaction_times VALUES ('3ac82108-995d-4347-9bb7-8e9951c35d38', '1️⃣', 'ana', 1798745173130);
INSERT INTO reaction_times VALUES ('3ac82108-995d-4347-9bb7-8e9951c35d38', '2️⃣', 'ana', 1798745173130);
INSERT INTO reaction_times VALUES ('3ac82108-995d-4347-9bb7-8e9951c35d38', '👍', 'ana', 1798745173130);
INSERT INTO reaction_times VALUES ('1ad3c16b-7861-421f-b40d-45e57f45be0b', '1️⃣', 'ana', 1798745173134);
INSERT INTO reaction_times VALUES ('1ad3c16b-7861-421f-b40d-45e57f45be0b', '👍', 'ana', 1798745173134);
INSERT INTO reaction_times VALUES ('1ad3c16b-7861-421f-b40d-45e57f45be0b', '2️⃣', 'ana', 1798745173135);
INSERT INTO reaction_times VALUES ('e77a597d-8f78-465e-8312-a8c42f89de28', '1️⃣', 'ana', 1798745173139);
INSERT INTO reaction_times VALUES ('e77a597d-8f78-465e-8312-a8c42f89de28', '2️⃣', 'ana', 1798745173139);
INSERT INTO reaction_times VALUES ('e77a597d-8f78-465e-8312-a8c42f89de28', '👍', 'ana', 1798745173139);
INSERT INTO reactions VALUES ('1ad3c16b-7861-421f-b40d-45e57f45be0b', '1️⃣', 'ana', 3);
INSERT INTO reactions VALUES ('1ad3c16b-7861-421f-b40d-45e57f45be0b', '👍', 'ana', 4);
INSERT INTO reactions VALUES ('3ac82108-995d-4347-9bb7-8e9951c35d38', '1️⃣', 'ana', 4);
INSERT INTO reactions VALUES ('3ac82108-995d-4347-9bb7-8e9951c35d38', '👍', 'ana', 5);
INSERT INTO reactions VALUES ('e77a597d-8f78-465e-8312-a8c42f89de28', '1️⃣', 'ana', 3);
INSERT INTO reactions VALUES ('e77a597d-8f78-465e-8312-a8c42f89de28', '👍', 'ana', 4);
INSERT INTO reactions_off VALUES ('1ad3c16b-7861-421f-b40d-45e57f45be0b', '2️⃣', 'ana', 6);
INSERT INTO reactions_off VALUES ('3ac82108-995d-4347-9bb7-8e9951c35d38', '2️⃣', 'ana', 7);
INSERT INTO reactions_off VALUES ('e77a597d-8f78-465e-8312-a8c42f89de28', '2️⃣', 'ana', 6);
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '1ad3c16b-7861-421f-b40d-45e57f45be0b');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '2950b4c2-2e50-4604-806f-185890b2f50c');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '381cbf48-8c9d-489f-ae3d-dec899f3e0c3');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '5700bf66-9f62-4523-a765-3b71f942e741');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '9a8fa0a8-4b83-4aa7-865d-a38d1a63ff6e');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', '9c2f4f42-0dc0-4441-85fc-31be627ab8e0');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', 'b2e40768-51c6-4b8e-9f20-c3f635ffaaef');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', 'c09b8aab-7015-45bd-9ba6-edb9a660fb9a');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', 'c18df975-cff5-4155-95a9-9bc17b530005');
INSERT INTO taken VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', 'c886b7e2-39c8-4774-894c-a57608d76937');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '022713e8-a98c-4f39-97c1-7435ffecbb7e');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '2c1b46e7-51f2-473d-8ef7-10b9dccb8ce5');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '3ac82108-995d-4347-9bb7-8e9951c35d38');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '6e1898c2-53e2-480e-8d68-dd311f4306cc');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '716bf599-6eb5-44e1-a4d8-3f8464f20911');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', '863535f4-a506-49e5-9c99-eefff6dd6bf4');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 'b1ec0c61-c278-47cd-ad7d-44d5294d557a');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 'c178108b-1f34-4713-8feb-d3cc14b96156');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 'e282d41e-9054-4b15-8408-d2a1ed2b913d');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 'f436f73e-e308-4782-b7cc-c78a3c65b14a');
INSERT INTO taken VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 'ff49b9c1-364d-422a-8db7-aaddb6387667');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '075ee9e7-bbb5-4291-9789-ecb4b1487fc6');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '10505379-a617-4da1-ac33-e23ba0dffd8b');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '48f6f1f8-242c-4943-9e86-82d132ab47df');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '76fe2380-b144-405e-9ffa-e46bb96084ed');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '7a46b9c2-7775-42cd-9d7a-2129c5f0fec8');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', '9f48531f-5f66-47ba-81cb-cb0751c45d8a');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', 'df7dd09a-6e17-4a12-b0c5-f6a5da11c153');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', 'e2109de9-2a63-425c-8203-fd0dfb2ff35d');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', 'e77a597d-8f78-465e-8312-a8c42f89de28');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', 'e9ada89e-ec30-4739-ab32-03d6ee141861');
INSERT INTO taken VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', 'eb799ded-7339-4a96-82ab-f714c3103619');
INSERT INTO taken_here VALUES ('c_NHg4cSxBrdHXMqV8Zb1tKd5c', 10);
INSERT INTO taken_here VALUES ('c_a4aHdclJJmvQyJvipaORxC5c', 11);
INSERT INTO taken_here VALUES ('d_2cFTlyiVPCkOVMc5p9N9CH39', 11);
INSERT INTO uploads VALUES ('3a53625c-8a11-4bbf-95da-b7e068363402', 'c_NHg4cSxBrdHXMqV8Zb1tKd5c', '{"id":"3a53625c-8a11-4bbf-95da-b7e068363402","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0","key":"2tTdA6O73TCRbnY3Rf3G-7QABNx7sIghyBB3VJ2s1T4"}', 1798745173136);
INSERT INTO uploads VALUES ('afb81621-4fd6-462c-965b-7a07ac46eea2', 'd_2cFTlyiVPCkOVMc5p9N9CH39', '{"id":"afb81621-4fd6-462c-965b-7a07ac46eea2","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0","key":"7o_y496DaQsimoQPeNfA7pUteeNFNg3-DwaulfLoIdk"}', 1798745173140);
INSERT INTO uploads VALUES ('e69acf57-5f53-452b-8dae-023b9c8b6be2', 'c_a4aHdclJJmvQyJvipaORxC5c', '{"id":"e69acf57-5f53-452b-8dae-023b9c8b6be2","name":"sound.wav","mime":"audio/wav","size":5,"sha256":"3SlELeymn1LFAAa4Mcshbt94p9ozdI8KgP8Z8uvlfs0"}', 1798745173131);
INSERT INTO words (rowid, text) SELECT n, text || coalesce((SELECT group_concat(' ' || (value ->> 'name'), '') FROM json_each(files)), '') FROM messages WHERE change IS NULL AND NOT deleted;
PRAGMA user_version = 3;
