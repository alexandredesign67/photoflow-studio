-- PhotoFlow Studio: catálogo SQLite, esquema 1.
-- Originais nunca são alterados: o catálogo guarda referências, metadados
-- lidos e instruções de edição (não destrutivas, versionadas).

CREATE TABLE folders (
    id          TEXT PRIMARY KEY,
    path        TEXT NOT NULL UNIQUE,          -- caminho absoluto canônico
    managed     INTEGER NOT NULL DEFAULT 0,    -- 1 = dentro da biblioteca gerenciada
    added_at    TEXT NOT NULL
);

CREATE TABLE events (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    event_date  TEXT,                          -- AAAA-MM-DD
    location    TEXT NOT NULL DEFAULT '',
    notes       TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL
);

CREATE TABLE import_sessions (
    id             TEXT PRIMARY KEY,
    source_path    TEXT NOT NULL,
    mode           TEXT NOT NULL CHECK (mode IN ('reference', 'copy')),
    dest_path      TEXT,
    event_id       TEXT REFERENCES events(id) ON DELETE SET NULL,
    status         TEXT NOT NULL CHECK (status IN ('running', 'completed', 'failed', 'interrupted')),
    files_found    INTEGER NOT NULL DEFAULT 0,
    files_imported INTEGER NOT NULL DEFAULT 0,
    duplicates     INTEGER NOT NULL DEFAULT 0,
    errors         INTEGER NOT NULL DEFAULT 0,
    started_at     TEXT NOT NULL,
    finished_at    TEXT,
    duration_ms    INTEGER
);

CREATE TABLE photos (
    id               TEXT PRIMARY KEY,          -- UUID v7 (ordenável por tempo)
    folder_id        TEXT NOT NULL REFERENCES folders(id) ON DELETE RESTRICT,
    rel_path         TEXT NOT NULL,             -- relativo à pasta
    file_name        TEXT NOT NULL,
    format           TEXT NOT NULL,             -- jpeg | png | tiff | cr3 | cr2 | raw
    is_raw           INTEGER NOT NULL,
    size_bytes       INTEGER NOT NULL,
    file_modified_at TEXT,
    content_hash     TEXT NOT NULL,             -- BLAKE3 do arquivo
    capture_time     TEXT,                      -- EXIF DateTimeOriginal (hora local da câmera)
    camera_make      TEXT,
    camera_model     TEXT,
    lens             TEXT,
    iso              INTEGER,
    exposure_time    TEXT,
    f_number         REAL,
    focal_length     REAL,
    width            INTEGER,
    height           INTEGER,
    orientation      INTEGER,
    rating           INTEGER NOT NULL DEFAULT 0 CHECK (rating BETWEEN 0 AND 5),
    flag             INTEGER NOT NULL DEFAULT 0 CHECK (flag IN (-1, 0, 1)),  -- -1 rejeitada, 1 selecionada
    color_label      TEXT,
    event_id         TEXT REFERENCES events(id) ON DELETE SET NULL,
    import_session_id TEXT REFERENCES import_sessions(id) ON DELETE SET NULL,
    current_edit_version INTEGER,
    missing          INTEGER NOT NULL DEFAULT 0,
    imported_at      TEXT NOT NULL,
    UNIQUE (folder_id, rel_path)
);
CREATE INDEX photos_hash_idx    ON photos(content_hash);
CREATE INDEX photos_capture_idx ON photos(capture_time);
CREATE INDEX photos_event_idx   ON photos(event_id);
CREATE INDEX photos_name_idx    ON photos(file_name COLLATE NOCASE);
CREATE INDEX photos_rating_idx  ON photos(rating, flag);

-- Metadados adicionais (EXIF/IPTC/XMP) em formato chave-valor.
CREATE TABLE metadata (
    photo_id   TEXT NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    namespace  TEXT NOT NULL CHECK (namespace IN ('exif', 'iptc', 'xmp', 'maker')),
    key        TEXT NOT NULL,
    value      TEXT NOT NULL,
    PRIMARY KEY (photo_id, namespace, key)
);

CREATE TABLE albums (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

CREATE TABLE collections (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    album_id    TEXT REFERENCES albums(id) ON DELETE SET NULL,
    is_favorites INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL
);

CREATE TABLE collection_photos (
    collection_id TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    photo_id      TEXT NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    position      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (collection_id, photo_id)
);

-- Presets de revelação no formato próprio do PhotoFlow (JSON versionado).
CREATE TABLE presets (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    group_name     TEXT NOT NULL DEFAULT '',
    format_version INTEGER NOT NULL DEFAULT 1,
    params_json    TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);

-- Edições não destrutivas: cada versão é imutável; a foto aponta para a atual.
CREATE TABLE edits (
    id             TEXT PRIMARY KEY,
    photo_id       TEXT NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    version        INTEGER NOT NULL,
    format_version INTEGER NOT NULL DEFAULT 1,
    params_json    TEXT NOT NULL,
    label          TEXT NOT NULL DEFAULT '',   -- ex.: "Preset Esportivo 80%", "Sincronizado de IMG_0012"
    created_at     TEXT NOT NULL,
    UNIQUE (photo_id, version)
);

CREATE TABLE export_profiles (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL UNIQUE,
    builtin       INTEGER NOT NULL DEFAULT 0,
    settings_json TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

CREATE TABLE export_jobs (
    id            TEXT PRIMARY KEY,
    profile_id    TEXT REFERENCES export_profiles(id) ON DELETE SET NULL,
    settings_json TEXT NOT NULL,               -- cópia do perfil no momento do job
    dest_path     TEXT NOT NULL,
    status        TEXT NOT NULL CHECK (status IN ('queued', 'running', 'paused', 'completed', 'failed', 'cancelled', 'interrupted')),
    total         INTEGER NOT NULL DEFAULT 0,
    done          INTEGER NOT NULL DEFAULT 0,
    failed        INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    started_at    TEXT,
    finished_at   TEXT
);

CREATE TABLE export_history (
    id           TEXT PRIMARY KEY,
    job_id       TEXT NOT NULL REFERENCES export_jobs(id) ON DELETE CASCADE,
    photo_id     TEXT NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    status       TEXT NOT NULL CHECK (status IN ('pending', 'done', 'failed', 'skipped')),
    output_path  TEXT,
    bytes        INTEGER,
    duration_ms  INTEGER,
    error        TEXT,
    finished_at  TEXT,
    UNIQUE (job_id, photo_id)
);

-- Índice do cache de previews (os arquivos ficam na pasta de cache).
CREATE TABLE previews (
    photo_id     TEXT NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    size         TEXT NOT NULL CHECK (size IN ('thumb', 'standard', 'full')),
    content_hash TEXT NOT NULL,               -- hash do original usado (invalida se mudar)
    edit_version INTEGER,
    cache_path   TEXT NOT NULL,
    width        INTEGER NOT NULL,
    height       INTEGER NOT NULL,
    created_at   TEXT NOT NULL,
    PRIMARY KEY (photo_id, size)
);

CREATE TABLE application_settings (
    key         TEXT PRIMARY KEY,
    value_json  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
