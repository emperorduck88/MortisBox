use crate::models::{ReminderItem, UpsertReminderPayload};
use crate::state::AppState;
use chrono::{Datelike, Local, Months, TimeZone, Utc};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub fn start_reminder_scheduler(app: AppHandle) {
    let notify = app.state::<AppState>().reminder_notify.clone();
    let wake_notify = notify.clone();
    crate::platform::start_system_wake_listener(move || {
        wake_notify.notify_one();
    });

    tauri::async_runtime::spawn(async move {
        loop {
            // 1. Fire any currently due or missed (post-sleep) reminders immediately
            check_due_reminders(&app).await;

            // 2. Sleep precisely until the next scheduled reminder (zero periodic polling;
            //    system sleep/wake and clock-change events wake us immediately via `notify`).
            let next_wait: Option<Duration> = {
                let state = app.state::<AppState>();
                let now = Utc::now().timestamp_millis();
                match state.db().next_pending_reminder_time() {
                    Ok(Some(next_ts)) => {
                        let diff_ms = (next_ts - now).max(50) as u64;
                        Some(Duration::from_millis(diff_ms))
                    }
                    _ => None,
                }
            };

            match next_wait {
                Some(wait_dur) => {
                    tokio::select! {
                        _ = tokio::time::sleep(wait_dur) => {}
                        _ = notify.notified() => {}
                    }
                }
                None => {
                    notify.notified().await;
                }
            }
        }
    });
}

async fn check_due_reminders(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.settings.read().modules.reminders {
        return;
    }

    let now = Utc::now().timestamp_millis();
    let Ok(due_list) = state.db().list_due_reminders(now) else {
        return;
    };

    let mut opened_this_tick = 0usize;
    for item in due_list {
        // Advance recurring reminders or mark one-off as done BEFORE opening the popup
        // so dismissing the alert ("Got it") never races with DB state or kills recurring schedules.
        if let Some(next_ts) = compute_next_trigger(&item, now) {
            let _ = state
                .db()
                .update_reminder_schedule(&item.id, next_ts, "pending");
        } else {
            let _ = state
                .db()
                .update_reminder_schedule(&item.id, item.trigger_at, "done");
        }
        let _ = app.emit("reminders-updated", ());

        // Always open our custom top-right strong alert popup card (capped to prevent popup storm after long sleep)
        if opened_this_tick < 4 {
            open_strong_alert_window(app, &item);
            opened_this_tick += 1;
        }
    }
}

fn open_strong_alert_window(app: &AppHandle, item: &ReminderItem) {
    let label = format!("reminder-alert-{}", &item.id[..8.min(item.id.len())]);
    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return;
    }

    let win_w = 360.0;
    let win_h = 190.0;
    let margin_right = 18.0;
    let margin_top = if cfg!(target_os = "macos") { 42.0 } else { 18.0 };

    // Cascade vertically if multiple alert cards are currently visible, clamped strictly inside screen height
    let open_alerts = app
        .webview_windows()
        .keys()
        .filter(|k| k.starts_with("reminder-alert-"))
        .count();
    if open_alerts >= 4 {
        return;
    }

    let (pos_x, pos_y) = if let Ok(Some(mon)) = app.primary_monitor() {
        let sf = mon.scale_factor().max(1.0);
        let screen_x = (mon.position().x as f64) / sf;
        let screen_y = (mon.position().y as f64) / sf;
        let screen_w = (mon.size().width as f64) / sf;
        let screen_h = (mon.size().height as f64) / sf;
        let x = (screen_x + screen_w - win_w - margin_right).max(screen_x + 12.0);
        let raw_y = screen_y + margin_top + ((open_alerts as f64) * (win_h + 10.0));
        let max_y = (screen_y + screen_h - win_h - 48.0).max(screen_y + margin_top);
        let y = raw_y.min(max_y);
        (x, y)
    } else {
        (1000.0, margin_top)
    };

    let query = format!(
        "index.html?window=reminder-alert&reminderId={}&title={}&description={}",
        url_encode(&item.id),
        url_encode(&item.title),
        url_encode(&item.description),
    );
    if let Ok(win) = WebviewWindowBuilder::new(app, label, WebviewUrl::App(query.into()))
        .title(crate::state::tr("MortisBox 提醒", "MortisBox Reminder"))
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(win_w, win_h)
        .position(pos_x, pos_y)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()
    {
        crate::platform::show_window_no_activate(&win);
    }
}

fn compute_next_trigger(item: &ReminderItem, now_ms: i64) -> Option<i64> {
    let base = item.trigger_at.max(now_ms);
    // Use `.earliest()` so DST fall-back ambiguous hours never drop recurring reminders
    let dt = Local.timestamp_millis_opt(base).earliest()?;
    match item.repeat_rule.as_str() {
        "daily" => Some((dt + chrono::Duration::days(1)).timestamp_millis()),
        "workday" => {
            let mut next = dt + chrono::Duration::days(1);
            while matches!(next.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
                next += chrono::Duration::days(1);
            }
            Some(next.timestamp_millis())
        }
        "weekly" => Some((dt + chrono::Duration::weeks(1)).timestamp_millis()),
        "monthly" => dt
            .checked_add_months(Months::new(1))
            .map(|next| next.timestamp_millis())
            .or_else(|| Some((dt + chrono::Duration::days(30)).timestamp_millis())),
        "interval" => {
            let mins = item.interval_minutes.max(1) as i64;
            Some(base + mins * 60_000)
        }
        _ => None,
    }
}

pub(crate) fn url_encode(input: &str) -> String {
    input
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{:02X}", b),
        })
        .collect()
}

#[tauri::command]
pub fn list_reminders(
    state: tauri::State<'_, AppState>,
    status: String,
) -> Result<Vec<ReminderItem>, String> {
    state.db().list_reminders(&status)
}

#[tauri::command]
pub fn upsert_reminder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    payload: UpsertReminderPayload,
) -> Result<ReminderItem, String> {
    let item = state.db().upsert_reminder(&payload)?;
    state.reminder_notify.notify_one();
    let _ = app.emit("reminders-updated", ());
    Ok(item)
}

#[tauri::command]
pub fn snooze_reminder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    minutes: u32,
) -> Result<ReminderItem, String> {
    let next_ts = Utc::now().timestamp_millis() + (minutes.max(1) as i64) * 60_000;
    let updated = state
        .db()
        .update_reminder_schedule(&id, next_ts, "snoozed")?;
    state.reminder_notify.notify_one();
    let _ = app.emit("reminders-updated", ());
    Ok(updated)
}

#[tauri::command]
pub fn complete_reminder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<ReminderItem, String> {
    let existing = state
        .db()
        .get_reminder(&id)?
        .ok_or_else(|| crate::state::tr("提醒不存在", "Reminder not found").to_string())?;
    let updated = state
        .db()
        .update_reminder_schedule(&id, existing.trigger_at, "done")?;
    state.reminder_notify.notify_one();
    let _ = app.emit("reminders-updated", ());
    Ok(updated)
}

#[tauri::command]
pub fn delete_reminder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.db().delete_reminder(&id)?;
    state.reminder_notify.notify_one();
    let _ = app.emit("reminders-updated", ());
    Ok(())
}
