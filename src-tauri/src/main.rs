#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use futures_util::{SinkExt, StreamExt};
use nico_server::{Comment, CommentInput, Control, ServerEvent, SessionInfo};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size};
#[cfg(any(target_os = "macos", test))]
use tauri::{LogicalPosition, LogicalSize};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    server_url: String,
    session_id: String,
    local: bool,
    port: u16,
    monitor: String,
    scale: f64,
    opacity: f64,
    qr_visible: bool,
    qr_corner: String,
    display_mode: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            server_url: "https://nico-slide.xpa.dev".into(),
            session_id: String::new(),
            local: false,
            port: 3000,
            monitor: String::new(),
            scale: 1.0,
            opacity: 1.0,
            qr_visible: true,
            qr_corner: "bottom-right".into(),
            display_mode: "comments".into(),
        }
    }
}
#[derive(Clone, Default, Serialize)]
struct Connection {
    connected: bool,
    accepting: bool,
    participant_url: String,
    message: String,
}
#[derive(Clone, Serialize)]
struct Snapshot {
    settings: Settings,
    connection: Connection,
    visible: bool,
    shortcut_available: bool,
}
#[derive(Serialize)]
struct MonitorInfo {
    id: String,
    name: String,
    width: u32,
    height: u32,
    scale: f64,
}
type BackgroundJobs = (
    Option<tokio::task::JoinHandle<()>>,
    Option<tokio::task::JoinHandle<()>>,
);
struct Runtime {
    session_access: Mutex<Option<SessionInfo>>,
    settings: Mutex<Settings>,
    connection: Mutex<Connection>,
    visible: AtomicBool,
    shortcut_available: AtomicBool,
    sender: Mutex<Option<mpsc::Sender<Control>>>,
    jobs: tokio::sync::Mutex<BackgroundJobs>,
}
fn snapshot_of(app: &tauri::AppHandle) -> Snapshot {
    let s = app.state::<Runtime>();
    let value = Snapshot {
        settings: s.settings.lock().unwrap().clone(),
        connection: s.connection.lock().unwrap().clone(),
        visible: s.visible.load(Ordering::SeqCst),
        shortcut_available: s.shortcut_available.load(Ordering::SeqCst),
    };
    value
}
fn broadcast(app: &tauri::AppHandle) {
    let _ = app.emit("state", snapshot_of(app));
}
#[tauri::command]
fn snapshot(app: tauri::AppHandle) -> Snapshot {
    snapshot_of(&app)
}
#[cfg(not(target_os = "macos"))]
fn monitor_id(m: &tauri::Monitor, index: usize) -> String {
    m.name()
        .cloned()
        .unwrap_or_else(|| format!("monitor-{index}"))
}
#[cfg(target_os = "macos")]
fn native_display_ids() -> Result<Vec<u32>, String> {
    use core_graphics::display::CGGetActiveDisplayList;

    let mut count = 0;
    let status = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) };
    if status != 0 {
        return Err(format!("モニター情報を取得できませんでした ({status})。"));
    }
    let mut ids = vec![0; count as usize];
    let status = unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &mut count) };
    if status != 0 {
        return Err(format!("モニター情報を取得できませんでした ({status})。"));
    }
    ids.truncate(count as usize);
    Ok(ids)
}
#[cfg(target_os = "macos")]
fn display_uuid(display_id: u32) -> Result<String, String> {
    use core_foundation::{base::TCFType, uuid::CFUUID};

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGDisplayCreateUUIDFromDisplayID(display: u32) -> core_foundation::uuid::CFUUIDRef;
    }

    let raw = unsafe { CGDisplayCreateUUIDFromDisplayID(display_id) };
    if raw.is_null() {
        return Err("モニターの識別情報を取得できませんでした。".into());
    }
    let uuid = unsafe { CFUUID::wrap_under_create_rule(raw) };
    let bytes = unsafe { core_foundation::uuid::CFUUIDGetUUIDBytes(uuid.as_concrete_TypeRef()) };
    Ok(format!(
        "cg-display:{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes.byte0,
        bytes.byte1,
        bytes.byte2,
        bytes.byte3,
        bytes.byte4,
        bytes.byte5,
        bytes.byte6,
        bytes.byte7,
        bytes.byte8,
        bytes.byte9,
        bytes.byte10,
        bytes.byte11,
        bytes.byte12,
        bytes.byte13,
        bytes.byte14,
        bytes.byte15,
    ))
}
fn canonical_monitor_ids(
    before: &[u32],
    after: &[u32],
    expected_count: usize,
    uuids: Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    if before != after || before.len() != expected_count {
        return Err("モニター構成が変更されました。もう一度お試しください。".into());
    }
    let ids = uuids?;
    if ids.len() != expected_count {
        return Err("モニター情報の対応付けに失敗しました。".into());
    }
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    if unique.len() != ids.len() {
        return Err("モニターの識別情報が重複しています。".into());
    }
    Ok(ids)
}
fn monitor_labels(names: Vec<String>) -> Vec<String> {
    let mut totals = std::collections::HashMap::new();
    for name in &names {
        *totals.entry(name.clone()).or_insert(0usize) += 1;
    }
    let mut ordinals = std::collections::HashMap::new();
    names
        .into_iter()
        .map(|name| {
            if totals[name.as_str()] == 1 {
                name
            } else {
                let ordinal = ordinals.entry(name.clone()).or_insert(0usize);
                *ordinal += 1;
                format!("{name} ({ordinal})")
            }
        })
        .collect()
}
fn selected_monitor_index(ids: &[String], selected_id: &str) -> Option<usize> {
    ids.iter().position(|id| id == selected_id)
}
#[cfg(target_os = "macos")]
fn available_monitors_with_ids(
    app: &tauri::AppHandle,
) -> Result<(Vec<tauri::Monitor>, Vec<String>), String> {
    let before = native_display_ids()?;
    let monitors = app.available_monitors().map_err(|e| e.to_string())?;
    let after = native_display_ids()?;
    let uuids = before.iter().copied().map(display_uuid).collect();
    let ids = canonical_monitor_ids(&before, &after, monitors.len(), uuids)?;
    Ok((monitors, ids))
}
#[cfg(not(target_os = "macos"))]
fn available_monitors_with_ids(
    app: &tauri::AppHandle,
) -> Result<(Vec<tauri::Monitor>, Vec<String>), String> {
    let monitors = app.available_monitors().map_err(|e| e.to_string())?;
    let ids = monitors
        .iter()
        .enumerate()
        .map(|(index, monitor)| monitor_id(monitor, index))
        .collect();
    Ok((monitors, ids))
}
#[tauri::command]
fn monitors(app: tauri::AppHandle) -> Result<Vec<MonitorInfo>, String> {
    let (monitors, ids) = available_monitors_with_ids(&app)?;
    let names = monitor_labels(
        monitors
            .iter()
            .enumerate()
            .map(|(i, m)| {
                m.name()
                    .cloned()
                    .unwrap_or_else(|| format!("画面 {}", i + 1))
            })
            .collect(),
    );
    Ok(monitors
        .iter()
        .zip(ids)
        .zip(names)
        .map(|((m, id), name)| MonitorInfo {
            id,
            name,
            width: m.size().width,
            height: m.size().height,
            scale: m.scale_factor(),
        })
        .collect())
}
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq)]
struct LogicalPlacement {
    current_position: Option<LogicalPosition<f64>>,
    current_size: Option<LogicalSize<f64>>,
    target_position: LogicalPosition<f64>,
    target_size: LogicalSize<f64>,
}
#[cfg(any(target_os = "macos", test))]
fn logical_placement(
    current_position: Option<PhysicalPosition<i32>>,
    current_size: Option<PhysicalSize<u32>>,
    current_scale_factor: f64,
    target_position: PhysicalPosition<i32>,
    target_size: PhysicalSize<u32>,
    target_scale_factor: f64,
) -> LogicalPlacement {
    LogicalPlacement {
        current_position: current_position
            .map(|position| position.to_logical(current_scale_factor)),
        current_size: current_size.map(|size| size.to_logical(current_scale_factor)),
        target_position: target_position.to_logical(target_scale_factor),
        target_size: target_size.to_logical(target_scale_factor),
    }
}

