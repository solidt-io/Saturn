CREATE TABLE cycles (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE CHECK(length(trim(name)) BETWEEN 1 AND 120)
);
CREATE TABLE cards (
    id INTEGER PRIMARY KEY,
    cycle_id INTEGER NOT NULL REFERENCES cycles(id),
    title TEXT NOT NULL CHECK(length(trim(title)) BETWEEN 1 AND 240),
    position INTEGER NOT NULL
);
CREATE INDEX cards_in_cycle ON cards(cycle_id, position);
