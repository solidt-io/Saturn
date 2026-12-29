CREATE TABLE items (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 240),
    done INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1)),
    revision INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX items_by_state ON items(done, id);
