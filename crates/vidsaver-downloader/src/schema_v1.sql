CREATE TABLE IF NOT EXISTS downloads (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    url             TEXT    NOT NULL UNIQUE,
    expected_hash   TEXT,
    total_bytes     INTEGER,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    status          TEXT    NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'downloading', 'complete', 'failed', 'cancelled')),
    file_path       TEXT,
    error_message   TEXT,
    created_at      TEXT    NOT NULL,
    updated_at      TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS remote_commands (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    command_type    TEXT    NOT NULL,
    payload_json    TEXT,
    received_at     TEXT    NOT NULL,
    executed_at     TEXT,
    status          TEXT    NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'executed', 'failed'))
);
