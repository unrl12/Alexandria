CREATE TABLE IF NOT EXISTS flame_catalog(singleton INTEGER PRIMARY KEY CHECK(singleton=1), body TEXT, stamp INTEGER);
CREATE TABLE IF NOT EXISTS flame_versions(id TEXT PRIMARY KEY, version TEXT);
CREATE INDEX IF NOT EXISTS queue_pending ON native_jobs(state,at);
CREATE INDEX IF NOT EXISTS watch_due ON watches(enabled,checked);
CREATE INDEX IF NOT EXISTS chapter_listing ON chapters(sid,available,n);
CREATE TABLE IF NOT EXISTS cover_cache(k BLOB PRIMARY KEY,mime TEXT,body BLOB,stamp INTEGER);
