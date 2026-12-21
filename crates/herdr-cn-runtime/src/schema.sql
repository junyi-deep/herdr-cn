-- Migration 2. New installations run schema-v1.sql first. Never derive
-- consent from existing team permissions or historical launch requests.
CREATE TABLE workspace_permissions (
    space TEXT NOT NULL,
    project TEXT NOT NULL,
    resolved BLOB NOT NULL,
    permission TEXT NOT NULL CHECK(permission IN ('inherit', 'collaboration', 'full')),
    revision TEXT NOT NULL,
    PRIMARY KEY (space, project)
) STRICT;
PRAGMA user_version=2;
