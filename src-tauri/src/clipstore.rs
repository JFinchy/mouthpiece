//! SQLite storage for clipboard history and Pockets.
//!
//! A clip has one Type (`kind`) and any number of descriptor tags. A clip is
//! "pinned" when it belongs to a Pocket. Likely secrets are stored as markers
//! with no body and no content hash (a hash of a short password can be
//! guessed), and the schema itself refuses a body on them or on Vault clips.

use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::path::Path;

const SCHEMA_VERSION: i64 = 1;
/// Starts every SQLite failure, to tell a broken store from a refused action.
pub const DB_ERROR: &str = "Clipboard database error";
const DEFAULT_POCKET: i64 = 1;

pub const MAX_TOTAL_TEXT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ORDINARY: usize = 100;
pub const MAX_PINNED: usize = 25;
/// Unpinned image clips kept; each is at most `media::MAX_BYTES` on disk.
pub const MAX_IMAGES: usize = 30;

const SCHEMA: &str = r#"
CREATE TABLE meta(key TEXT PRIMARY KEY, value INTEGER NOT NULL);
INSERT INTO meta VALUES('next_sequence', 1);

CREATE TABLE clips(
  rowid INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK(kind IN
    ('code','command','json','text','url','image','file','ocr')),
  body TEXT,
  body_bytes INTEGER NOT NULL DEFAULT 0,
  content_hash TEXT UNIQUE,
  created_ms INTEGER NOT NULL,
  updated_ms INTEGER NOT NULL,
  sequence INTEGER NOT NULL UNIQUE,
  source_app TEXT,
  source_bundle TEXT,
  source_declared INTEGER NOT NULL DEFAULT 0,
  sensitive INTEGER NOT NULL DEFAULT 0,
  vault INTEGER NOT NULL DEFAULT 0,
  CHECK((sensitive = 0 AND vault = 0) OR (body IS NULL AND content_hash IS NULL))
);
CREATE INDEX clips_recent ON clips(updated_ms, sequence);

CREATE TABLE tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE);
CREATE TABLE clip_tags(
  clip_rowid INTEGER NOT NULL REFERENCES clips(rowid) ON DELETE CASCADE,
  tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  origin TEXT NOT NULL CHECK(origin IN ('auto','user','ai')),
  PRIMARY KEY(clip_rowid, tag_id)
);
CREATE INDEX clip_tags_by_tag ON clip_tags(tag_id);

CREATE TABLE pockets(
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  delimiter TEXT NOT NULL DEFAULT (char(10, 10)),
  position INTEGER NOT NULL DEFAULT 0
);
INSERT INTO pockets(id, name) VALUES(1, 'Pocket');
CREATE TABLE pocket_items(
  pocket_id INTEGER NOT NULL REFERENCES pockets(id) ON DELETE CASCADE,
  clip_rowid INTEGER NOT NULL REFERENCES clips(rowid) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  PRIMARY KEY(pocket_id, clip_rowid)
);
CREATE INDEX pocket_items_by_clip ON pocket_items(clip_rowid);

-- Ciphertext only. Nothing writes here until the Vault phase.
CREATE TABLE vault(
  clip_rowid INTEGER PRIMARY KEY REFERENCES clips(rowid) ON DELETE CASCADE,
  nonce BLOB NOT NULL CHECK(length(nonce) = 12),
  ciphertext BLOB NOT NULL
);

CREATE VIRTUAL TABLE clips_fts USING fts5(body, tags, meta, tokenize='trigram');
INSERT INTO clips_fts(clips_fts, rank) VALUES('secure-delete', 1);

CREATE TRIGGER clips_ai AFTER INSERT ON clips BEGIN
  INSERT INTO clips_fts(rowid, body, tags, meta) VALUES(
    new.rowid, coalesce(new.body, ''), '',
    coalesce(new.source_app, '') || ' ' || coalesce(new.source_bundle, ''));
END;
CREATE TRIGGER clips_au AFTER UPDATE OF body, source_app, source_bundle ON clips BEGIN
  UPDATE clips_fts SET body = coalesce(new.body, ''),
    meta = coalesce(new.source_app, '') || ' ' || coalesce(new.source_bundle, '')
  WHERE rowid = new.rowid;
END;
CREATE TRIGGER clips_ad AFTER DELETE ON clips BEGIN
  DELETE FROM clips_fts WHERE rowid = old.rowid;
END;
CREATE TRIGGER clip_tags_ai AFTER INSERT ON clip_tags BEGIN
  UPDATE clips_fts SET tags = (SELECT coalesce(group_concat(t.name, ' '), '')
    FROM clip_tags ct JOIN tags t ON t.id = ct.tag_id
    WHERE ct.clip_rowid = new.clip_rowid)
  WHERE rowid = new.clip_rowid;
END;
CREATE TRIGGER clip_tags_ad AFTER DELETE ON clip_tags BEGIN
  UPDATE clips_fts SET tags = (SELECT coalesce(group_concat(t.name, ' '), '')
    FROM clip_tags ct JOIN tags t ON t.id = ct.tag_id
    WHERE ct.clip_rowid = old.clip_rowid)
  WHERE rowid = old.clip_rowid;
END;
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Code,
    Command,
    Json,
    Text,
    Url,
    /// Text read from an image.
    Ocr,
    /// The picture is on disk; the body only describes it.
    Image,
    /// Copied files; the body lists their paths.
    File,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Code => "code",
            Kind::Command => "command",
            Kind::Json => "json",
            Kind::Text => "text",
            Kind::Url => "url",
            Kind::Ocr => "ocr",
            Kind::Image => "image",
            Kind::File => "file",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub app_name: String,
    pub bundle_id: String,
    pub declared: bool,
}

