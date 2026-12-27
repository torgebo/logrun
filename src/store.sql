-- Layout version 1 of the store. This file is the contract: the tool creates exactly this.
-- Set once, when the store is created, before any table exists.
PRAGMA page_size = 16384;
PRAGMA auto_vacuum = INCREMENTAL;
PRAGMA journal_mode = WAL;
PRAGMA application_id = 1280264018; -- "LOGR" in ASCII; identifies the file as a store of this tool.
PRAGMA user_version = 1;            -- Layout version.

CREATE TABLE runs (
    run_id            INTEGER PRIMARY KEY AUTOINCREMENT, -- Increases with start order, never reused.
    command           ANY NOT NULL,      -- Command name as given to the tool.
    program_path      ANY,               -- Program that ran. NULL if none was found.
    working_directory ANY,               -- NULL if it could not be determined.
    started_at_us     INTEGER NOT NULL,  -- Microseconds since 1970-01-01 UTC.
    duration_us       INTEGER,           -- From start to exit of the command. NULL until it exits.
    recording         TEXT NOT NULL CHECK (recording IN ('unfinished', 'complete', 'cut', 'incomplete')),
    outcome           TEXT CHECK (outcome IN ('exited', 'killed', 'not_started')),
    exit_code         INTEGER,           -- For 'exited', and 126 or 127 for 'not_started'.
    signal_number     INTEGER,           -- For 'killed'. Numbers differ between Linux and macOS.
    signal_name       TEXT,              -- For 'killed', for example 'SIGTERM'.
    start_error       TEXT,              -- For 'not_started': the reason.
    stdout_size_bytes INTEGER NOT NULL DEFAULT 0, -- Everything the command wrote, stored or not.
    stdout_gap_bytes  INTEGER NOT NULL DEFAULT 0, -- Part of it that is missing from run_output.
    stderr_size_bytes INTEGER NOT NULL DEFAULT 0,
    stderr_gap_bytes  INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE run_arguments (
    run_id   INTEGER NOT NULL REFERENCES runs (run_id),
    position INTEGER NOT NULL CHECK (position >= 1), -- 1 is the first argument after the command name.
    value    ANY NOT NULL,
    PRIMARY KEY (run_id, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE run_output (
    segment_id    INTEGER PRIMARY KEY,
    run_id        INTEGER NOT NULL REFERENCES runs (run_id),
    stream        INTEGER NOT NULL CHECK (stream IN (1, 2)), -- 1 is stdout, 2 is stderr.
    offset_bytes  INTEGER NOT NULL CHECK (offset_bytes >= 0), -- Position of the first byte in its stream.
    arrival_order INTEGER NOT NULL,      -- Order across both streams; approximate between them.
    arrived_us    INTEGER NOT NULL,      -- When the first byte arrived, in microseconds since the start.
    bytes         BLOB NOT NULL CHECK (length(bytes) BETWEEN 1 AND 65536),
    UNIQUE (run_id, stream, offset_bytes)
) STRICT;
