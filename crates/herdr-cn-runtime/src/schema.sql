-- Mission aggregate: an immutable Crew snapshot, a bounded task DAG and links
-- to session ownership tokens. Inbox and Feed grow independently of that DAG.
CREATE TABLE crews (
    id TEXT PRIMARY KEY, doc TEXT NOT NULL CHECK(json_valid(doc))
) STRICT;
CREATE TABLE missions (
    id TEXT PRIMARY KEY,
    created INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('queued','running','waiting_review','waiting_user','paused','interrupted','failed','completed','cancelled')),
    doc TEXT NOT NULL CHECK(json_valid(doc))
) STRICT;
CREATE INDEX open_missions ON missions(state);
CREATE TABLE sessions (
    owner TEXT PRIMARY KEY, mission TEXT NOT NULL REFERENCES missions(id),
    task TEXT NOT NULL, member TEXT NOT NULL,
    target TEXT NOT NULL CHECK(json_valid(target)), status TEXT NOT NULL,
    checked INTEGER NOT NULL DEFAULT 0, reconnect INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX by_mission ON sessions(mission,task,member);
CREATE TABLE messages (
    seq INTEGER PRIMARY KEY, id TEXT UNIQUE NOT NULL,
    mission TEXT NOT NULL REFERENCES missions(id), task TEXT NOT NULL,
    owner TEXT REFERENCES sessions(owner), kind TEXT NOT NULL,
    sender TEXT NOT NULL, recipient TEXT NOT NULL, body TEXT NOT NULL,
    reply_to TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','delivering','written','received','processed','uncertain','failed','open','answered','cancelled','recorded')),
    error TEXT NOT NULL DEFAULT '', attempt INTEGER NOT NULL DEFAULT 0,
    due INTEGER NOT NULL DEFAULT 0, tries INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX feed ON messages(mission,seq);
CREATE INDEX feed_by_task ON messages(mission,task,seq);
CREATE INDEX route_deliveries ON messages(owner,state);
CREATE INDEX deliveries ON messages(state,due);
CREATE INDEX inbox ON messages(mission,state);
CREATE TABLE reports (
    id TEXT NOT NULL, message TEXT NOT NULL, imported INTEGER NOT NULL,
    doc TEXT NOT NULL CHECK(json_valid(doc)), error TEXT NOT NULL, PRIMARY KEY(message,id)
) STRICT;
CREATE TABLE operations (
    id TEXT PRIMARY KEY, request TEXT NOT NULL CHECK(json_valid(request)),
    result TEXT NOT NULL CHECK(json_valid(result))
) STRICT;
PRAGMA user_version=1;
