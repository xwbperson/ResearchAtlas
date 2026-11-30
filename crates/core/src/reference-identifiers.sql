CREATE TABLE reference_identifiers (
    record_id TEXT NOT NULL REFERENCES records(id),
    identifier TEXT NOT NULL,
    PRIMARY KEY (record_id, identifier)
) STRICT;
CREATE INDEX reference_identifiers_lookup ON reference_identifiers (identifier);
