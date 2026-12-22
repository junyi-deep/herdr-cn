-- Migration 3. Older schedulers must not open a suspended team database.
CREATE TABLE team_mode (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
    revision INTEGER NOT NULL
) STRICT;
INSERT INTO team_mode VALUES(1,1,0);
CREATE TABLE suspended_teams (
    mission TEXT PRIMARY KEY REFERENCES missions(id) ON DELETE CASCADE
) STRICT;
PRAGMA user_version=3;
