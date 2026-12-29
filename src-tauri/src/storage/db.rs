use crate::models::{
    ClipboardItem, MediaFolder, MediaRecord, NoteAttachment, NoteItem, ReminderItem,
    UpsertNotePayload, UpsertReminderPayload, ProxyFilterConfig, ProxyHeaderOp, ProxyRule,
    ProxyRuleGroup,
};
use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use uuid::Uuid;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS clipboard_items (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                content_text TEXT NOT NULL DEFAULT '',
                file_rel_path TEXT NOT NULL DEFAULT '',
                thumb_rel_path TEXT NOT NULL DEFAULT '',
                byte_size INTEGER NOT NULL DEFAULT 0,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                source_app TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_clipboard_created ON clipboard_items(created_at DESC);

            CREATE TABLE IF NOT EXISTS notes (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL DEFAULT '',
                tags_json TEXT NOT NULL DEFAULT '[]',
                is_pinned INTEGER NOT NULL DEFAULT 0,
                is_deleted INTEGER NOT NULL DEFAULT 0,
                deleted_at INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS note_attachments (
                id TEXT PRIMARY KEY,
                note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                kind TEXT NOT NULL,
                file_name TEXT NOT NULL,
                rel_path TEXT NOT NULL,
                thumb_rel_path TEXT NOT NULL DEFAULT '',
                byte_size INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_note_att_note ON note_attachments(note_id);

            CREATE TABLE IF NOT EXISTS reminders (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                note_id TEXT,
                trigger_at INTEGER NOT NULL,
                repeat_rule TEXT NOT NULL DEFAULT 'none',
                interval_minutes INTEGER NOT NULL DEFAULT 60,
                is_strong_alert INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'pending',
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_reminders_trigger ON reminders(status, trigger_at);

            CREATE TABLE IF NOT EXISTS media_folders (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL COLLATE NOCASE UNIQUE,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS media_records (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                rel_path TEXT NOT NULL,
                thumb_rel_path TEXT NOT NULL DEFAULT '',
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                fps INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                byte_size INTEGER NOT NULL DEFAULT 0,
                transcript_text TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_media_created ON media_records(created_at DESC);

            CREATE TABLE IF NOT EXISTS proxy_rule_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS proxy_rules (
                id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL REFERENCES proxy_rule_groups(id) ON DELETE CASCADE,
                name TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0,
                match_pattern TEXT NOT NULL DEFAULT '',
                match_type TEXT NOT NULL DEFAULT 'wildcard',
                methods_json TEXT NOT NULL DEFAULT '[]',
                rule_kind TEXT NOT NULL DEFAULT 'map_remote',
                map_remote_url TEXT NOT NULL DEFAULT '',
                rewrite_host INTEGER NOT NULL DEFAULT 1,
                rewrite_cookie INTEGER NOT NULL DEFAULT 1,
                auto_cors INTEGER NOT NULL DEFAULT 0,
                skip_tls_verify INTEGER NOT NULL DEFAULT 0,
                header_ops_json TEXT NOT NULL DEFAULT '[]',
                mock_status INTEGER NOT NULL DEFAULT 200,
                mock_content_type TEXT NOT NULL DEFAULT 'application/json; charset=utf-8',
                mock_body TEXT NOT NULL DEFAULT '',
                map_local_path TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_proxy_rules_group ON proxy_rules(group_id, sort_order);

            CREATE TABLE IF NOT EXISTS proxy_kv (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );
            "#,
        )
        .map_err(|e| e.to_string())?;

        // Idempotent schema migration: add optional `fault_json` column to `proxy_rules`
        let has_fault_col: bool = conn
            .prepare("PRAGMA table_info(proxy_rules)")
            .and_then(|mut stmt| {
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                let mut found = false;
                for name in rows.flatten() {
                    if name == "fault_json" {
                        found = true;
                        break;
                    }
                }
                Ok(found)
            })
            .unwrap_or(false);
        if !has_fault_col {
            conn.execute(
                "ALTER TABLE proxy_rules ADD COLUMN fault_json TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| e.to_string())?;
        }

        // Idempotent schema migration: add optional `folder_id` column to `media_records`
        let has_media_folder_col: bool = conn
            .prepare("PRAGMA table_info(media_records)")
            .and_then(|mut stmt| {
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                let mut found = false;
                for name in rows.flatten() {
                    if name == "folder_id" {
                        found = true;
                        break;
                    }
                }
                Ok(found)
            })
            .unwrap_or(false);
        if !has_media_folder_col {
            conn.execute(
                "ALTER TABLE media_records ADD COLUMN folder_id TEXT",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_media_folder ON media_records(folder_id)",
            [],
        )
        .map_err(|e| e.to_string())?;

        // Idempotent schema migration: add optional `source_key` column to `media_records`
        let has_media_source_key_col: bool = conn
            .prepare("PRAGMA table_info(media_records)")
            .and_then(|mut stmt| {
                let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
                let mut found = false;
                for name in rows.flatten() {
                    if name == "source_key" {
                        found = true;
                        break;
                    }
                }
                Ok(found)
            })
            .unwrap_or(false);
        if !has_media_source_key_col {
            conn.execute("ALTER TABLE media_records ADD COLUMN source_key TEXT", [])
                .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_media_source_key ON media_records(source_key)",
            [],
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    // ==================== Clipboard (1..=200 FIFO) ====================

    pub fn insert_clipboard_item(
        &self,
        item: &ClipboardItem,
        max_items: u32,
    ) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        let limit = max_items.clamp(1, 200) as i64;

        if (item.kind == "text" || item.kind == "files") && !item.content_text.is_empty() {
            let latest: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT id, kind, content_text FROM clipboard_items ORDER BY created_at DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if let Some((prev_id, prev_kind, prev_text)) = latest {
                if prev_kind == item.kind && prev_text == item.content_text {
                    conn.execute(
                        "UPDATE clipboard_items SET created_at = ?1 WHERE id = ?2",
                        params![item.created_at, prev_id],
                    )
                    .map_err(|e| e.to_string())?;
                    return Ok(Vec::new());
                }
            }
        }

        conn.execute(
            "INSERT INTO clipboard_items (id, kind, content_text, file_rel_path, thumb_rel_path, byte_size, is_pinned, source_app, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                item.id,
                item.kind,
                item.content_text,
                item.file_rel_path,
                item.thumb_rel_path,
                item.byte_size as i64,
                item.is_pinned as i32,
                item.source_app,
                item.created_at,
            ],
        )
        .map_err(|e| e.to_string())?;

        Self::evict_clipboard_overflow_locked(&conn, limit)
    }

    pub fn enforce_clipboard_limit(&self, max_items: u32) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        Self::evict_clipboard_overflow_locked(&conn, max_items.clamp(1, 200) as i64)
    }

    fn evict_clipboard_overflow_locked(
        conn: &Connection,
        limit: i64,
    ) -> Result<Vec<String>, String> {
        let mut stmt = conn
            .prepare(
                "SELECT id, file_rel_path, thumb_rel_path FROM clipboard_items
                 WHERE is_pinned = 0
                 ORDER BY created_at DESC
                 LIMIT -1 OFFSET ?1",
            )
            .map_err(|e| e.to_string())?;

        let rows: Vec<(String, String, String)> = stmt
            .query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        let mut removed_files = Vec::new();
        for (id, file_rel, thumb_rel) in rows {
            conn.execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
            if !file_rel.is_empty() {
                removed_files.push(file_rel);
            }
            if !thumb_rel.is_empty() {
                removed_files.push(thumb_rel);
            }
        }
        Ok(removed_files)
    }

    pub fn list_clipboard_items(
        &self,
        query: &str,
        kind: &str,
        preview: bool,
    ) -> Result<Vec<ClipboardItem>, String> {
        let conn = self.conn.lock();
        let like = format!("%{}%", query.trim());
        // Match the full content even when the popup only needs a single line.
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, CASE WHEN ?3 THEN substr(content_text, 1, 160) ELSE content_text END,
                        file_rel_path, thumb_rel_path, byte_size, is_pinned, source_app, created_at
                 FROM clipboard_items
                 WHERE (?1 = 'all' OR kind = ?1)
                   AND (?2 = '%%' OR content_text LIKE ?2 OR source_app LIKE ?2 OR file_rel_path LIKE ?2)
                 ORDER BY is_pinned DESC, created_at DESC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![kind, like, preview], |r| {
                Ok(ClipboardItem {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    content_text: r.get(2)?,
                    file_rel_path: r.get(3)?,
                    thumb_rel_path: r.get(4)?,
                    byte_size: r.get::<_, i64>(5)? as u64,
                    is_pinned: r.get::<_, i32>(6)? != 0,
                    source_app: r.get(7)?,
                    created_at: r.get(8)?,
                    detected_url: None,
                })
            })
            .map_err(|e| e.to_string())?;

        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get_clipboard_item(&self, id: &str) -> Result<Option<ClipboardItem>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, kind, content_text, file_rel_path, thumb_rel_path, byte_size, is_pinned, source_app, created_at
             FROM clipboard_items WHERE id = ?1",
            params![id],
            |r| {
                Ok(ClipboardItem {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    content_text: r.get(2)?,
                    file_rel_path: r.get(3)?,
                    thumb_rel_path: r.get(4)?,
                    byte_size: r.get::<_, i64>(5)? as u64,
                    is_pinned: r.get::<_, i32>(6)? != 0,
                    source_app: r.get(7)?,
                    created_at: r.get(8)?,
                    detected_url: None,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn toggle_pin_clipboard_item(&self, id: &str) -> Result<bool, String> {
        self.conn.lock().query_row(
            "UPDATE clipboard_items SET is_pinned = NOT is_pinned WHERE id = ?1 RETURNING is_pinned",
            params![id],
            |row| row.get(0),
        )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| crate::state::tr("剪贴板记录不存在", "Clipboard item not found").into())
    }

    pub fn update_clipboard_item_image(
        &self,
        id: &str,
        content_text: &str,
        file_rel_path: &str,
        thumb_rel_path: &str,
        byte_size: u64,
    ) -> Result<(ClipboardItem, Vec<String>), String> {
        let old_files = {
            let conn = self.conn.lock();
            let prev: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT kind, file_rel_path, thumb_rel_path FROM clipboard_items WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((kind, old_file, old_thumb)) = prev else {
                return Err(crate::state::tr("剪贴板记录不存在", "Clipboard item not found").into());
            };
            if kind != "image" {
                return Err(crate::state::tr("该剪贴板记录不是图片", "Clipboard item is not an image").into());
            }
            conn.execute(
                "UPDATE clipboard_items SET content_text = ?1, file_rel_path = ?2, thumb_rel_path = ?3, byte_size = ?4 WHERE id = ?5",
                params![content_text, file_rel_path, thumb_rel_path, byte_size as i64, id],
            )
            .map_err(|e| e.to_string())?;
            let mut files = Vec::new();
            if !old_file.is_empty() && old_file != file_rel_path {
                files.push(old_file);
            }
            if !old_thumb.is_empty() && old_thumb != thumb_rel_path {
                files.push(old_thumb);
            }
            files
        };
        let item = self
            .get_clipboard_item(id)?
            .ok_or_else(|| crate::state::tr("剪贴板记录不存在", "Clipboard item not found").to_string())?;
        Ok((item, old_files))
    }

    pub fn delete_clipboard_item(&self, id: &str) -> Result<Vec<String>, String> {
        let item = self.get_clipboard_item(id)?;
        let conn = self.conn.lock();
        conn.execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        if let Some(it) = item {
            if !it.file_rel_path.is_empty() {
                files.push(it.file_rel_path);
            }
            if !it.thumb_rel_path.is_empty() {
                files.push(it.thumb_rel_path);
            }
        }
        Ok(files)
    }

    pub fn clear_unpinned_clipboard(&self) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT file_rel_path, thumb_rel_path FROM clipboard_items WHERE is_pinned = 0")
            .map_err(|e| e.to_string())?;
        let files: Vec<String> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .flat_map(|(a, b)| [a, b])
            .filter(|s| !s.is_empty())
            .collect();
        conn.execute("DELETE FROM clipboard_items WHERE is_pinned = 0", [])
            .map_err(|e| e.to_string())?;
        Ok(files)
    }

    // ==================== Notes (Auto-Save Permanent) ====================

    pub fn upsert_note(&self, payload: &UpsertNotePayload) -> Result<NoteItem, String> {
        let now = Utc::now().timestamp_millis();
        let id = payload
            .id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let tags_json = serde_json::to_string(&payload.tags).unwrap_or_else(|_| "[]".into());

        {
            let conn = self.conn.lock();
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM notes WHERE id = ?1)",
                    params![id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;

            if exists {
                conn.execute(
                    "UPDATE notes SET title = ?1, content = ?2, tags_json = ?3, is_pinned = ?4, updated_at = ?5 WHERE id = ?6",
                    params![
                        payload.title,
                        payload.content,
                        tags_json,
                        payload.is_pinned as i32,
                        now,
                        id
                    ],
                )
                .map_err(|e| e.to_string())?;
            } else {
                conn.execute(
                    "INSERT INTO notes (id, title, content, tags_json, is_pinned, is_deleted, deleted_at, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL, ?6, ?6)",
                    params![
                        id,
                        payload.title,
                        payload.content,
                        tags_json,
                        payload.is_pinned as i32,
                        now
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
        }

        self.get_note(&id)?
            .ok_or_else(|| crate::state::tr("读取备忘录失败", "Failed to read note").into())
    }

    pub fn get_note(&self, id: &str) -> Result<Option<NoteItem>, String> {
        let conn = self.conn.lock();
        let note_opt = conn
            .query_row(
                "SELECT id, title, content, tags_json, is_pinned, is_deleted, deleted_at, created_at, updated_at
                 FROM notes WHERE id = ?1",
                params![id],
                Self::map_note_row,
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if let Some(mut note) = note_opt {
            note.attachments = Self::list_note_attachments_locked(&conn, &note.id)?;
            Ok(Some(note))
        } else {
            Ok(None)
        }
    }

    pub fn list_notes(
        &self,
        query: &str,
        tag: &str,
        include_trash: bool,
    ) -> Result<Vec<NoteItem>, String> {
        let conn = self.conn.lock();
        let deleted_flag = if include_trash { 1 } else { 0 };
        let q_lower = query.trim().to_lowercase();

        let mut stmt = conn
            .prepare(
                "SELECT id, title, content, tags_json, is_pinned, is_deleted, deleted_at, created_at, updated_at
                 FROM notes
                 WHERE is_deleted = ?1
                 ORDER BY is_pinned DESC, updated_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let mut notes: Vec<NoteItem> = stmt
            .query_map(params![deleted_flag], Self::map_note_row)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        if !tag.trim().is_empty() {
            notes.retain(|n| n.tags.iter().any(|t| t == tag));
        }
        for note in &mut notes {
            note.attachments = Self::list_note_attachments_locked(&conn, &note.id)?;
        }
        if !q_lower.is_empty() {
            notes.retain(|n| {
                n.title.to_lowercase().contains(&q_lower)
                    || strip_html_for_search(&n.content)
                        .to_lowercase()
                        .contains(&q_lower)
                    || n.tags.iter().any(|t| t.to_lowercase().contains(&q_lower))
                    || n.attachments
                        .iter()
                        .any(|a| a.file_name.to_lowercase().contains(&q_lower))
            });
        }
        Ok(notes)
    }

    fn map_note_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NoteItem> {
        let tags_raw: String = r.get(3)?;
        let tags: Vec<String> = serde_json::from_str(&tags_raw).unwrap_or_default();
        Ok(NoteItem {
            id: r.get(0)?,
            title: r.get(1)?,
            content: r.get(2)?,
            tags,
            is_pinned: r.get::<_, i32>(4)? != 0,
            is_deleted: r.get::<_, i32>(5)? != 0,
            deleted_at: r.get(6)?,
            attachments: Vec::new(),
            created_at: r.get(7)?,
            updated_at: r.get(8)?,
        })
    }

    fn list_note_attachments_locked(
        conn: &Connection,
        note_id: &str,
    ) -> Result<Vec<NoteAttachment>, String> {
        let mut stmt = conn
            .prepare(
                "SELECT id, note_id, kind, file_name, rel_path, thumb_rel_path, byte_size, duration_ms, created_at
                 FROM note_attachments WHERE note_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![note_id], |r| {
                Ok(NoteAttachment {
                    id: r.get(0)?,
                    note_id: r.get(1)?,
                    kind: r.get(2)?,
                    file_name: r.get(3)?,
                    rel_path: r.get(4)?,
                    thumb_rel_path: r.get(5)?,
                    byte_size: r.get::<_, i64>(6)? as u64,
                    duration_ms: r.get::<_, i64>(7)? as u64,
                    created_at: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn insert_note_attachment(&self, att: &NoteAttachment) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO note_attachments (id, note_id, kind, file_name, rel_path, thumb_rel_path, byte_size, duration_ms, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                att.id,
                att.note_id,
                att.kind,
                att.file_name,
                att.rel_path,
                att.thumb_rel_path,
                att.byte_size as i64,
                att.duration_ms as i64,
                att.created_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE notes SET updated_at = ?1 WHERE id = ?2",
            params![Utc::now().timestamp_millis(), att.note_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_note_attachment(&self, attachment_id: &str) -> Result<Option<NoteAttachment>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, note_id, kind, file_name, rel_path, thumb_rel_path, byte_size, duration_ms, created_at
             FROM note_attachments WHERE id = ?1",
            params![attachment_id],
            |r| {
                Ok(NoteAttachment {
                    id: r.get(0)?,
                    note_id: r.get(1)?,
                    kind: r.get(2)?,
                    file_name: r.get(3)?,
                    rel_path: r.get(4)?,
                    thumb_rel_path: r.get(5)?,
                    byte_size: r.get::<_, i64>(6)? as u64,
                    duration_ms: r.get::<_, i64>(7)? as u64,
                    created_at: r.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn update_note_attachment_image(
        &self,
        attachment_id: &str,
        file_name: &str,
        rel_path: &str,
        thumb_rel_path: &str,
        byte_size: u64,
    ) -> Result<(NoteAttachment, Vec<String>), String> {
        let old_files = {
            let conn = self.conn.lock();
            let prev: Option<(String, String, String, String)> = conn
                .query_row(
                    "SELECT note_id, kind, rel_path, thumb_rel_path FROM note_attachments WHERE id = ?1",
                    params![attachment_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((note_id, kind, old_rel, old_thumb)) = prev else {
                return Err(crate::state::tr("备忘录附件不存在", "Note attachment not found").into());
            };
            if kind != "image" {
                return Err(crate::state::tr("该附件不是图片", "Note attachment is not an image").into());
            }
            conn.execute(
                "UPDATE note_attachments SET file_name = ?1, rel_path = ?2, thumb_rel_path = ?3, byte_size = ?4 WHERE id = ?5",
                params![file_name, rel_path, thumb_rel_path, byte_size as i64, attachment_id],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE notes SET updated_at = ?1 WHERE id = ?2",
                params![Utc::now().timestamp_millis(), note_id],
            )
            .map_err(|e| e.to_string())?;
            let mut files = Vec::new();
            if !old_rel.is_empty() && old_rel != rel_path {
                files.push(old_rel);
            }
            if !old_thumb.is_empty() && old_thumb != thumb_rel_path {
                files.push(old_thumb);
            }
            files
        };
        let att = self
            .get_note_attachment(attachment_id)?
            .ok_or_else(|| crate::state::tr("备忘录附件不存在", "Note attachment not found").to_string())?;
        Ok((att, old_files))
    }

    pub fn delete_note_attachment(&self, attachment_id: &str) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT rel_path, thumb_rel_path FROM note_attachments WHERE id = ?1",
                params![attachment_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        conn.execute(
            "DELETE FROM note_attachments WHERE id = ?1",
            params![attachment_id],
        )
        .map_err(|e| e.to_string())?;

        let mut files = Vec::new();
        if let Some((a, b)) = row {
            if !a.is_empty() {
                files.push(a);
            }
            if !b.is_empty() {
                files.push(b);
            }
        }
        Ok(files)
    }

    pub fn soft_delete_note(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        let now = Utc::now().timestamp_millis();
        conn.execute(
            "UPDATE notes SET is_deleted = 1, deleted_at = ?1 WHERE id = ?2",
            params![now, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn restore_note(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE notes SET is_deleted = 0, deleted_at = NULL WHERE id = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn permanent_delete_note(&self, id: &str) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        let atts = Self::list_note_attachments_locked(&conn, id)?;
        let mut files = Vec::new();
        for a in atts {
            if !a.rel_path.is_empty() {
                files.push(a.rel_path);
            }
            if !a.thumb_rel_path.is_empty() {
                files.push(a.thumb_rel_path);
            }
        }
        conn.execute("DELETE FROM notes WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(files)
    }

    pub fn empty_note_trash(&self) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare("SELECT id FROM notes WHERE is_deleted = 1")
            .map_err(|e| e.to_string())?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        let mut files = Vec::new();
        for id in ids {
            let atts = Self::list_note_attachments_locked(&conn, &id)?;
            for a in atts {
                if !a.rel_path.is_empty() {
                    files.push(a.rel_path);
                }
                if !a.thumb_rel_path.is_empty() {
                    files.push(a.thumb_rel_path);
                }
            }
            conn.execute("DELETE FROM notes WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
        }
        Ok(files)
    }

    // ==================== Reminders ====================

    pub fn upsert_reminder(&self, payload: &UpsertReminderPayload) -> Result<ReminderItem, String> {
        let now = Utc::now().timestamp_millis();
        let id = payload
            .id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        {
            let conn = self.conn.lock();
            conn.execute(
                "INSERT INTO reminders (id, title, description, note_id, trigger_at, repeat_rule, interval_minutes, is_strong_alert, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 'pending', ?8)
                 ON CONFLICT(id) DO UPDATE SET
                   title = excluded.title,
                   description = excluded.description,
                   note_id = excluded.note_id,
                   trigger_at = excluded.trigger_at,
                   repeat_rule = excluded.repeat_rule,
                   interval_minutes = excluded.interval_minutes",
                params![
                    id,
                    payload.title,
                    payload.description,
                    payload.note_id,
                    payload.trigger_at,
                    payload.repeat_rule,
                    payload.interval_minutes,
                    now,
                ],
            )
            .map_err(|e| e.to_string())?;
        }

        self.get_reminder(&id)?
            .ok_or_else(|| crate::state::tr("保存提醒失败", "Failed to save reminder").into())
    }

    pub fn get_reminder(&self, id: &str) -> Result<Option<ReminderItem>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, title, description, note_id, trigger_at, repeat_rule, interval_minutes, is_strong_alert, status, created_at
             FROM reminders WHERE id = ?1",
            params![id],
            Self::map_reminder_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn list_reminders(&self, status: &str) -> Result<Vec<ReminderItem>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, title, description, note_id, trigger_at, repeat_rule, interval_minutes, is_strong_alert, status, created_at
                 FROM reminders
                 WHERE (?1 = 'all' OR status = ?1)
                 ORDER BY trigger_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![status], Self::map_reminder_row)
            .map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn next_pending_reminder_time(&self) -> Result<Option<i64>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT MIN(trigger_at) FROM reminders WHERE status IN ('pending', 'snoozed')",
            [],
            |r| r.get::<_, Option<i64>>(0),
        )
        .map_err(|e| e.to_string())
    }

    pub fn list_due_reminders(&self, now_ms: i64) -> Result<Vec<ReminderItem>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, title, description, note_id, trigger_at, repeat_rule, interval_minutes, is_strong_alert, status, created_at
                 FROM reminders
                 WHERE status IN ('pending', 'snoozed') AND trigger_at <= ?1
                 ORDER BY trigger_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![now_ms], Self::map_reminder_row)
            .map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn update_reminder_schedule(
        &self,
        id: &str,
        next_trigger_at: i64,
        next_status: &str,
    ) -> Result<ReminderItem, String> {
        {
            let conn = self.conn.lock();
            conn.execute(
                "UPDATE reminders SET trigger_at = ?1, status = ?2 WHERE id = ?3",
                params![next_trigger_at, next_status, id],
            )
            .map_err(|e| e.to_string())?;
        }
        self.get_reminder(id)?
            .ok_or_else(|| crate::state::tr("提醒不存在", "Reminder not found").into())
    }

    pub fn delete_reminder(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM reminders WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn map_reminder_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReminderItem> {
        Ok(ReminderItem {
            id: r.get(0)?,
            title: r.get(1)?,
            description: r.get(2)?,
            note_id: r.get(3)?,
            trigger_at: r.get(4)?,
            repeat_rule: r.get(5)?,
            interval_minutes: r.get::<_, i64>(6)? as u32,
            status: r.get(8)?,
            created_at: r.get(9)?,
        })
    }

    // ==================== Media Folders ====================

    pub fn list_media_folders(&self) -> Result<Vec<MediaFolder>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, name, is_pinned, sort_order, created_at, updated_at
                 FROM media_folders
                 ORDER BY is_pinned DESC, sort_order ASC, created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], Self::map_media_folder_row)
            .map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get_media_folder(&self, id: &str) -> Result<Option<MediaFolder>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, name, is_pinned, sort_order, created_at, updated_at
             FROM media_folders WHERE id = ?1",
            params![id],
            Self::map_media_folder_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_media_folder(&self, raw_name: &str) -> Result<MediaFolder, String> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(crate::state::tr("文件夹名称不能为空", "Folder name cannot be empty").into());
        }
        let now = Utc::now().timestamp_millis();
        let id = Uuid::new_v4().to_string();
        let folder = {
            let conn = self.conn.lock();
            let dup: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM media_folders WHERE name = ?1 COLLATE NOCASE)",
                    params![name],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if dup {
                return Err(crate::state::tr("已存在同名文件夹", "A folder with this name already exists").into());
            }
            let max_order: i32 = conn
                .query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) FROM media_folders",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(-1);
            let sort_order = max_order + 1;
            conn.execute(
                "INSERT INTO media_folders (id, name, is_pinned, sort_order, created_at, updated_at)
                 VALUES (?1, ?2, 0, ?3, ?4, ?5)",
                params![id, name, sort_order, now, now],
            )
            .map_err(|e| e.to_string())?;
            MediaFolder {
                id,
                name: name.to_string(),
                is_pinned: false,
                sort_order,
                created_at: now,
                updated_at: now,
            }
        };
        Ok(folder)
    }

    pub fn rename_media_folder(&self, id: &str, raw_name: &str) -> Result<MediaFolder, String> {
        let name = raw_name.trim();
        if name.is_empty() {
            return Err(crate::state::tr("文件夹名称不能为空", "Folder name cannot be empty").into());
        }
        let now = Utc::now().timestamp_millis();
        {
            let conn = self.conn.lock();
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM media_folders WHERE id = ?1)",
                    params![id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !exists {
                return Err(crate::state::tr("文件夹不存在", "Folder not found").into());
            }
            let dup: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM media_folders WHERE name = ?1 COLLATE NOCASE AND id != ?2)",
                    params![name, id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if dup {
                return Err(crate::state::tr("已存在同名文件夹", "A folder with this name already exists").into());
            }
            conn.execute(
                "UPDATE media_folders SET name = ?1, updated_at = ?2 WHERE id = ?3",
                params![name, now, id],
            )
            .map_err(|e| e.to_string())?;
        }
        self.get_media_folder(id)?
            .ok_or_else(|| crate::state::tr("文件夹不存在", "Folder not found").into())
    }

    pub fn toggle_pin_media_folder(&self, id: &str) -> Result<MediaFolder, String> {
        let now = Utc::now().timestamp_millis();
        {
            let conn = self.conn.lock();
            let changed = conn
                .execute(
                    "UPDATE media_folders SET is_pinned = CASE WHEN is_pinned = 0 THEN 1 ELSE 0 END, updated_at = ?1 WHERE id = ?2",
                    params![now, id],
                )
                .map_err(|e| e.to_string())?;
            if changed == 0 {
                return Err(crate::state::tr("文件夹不存在", "Folder not found").into());
            }
        }
        self.get_media_folder(id)?
            .ok_or_else(|| crate::state::tr("文件夹不存在", "Folder not found").into())
    }

    pub fn reorder_media_folders(&self, ordered_ids: &[String]) -> Result<Vec<MediaFolder>, String> {
        let now = Utc::now().timestamp_millis();
        {
            let mut conn = self.conn.lock();
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let existing: Vec<String> = {
                let mut stmt = tx
                    .prepare(
                        "SELECT id FROM media_folders ORDER BY is_pinned DESC, sort_order ASC, created_at ASC",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                rows.filter_map(Result::ok).collect()
            };
            let mut final_order = Vec::with_capacity(existing.len());
            for id in ordered_ids {
                if existing.contains(id) && !final_order.contains(id) {
                    final_order.push(id.clone());
                }
            }
            for id in existing {
                if !final_order.contains(&id) {
                    final_order.push(id);
                }
            }
            for (idx, id) in final_order.iter().enumerate() {
                tx.execute(
                    "UPDATE media_folders SET sort_order = ?1, updated_at = ?2 WHERE id = ?3",
                    params![idx as i32, now, id],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        self.list_media_folders()
    }

    /// Dissolve a folder without deleting any media files; items return to uncategorized (`folder_id = NULL`).
    pub fn delete_media_folder(&self, id: &str) -> Result<usize, String> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let moved = tx
            .execute(
                "UPDATE media_records SET folder_id = NULL WHERE folder_id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM media_folders WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(moved)
    }

    pub fn move_media_records_to_folder(
        &self,
        ids: &[String],
        folder_id: Option<&str>,
    ) -> Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        let target = folder_id.map(str::trim).filter(|s| !s.is_empty());
        let mut conn = self.conn.lock();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        if let Some(fid) = target {
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM media_folders WHERE id = ?1)",
                    params![fid],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !exists {
                return Err(crate::state::tr("目标文件夹不存在", "Target folder not found").into());
            }
        }
        let mut updated = 0usize;
        for id in ids {
            updated += tx
                .execute(
                    "UPDATE media_records SET folder_id = ?1 WHERE id = ?2",
                    params![target, id],
                )
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(updated)
    }

    fn map_media_folder_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MediaFolder> {
        Ok(MediaFolder {
            id: r.get(0)?,
            name: r.get(1)?,
            is_pinned: r.get::<_, i64>(2)? != 0,
            sort_order: r.get::<_, i64>(3)? as i32,
            created_at: r.get(4)?,
            updated_at: r.get(5)?,
        })
    }

    // ==================== Media Library ====================

    pub fn insert_media_record(&self, rec: &MediaRecord) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO media_records (id, kind, title, rel_path, thumb_rel_path, width, height, fps, duration_ms, byte_size, transcript_text, folder_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                rec.id,
                rec.kind,
                rec.title,
                rec.rel_path,
                rec.thumb_rel_path,
                rec.width,
                rec.height,
                rec.fps,
                rec.duration_ms as i64,
                rec.byte_size as i64,
                rec.transcript_text,
                rec.folder_id.as_deref(),
                rec.created_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_media_record_source_key(&self, id: &str, source_key: &str) -> Result<(), String> {
        let key = source_key.trim();
        if key.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE media_records SET source_key = ?2 WHERE id = ?1",
            params![id, key],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn has_media_record_by_source_key(&self, source_key: &str) -> Result<bool, String> {
        let key = source_key.trim();
        if key.is_empty() {
            return Ok(false);
        }
        let conn = self.conn.lock();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM media_records WHERE source_key = ?1 LIMIT 1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(found.is_some())
    }

    pub fn list_media_records(&self, kind: &str, query: &str) -> Result<Vec<MediaRecord>, String> {
        let conn = self.conn.lock();
        let like = format!("%{}%", query.trim());
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, title, rel_path, thumb_rel_path, width, height, fps, duration_ms, byte_size, transcript_text, folder_id, created_at
                 FROM media_records
                 WHERE (?1 = 'all' OR kind = ?1)
                   AND (?2 = '%%' OR title LIKE ?2 OR transcript_text LIKE ?2)
                 ORDER BY created_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![kind, like], Self::map_media_row)
            .map_err(|e| e.to_string())?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn get_media_record(&self, id: &str) -> Result<Option<MediaRecord>, String> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, kind, title, rel_path, thumb_rel_path, width, height, fps, duration_ms, byte_size, transcript_text, folder_id, created_at
             FROM media_records WHERE id = ?1",
            params![id],
            Self::map_media_row,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn rename_media_record(&self, id: &str, raw_title: &str) -> Result<MediaRecord, String> {
        let title = raw_title.trim();
        if title.is_empty() {
            return Err(crate::state::tr("名称不能为空", "Title cannot be empty").into());
        }
        let changed = {
            let conn = self.conn.lock();
            conn.execute(
                "UPDATE media_records SET title = ?2 WHERE id = ?1",
                params![id, title],
            )
            .map_err(|e| e.to_string())?
        };
        if changed == 0 {
            return Err(crate::state::tr("媒体记录不存在", "Media record not found").into());
        }
        self.get_media_record(id)?
            .ok_or_else(|| crate::state::tr("媒体记录不存在", "Media record not found").into())
    }

    pub fn update_media_transcript(&self, id: &str, text: &str) -> Result<MediaRecord, String> {
        {
            let conn = self.conn.lock();
            conn.execute(
                "UPDATE media_records SET transcript_text = ?1 WHERE id = ?2",
                params![text, id],
            )
            .map_err(|e| e.to_string())?;
        }
        self.get_media_record(id)?
            .ok_or_else(|| crate::state::tr("媒体记录不存在", "Media record not found").into())
    }

    pub fn update_media_record_image(
        &self,
        id: &str,
        rel_path: &str,
        thumb_rel_path: &str,
        width: u32,
        height: u32,
        byte_size: u64,
    ) -> Result<(MediaRecord, Vec<String>), String> {
        let old_files = {
            let conn = self.conn.lock();
            let prev: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT kind, rel_path, thumb_rel_path FROM media_records WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some((kind, old_rel, old_thumb)) = prev else {
                return Err(crate::state::tr("媒体记录不存在", "Media record not found").into());
            };
            if kind != "screenshot" {
                return Err(crate::state::tr("该媒体记录不是图片", "Media record is not an image").into());
            }
            conn.execute(
                "UPDATE media_records SET rel_path = ?1, thumb_rel_path = ?2, width = ?3, height = ?4, byte_size = ?5 WHERE id = ?6",
                params![rel_path, thumb_rel_path, width, height, byte_size as i64, id],
            )
            .map_err(|e| e.to_string())?;
            let mut files = Vec::new();
            if !old_rel.is_empty() && old_rel != rel_path {
                files.push(old_rel);
            }
            if !old_thumb.is_empty() && old_thumb != thumb_rel_path {
                files.push(old_thumb);
            }
            files
        };
        let rec = self
            .get_media_record(id)?
            .ok_or_else(|| crate::state::tr("媒体记录不存在", "Media record not found").to_string())?;
        Ok((rec, old_files))
    }

    pub fn delete_media_record(&self, id: &str) -> Result<Vec<String>, String> {
        let rec = self.get_media_record(id)?;
        let conn = self.conn.lock();
        conn.execute("DELETE FROM media_records WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        if let Some(r) = rec {
            if !r.rel_path.is_empty() {
                files.push(r.rel_path);
            }
            if !r.thumb_rel_path.is_empty() {
                files.push(r.thumb_rel_path);
            }
        }
        Ok(files)
    }

    fn map_media_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MediaRecord> {
        Ok(MediaRecord {
            id: r.get(0)?,
            kind: r.get(1)?,
            title: r.get(2)?,
            rel_path: r.get(3)?,
            thumb_rel_path: r.get(4)?,
            width: r.get::<_, i64>(5)? as u32,
            height: r.get::<_, i64>(6)? as u32,
            fps: r.get::<_, i64>(7)? as u32,
            duration_ms: r.get::<_, i64>(8)? as u64,
            byte_size: r.get::<_, i64>(9)? as u64,
            transcript_text: r.get(10)?,
            folder_id: r.get::<_, Option<String>>(11)?,
            created_at: r.get(12)?,
        })
    }

    // ==================== Network Proxy Rules & Filters ====================

    pub fn list_proxy_rule_groups(&self) -> Result<Vec<ProxyRuleGroup>, String> {
        let conn = self.conn.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, name, enabled, sort_order, created_at, updated_at
                 FROM proxy_rule_groups ORDER BY sort_order ASC, created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ProxyRuleGroup {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    enabled: r.get::<_, i32>(2)? != 0,
                    sort_order: r.get(3)?,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn ensure_default_proxy_group(&self) -> Result<Vec<ProxyRuleGroup>, String> {
        let groups = self.list_proxy_rule_groups()?;
        if !groups.is_empty() {
            return Ok(groups);
        }
        let now = Utc::now().timestamp_millis();
        let default_group = ProxyRuleGroup {
            id: "default".into(),
            name: crate::state::tr("默认规则组", "Default Profile").into(),
            enabled: true,
            sort_order: 0,
            created_at: now,
            updated_at: now,
        };
        self.upsert_proxy_rule_group(default_group)?;
        self.list_proxy_rule_groups()
    }

    pub fn upsert_proxy_rule_group(
        &self,
        mut group: ProxyRuleGroup,
    ) -> Result<ProxyRuleGroup, String> {
        let conn = self.conn.lock();
        let now = Utc::now().timestamp_millis();
        if group.id.trim().is_empty() {
            group.id = Uuid::new_v4().to_string();
        }
        if group.created_at <= 0 {
            group.created_at = now;
        }
        group.updated_at = now;
        conn.execute(
            "INSERT INTO proxy_rule_groups (id, name, enabled, sort_order, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               enabled = excluded.enabled,
               sort_order = excluded.sort_order,
               updated_at = excluded.updated_at",
            params![
                group.id,
                group.name,
                group.enabled as i32,
                group.sort_order,
                group.created_at,
                group.updated_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(group)
    }

    pub fn delete_proxy_rule_group(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM proxy_rule_groups WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_proxy_rules(&self, group_id: Option<&str>) -> Result<Vec<ProxyRule>, String> {
        let conn = self.conn.lock();
        let sql = if group_id.is_some() {
            "SELECT id, group_id, name, enabled, sort_order, match_pattern, match_type, methods_json,
                    rule_kind, map_remote_url, rewrite_host, rewrite_cookie, auto_cors, skip_tls_verify,
                    header_ops_json, mock_status, mock_content_type, mock_body, map_local_path, created_at, updated_at, fault_json
             FROM proxy_rules WHERE group_id = ?1 ORDER BY sort_order ASC, created_at ASC"
        } else {
            "SELECT id, group_id, name, enabled, sort_order, match_pattern, match_type, methods_json,
                    rule_kind, map_remote_url, rewrite_host, rewrite_cookie, auto_cors, skip_tls_verify,
                    header_ops_json, mock_status, mock_content_type, mock_body, map_local_path, created_at, updated_at, fault_json
             FROM proxy_rules ORDER BY sort_order ASC, created_at ASC"
        };
        let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ProxyRule> {
            let methods_raw: String = r.get(7)?;
            let header_ops_raw: String = r.get(14)?;
            let fault_raw: String = r.get::<_, Option<String>>(21)?.unwrap_or_default();
            let methods: Vec<String> = serde_json::from_str(&methods_raw).unwrap_or_default();
            let header_ops: Vec<ProxyHeaderOp> =
                serde_json::from_str(&header_ops_raw).unwrap_or_default();
            let fault: Option<crate::models::ProxyRuleFault> = if fault_raw.trim().is_empty() {
                None
            } else {
                serde_json::from_str(&fault_raw).ok()
            };
            Ok(ProxyRule {
                id: r.get(0)?,
                group_id: r.get(1)?,
                name: r.get(2)?,
                enabled: r.get::<_, i32>(3)? != 0,
                sort_order: r.get(4)?,
                match_pattern: r.get(5)?,
                match_type: r.get(6)?,
                methods,
                rule_kind: r.get(8)?,
                map_remote_url: r.get(9)?,
                rewrite_host: r.get::<_, i32>(10)? != 0,
                rewrite_cookie: r.get::<_, i32>(11)? != 0,
                auto_cors: r.get::<_, i32>(12)? != 0,
                skip_tls_verify: r.get::<_, i32>(13)? != 0,
                header_ops,
                mock_status: r.get::<_, i64>(15)?.clamp(100, 599) as u16,
                mock_content_type: r.get(16)?,
                mock_body: r.get(17)?,
                map_local_path: r.get(18)?,
                fault,
                created_at: r.get(19)?,
                updated_at: r.get(20)?,
            })
        };
        let mut out = Vec::new();
        if let Some(gid) = group_id {
            let rows = stmt
                .query_map(params![gid], map_row)
                .map_err(|e| e.to_string())?;
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
        } else {
            let rows = stmt.query_map([], map_row).map_err(|e| e.to_string())?;
            for row in rows {
                out.push(row.map_err(|e| e.to_string())?);
            }
        }
        Ok(out)
    }

    pub fn upsert_proxy_rule(&self, mut rule: ProxyRule) -> Result<ProxyRule, String> {
        let conn = self.conn.lock();
        let now = Utc::now().timestamp_millis();
        if rule.id.trim().is_empty() {
            rule.id = Uuid::new_v4().to_string();
        }
        if rule.created_at <= 0 {
            rule.created_at = now;
        }
        rule.updated_at = now;
        let methods_json = serde_json::to_string(&rule.methods).unwrap_or_else(|_| "[]".into());
        let header_ops_json =
            serde_json::to_string(&rule.header_ops).unwrap_or_else(|_| "[]".into());
        rule.fault = crate::modules::proxy::fault::normalize_rule_fault(rule.fault);
        let fault_json = match &rule.fault {
            Some(f) => serde_json::to_string(f).unwrap_or_default(),
            None => String::new(),
        };
        conn.execute(
            "INSERT INTO proxy_rules (
                id, group_id, name, enabled, sort_order, match_pattern, match_type, methods_json,
                rule_kind, map_remote_url, rewrite_host, rewrite_cookie, auto_cors, skip_tls_verify,
                header_ops_json, mock_status, mock_content_type, mock_body, map_local_path, created_at, updated_at, fault_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)
             ON CONFLICT(id) DO UPDATE SET
               group_id = excluded.group_id,
               name = excluded.name,
               enabled = excluded.enabled,
               sort_order = excluded.sort_order,
               match_pattern = excluded.match_pattern,
               match_type = excluded.match_type,
               methods_json = excluded.methods_json,
               rule_kind = excluded.rule_kind,
               map_remote_url = excluded.map_remote_url,
               rewrite_host = excluded.rewrite_host,
               rewrite_cookie = excluded.rewrite_cookie,
               auto_cors = excluded.auto_cors,
               skip_tls_verify = excluded.skip_tls_verify,
               header_ops_json = excluded.header_ops_json,
               mock_status = excluded.mock_status,
               mock_content_type = excluded.mock_content_type,
               mock_body = excluded.mock_body,
               map_local_path = excluded.map_local_path,
               updated_at = excluded.updated_at,
               fault_json = excluded.fault_json",
            params![
                rule.id,
                rule.group_id,
                rule.name,
                rule.enabled as i32,
                rule.sort_order,
                rule.match_pattern,
                rule.match_type,
                methods_json,
                rule.rule_kind,
                rule.map_remote_url,
                rule.rewrite_host as i32,
                rule.rewrite_cookie as i32,
                rule.auto_cors as i32,
                rule.skip_tls_verify as i32,
                header_ops_json,
                rule.mock_status as i64,
                rule.mock_content_type,
                rule.mock_body,
                rule.map_local_path,
                rule.created_at,
                rule.updated_at,
                fault_json,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(rule)
    }

    pub fn delete_proxy_rule(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM proxy_rules WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_proxy_filter_config(&self) -> Result<ProxyFilterConfig, String> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM proxy_kv WHERE key = 'filter_config'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<ProxyFilterConfig>(&s).ok())
            .unwrap_or_default())
    }

    pub fn save_proxy_filter_config(&self, cfg: &ProxyFilterConfig) -> Result<(), String> {
        let conn = self.conn.lock();
        let json = serde_json::to_string(cfg).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO proxy_kv (key, value_json) VALUES ('filter_config', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_proxy_fault_config(&self) -> Result<crate::models::ProxyFaultConfig, String> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM proxy_kv WHERE key = 'fault_config'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let cfg = raw
            .and_then(|s| serde_json::from_str::<crate::models::ProxyFaultConfig>(&s).ok())
            .unwrap_or_default();
        Ok(crate::modules::proxy::fault::normalize_fault_config(cfg))
    }

    pub fn save_proxy_fault_config(
        &self,
        cfg: &crate::models::ProxyFaultConfig,
    ) -> Result<crate::models::ProxyFaultConfig, String> {
        let normalized = crate::modules::proxy::fault::normalize_fault_config(cfg.clone());
        let json = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO proxy_kv (key, value_json) VALUES ('fault_config', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(normalized)
    }

    /// Always reset global fault injection to disabled on app startup so forgotten rules
    /// never leave users wondering why their requests hang or fail.
    pub fn reset_proxy_fault_enabled(&self) {
        if let Ok(mut cfg) = self.get_proxy_fault_config() {
            if cfg.enabled {
                cfg.enabled = false;
                let _ = self.save_proxy_fault_config(&cfg);
            }
        }
    }
}

/// Strip HTML comments/tags & decode common entities so rich-note search only matches visible text.
fn strip_html_for_search(raw: &str) -> String {
    if !raw.contains('<') && !raw.contains('&') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        if bytes[i] == b'<' {
            // Skip HTML comments <!-- ... -->
            if raw[i..].starts_with("<!--") {
                if let Some(end_rel) = raw[i + 4..].find("-->") {
                    i += 4 + end_rel + 3;
                    continue;
                }
            }
            if let Some(close_rel) = raw[i + 1..].find('>') {
                let tag_body = raw[i + 1..i + 1 + close_rel].trim();
                let lower_prefix = tag_body
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    lower_prefix.as_str(),
                    "div" | "p" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "blockquote" | "pre" | "hr"
                ) && !out.ends_with(' ')
                {
                    out.push(' ');
                }
                i += close_rel + 2;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        if ch != '\u{200B}' {
            out.push(ch);
        }
        i += ch.len_utf8();
    }

    if out.contains('&') {
        out.replace("&nbsp;", " ")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{strip_html_for_search, Database};
    use crate::models::{ClipboardItem, MediaRecord, NoteAttachment, UpsertNotePayload};

    #[test]
    fn strips_rich_note_html_without_matching_tags_or_breaking_inline_words() {
        let html = r#"<!--mb-rich--><div class="mb-todo" style="color: red"><span>重要</span><strong>会议</strong></div><div>下午 3 点 &amp; 评审</div>"#;
        let plain = strip_html_for_search(html);
        assert!(plain.contains("重要会议"));
        assert!(plain.contains("下午 3 点 & 评审"));
        assert!(!plain.contains("mb-rich"));
        assert!(!plain.contains("style"));
        assert!(!plain.contains("div"));
    }

    #[test]
    fn clipboard_preview_matches_full_text_and_keeps_original_for_copy() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let text = format!("{}needle", "长🦀".repeat(100));
        db.conn.lock().execute(
            "INSERT INTO clipboard_items (id, kind, content_text, created_at) VALUES ('id', 'text', ?1, 1)",
            [&text],
        ).unwrap();
        let preview = db.list_clipboard_items("needle", "all", true).unwrap();
        assert_eq!(preview[0].content_text, "长🦀".repeat(80));
        assert!(db.toggle_pin_clipboard_item("id").unwrap());
        assert_eq!(db.get_clipboard_item("id").unwrap().unwrap().content_text, text);
        assert!(!db.toggle_pin_clipboard_item("id").unwrap());
        assert_eq!(db.list_clipboard_items("", "text", false).unwrap()[0].content_text, text);
        assert!(db.toggle_pin_clipboard_item("missing").is_err());
    }

    #[test]
    fn updates_image_records_and_returns_old_files() {
        let dir = std::env::temp_dir().join(format!("mortisbox_db_img_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir.join("test.db")).unwrap();

        let cb = ClipboardItem {
            id: "cb1".into(),
            kind: "image".into(),
            content_text: "100 × 80 px".into(),
            file_rel_path: "clipboard/old.png".into(),
            thumb_rel_path: "thumbs/cb-old.png".into(),
            byte_size: 100,
            is_pinned: true,
            source_app: "Demo".into(),
            created_at: 1000,
            detected_url: None,
        };
        db.insert_clipboard_item(&cb, 20).unwrap();
        let (cb_upd, cb_old) = db
            .update_clipboard_item_image("cb1", "50 × 40 px", "clipboard/new.png", "thumbs/cb-new.png", 55)
            .unwrap();
        assert_eq!(cb_upd.file_rel_path, "clipboard/new.png");
        assert_eq!(cb_upd.content_text, "50 × 40 px");
        assert!(cb_upd.is_pinned);
        assert_eq!(cb_old, vec!["clipboard/old.png", "thumbs/cb-old.png"]);

        let media = MediaRecord {
            id: "m1".into(),
            kind: "screenshot".into(),
            title: "shot".into(),
            rel_path: "screenshots/old.png".into(),
            thumb_rel_path: "thumbs/m-old.png".into(),
            width: 200,
            height: 100,
            fps: 0,
            duration_ms: 0,
            byte_size: 200,
            transcript_text: String::new(),
            folder_id: None,
            created_at: 1000,
        };
        db.insert_media_record(&media).unwrap();
        let (m_upd, m_old) = db
            .update_media_record_image("m1", "screenshots/new.png", "thumbs/m-new.png", 120, 60, 88)
            .unwrap();
        assert_eq!(m_upd.width, 120);
        assert_eq!(m_upd.height, 60);
        assert_eq!(m_upd.rel_path, "screenshots/new.png");
        assert_eq!(m_old, vec!["screenshots/old.png", "thumbs/m-old.png"]);

        let note = db
            .upsert_note(&UpsertNotePayload {
                id: Some("n1".into()),
                title: "t".into(),
                content: "c".into(),
                tags: vec![],
                is_pinned: false,
            })
            .unwrap();
        let att = NoteAttachment {
            id: "a1".into(),
            note_id: note.id.clone(),
            kind: "image".into(),
            file_name: "photo.jpg".into(),
            rel_path: "notes/n1/old.jpg".into(),
            thumb_rel_path: "thumbs/a-old.png".into(),
            byte_size: 300,
            duration_ms: 0,
            created_at: 1000,
        };
        db.insert_note_attachment(&att).unwrap();
        let (a_upd, a_old) = db
            .update_note_attachment_image("a1", "photo.png", "notes/n1/new.png", "thumbs/a-new.png", 150)
            .unwrap();
        assert_eq!(a_upd.file_name, "photo.png");
        assert_eq!(a_upd.rel_path, "notes/n1/new.png");
        assert_eq!(a_old, vec!["notes/n1/old.jpg", "thumbs/a-old.png"]);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_folders_crud_pin_reorder_move_and_safe_delete() {
        let dir = std::env::temp_dir().join(format!("mortisbox_db_folders_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir.join("test.db")).unwrap();

        let f1 = db.create_media_folder("Work").unwrap();
        let f2 = db.create_media_folder("Bugs").unwrap();
        assert!(db.create_media_folder("work").is_err());
        assert!(db.create_media_folder("   ").is_err());

        let renamed = db.rename_media_folder(&f2.id, "Bug Repro").unwrap();
        assert_eq!(renamed.name, "Bug Repro");
        assert!(db.rename_media_folder(&f2.id, "WORK").is_err());

        let pinned = db.toggle_pin_media_folder(&f2.id).unwrap();
        assert!(pinned.is_pinned);
        let listed = db.list_media_folders().unwrap();
        assert_eq!(listed[0].id, f2.id);

        let reordered = db.reorder_media_folders(&[f2.id.clone(), f1.id.clone()]).unwrap();
        assert_eq!(reordered[0].id, f2.id);

        let m1 = MediaRecord {
            id: "m1".into(),
            kind: "screenshot".into(),
            title: "s1".into(),
            rel_path: "screenshots/s1.png".into(),
            thumb_rel_path: String::new(),
            width: 100,
            height: 100,
            fps: 0,
            duration_ms: 0,
            byte_size: 100,
            transcript_text: String::new(),
            folder_id: None,
            created_at: 1000,
        };
        db.insert_media_record(&m1).unwrap();
        let moved = db
            .move_media_records_to_folder(&["m1".into()], Some(&f1.id))
            .unwrap();
        assert_eq!(moved, 1);
        assert_eq!(
            db.get_media_record("m1").unwrap().unwrap().folder_id,
            Some(f1.id.clone())
        );

        let dissolved = db.delete_media_folder(&f1.id).unwrap();
        assert_eq!(dissolved, 1);
        // Media record must remain intact with folder_id cleared back to None
        assert_eq!(db.get_media_record("m1").unwrap().unwrap().folder_id, None);
        assert_eq!(db.list_media_folders().unwrap().len(), 1);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
