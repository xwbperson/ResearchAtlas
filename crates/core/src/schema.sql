PRAGMA foreign_keys = ON;

CREATE TABLE workspace_meta (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    workspace_id TEXT NOT NULL UNIQUE,
    schema_version INTEGER NOT NULL,
    name TEXT NOT NULL CHECK (length(name) > 0),
    created_at TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0)
) STRICT;

CREATE TABLE workspace_settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL CHECK (json_valid(value))
) STRICT;

CREATE TABLE records (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN (
        'category', 'topic', 'section', 'reference', 'resource', 'attachment',
        'attachment_folder', 'relation', 'reference_evidence', 'evaluation', 'prompt'
    )),
    scope_id TEXT REFERENCES records(id) DEFERRABLE INITIALLY DEFERRED,
    identity_key TEXT,
    fields TEXT NOT NULL CHECK (json_valid(fields) AND json_type(fields) = 'object'),
    body_path TEXT UNIQUE,
    body_hash TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    archived_at TEXT,
    deleted_at TEXT,
    delete_batch_id TEXT,
    source TEXT NOT NULL,
    CHECK ((body_path IS NULL) = (body_hash IS NULL)),
    CHECK (body_hash IS NULL OR length(body_hash) = 64),
    CHECK ((deleted_at IS NULL) = (delete_batch_id IS NULL))
) STRICT;

CREATE INDEX records_by_scope ON records (kind, scope_id, deleted_at);
CREATE INDEX records_by_owner ON records (scope_id);
CREATE INDEX records_by_change ON records (updated_at DESC, id);
CREATE INDEX records_relation_target ON records (json_extract(fields, '$.to_id'))
    WHERE kind = 'relation';
CREATE UNIQUE INDEX records_active_identity
    ON records (kind, coalesce(scope_id, ''), identity_key)
    WHERE deleted_at IS NULL AND identity_key IS NOT NULL;

CREATE TABLE template_versions (
    id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    kind TEXT NOT NULL CHECK (kind IN ('content', 'score')),
    title TEXT NOT NULL CHECK (length(title) > 0),
    applicable_to TEXT NOT NULL CHECK (json_valid(applicable_to) AND json_type(applicable_to) = 'array'),
    definition TEXT NOT NULL CHECK (json_valid(definition) AND json_type(definition) = 'object'),
    description TEXT,
    builtin INTEGER NOT NULL DEFAULT 0 CHECK (builtin IN (0, 1)),
    PRIMARY KEY (id, version)
) STRICT;

CREATE TABLE committed_operations (
    operation_id TEXT PRIMARY KEY NOT NULL,
    request_hash TEXT NOT NULL,
    committed_at TEXT NOT NULL,
    result_json TEXT NOT NULL CHECK (json_valid(result_json))
) STRICT;

CREATE TABLE change_entries (
    operation_id TEXT NOT NULL REFERENCES committed_operations(operation_id)
        DEFERRABLE INITIALLY DEFERRED,
    record_id TEXT NOT NULL REFERENCES records(id) DEFERRABLE INITIALLY DEFERRED,
    before_json TEXT,
    after_json TEXT NOT NULL,
    before_body_path TEXT,
    PRIMARY KEY (operation_id, record_id)
) STRICT;

CREATE INDEX change_entries_by_record ON change_entries(record_id, operation_id);

CREATE TABLE search_index (
    record_id TEXT PRIMARY KEY NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    metadata TEXT NOT NULL,
    body TEXT NOT NULL,
    body_normalized TEXT NOT NULL
) STRICT;

CREATE TABLE asset_blobs (
    sha256 TEXT PRIMARY KEY NOT NULL CHECK (length(sha256) = 64),
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    path TEXT NOT NULL UNIQUE,
    availability TEXT NOT NULL CHECK (availability IN ('pending', 'available', 'fault')),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1)
) STRICT;

CREATE TABLE asset_history (
    operation_id TEXT NOT NULL REFERENCES committed_operations(operation_id)
        DEFERRABLE INITIALLY DEFERRED,
    sha256 TEXT NOT NULL REFERENCES asset_blobs(sha256) DEFERRABLE INITIALLY DEFERRED,
    before_state TEXT,
    after_state TEXT NOT NULL,
    PRIMARY KEY (operation_id, sha256)
) STRICT;

CREATE TABLE imported_packages (
    package_id TEXT PRIMARY KEY NOT NULL,
    fingerprint TEXT NOT NULL,
    last_operation_id TEXT NOT NULL REFERENCES committed_operations(operation_id)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX imported_packages_by_operation ON imported_packages(last_operation_id);

CREATE TABLE import_mappings (
    package_id TEXT NOT NULL REFERENCES imported_packages(package_id),
    record_key TEXT NOT NULL,
    target_id TEXT NOT NULL,
    template_version INTEGER,
    operation_id TEXT NOT NULL REFERENCES committed_operations(operation_id)
        DEFERRABLE INITIALLY DEFERRED,
    PRIMARY KEY (package_id, record_key)
) STRICT;
CREATE INDEX import_mappings_by_operation ON import_mappings(operation_id);

CREATE TABLE reference_identifiers (
    record_id TEXT NOT NULL REFERENCES records(id),
    identifier TEXT NOT NULL,
    PRIMARY KEY (record_id, identifier)
) STRICT;
CREATE INDEX reference_identifiers_lookup ON reference_identifiers (identifier);

CREATE TABLE research_tasks (
    task_id TEXT PRIMARY KEY NOT NULL,
    workspace_id TEXT NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    payload_hash TEXT NOT NULL CHECK (length(payload_hash) = 64),
    prompt TEXT NOT NULL,
    context TEXT NOT NULL CHECK (json_valid(context)),
    status TEXT NOT NULL CHECK (status IN ('open', 'closed', 'cancelled')),
    created_at TEXT NOT NULL,
    output_path TEXT,
    output_status TEXT NOT NULL CHECK (output_status IN ('registered', 'exported', 'failed'))
) STRICT;

CREATE TABLE research_task_returns (
    task_id TEXT NOT NULL REFERENCES research_tasks(task_id),
    operation_id TEXT NOT NULL REFERENCES committed_operations(operation_id)
        DEFERRABLE INITIALLY DEFERRED,
    package_id TEXT NOT NULL REFERENCES imported_packages(package_id),
    applied_at TEXT NOT NULL,
    PRIMARY KEY (task_id, operation_id)
) STRICT;

CREATE TABLE recovery_audit (
    recovery_id TEXT PRIMARY KEY NOT NULL,
    operation_id TEXT,
    capture_sha256 TEXT NOT NULL,
    repaired_at TEXT NOT NULL,
    details TEXT NOT NULL CHECK (json_valid(details))
) STRICT;
