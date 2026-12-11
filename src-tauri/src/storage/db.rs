use crate::models::{
    ClipboardItem, MediaRecord, NoteAttachment, NoteItem, ReminderItem, UpsertNotePayload,
    UpsertReminderPayload,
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
            "#,
        )
        .map_err(|e| e.to_string())?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    // ==================== Clipboard (1..=50 FIFO) ====================

    pub fn insert_clipboard_item(
        &self,
        item: &ClipboardItem,
        max_items: u32,
    ) -> Result<Vec<String>, String> {
        let conn = self.conn.lock();
        let limit = max_items.clamp(1, 50) as i64;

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
        Self::evict_clipboard_overflow_locked(&conn, max_items.clamp(1, 50) as i64)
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
    ) -> Result<Vec<ClipboardItem>, String> {
        let conn = self.conn.lock();
        let like = format!("%{}%", query.trim());
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, content_text, file_rel_path, thumb_rel_path, byte_size, is_pinned, source_app, created_at
                 FROM clipboard_items
                 WHERE (?1 = 'all' OR kind = ?1)
                   AND (?2 = '%%' OR content_text LIKE ?2 OR source_app LIKE ?2 OR file_rel_path LIKE ?2)
                 ORDER BY is_pinned DESC, created_at DESC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![kind, like], |r| {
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

    pub fn toggle_pin_clipboard_item(&self, id: &str) -> Result<ClipboardItem, String> {
        {
            let conn = self.conn.lock();
            conn.execute(
                "UPDATE clipboard_items SET is_pinned = CASE WHEN is_pinned = 0 THEN 1 ELSE 0 END WHERE id = ?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
        }
        self.get_clipboard_item(id)?
            .ok_or_else(|| crate::state::tr("剪贴板记录不存在", "Clipboard item not found").into())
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

    // ==================== Media Library ====================

    pub fn insert_media_record(&self, rec: &MediaRecord) -> Result<(), String> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO media_records (id, kind, title, rel_path, thumb_rel_path, width, height, fps, duration_ms, byte_size, transcript_text, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
                rec.created_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_media_records(&self, kind: &str, query: &str) -> Result<Vec<MediaRecord>, String> {
        let conn = self.conn.lock();
        let like = format!("%{}%", query.trim());
        let mut stmt = conn
            .prepare(
                "SELECT id, kind, title, rel_path, thumb_rel_path, width, height, fps, duration_ms, byte_size, transcript_text, created_at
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
            "SELECT id, kind, title, rel_path, thumb_rel_path, width, height, fps, duration_ms, byte_size, transcript_text, created_at
             FROM media_records WHERE id = ?1",
            params![id],
            Self::map_media_row,
        )
        .optional()
        .map_err(|e| e.to_string())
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
            created_at: r.get(11)?,
        })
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
    use super::strip_html_for_search;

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
}