pub struct NewClip<'a> {
    /// `None` records a likely secret as a marker; the value never arrives.
    pub text: Option<&'a str>,
    pub kind: Kind,
    pub tags: &'a [&'a str],
    pub source: Option<Source>,
    pub now_ms: u64,
    pub pin: bool,
}

#[derive(Debug)]
pub struct Saved {
    pub id: String,
    /// The same content was already stored; it was moved to the top.
    pub duplicate: bool,
    pub already_pinned: bool,
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub id: String,
    pub kind: String,
    pub body: Option<String>,
    pub updated_ms: u64,
    pub source: Option<Source>,
    pub sensitive: bool,
    /// Encrypted: there is no body to read.
    pub vault: bool,
    pub pinned: bool,
    pub tags: Vec<String>,
    /// The ones a model suggested and the user hasn't confirmed.
    pub ai_tags: Vec<String>,
}

/// A named Pocket and its clips in order.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Pocket {
    pub id: i64,
    pub name: String,
    pub delimiter: String,
    pub active: bool,
    pub items: Vec<String>,
}

pub const MAX_POCKETS: usize = 12;

pub struct Stats {
    pub entries: usize,
    pub pinned: usize,
    pub text_bytes: usize,
}

fn db_error(err: rusqlite::Error) -> String {
    // rusqlite errors can quote SQL but never bound values.
    format!("{DB_ERROR}: {err}")
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Identifies a legacy file's contents.
pub fn fingerprint(bytes: &[u8]) -> i64 {
    let digest = Sha256::digest(bytes);
    i64::from_le_bytes(std::array::from_fn(|i| digest[i]))
}

pub struct Db(Connection);

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        // Create the file owner-only before SQLite can; journals inherit it.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(path)
            .map_err(|e| format!("Couldn't open clipboard history: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }

        let mut conn = Connection::open(path).map_err(db_error)?;
        conn.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(db_error)?;
        // secure_delete overwrites freed pages, so removed clips don't linger.
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")
            .map_err(db_error)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let version: i64 = tx
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(db_error)?;
        match version {
            0 => {
                tx.execute_batch(SCHEMA).map_err(db_error)?;
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                    .map_err(db_error)?;
            }
            SCHEMA_VERSION => {}
            newer => {
                return Err(format!(
                    "Clipboard history was written by a newer Mouthpiece (schema {newer})."
                ))
            }
        }
        tx.commit().map_err(db_error)?;
        Ok(Self(conn))
    }

    /// Runs `work` in one transaction; an error rolls all of it back.
    pub fn transaction<T>(
        &mut self,
        work: impl FnOnce(&Tx) -> Result<T, String>,
    ) -> Result<T, String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let tx = Tx(tx);
        let out = work(&tx)?;
        tx.0.commit().map_err(db_error)?;
        Ok(out)
    }
}

pub struct Tx<'a>(rusqlite::Transaction<'a>);

const SELECT: &str = "SELECT c.rowid, c.id, c.kind, c.body, c.updated_ms, c.source_app,
    c.source_bundle, c.source_declared, c.sensitive,
    EXISTS(SELECT 1 FROM pocket_items p WHERE p.clip_rowid = c.rowid), c.vault
  FROM clips c";

