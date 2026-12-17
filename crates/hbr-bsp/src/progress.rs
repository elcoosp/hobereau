//! Task progress from the event model (P7: one observability seam feeds
//! every surface): the REAL journal entries fold into BSP task
//! notifications — `build/taskStart` for the build and every action, a
//! `build/taskProgress` per cached action's tier evidence, and
//! `build/taskFinish` with the action's verdict.

use hbr_events::{CacheTier, Entry, Event};

use crate::proto::{TaskFinishParams, TaskId, TaskProgressParams, TaskStartParams, TaskStatus};
use crate::rpc::Message;

/// Folds journal entries into ordered BSP task notifications:
///
/// - `BuildStart` → `build/taskStart` (task `build`);
/// - `ActionStart` → `build/taskStart` (task `build:<action>`, parent
///   `build`, the action's key in `data`);
/// - `CacheHit` → `build/taskProgress` (the tier and recorded cost ride
///   the data) then `build/taskFinish` (`succeeded`, the
///   `compile-report` data kind);
/// - `ActionEnd` → `build/taskFinish` (`succeeded`, the duration in the
///   data);
/// - `CacheMiss` → `build/taskProgress` (the consulted tier);
/// - `Diagnostic` → `build/taskProgress` (the code and message; the
///   diagnostics surface is HM-105's seam);
/// - `BuildEnd` → `build/taskFinish` on the root `build` task.
///
/// # Panics
///
/// Panics only if the serde serialization of the typed notification
/// params fails, which is a programmer error the DTO tests pin.
#[must_use]
pub fn task_progress_from_journal(entries: &[Entry]) -> Vec<Message> {
    let mut notifications = Vec::new();
    for entry in entries {
        let stamp = Some(entry.ts_ms);
        match &entry.event {
            Event::BuildStart => notifications.push(Message::notification(
                "build/taskStart",
                serde_json::to_value(TaskStartParams {
                    task_id: TaskId {
                        id: String::from("build"),
                        parent: None,
                    },
                    event_time: stamp,
                    message: Some(format!("build {}", entry.build_id.as_str())),
                    data: None,
                    data_kind: None,
                })
                .expect("taskStart serializes"),
            )),
            Event::BuildEnd { ok } => notifications.push(Message::notification(
                "build/taskFinish",
                serde_json::to_value(TaskFinishParams {
                    task_id: TaskId {
                        id: String::from("build"),
                        parent: None,
                    },
                    event_time: stamp,
                    status: if *ok {
                        TaskStatus::Succeeded
                    } else {
                        TaskStatus::Failed
                    },
                    message: None,
                    data: None,
                    data_kind: None,
                })
                .expect("taskFinish serializes"),
            )),
            Event::ActionStart {
                action_id,
                domain,
                key,
                ..
            } => notifications.push(Message::notification(
                "build/taskStart",
                serde_json::to_value(TaskStartParams {
                    task_id: TaskId {
                        id: format!("build:{action_id}"),
                        parent: Some(String::from("build")),
                    },
                    event_time: stamp,
                    message: Some(format!("{domain} {action_id}")),
                    data: Some(serde_json::json!({ "key": key })),
                    data_kind: None,
                })
                .expect("taskStart serializes"),
            )),
            Event::ActionEnd {
                action_id, dur_ms, ..
            } => notifications.push(Message::notification(
                "build/taskFinish",
                serde_json::to_value(TaskFinishParams {
                    task_id: TaskId {
                        id: format!("build:{action_id}"),
                        parent: Some(String::from("build")),
                    },
                    event_time: stamp,
                    status: TaskStatus::Succeeded,
                    message: None,
                    data: Some(serde_json::json!({ "durationMs": dur_ms })),
                    data_kind: Some(String::from("compile-report")),
                })
                .expect("taskFinish serializes"),
            )),
            Event::CacheHit {
                action_id,
                tier,
                cost_ms,
                ..
            } => {
                notifications.push(Message::notification(
                    "build/taskProgress",
                    serde_json::to_value(TaskProgressParams {
                        task_id: TaskId {
                            id: format!("build:{action_id}"),
                            parent: Some(String::from("build")),
                        },
                        event_time: stamp,
                        message: Some(String::from("cache hit")),
                        data: Some(tier_data(*tier, *cost_ms)),
                        data_kind: None,
                    })
                    .expect("taskProgress serializes"),
                ));
                notifications.push(Message::notification(
                    "build/taskFinish",
                    serde_json::to_value(TaskFinishParams {
                        task_id: TaskId {
                            id: format!("build:{action_id}"),
                            parent: Some(String::from("build")),
                        },
                        event_time: stamp,
                        status: TaskStatus::Succeeded,
                        message: Some(String::from("cache hit")),
                        data: Some(tier_data(*tier, *cost_ms)),
                        data_kind: Some(String::from("compile-report")),
                    })
                    .expect("taskFinish serializes"),
                ));
            }
            Event::CacheMiss {
                action_id, tier, ..
            } => notifications.push(Message::notification(
                "build/taskProgress",
                serde_json::to_value(TaskProgressParams {
                    task_id: TaskId {
                        id: format!("build:{action_id}"),
                        parent: Some(String::from("build")),
                    },
                    event_time: stamp,
                    message: Some(String::from("cache miss; running")),
                    data: Some(tier_data(*tier, None)),
                    data_kind: None,
                })
                .expect("taskProgress serializes"),
            )),
            Event::Diagnostic { code, message, .. } => notifications.push(Message::notification(
                "build/taskProgress",
                serde_json::to_value(TaskProgressParams {
                    task_id: TaskId {
                        id: String::from("build"),
                        parent: None,
                    },
                    event_time: stamp,
                    message: Some(format!("{code}: {message}")),
                    data: Some(serde_json::json!({ "code": code.clone() })),
                    data_kind: None,
                })
                .expect("taskProgress serializes"),
            )),
            _ => {}
        }
    }
    notifications
}

/// The tier evidence shape (`tier` as the wire name, the recorded cost
/// when the producer stamped one).
fn tier_data(tier: CacheTier, cost_ms: Option<u64>) -> serde_json::Value {
    let tier_name = match tier {
        CacheTier::Local => "L1",
        CacheTier::Remote => "L2",
    };
    serde_json::json!({ "tier": tier_name, "costMs": cost_ms })
}