fn overlay_placement(
    current_position: Option<PhysicalPosition<i32>>,
    current_size: Option<PhysicalSize<u32>>,
    current_scale_factor: f64,
    target_position: PhysicalPosition<i32>,
    target_size: PhysicalSize<u32>,
    target_scale_factor: f64,
) -> (Option<Position>, Option<Size>) {
    #[cfg(target_os = "macos")]
    {
        // AppKit uses points. Convert each monitor with its own backing scale.
        let geometry = logical_placement(
            current_position,
            current_size,
            current_scale_factor,
            target_position,
            target_size,
            target_scale_factor,
        );
        (
            (geometry.current_position != Some(geometry.target_position))
                .then_some(geometry.target_position.into()),
            (geometry.current_size != Some(geometry.target_size))
                .then_some(geometry.target_size.into()),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Windows uses physical desktop coordinates. Logical arguments would be
        // multiplied by the window's current DPI, which can still be the OLD
        // monitor's DPI while moving. Physical arguments also preserve negative
        // origins and remain correct when a pending DPI change resizes the window.
        let _ = (current_scale_factor, target_scale_factor);
        (
            (current_position != Some(target_position)).then_some(target_position.into()),
            (current_size != Some(target_size)).then_some(target_size.into()),
        )
    }
}
fn place_overlay(app: &tauri::AppHandle) -> Result<(), String> {
    let id = app
        .state::<Runtime>()
        .settings
        .lock()
        .unwrap()
        .monitor
        .clone();
    let (monitors, ids) = available_monitors_with_ids(app)?;
    let m = selected_monitor_index(&ids, &id)
        .and_then(|index| monitors.get(index))
        .ok_or("表示先のモニターを選択してください。")?;
    let w = app
        .get_webview_window("overlay")
        .ok_or("表示ウィンドウがありません。")?;
    let current_scale_factor = w.scale_factor().map_err(|e| e.to_string())?;
    let (position, size) = overlay_placement(
        w.outer_position().ok(),
        w.inner_size().ok(),
        current_scale_factor,
        *m.position(),
        *m.size(),
        m.scale_factor(),
    );
    if let Some(position) = position {
        w.set_position(position).map_err(|e| e.to_string())?;
    }
    if let Some(size) = size {
        w.set_size(size).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joining_requires_an_id_and_remote_mode_but_creation_does_not() {
        let mut settings = Settings::default();
        assert!(validate_join_settings(&settings, Some("key")).is_err());
        assert!(validate_join_settings(&settings, None).is_ok());
        settings.session_id = "conference".into();
        assert!(validate_join_settings(&settings, Some("key")).is_ok());
        settings.local = true;
        assert!(validate_join_settings(&settings, Some("key")).is_err());
        assert!(validate_join_settings(&settings, None).is_ok());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_monitor_moves_use_exact_pixels_at_every_dpi() {
        for current_scale in [1.0, 1.25, 1.5, 2.0] {
            for target_scale in [1.0, 1.25, 1.5, 2.0] {
                for origin in [(1920, 0), (-3840, -2160), (0, 1080)] {
                    let target_position = PhysicalPosition::new(origin.0, origin.1);
                    let target_size = PhysicalSize::new(3840, 2160);
                    let (position, size) = overlay_placement(
                        Some(PhysicalPosition::new(0, 0)),
                        Some(PhysicalSize::new(1920, 1080)),
                        current_scale,
                        target_position,
                        target_size,
                        target_scale,
                    );
                    // Model Tao's conversion before and after WM_DPICHANGED.
                    // Passing logical coordinates regresses this assertion.
                    for window_scale in [current_scale, target_scale] {
                        assert_eq!(
                            position.unwrap().to_physical::<i32>(window_scale),
                            target_position
                        );
                        assert_eq!(size.unwrap().to_physical::<u32>(window_scale), target_size);
                    }
                    assert_eq!(
                        overlay_placement(
                            Some(target_position),
                            Some(target_size),
                            target_scale,
                            target_position,
                            target_size,
                            target_scale,
                        ),
                        (None, None)
                    );
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reapplies_bounds_after_dpi_resize() {
        let position = PhysicalPosition::new(-2560, 0);
        let size = PhysicalSize::new(2560, 1440);
        assert_eq!(
            overlay_placement(
                Some(position),
                Some(PhysicalSize::new(3840, 2160)),
                1.5,
                position,
                size,
                1.5,
            ),
            (None, Some(Size::Physical(size)))
        );
        assert_eq!(
            overlay_placement(None, None, 1.0, position, size, 1.5),
            (
                Some(Position::Physical(position)),
                Some(Size::Physical(size))
            )
        );
    }

    #[test]
    fn canonical_ids_select_same_named_monitors_independently() {
        let ids = vec![
            "cg-display:11111111-1111-1111-1111-111111111111".into(),
            "cg-display:22222222-2222-2222-2222-222222222222".into(),
        ];

        assert_eq!(selected_monitor_index(&ids, &ids[0]), Some(0));
        assert_eq!(selected_monitor_index(&ids, &ids[1]), Some(1));
    }

    #[test]
    fn legacy_name_only_selection_is_rejected() {
        let ids = vec!["cg-display:11111111-1111-1111-1111-111111111111".into()];

        assert_eq!(selected_monitor_index(&ids, "Studio Display"), None);
    }

    #[test]
    fn duplicate_monitor_names_get_connection_local_ordinals() {
        assert_eq!(
            monitor_labels(vec![
                "Studio Display".into(),
                "Built-in Retina Display".into(),
                "Studio Display".into(),
            ]),
            vec![
                "Studio Display (1)",
                "Built-in Retina Display",
                "Studio Display (2)",
            ]
        );
    }

    #[test]
    fn canonical_ids_reject_count_mismatch() {
        let result = canonical_monitor_ids(
            &[1, 2],
            &[1, 2],
            1,
            Ok(vec!["cg-display:a".into(), "cg-display:b".into()]),
        );

        assert!(result.is_err());
    }

    #[test]
    fn canonical_ids_reject_same_count_reorder_or_replacement() {
        let reordered = canonical_monitor_ids(
            &[1, 2],
            &[2, 1],
            2,
            Ok(vec!["cg-display:a".into(), "cg-display:b".into()]),
        );
        let replaced = canonical_monitor_ids(
            &[1, 2],
            &[1, 3],
            2,
            Ok(vec!["cg-display:a".into(), "cg-display:c".into()]),
        );

        assert!(reordered.is_err());
        assert!(replaced.is_err());
    }

    #[test]
    fn canonical_ids_reject_duplicate_uuids() {
        let result = canonical_monitor_ids(
            &[1, 2],
            &[1, 2],
            2,
            Ok(vec!["cg-display:a".into(), "cg-display:a".into()]),
        );

        assert!(result.is_err());
    }

    #[test]
    fn canonical_ids_reject_uuid_conversion_failure() {
        let result = canonical_monitor_ids(&[1], &[1], 1, Err("uuid conversion failed".into()));

        assert!(result.is_err());
    }

    #[test]
    fn geometry_from_retina_to_standard_display() {
        let geometry = logical_placement(
            Some(PhysicalPosition::new(200, 100)),
            Some(PhysicalSize::new(3024, 1964)),
            2.0,
            PhysicalPosition::new(3024, 0),
            PhysicalSize::new(1920, 1080),
            1.0,
        );

        assert_eq!(
            geometry.current_position,
            Some(LogicalPosition::new(100.0, 50.0))
        );
        assert_eq!(geometry.current_size, Some(LogicalSize::new(1512.0, 982.0)));
        assert_eq!(geometry.target_position, LogicalPosition::new(3024.0, 0.0));
        assert_eq!(geometry.target_size, LogicalSize::new(1920.0, 1080.0));

        let competing_current_scale = logical_placement(
            Some(PhysicalPosition::new(200, 100)),
            Some(PhysicalSize::new(3024, 1964)),
            1.0,
            PhysicalPosition::new(3024, 0),
            PhysicalSize::new(1920, 1080),
            1.0,
        );
        assert_eq!(
            geometry.target_position,
            competing_current_scale.target_position
        );
        assert_eq!(geometry.target_size, competing_current_scale.target_size);
        assert_ne!(
            geometry.current_position,
            competing_current_scale.current_position
        );
        assert_ne!(geometry.current_size, competing_current_scale.current_size);
    }

    #[test]
    fn geometry_from_standard_to_retina_display() {
        let geometry = logical_placement(
            Some(PhysicalPosition::new(100, 50)),
            Some(PhysicalSize::new(1920, 1080)),
            1.0,
            PhysicalPosition::new(1920, 0),
            PhysicalSize::new(3024, 1964),
            2.0,
        );

        assert_eq!(
            geometry.current_position,
            Some(LogicalPosition::new(100.0, 50.0))
        );
        assert_eq!(
            geometry.current_size,
            Some(LogicalSize::new(1920.0, 1080.0))
        );
        assert_eq!(geometry.target_position, LogicalPosition::new(960.0, 0.0));
        assert_eq!(geometry.target_size, LogicalSize::new(1512.0, 982.0));

        let competing_current_scale = logical_placement(
            Some(PhysicalPosition::new(100, 50)),
            Some(PhysicalSize::new(1920, 1080)),
            2.0,
            PhysicalPosition::new(1920, 0),
            PhysicalSize::new(3024, 1964),
            2.0,
        );
        assert_eq!(
            geometry.target_position,
            competing_current_scale.target_position
        );
        assert_eq!(geometry.target_size, competing_current_scale.target_size);
        assert_ne!(
            geometry.current_position,
            competing_current_scale.current_position
        );
        assert_ne!(geometry.current_size, competing_current_scale.current_size);
    }

    #[test]
    fn geometry_on_same_dpi_display_is_unchanged() {
        let geometry = logical_placement(
            Some(PhysicalPosition::new(10, 20)),
            Some(PhysicalSize::new(800, 600)),
            1.0,
            PhysicalPosition::new(1920, 120),
            PhysicalSize::new(2560, 1440),
            1.0,
        );

        assert_eq!(
            geometry.current_position,
            Some(LogicalPosition::new(10.0, 20.0))
        );
        assert_eq!(geometry.current_size, Some(LogicalSize::new(800.0, 600.0)));
        assert_eq!(
            geometry.target_position,
            LogicalPosition::new(1920.0, 120.0)
        );
        assert_eq!(geometry.target_size, LogicalSize::new(2560.0, 1440.0));
    }

    #[test]
    fn geometry_preserves_negative_monitor_origin() {
        let geometry = logical_placement(
            None,
            None,
            1.0,
            PhysicalPosition::new(-3840, -2160),
            PhysicalSize::new(3840, 2160),
            2.0,
        );

        assert_eq!(
            geometry.target_position,
            LogicalPosition::new(-1920.0, -1080.0)
        );
    }

    #[test]
    fn geometry_uses_target_scale_for_logical_size() {
        let geometry = logical_placement(
            None,
            None,
            1.0,
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(5120, 2880),
            2.0,
        );

        assert_eq!(geometry.target_size, LogicalSize::new(2560.0, 1440.0));
    }
}
fn visibility(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let state = app.state::<Runtime>();
    let w = app
        .get_webview_window("overlay")
        .ok_or("表示ウィンドウがありません。")?;
    state.visible.store(false, Ordering::SeqCst);
    let _ = app.emit_to("overlay", "clear", ());
    if enabled {
        if let Err(e) = place_overlay(app) {
            let _ = w.hide();
            broadcast(app);
            return Err(e);
        }
        w.set_ignore_cursor_events(true)
            .map_err(|e| e.to_string())?;
        w.set_focusable(false).map_err(|e| e.to_string())?;
        show_overlay(&w)?;
        state.visible.store(true, Ordering::SeqCst);
    } else {
        w.hide().map_err(|e| e.to_string())?;
    }
    broadcast(app);
    Ok(())
}
#[tauri::command]
fn set_visible(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    visibility(&app, enabled)
}
#[tauri::command]
fn clear_comments(app: tauri::AppHandle) -> Result<(), String> {
    app.emit_to("overlay", "clear", ())
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn save_settings(app: tauri::AppHandle, settings: Settings) -> Result<(), String> {
    if !settings.session_id.is_empty() {
        nico_server::validate_session_id(&settings.session_id)?;
    }
    if !(0.5..=2.0).contains(&settings.scale)
        || !(0.2..=1.0).contains(&settings.opacity)
        || settings.port == 0
        || !["comments", "join"].contains(&settings.display_mode.as_str())
        || !["top-left", "top-right", "bottom-left", "bottom-right"]
            .contains(&settings.qr_corner.as_str())
    {
        return Err("設定値が正しくありません。".into());
    }
    let path = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    std::fs::write(
        path.join("settings.json"),
        serde_json::to_vec_pretty(&settings).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    let state = app.state::<Runtime>();
    let old_mode = state.settings.lock().unwrap().display_mode.clone();
    *state.settings.lock().unwrap() = settings;
    if old_mode != state.settings.lock().unwrap().display_mode {
        let _ = app.emit_to("overlay", "clear", ());
    }
    if state.visible.load(Ordering::SeqCst) && place_overlay(&app).is_err() {
        visibility(&app, false)?;
    }
    broadcast(&app);
    Ok(())
}
#[tauri::command]
async fn set_accepting(app: tauri::AppHandle, accepting: bool) -> Result<(), String> {
    let tx = app
        .state::<Runtime>()
        .sender
        .lock()
        .unwrap()
        .clone()
        .ok_or("サーバーに接続していません。")?;
    tx.send(Control::SetAccepting { accepting })
        .await
        .map_err(|_| "接続が切れています。".into())
}
#[tauri::command]
fn test_comment(app: tauri::AppHandle) -> Result<(), String> {
    app.emit_to(
        "overlay",
        "comment",
        Comment {
            id: "test".into(),
            input: CommentInput {
                text: "テストコメントです 🎉".into(),
                color: "white".into(),
                size: "medium".into(),
                position: "flow".into(),
            },
        },
    )
    .map_err(|e| e.to_string())
}
fn connection_message(app: &tauri::AppHandle, message: &str) {
    {
        let s = app.state::<Runtime>();
        let mut c = s.connection.lock().unwrap();
        c.connected = false;
        c.accepting = false;
        c.message = message.into();
    }
    let _ = app.emit_to("overlay", "clear", ());
    broadcast(app);
}

#[cfg(not(target_os = "macos"))]
fn show_overlay(w: &tauri::WebviewWindow) -> Result<(), String> {
    w.show().map_err(|e| e.to_string())
}
#[cfg(target_os = "macos")]
fn show_overlay(w: &tauri::WebviewWindow) -> Result<(), String> {
    let owned = w.clone();
    w.run_on_main_thread(move || {
        if let Ok(ptr) = owned.ns_window() {
            // Tauri show() calls makeKeyAndOrderFront. An overlay must never do that.
            unsafe {
                (&*(ptr as *const objc2_app_kit::NSWindow)).orderFrontRegardless();
            }
        }
    })
    .map_err(|e| e.to_string())
}
#[tauri::command]
fn session_access(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<SessionInfo, String> {
    if window.label() != "main" {
        return Err("管理画面から操作してください。".into());
    }
    app.state::<Runtime>()
        .session_access
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "接続中のセッションがありません。".into())
}
#[tauri::command]
async fn connect_server(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    management_token: Option<String>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("管理画面から操作してください。".into());
    }
    let management_token = management_token.filter(|v| !v.is_empty());
    let settings = app.state::<Runtime>().settings.lock().unwrap().clone();
    validate_join_settings(&settings, management_token.as_deref())?;
    let result = connect_server_inner(app.clone(), settings, management_token).await;
    if let Err(ref message) = result {
        connection_message(&app, message);
    }
    result
}
async fn connect_server_inner(
    app: tauri::AppHandle,
    settings: Settings,
    management_token: Option<String>,
) -> Result<(), String> {
    let state = app.state::<Runtime>();
    let mut jobs = state.jobs.lock().await;
    *state.session_access.lock().unwrap() = None;
    if let Some(j) = jobs.0.take() {
        j.abort();
        let _ = j.await;
    }
    if let Some(j) = jobs.1.take() {
        j.abort();
        let _ = j.await;
    }
    *state.sender.lock().unwrap() = None;
    *state.connection.lock().unwrap() = Connection::default();
    connection_message(&app, "セッションを作成しています…");
    let base = if settings.local {
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", settings.port))
            .await
            .map_err(|e| format!("ポート {} を使用できません: {e}", settings.port))?;
        // A configured public URL can be used for a user-managed tunnel in local mode.
        let public = if settings.server_url.trim().is_empty() {
            format!("http://localhost:{}", settings.port)
        } else {
            settings.server_url.trim_end_matches('/').to_string()
        };
        let router = nico_server::router(nico_server::Registry::new(public));
        jobs.1 = Some(tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        }));
        format!("http://127.0.0.1:{}", settings.port)
    } else {
        settings.server_url.trim_end_matches('/').to_string()
    };
    let mut url = reqwest::Url::parse(&base).map_err(|_| "サーバーURLを確認してください。")?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("サーバーURLは http(s)://ホスト名[:ポート] で指定してください。".into());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client.post(format!("{base}/api/sessions"));
    if let Some(token) = management_token {
        request = request.bearer_auth(token);
    }
    if !settings.session_id.is_empty() {
        request = request.json(&serde_json::json!({"id": settings.session_id}));
    }
    let response = request
        .send()
        .await
        .map_err(|_| "サーバーに接続できません。URLと公開状態を確認してください。")?;
    if !response.status().is_success() {
        let status = response.status();
        if let Ok(body) = response.json::<serde_json::Value>().await {
            if let Some(message) = body.get("error").and_then(|v| v.as_str()) {
                return Err(format!("{message} (HTTP {status})"));
            }
        }
        return Err(format!(
            "セッションを作成できませんでした (HTTP {})",
            status
        ));
    }
    let session: SessionInfo = response
        .json()
        .await
        .map_err(|_| "サーバーの応答が正しくありません。")?;
    if !settings.session_id.is_empty() && session.id != settings.session_id {
        return Err(
            "サーバーがセッションID指定に対応していません。サーバーを更新してください。".into(),
        );
    }
    *state.session_access.lock().unwrap() = Some(session.clone());
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme)
        .map_err(|_| "URLが正しくありません。")?;
    url.set_path(&format!("/api/sessions/{}/presenter", session.id));
    {
        let mut c = state.connection.lock().unwrap();
        c.participant_url = session.participant_url;
        c.message = "接続中…".into();
    }
    let (tx, rx) = mpsc::channel(8);
    *state.sender.lock().unwrap() = Some(tx);
    jobs.0 = Some(tokio::spawn(connection_loop(
        app.clone(),
        url.to_string(),
        session.token,
        rx,
    )));
    broadcast(&app);
    Ok(())
}
fn validate_join_settings(
    settings: &Settings,
    management_token: Option<&str>,
) -> Result<(), String> {
    if management_token.is_some() && (settings.session_id.is_empty() || settings.local) {
        return Err(
            "既存セッションへの参加にはセッションIDと外部サーバーURLを指定してください。".into(),
        );
    }
    Ok(())
}
async fn connection_loop(
    app: tauri::AppHandle,
    url: String,
    token: String,
    mut controls: mpsc::Receiver<Control>,
) {
    loop {
        let mut request = match url.as_str().into_client_request() {
            Ok(r) => r,
            Err(_) => {
                connection_message(&app, "接続URLが不正です。");
                return;
            }
        };
        request.headers_mut().insert(
            "authorization",
            match format!("Bearer {token}").parse() {
                Ok(h) => h,
                Err(_) => return,
            },
        );
        match tokio::time::timeout(
            std::time::Duration::from_secs(15),
            tokio_tungstenite::connect_async(request),
        )
        .await
        {
            Ok(Ok((mut ws, _))) => {
                while controls.try_recv().is_ok() {} // Never replay a stale start/stop on reconnect.
                let mut last_seen = std::time::Instant::now();
                let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(5));
                loop {
                    let outgoing = tokio::select! {
                        _ = heartbeat.tick() => { if last_seen.elapsed().as_secs() > 20 { break; } Some(Message::Ping(vec![].into())) },
                        command = controls.recv() => { match command { Some(v) => Some(Message::Text(serde_json::to_string(&v).unwrap().into())), None => return } },
                        message = ws.next() => {
                            match message {
                                Some(Ok(Message::Text(text))) => {
                                    last_seen = std::time::Instant::now();
                                    if let Ok(event) = serde_json::from_str::<ServerEvent>(&text) { match event {
                                        ServerEvent::Status { connected, accepting } => {
                                            { let state = app.state::<Runtime>(); let mut c = state.connection.lock().unwrap(); c.connected = connected; c.accepting = accepting; c.message = "接続済み".into(); }
                                            broadcast(&app);
                                        },
                                        ServerEvent::Comment { comment } => {
                                            let state = app.state::<Runtime>();
                                            if state.visible.load(Ordering::SeqCst) && state.settings.lock().unwrap().display_mode == "comments" { let _ = app.emit_to("overlay", "comment", comment); }
                                        }
                                    }} None
                                },
                                Some(Ok(Message::Ping(v))) => { last_seen = std::time::Instant::now(); Some(Message::Pong(v)) },
                                Some(Ok(Message::Pong(_))) => { last_seen = std::time::Instant::now(); None },
                                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                                _ => None,
                            }
                        }
                    };
                    if let Some(msg) = outgoing {
                        if !matches!(
                            tokio::time::timeout(std::time::Duration::from_secs(3), ws.send(msg))
                                .await,
                            Ok(Ok(()))
                        ) {
                            break;
                        }
                    }
                }
            }
            Ok(Err(tokio_tungstenite::tungstenite::Error::Http(response)))
                if response.status().as_u16() == 404 =>
            {
                connection_message(
                    &app,
                    "セッションが終了しました。「新しいセッション」で作り直してください。",
                );
                return;
            }
            _ => {}
        }
        connection_message(
            &app,
            "接続が切れました。再接続中…（復旧後に受付を再開してください）",
        );
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

#[cfg(target_os = "macos")]
fn configure_macos(w: &tauri::WebviewWindow) -> Result<(), Box<dyn std::error::Error>> {
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior};
    // Runs in setup, on the main thread. Never activate the app to show the overlay.
    let ns = w.ns_window()? as *mut NSWindow;
    unsafe {
        let ns = &*ns;
        let mut behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle;
        // Introduced in macOS 13; earlier systems use FullScreenAuxiliary.
        if objc2::available!(macos = 13.0) {
            behavior |= NSWindowCollectionBehavior::CanJoinAllApplications;
        }
        ns.setCollectionBehavior(behavior);
        ns.setLevel(25); // Above presentation windows, below screen saver / system alerts.
        ns.setHidesOnDeactivate(false);
        ns.setIgnoresMouseEvents(true);
    }
    Ok(())
}
fn show_main(app: &tauri::AppHandle) {
    if app.state::<Runtime>().settings.lock().unwrap().display_mode == "join" {
        let _ = visibility(app, false);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn main() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        let enabled = app.state::<Runtime>().visible.load(Ordering::SeqCst);
                        if let Err(e) = visibility(app, !enabled) {
                            let _ = app.emit("display-error", e);
                        }
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            snapshot,
            monitors,
            save_settings,
            connect_server,
            session_access,
            set_accepting,
            set_visible,
            clear_comments,
            test_comment
        ])
        .setup(|app| {
            let settings = app
                .path()
                .app_config_dir()
                .ok()
                .and_then(|p| std::fs::read(p.join("settings.json")).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            app.manage(Runtime {
                session_access: Mutex::new(None),
                settings: Mutex::new(settings),
                connection: Mutex::new(Connection::default()),
                visible: AtomicBool::new(false),
                shortcut_available: AtomicBool::new(false),
                sender: Mutex::new(None),
                jobs: tokio::sync::Mutex::new((None, None)),
            });
            let overlay = tauri::WebviewWindowBuilder::new(
                app,
                "overlay",
                tauri::WebviewUrl::App("index.html?overlay".into()),
            )
            .title("コメント・参加案内")
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .always_on_top(true)
            .visible(false)
            .focused(false)
            .focusable(false)
            .skip_taskbar(true)
            .resizable(false)
            .disable_drag_drop_handler()
            .build()?;
            overlay.set_ignore_cursor_events(true)?;
            use tauri_plugin_global_shortcut::GlobalShortcutExt;
            let registered = app
                .global_shortcut()
                .register("CommandOrControl+Shift+Space")
                .is_ok();
            app.state::<Runtime>()
                .shortcut_available
                .store(registered, Ordering::SeqCst);
            #[cfg(target_os = "macos")]
            configure_macos(&overlay)?;
            use tauri::{
                menu::{Menu, MenuItem},
                tray::TrayIconBuilder,
            };
            let show = MenuItem::with_id(app, "show", "管理画面を開く", true, None::<&str>)?;
            let toggle =
                MenuItem::with_id(app, "toggle", "コメント表示 オン／オフ", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "終了", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &toggle, &quit])?;
            let rgba: Vec<u8> = (0..32 * 32)
                .flat_map(|i| {
                    let x = i % 32;
                    let y = i / 32;
                    if (7..25).contains(&x) && (7..25).contains(&y) {
                        [211, 237, 161, 255]
                    } else {
                        [36, 74, 56, 255]
                    }
                })
                .collect();
            TrayIconBuilder::new()
                .icon(tauri::image::Image::new_owned(rgba, 32, 32))
                .tooltip("コメント表示")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "toggle" => {
                        let visible = app.state::<Runtime>().visible.load(Ordering::SeqCst);
                        if let Err(e) = visibility(app, !visible) {
                            let _ = app.emit("display-error", e);
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    if handle.state::<Runtime>().visible.load(Ordering::SeqCst)
                        && place_overlay(&handle).is_err()
                    {
                        let _ = visibility(&handle, false);
                        let _ = handle.emit(
                            "display-error",
                            "表示先のモニターが切断されました。表示先を選び直してください。",
                        );
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|w, e| {
            if w.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Failed to build Nico Slide")
        .run(|app, event| {
            // Closing the main window only hides it. On macOS, clicking the Dock icon
            // sends Reopen, which must bring the window back.
            #[cfg(target_os = "macos")]
            {
                if let tauri::RunEvent::Reopen { .. } = event {
                    show_main(app);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