impl Tx<'_> {
    fn next_sequence(&self) -> Result<i64, String> {
        self.0
            .query_row(
                "UPDATE meta SET value = value + 1 WHERE key = 'next_sequence' RETURNING value - 1",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    /// Stores a clip, or moves an identical one to the top. A moved clip keeps
    /// its id, tags and Pocket membership.
    pub fn save(&self, clip: NewClip) -> Result<Saved, String> {
        let content_hash = clip.text.map(hash);
        let existing: Option<(i64, String)> = match &content_hash {
            Some(h) => self
                .0
                .query_row(
                    "SELECT rowid, id FROM clips WHERE content_hash = ?1",
                    [h],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(db_error)?,
            None => None,
        };
        let sequence = self.next_sequence()?;
        let now = clip.now_ms as i64;
        let source = clip.source.as_ref();
        let (rowid, id, duplicate) = match existing {
            Some((rowid, id)) => {
                self.0
                    .execute(
                        "UPDATE clips SET updated_ms = max(updated_ms, ?2), sequence = ?3
                         WHERE rowid = ?1",
                        params![rowid, now, sequence],
                    )
                    .map_err(db_error)?;
                if let Some(source) = source {
                    self.0
                        .execute(
                            "UPDATE clips SET source_app = ?2, source_bundle = ?3,
                               source_declared = ?4 WHERE rowid = ?1",
                            params![rowid, source.app_name, source.bundle_id, source.declared],
                        )
                        .map_err(db_error)?;
                }
                (rowid, id, true)
            }
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                self.0
                    .execute(
                        "INSERT INTO clips(id, kind, body, body_bytes, content_hash,
                           created_ms, updated_ms, sequence, source_app, source_bundle,
                           source_declared, sensitive)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, ?10, ?11)",
                        params![
                            id,
                            clip.kind.as_str(),
                            clip.text,
                            clip.text.map_or(0, str::len) as i64,
                            content_hash,
                            now,
                            sequence,
                            source.map(|s| &s.app_name),
                            source.map(|s| &s.bundle_id),
                            source.is_some_and(|s| s.declared),
                            clip.text.is_none(),
                        ],
                    )
                    .map_err(db_error)?;
                (self.0.last_insert_rowid(), id, false)
            }
        };
        for tag in clip.tags {
            self.tag_row(rowid, tag, "auto")?;
        }
        let already_pinned = self.is_pinned(rowid)?;
        if clip.pin && clip.text.is_some() {
            self.add_to_pocket(rowid)?;
        }
        Ok(Saved {
            id,
            duplicate,
            already_pinned,
        })
    }

    fn tag_row(&self, rowid: i64, name: &str, origin: &str) -> Result<(), String> {
        self.0
            .execute("INSERT OR IGNORE INTO tags(name) VALUES(?1)", [name])
            .map_err(db_error)?;
        self.0
            .execute(
                "INSERT OR IGNORE INTO clip_tags(clip_rowid, tag_id, origin)
                 SELECT ?1, id, ?3 FROM tags WHERE name = ?2",
                params![rowid, name, origin],
            )
            .map_err(db_error)?;
        Ok(())
    }

    fn is_pinned(&self, rowid: i64) -> Result<bool, String> {
        self.0
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pocket_items WHERE clip_rowid = ?1)",
                [rowid],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    pub fn imported(&self, fingerprint: i64) -> Result<bool, String> {
        self.0
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'imported' AND value = ?1)",
                [fingerprint],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    pub fn mark_imported(&self, fingerprint: i64) -> Result<(), String> {
        self.0
            .execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('imported', ?1)",
                [fingerprint],
            )
            .map_err(db_error)?;
        Ok(())
    }

    /// Keeps a pin that already existed, even past the cap.
    pub fn keep_pin(&self, id: &str) -> Result<(), String> {
        let rowid = self
            .0
            .query_row("SELECT rowid FROM clips WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .map_err(db_error)?;
        self.insert_pocket_item(rowid)
    }

    fn add_to_pocket(&self, rowid: i64) -> Result<(), String> {
        if self.is_pinned(rowid)? {
            return Ok(());
        }
        let vault: bool = self
            .0
            .query_row("SELECT vault FROM clips WHERE rowid = ?1", [rowid], |row| {
                row.get(0)
            })
            .map_err(db_error)?;
        if vault {
            return Err("Vault clips can't go in a Pocket.".to_string());
        }
        // Checked here, not in retention, so an over-full Pocket (after a
        // downgrade) never blocks ordinary captures.
        if self.stats()?.pinned >= MAX_PINNED {
            return Err(format!(
                "Pocket is full ({MAX_PINNED} pinned clips maximum)."
            ));
        }
        self.insert_pocket_item(rowid)
    }

    fn insert_pocket_item(&self, rowid: i64) -> Result<(), String> {
        if self.is_pinned(rowid)? {
            return Ok(());
        }
        self.put_in_pocket(self.active_pocket()?, rowid)
    }

    fn put_in_pocket(&self, pocket: i64, rowid: i64) -> Result<(), String> {
        self.0
            .execute(
                "INSERT OR IGNORE INTO pocket_items(pocket_id, clip_rowid, position)
                 SELECT ?1, ?2, coalesce(max(position), 0) + 1
                 FROM pocket_items WHERE pocket_id = ?1",
                params![pocket, rowid],
            )
            .map_err(db_error)?;
        Ok(())
    }

    /// Where Add to Pocket puts things.
    pub fn active_pocket(&self) -> Result<i64, String> {
        self.0
            .query_row(
                "SELECT coalesce((SELECT p.id FROM meta m JOIN pockets p ON p.id = m.value
                   WHERE m.key = 'active_pocket'), ?1)",
                [DEFAULT_POCKET],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    pub fn set_active_pocket(&self, pocket: i64) -> Result<(), String> {
        self.require_pocket(pocket)?;
        self.0
            .execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('active_pocket', ?1)",
                [pocket],
            )
            .map_err(db_error)?;
        Ok(())
    }

    fn require_pocket(&self, pocket: i64) -> Result<(), String> {
        let exists: bool = self
            .0
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pockets WHERE id = ?1)",
                [pocket],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        if exists {
            Ok(())
        } else {
            Err("That Pocket no longer exists.".to_string())
        }
    }

    pub fn pockets(&self) -> Result<Vec<Pocket>, String> {
        let active = self.active_pocket()?;
        let mut pockets = self
            .0
            .prepare("SELECT id, name, delimiter FROM pockets ORDER BY position, id")
            .map_err(db_error)?
            .query_map([], |row| {
                let id = row.get(0)?;
                Ok(Pocket {
                    id,
                    name: row.get(1)?,
                    delimiter: row.get(2)?,
                    active: id == active,
                    items: Vec::new(),
                })
            })
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(db_error)?;
        let mut items = self
            .0
            .prepare(
                "SELECT c.id FROM pocket_items p JOIN clips c ON c.rowid = p.clip_rowid
                 WHERE p.pocket_id = ?1 ORDER BY p.position",
            )
            .map_err(db_error)?;
        for pocket in &mut pockets {
            pocket.items = items
                .query_map([pocket.id], |row| row.get(0))
                .and_then(Iterator::collect)
                .map_err(db_error)?;
        }
        Ok(pockets)
    }

    /// Creates a Pocket and makes it the active one.
    pub fn create_pocket(&self, name: &str) -> Result<i64, String> {
        let count: i64 = self
            .0
            .query_row("SELECT count(*) FROM pockets", [], |row| row.get(0))
            .map_err(db_error)?;
        if count as usize >= MAX_POCKETS {
            return Err(format!("{MAX_POCKETS} Pockets is the maximum."));
        }
        let id = self
            .0
            .query_row(
                "INSERT OR IGNORE INTO pockets(name, position) VALUES(?1, ?2) RETURNING id",
                params![name, count],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?
            .ok_or("A Pocket with that name already exists.")?;
        self.set_active_pocket(id)?;
        Ok(id)
    }

    pub fn set_delimiter(&self, pocket: i64, delimiter: &str) -> Result<(), String> {
        self.require_pocket(pocket)?;
        self.0
            .execute(
                "UPDATE pockets SET delimiter = ?2 WHERE id = ?1",
                params![pocket, delimiter],
            )
            .map_err(db_error)?;
        Ok(())
    }

    /// The first Pocket stays. Clips stay in history.
    pub fn delete_pocket(&self, pocket: i64) -> Result<(), String> {
        if pocket == DEFAULT_POCKET {
            return Err("The first Pocket can't be deleted.".to_string());
        }
        self.0
            .execute("DELETE FROM pockets WHERE id = ?1", [pocket])
            .map_err(db_error)?;
        Ok(())
    }

    /// All of them or, inside one transaction, none.
    pub fn add_all_to_pocket(&self, pocket: i64, ids: &[String]) -> Result<(), String> {
        ids.iter()
            .try_for_each(|id| self.set_pocket_item(pocket, id, true))
    }

    pub fn set_pocket_item(&self, pocket: i64, id: &str, member: bool) -> Result<(), String> {
        self.require_pocket(pocket)?;
        let (rowid, stored): (i64, bool) = self
            .0
            .query_row(
                "SELECT rowid, body IS NOT NULL FROM clips WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)?
            .ok_or("That clip no longer exists.")?;
        if !member {
            self.0
                .execute(
                    "DELETE FROM pocket_items WHERE pocket_id = ?1 AND clip_rowid = ?2",
                    params![pocket, rowid],
                )
                .map_err(db_error)?;
            return Ok(());
        }
        if !stored {
            return Err("Sensitive and Vault clips can't go in a Pocket.".to_string());
        }
        if !self.is_pinned(rowid)? && self.stats()?.pinned >= MAX_PINNED {
            return Err(format!(
                "Pocket is full ({MAX_PINNED} pinned clips maximum)."
            ));
        }
        self.put_in_pocket(pocket, rowid)
    }

    fn read(&self, tail: &str, args: Vec<String>) -> Result<Vec<Clip>, String> {
        let mut statement = self
            .0
            .prepare(&format!("{SELECT} {tail}"))
            .map_err(db_error)?;
        let rows = statement
            .query_map(params_from_iter(args), |row| {
                let app_name: Option<String> = row.get(5)?;
                let source = match app_name {
                    Some(app_name) => Some(Source {
                        app_name,
                        bundle_id: row.get(6)?,
                        declared: row.get(7)?,
                    }),
                    None => None,
                };
                Ok((
                    row.get::<_, i64>(0)?,
                    Clip {
                        id: row.get(1)?,
                        kind: row.get(2)?,
                        body: row.get(3)?,
                        updated_ms: row.get::<_, i64>(4)? as u64,
                        source,
                        sensitive: row.get(8)?,
                        pinned: row.get(9)?,
                        vault: row.get(10)?,
                        tags: Vec::new(),
                        ai_tags: Vec::new(),
                    },
                ))
            })
            .map_err(db_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_error)?;

        let mut tags = self
            .0
            .prepare(
                "SELECT t.name, ct.origin = 'ai' FROM clip_tags ct JOIN tags t ON t.id = ct.tag_id
                 WHERE ct.clip_rowid = ?1 ORDER BY t.name",
            )
            .map_err(db_error)?;
        rows.into_iter()
            .map(|(rowid, mut clip)| {
                let found: Vec<(String, bool)> = tags
                    .query_map([rowid], |row| Ok((row.get(0)?, row.get(1)?)))
                    .and_then(Iterator::collect)
                    .map_err(db_error)?;
                clip.ai_tags = found
                    .iter()
                    .filter(|(_, ai)| *ai)
                    .map(|(name, _)| name.clone())
                    .collect();
                clip.tags = found.into_iter().map(|(name, _)| name).collect();
                Ok(clip)
            })
            .collect()
    }

    /// Newest first. Every word must match; `#word` matches a tag prefix.
    pub fn search(&self, query: &str) -> Result<Vec<Clip>, String> {
        // SQLite would end the pattern at a NUL.
        let query = query.replace('\0', " ");
        let mut clauses = Vec::new();
        let mut args = Vec::new();
        for word in query.split_whitespace() {
            let n = args.len() + 1;
            match word.strip_prefix('#').filter(|tag| !tag.is_empty()) {
                Some(tag) => {
                    clauses.push(format!(
                        "EXISTS(SELECT 1 FROM clip_tags ct JOIN tags t ON t.id = ct.tag_id
                          WHERE ct.clip_rowid = c.rowid AND t.name LIKE ?{n} ESCAPE '\\')"
                    ));
                    args.push(format!("{}%", escape_like(tag)));
                }
                // The trigram index needs three characters; shorter words scan.
                None if word.chars().count() >= 3 => {
                    clauses.push(format!(
                        "c.rowid IN (SELECT rowid FROM clips_fts WHERE clips_fts MATCH ?{n})"
                    ));
                    args.push(format!("\"{}\"", word.replace('"', "\"\"")));
                }
                None => {
                    clauses.push(format!(
                        "c.rowid IN (SELECT rowid FROM clips_fts
                          WHERE body LIKE ?{n} ESCAPE '\\' OR tags LIKE ?{n} ESCAPE '\\'
                             OR meta LIKE ?{n} ESCAPE '\\')"
                    ));
                    args.push(format!("%{}%", escape_like(word)));
                }
            }
        }
        let filter = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        self.read(
            &format!("{filter} ORDER BY c.updated_ms DESC, c.sequence DESC"),
            args,
        )
    }

    pub fn get(&self, id: &str) -> Result<Option<Clip>, String> {
        Ok(self.read("WHERE c.id = ?1", vec![id.to_string()])?.pop())
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), String> {
        let (rowid, sensitive): (i64, bool) = self
            .0
            .query_row(
                "SELECT rowid, sensitive FROM clips WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)?
            .ok_or("That clip no longer exists.")?;
        if !pinned {
            self.0
                .execute("DELETE FROM pocket_items WHERE clip_rowid = ?1", [rowid])
                .map_err(db_error)?;
            return Ok(());
        }
        if sensitive {
            return Err("Sensitive content can't be pinned.".to_string());
        }
        self.add_to_pocket(rowid)
    }

    /// Adds or removes one tag on several clips.
    pub fn set_tag(&self, ids: &[String], name: &str, add: bool) -> Result<(), String> {
        for id in ids {
            let rowid: i64 = self
                .0
                .query_row("SELECT rowid FROM clips WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional()
                .map_err(db_error)?
                .ok_or("A selected clip no longer exists. Refresh and try again.")?;
            if add {
                self.tag_row(rowid, name, "user")?;
                // Adding a suggested tag by hand confirms it.
                self.0
                    .execute(
                        "UPDATE clip_tags SET origin = 'user' WHERE clip_rowid = ?1
                           AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
                        params![rowid, name],
                    )
                    .map_err(db_error)?;
            } else {
                self.0
                    .execute(
                        "DELETE FROM clip_tags WHERE clip_rowid = ?1
                           AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
                        params![rowid, name],
                    )
                    .map_err(db_error)?;
            }
        }
        self.drop_unused_tags()
    }

    /// The tags in use, most used first.
    pub fn popular_tags(&self) -> Result<Vec<String>, String> {
        let mut statement = self
            .0
            .prepare(
                "SELECT t.name FROM tags t JOIN clip_tags ct ON ct.tag_id = t.id
                 GROUP BY t.id ORDER BY count(*) DESC, t.name",
            )
            .map_err(db_error)?;
        let names = statement
            .query_map([], |row| row.get(0))
            .and_then(Iterator::collect)
            .map_err(db_error)?;
        Ok(names)
    }

    /// Suggested tags; nothing happens if the clip has gone or gone private.
    pub fn add_ai_tags(&self, id: &str, names: &[String]) -> Result<(), String> {
        let rowid: Option<i64> = self
            .0
            .query_row(
                "SELECT rowid FROM clips WHERE id = ?1 AND body IS NOT NULL",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        for name in names {
            if let Some(rowid) = rowid {
                self.tag_row(rowid, name, "ai")?;
            }
        }
        Ok(())
    }

    pub fn tag_names(&self) -> Result<Vec<String>, String> {
        let mut statement = self
            .0
            .prepare("SELECT name FROM tags ORDER BY name")
            .map_err(db_error)?;
        let names = statement
            .query_map([], |row| row.get(0))
            .and_then(Iterator::collect)
            .map_err(db_error)?;
        Ok(names)
    }

    pub fn image_ids(&self) -> Result<std::collections::HashSet<String>, String> {
        let mut statement = self
            .0
            .prepare("SELECT id FROM clips WHERE kind = 'image'")
            .map_err(db_error)?;
        let ids = statement
            .query_map([], |row| row.get(0))
            .and_then(Iterator::collect)
            .map_err(db_error)?;
        Ok(ids)
    }

    fn vault_row(
        &self,
        rowid: i64,
        label: &str,
        nonce: &[u8],
        ciphertext: &[u8],
        fingerprint: &str,
    ) -> Result<(), String> {
        self.0
            .execute(
                "INSERT INTO vault(clip_rowid, nonce, ciphertext) VALUES(?1, ?2, ?3)",
                params![rowid, nonce, ciphertext],
            )
            .map_err(db_error)?;
        self.0
            .execute(
                // One entry per clip: the same value can be saved twice.
                "INSERT OR REPLACE INTO meta(key, value)
                 VALUES('vault:' || ?1 || ':' || ?2, ?2)",
                params![fingerprint, rowid],
            )
            .map_err(db_error)?;
        self.tag_row(rowid, label, "user")
    }

    /// Replaces a stored clip's text with ciphertext and takes it out of every
    /// Pocket. `secure_delete` overwrites the old text.
    pub fn move_to_vault(
        &self,
        id: &str,
        label: &str,
        nonce: &[u8],
        ciphertext: &[u8],
        fingerprint: &str,
    ) -> Result<(), String> {
        let rowid: i64 = self
            .0
            .query_row(
                "UPDATE clips SET vault = 1, body = NULL, body_bytes = 0,
                   content_hash = NULL, kind = 'text'
                 WHERE id = ?1 AND body IS NOT NULL AND kind NOT IN ('image','file')
                 RETURNING rowid",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?
            .ok_or("Only text clips can go in the Vault.")?;
        self.0
            .execute("DELETE FROM pocket_items WHERE clip_rowid = ?1", [rowid])
            .map_err(db_error)?;
        self.vault_row(rowid, label, nonce, ciphertext, fingerprint)
    }

    /// A Vault clip that was never in history. Any plain copy of the same
    /// text is removed.
    pub fn add_vault_clip(
        &self,
        id: &str,
        plain: &str,
        label: &str,
        sealed: (&[u8], &[u8], &str),
        now_ms: u64,
    ) -> Result<(), String> {
        self.0
            .execute("DELETE FROM clips WHERE content_hash = ?1", [hash(plain)])
            .map_err(db_error)?;
        let sequence = self.next_sequence()?;
        self.0
            .execute(
                "INSERT INTO clips(id, kind, created_ms, updated_ms, sequence, vault)
                 VALUES(?1, 'text', ?2, ?2, ?3, 1)",
                params![id, now_ms as i64, sequence],
            )
            .map_err(db_error)?;
        let rowid = self.0.last_insert_rowid();
        self.vault_row(rowid, label, sealed.0, sealed.1, sealed.2)?;
        self.drop_unused_tags()
    }

    pub fn vault_blob(&self, id: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
        self.0
            .query_row(
                "SELECT v.nonce, v.ciphertext FROM vault v
                 JOIN clips c ON c.rowid = v.clip_rowid WHERE c.id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| "That Vault clip no longer exists.".to_string())
    }

    pub fn has_vault(&self) -> Result<bool, String> {
        self.0
            .query_row("SELECT EXISTS(SELECT 1 FROM vault)", [], |row| row.get(0))
            .map_err(db_error)
    }

    pub fn is_vaulted(&self, fingerprint: &str) -> Result<bool, String> {
        self.0
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM meta m JOIN vault v ON v.clip_rowid = m.value
                   WHERE m.key GLOB 'vault:' || ?1 || ':*')",
                [fingerprint],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        match self
            .0
            .execute("DELETE FROM clips WHERE id = ?1", [id])
            .map_err(db_error)?
        {
            0 => Err("That clip no longer exists.".to_string()),
            _ => {
                self.drop_unused_tags()?;
                Ok(())
            }
        }
    }

    pub fn clear(&self) -> Result<(), String> {
        // Clear all empties history. Vault clips are deleted one at a time.
        self.0
            .execute("DELETE FROM clips WHERE vault = 0", [])
            .map_err(db_error)?;
        self.drop_unused_tags()
    }

    /// A tag name can itself be private, so it goes with its last clip.
    fn drop_unused_tags(&self) -> Result<(), String> {
        self.0
            .execute(
                "DELETE FROM tags WHERE id NOT IN (SELECT tag_id FROM clip_tags)",
                [],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn stats(&self) -> Result<Stats, String> {
        self.0
            .query_row(
                "SELECT count(*),
                   count(*) FILTER (WHERE rowid IN (SELECT clip_rowid FROM pocket_items)),
                   coalesce(sum(body_bytes), 0)
                 FROM clips",
                [],
                |row| {
                    Ok(Stats {
                        entries: row.get::<_, i64>(0)? as usize,
                        pinned: row.get::<_, i64>(1)? as usize,
                        text_bytes: row.get::<_, i64>(2)? as usize,
                    })
                },
            )
            .map_err(db_error)
    }

    /// Applies retention and caps. Returns whether anything was removed.
    /// Pocketed clips are never evicted; an overfull Pocket is an error.
    pub fn enforce_limits(&self, retention_days: u32, now_ms: u64) -> Result<bool, String> {
        let cutoff = now_ms.saturating_sub(retention_days as u64 * 24 * 60 * 60 * 1000) as i64;
        let mut removed = self
            .0
            .execute(
                "DELETE FROM clips WHERE updated_ms < ?1 AND vault = 0
                   AND rowid NOT IN (SELECT clip_rowid FROM pocket_items)",
                [cutoff],
            )
            .map_err(db_error)?;

        let pinned_bytes: i64 = self
            .0
            .query_row(
                "SELECT coalesce(sum(body_bytes), 0) FROM clips
                 WHERE rowid IN (SELECT clip_rowid FROM pocket_items)",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        if pinned_bytes as usize > MAX_TOTAL_TEXT_BYTES {
            return Err(
                "Pinned clips exceed the total storage limit. Unpin or delete one first.".into(),
            );
        }

        // Keep the newest ordinary clips that fit both the count and bytes.
        removed += self
            .0
            .execute(
                "DELETE FROM clips WHERE rowid IN (
                   SELECT rowid FROM (
                     SELECT rowid,
                       row_number() OVER newest AS position,
                       sum(body_bytes) OVER newest AS running
                     FROM clips
                     WHERE vault = 0
                       AND rowid NOT IN (SELECT clip_rowid FROM pocket_items)
                     WINDOW newest AS (ORDER BY updated_ms DESC, sequence DESC)
                   )
                   WHERE position > ?1 OR running > ?2
                 )",
                params![
                    MAX_ORDINARY as i64,
                    MAX_TOTAL_TEXT_BYTES as i64 - pinned_bytes
                ],
            )
            .map_err(db_error)?;
        removed += self
            .0
            .execute(
                "DELETE FROM clips WHERE rowid IN (
                   SELECT rowid FROM clips
                   WHERE kind = 'image'
                     AND rowid NOT IN (SELECT clip_rowid FROM pocket_items)
                   ORDER BY updated_ms DESC, sequence DESC
                   LIMIT -1 OFFSET ?1)",
                [MAX_IMAGES as i64],
            )
            .map_err(db_error)?;
        if removed > 0 {
            self.drop_unused_tags()?;
        }
        Ok(removed > 0)
    }
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(std::path::PathBuf);
    impl Temp {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("mouthpiece-clips-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn db(&self) -> Db {
            Db::open(&self.0.join("clips.db")).unwrap()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn clip(text: &str, now_ms: u64) -> NewClip<'_> {
        NewClip {
            text: Some(text),
            kind: Kind::Text,
            tags: &[],
            source: None,
            now_ms,
            pin: false,
        }
    }

    fn bodies(db: &mut Db, query: &str) -> Vec<String> {
        db.transaction(|tx| tx.search(query))
            .unwrap()
            .into_iter()
            .map(|c| c.body.unwrap_or_default())
            .collect()
    }

    #[test]
    fn identical_content_moves_to_the_top_and_keeps_id_and_pocket() {
        let temp = Temp::new();
        let mut db = temp.db();
        let (first, again) = db
            .transaction(|tx| {
                let first = tx.save(NewClip {
                    pin: true,
                    ..clip("alpha", 10)
                })?;
                tx.save(clip("beta", 20))?;
                Ok((first, tx.save(clip("alpha", 30))?))
            })
            .unwrap();
        assert!(again.duplicate && again.already_pinned);
        assert_eq!(first.id, again.id);
        assert_eq!(bodies(&mut db, ""), ["alpha", "beta"]);
        let stored = db.transaction(|tx| tx.get(&first.id)).unwrap().unwrap();
        assert!(stored.pinned);
        assert_eq!(stored.updated_ms, 30);
    }

    #[test]
    fn search_combines_tags_with_words_and_matches_inside_words() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| {
            tx.save(NewClip {
                tags: &["dev"],
                ..clip("docker compose up", 1)
            })?;
            tx.save(NewClip {
                tags: &["docs"],
                ..clip("docker handbook", 2)
            })?;
            tx.save(clip("50% off \"today\" a_b", 3))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(bodies(&mut db, "#dev docker"), ["docker compose up"]);
        assert_eq!(bodies(&mut db, "#d ocke").len(), 2);
        assert_eq!(bodies(&mut db, "up"), ["docker compose up"]);
        for literal in ["%", "_", "\"today\"", "50%"] {
            assert_eq!(bodies(&mut db, literal).len(), 1, "{literal}");
        }
        assert!(bodies(&mut db, "#nope").is_empty());
        assert_eq!(bodies(&mut db, "a\0bcxyz").len(), 0);
    }

    #[test]
    fn secret_markers_and_vault_rows_can_hold_no_body_or_hash() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| {
            let marker = NewClip {
                text: None,
                pin: true,
                ..clip("", 1)
            };
            tx.save(marker)?;
            Ok(())
        })
        .unwrap();
        let found = db.transaction(|tx| tx.search("")).unwrap();
        assert!(found[0].sensitive && !found[0].pinned && found[0].body.is_none());
        for flag in ["sensitive", "vault"] {
            let result = db.0.execute(
                &format!(
                    "INSERT INTO clips(id, kind, body, created_ms, updated_ms, sequence, {flag})
                     VALUES('x', 'text', 'canary', 1, 1, 99, 1)"
                ),
                [],
            );
            assert!(result.is_err(), "{flag} row accepted a body");
        }
    }

    #[test]
    fn text_round_trips_exactly_including_nul() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| tx.save(clip("héllo\0🦀  \r\n", 1)))
            .unwrap();
        assert_eq!(bodies(&mut db, ""), ["héllo\0🦀  \r\n"]);
    }

    #[test]
    fn suggested_tags_stay_marked_until_confirmed() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| {
            let id = tx.save(clip("select 1", 1))?.id;
            tx.add_ai_tags(&id, &["sql".into(), "dev".into()])?;
            assert_eq!(tx.get(&id)?.unwrap().ai_tags, ["dev", "sql"]);
            tx.set_tag(std::slice::from_ref(&id), "sql", true)?;
            tx.set_tag(std::slice::from_ref(&id), "dev", false)?;
            let clip = tx.get(&id)?.unwrap();
            assert_eq!(clip.tags, ["sql"]);
            assert!(clip.ai_tags.is_empty());
            tx.add_ai_tags("gone", &["sql".into()])
        })
        .unwrap();
    }

    #[test]
    fn a_pocket_takes_all_of_a_selection_or_none() {
        let temp = Temp::new();
        let mut db = temp.db();
        let ids = db
            .transaction(|tx| Ok(vec![tx.save(clip("one", 1))?.id]))
            .unwrap();
        let with_missing = vec![ids[0].clone(), "gone".to_string()];
        assert!(db
            .transaction(|tx| {
                let pocket = tx.create_pocket("work")?;
                tx.add_all_to_pocket(pocket, &with_missing)
            })
            .is_err());
        db.transaction(|tx| {
            assert!(tx.pockets()?.iter().all(|p| p.name != "work"));
            let pocket = tx.create_pocket("work")?;
            tx.add_all_to_pocket(pocket, &ids)
        })
        .unwrap();
    }

    #[test]
    fn tags_are_added_and_removed_across_clips() {
        let temp = Temp::new();
        let mut db = temp.db();
        let ids = db
            .transaction(|tx| {
                Ok(vec![
                    tx.save(clip("one", 1))?.id,
                    tx.save(clip("two", 2))?.id,
                ])
            })
            .unwrap();
        db.transaction(|tx| tx.set_tag(&ids, "sql", true)).unwrap();
        assert_eq!(bodies(&mut db, "#sql").len(), 2);
        db.transaction(|tx| tx.set_tag(&ids[..1], "SQL", false))
            .unwrap();
        assert_eq!(bodies(&mut db, "#sql"), ["two"]);
        db.transaction(|tx| tx.set_tag(&ids, "sql", false)).unwrap();
        assert!(db.transaction(|tx| tx.tag_names()).unwrap().is_empty());
        // One missing id changes nothing.
        let bad = vec![ids[0].clone(), "gone".to_string()];
        assert!(db.transaction(|tx| tx.set_tag(&bad, "x", true)).is_err());
        assert!(bodies(&mut db, "#x").is_empty());
    }

    #[test]
    fn vault_clips_have_no_text_and_outlive_retention_and_clear() {
        let temp = Temp::new();
        let mut db = temp.db();
        let id = db
            .transaction(|tx| Ok(tx.save(clip("s3cret-value", 1))?.id))
            .unwrap();
        db.transaction(|tx| {
            tx.move_to_vault(&id, "password", &[0; 12], b"sealed", "f1")?;
            tx.add_vault_clip("v2", "other", "key", (&[1; 12], b"x", "f2"), 2)?;
            tx.enforce_limits(1, 10_u64.pow(12))?;
            tx.clear()
        })
        .unwrap();
        db.transaction(|tx| {
            let found = tx.search("#password")?;
            assert!(found[0].vault && found[0].body.is_none());
            assert!(tx.search("s3cret")?.is_empty());
            assert_eq!(tx.vault_blob(&id)?.1, b"sealed");
            assert!(tx.is_vaulted("f1")? && !tx.is_vaulted("nope")?);
            // The same value twice: deleting one still leaves it protected.
            tx.add_vault_clip("v3", "other", "key", (&[2; 12], b"y", "f2"), 3)?;
            tx.delete("v3")?;
            assert!(tx.is_vaulted("f2")?);
            assert!(tx.set_pinned("v2", true).is_err());
            tx.delete(&id)?;
            assert!(!tx.is_vaulted("f1")?);
            Ok(())
        })
        .unwrap();
        let bytes = std::fs::read(temp.0.join("clips.db")).unwrap();
        assert!(!bytes.windows(12).any(|w| w == b"s3cret-value"));
    }

    #[test]
    fn named_pockets_keep_their_own_order() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| {
            let a = tx.save(clip("a", 1))?.id;
            let b = tx.save(clip("b", 2))?.id;
            let work = tx.create_pocket("Work")?;
            assert!(tx.create_pocket("Work").is_err());
            tx.set_pocket_item(work, &b, true)?;
            tx.set_pocket_item(work, &a, true)?;
            tx.set_delimiter(work, ", ")?;
            let pockets = tx.pockets()?;
            assert_eq!(pockets[1].items, [b.clone(), a.clone()]);
            assert!(pockets[1].active && pockets[1].delimiter == ", ");
            assert_eq!(pockets[0].delimiter, "\n\n");
            assert!(tx.delete_pocket(1).is_err());
            tx.delete_pocket(work)?;
            assert_eq!(tx.active_pocket()?, 1);
            assert!(tx.get(&a)?.is_some_and(|clip| !clip.pinned));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn deleted_text_leaves_no_trace_in_the_file() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| {
            tx.save(NewClip {
                tags: &["canarytagzz"],
                ..clip("canary-body-zzqx", 1)
            })
        })
        .unwrap();
        db.transaction(|tx| tx.clear()).unwrap();
        drop(db);
        let bytes = std::fs::read(temp.0.join("clips.db")).unwrap();
        for needle in ["canary-body", "canarytag", "zzq"] {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
                "{needle} survived"
            );
        }
    }

    #[test]
    fn retention_and_caps_evict_oldest_ordinary_clips_and_never_pins() {
        let temp = Temp::new();
        let mut db = temp.db();
        db.transaction(|tx| {
            tx.save(NewClip {
                pin: true,
                ..clip("keep", 1)
            })?;
            for n in 2..=105u64 {
                tx.save(clip(&format!("e{n}"), n))?;
            }
            tx.enforce_limits(7, 200)
        })
        .unwrap();
        let left = bodies(&mut db, "");
        assert_eq!(left.len(), MAX_ORDINARY + 1);
        assert!(left.contains(&"keep".to_string()));
        assert!(!left.contains(&"e2".to_string()) && left.contains(&"e105".to_string()));

        let week = 7 * 24 * 60 * 60 * 1000;
        db.transaction(|tx| tx.enforce_limits(7, week + 1000))
            .unwrap();
        assert_eq!(bodies(&mut db, ""), ["keep"]);
    }

    #[test]
    fn an_overfull_pocket_rolls_the_new_pin_back() {
        let temp = Temp::new();
        let mut db = temp.db();
        let save = |db: &mut Db, n: u64| {
            db.transaction(|tx| {
                tx.save(NewClip {
                    pin: true,
                    ..clip(&format!("p{n}"), n)
                })?;
                tx.enforce_limits(7, 100)
            })
        };
        for n in 0..MAX_PINNED as u64 {
            save(&mut db, n).unwrap();
        }
        assert!(save(&mut db, 99).is_err());
        assert_eq!(bodies(&mut db, "").len(), MAX_PINNED);
    }

    #[test]
    fn pinned_bytes_count_against_the_total_text_cap() {
        let temp = Temp::new();
        let mut db = temp.db();
        let large = "x".repeat(MAX_TOTAL_TEXT_BYTES);
        db.transaction(|tx| {
            tx.save(NewClip {
                pin: true,
                ..clip(&large, 1)
            })?;
            tx.save(clip("ordinary", 2))?;
            tx.enforce_limits(7, 100)
        })
        .unwrap();
        assert_eq!(db.transaction(|tx| tx.stats()).unwrap().entries, 1);
    }

    #[test]
    fn the_file_is_private_and_corruption_is_not_overwritten() {
        let temp = Temp::new();
        drop(temp.db());
        let path = temp.0.join("clips.db");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let junk = "not a database".repeat(100);
        std::fs::write(&path, &junk).unwrap();
        assert!(Db::open(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), junk);
    }
}
