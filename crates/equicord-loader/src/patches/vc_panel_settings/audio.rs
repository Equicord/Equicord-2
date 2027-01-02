//! Plugin audio requests run on the owning App thread and settle once.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::devices;
use crate::api::{RequestScope, state};
use crate::plugin_api::notifications;
use crate::utils::image::Image;

static PENDING: AtomicUsize = AtomicUsize::new(0);
const MAX_PENDING: usize = 8;

struct Pending;

impl Pending {
    fn acquire() -> Option<Self> {
        PENDING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_PENDING).then_some(count + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::Release);
    }
}

enum Operation {
    List,
    State,
    VideoList,
    VideoState,
    Select { kind: u8, id: String },
}

fn device_id(request: &Value) -> Option<String> {
    let id = request["id"].as_str()?;
    (!id.is_empty() && id.len() <= 4096 && !id.contains('\0')).then(|| id.to_owned())
}

impl Operation {
    fn parse(request: &Value) -> Option<Self> {
        match request["op"].as_str()? {
            "list" => Some(Self::List),
            "state" => Some(Self::State),
            "videoState" => Some(Self::VideoState),
            "videoList" => Some(Self::VideoList),
            "select" => {
                let kind = match request["kind"].as_str()? {
                    "input" => 0,
                    "output" => 1,
                    _ => return None,
                };
                Some(Self::Select {
                    kind,
                    id: device_id(request)?,
                })
            }
            "selectVideo" => Some(Self::Select {
                kind: 2,
                id: device_id(request)?,
            }),
            _ => None,
        }
    }

    fn unavailable(&self) -> Value {
        match self {
            Self::List | Self::State | Self::VideoList | Self::VideoState => Value::Null,
            Self::Select { .. } => Value::Bool(false),
        }
    }
}

pub(crate) fn install(image: &Image) -> String {
    devices::install_membership(image)
}

fn settle(reply: &Mutex<Option<impl FnOnce(Value)>>, value: Value) {
    let finish = reply.lock().unwrap_or_else(|error| error.into_inner()).take();
    if let Some(finish) = finish {
        finish(value);
    }
}

pub(crate) fn request(scope: RequestScope, request: Value, done: impl FnOnce(Value) + Send + 'static) {
    let Some(operation) = Operation::parse(&request) else {
        return done(if matches!(request["op"].as_str(), Some("select" | "selectVideo")) {
            false.into()
        } else {
            Value::Null
        });
    };
    let unavailable = operation.unavailable();
    let Some(account) = state::profile_session(None).filter(|_| scope.active()) else {
        return done(unavailable);
    };
    let Some(pending) = Pending::acquire() else {
        return done(unavailable);
    };
    let start = Instant::now();
    let reply = Arc::new(Mutex::new(Some(done)));
    let task_reply = reply.clone();
    let queued = notifications::run_on_app(move |app| {
        let _pending = pending;
        let current = || scope.active() && state::profile_session(None) == Some(account);
        let result = if current() && start.elapsed() <= Duration::from_secs(5) {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // SAFETY: the task runs on the GPUI thread with its live App.
                unsafe {
                    match &operation {
                        Operation::List => devices::list_on_app(app, &scope),
                        Operation::State => devices::state_on_app(app, &scope),
                        Operation::VideoState => devices::video_state_on_app(app, &scope),
                        Operation::VideoList => devices::video_list_on_app(app, &scope),
                        Operation::Select { kind, id } => {
                            devices::select_id_on_app(app, *kind, id, &scope).map(Value::Bool)
                        }
                    }
                }
            }))
            .ok()
            .flatten()
            .filter(|_| current())
        } else {
            None
        };
        settle(&task_reply, result.unwrap_or_else(|| operation.unavailable()));
    });
    if queued {
        notifications::wake();
    } else {
        settle(&reply, unavailable);
    }
}

#[test]
fn device_requests_keep_kinds_apart() {
    use serde_json::json;
    let parse = |request| Operation::parse(&request);
    assert!(matches!(parse(json!({ "op": "state" })), Some(Operation::State)));
    assert!(matches!(
        parse(json!({ "op": "videoState" })),
        Some(Operation::VideoState)
    ));
    assert!(matches!(
        parse(json!({ "op": "videoList" })),
        Some(Operation::VideoList)
    ));
    assert!(matches!(
        parse(json!({ "op": "select", "kind": "input", "id": "default" })),
        Some(Operation::Select { kind: 0, .. })
    ));
    assert!(matches!(
        parse(json!({ "op": "selectVideo", "id": "camera" })),
        Some(Operation::Select { kind: 2, .. })
    ));
    // The audio selector never reaches the camera branch.
    assert!(parse(json!({ "op": "select", "kind": "video", "id": "camera" })).is_none());
    assert!(parse(json!({ "op": "selectVideo", "id": "" })).is_none());
    assert!(parse(json!({ "op": "selectVideo", "id": "a\u{0}b" })).is_none());
    assert_eq!(parse(json!({ "op": "state" })).unwrap().unavailable(), Value::Null);
}
