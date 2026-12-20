-- People who get parcels through this counter.
CREATE TABLE neighbours (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    -- What the door display shows; falls back to name.
    door_label TEXT,
    unit TEXT,
    note TEXT,
    created_at INTEGER NOT NULL,
    archived_at INTEGER
);

-- One row per parcel. The id is the receipt number written on the box.
CREATE TABLE parcels (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tracking TEXT NOT NULL,
    carrier TEXT NOT NULL,
    raw_code TEXT,
    neighbour_id INTEGER REFERENCES neighbours (id) ON DELETE SET NULL,
    note TEXT,
    received_at INTEGER NOT NULL,
    handed_out_at INTEGER,
    handed_out_to TEXT
);

CREATE INDEX parcels_handed_out_at ON parcels (handed_out_at);
CREATE UNIQUE INDEX parcels_tracking_in_stock ON parcels (tracking) WHERE handed_out_at IS NULL;

CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
