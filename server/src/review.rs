//! Short-lived rendezvous between a signed-in tab and its one-shot helper.
//! The URI contains no command. Both parties must be the same person and
//! the helper must match the selected device. The server never gets the
//! key for the approval or any connector values.
use crate::{AppState, Error, Identity, Result};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderName},
    routing::post,
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::watch;
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(180);
#[derive(Default)]
pub(crate) struct Reviews(Mutex<HashMap<Uuid, Review>>);

struct Review {
    user: i32,
    expires: Instant,
    device: String,
    target: Value,
    state: watch::Sender<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Start {
        device: String,
        action: String,
        kind: String,
        id: String,
    },
    Connect {
        session: Uuid,
        device: String,
    },
    Ready {
        session: Uuid,
        preview: String,
    },
    Wait {
        session: Uuid,
        phase: String,
    },
    Approve {
        session: Uuid,
        sealed: String,
    },
    Cancel {
        session: Uuid,
    },
    Finish {
        session: Uuid,
        result: Value,
    },
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new().route(
        "/device-review",
        post(exchange).layer(DefaultBodyLimit::max(131072)),
    )
}

async fn exchange(
    State(s): State<AppState>,
    Extension(user): Extension<Identity>,
    Json(request): Json<Request>,
) -> Result<([(HeaderName, &'static str); 1], Json<Value>)> {
    if user.is_machine || user.token.is_some() {
        return Err(Error::forbidden(
            "Sign in with a personal account to manage this device.",
        ));
    }
    let response = s.reviews.exchange(user.person()?, request).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(response)))
}

impl Reviews {
    async fn exchange(&self, user: i32, request: Request) -> Result<Value> {
        let (mut changes, deadline) = {
            let mut sessions = self.0.lock().expect("review lock");
            let now = Instant::now();
            sessions.retain(|_, r| r.expires > now);
            let session = match &request {
                Request::Start {
                    device,
                    action,
                    kind,
                    id,
                } => {
                    if device.is_empty()
                        || device.len() > 256
                        || id.is_empty()
                        || id.len() > 256
                        || !matches!(
                            (action.as_str(), kind.as_str()),
                            ("install", "package" | "bundle")
                                | ("uninstall", "package")
                                | (
                                    "enable"
                                        | "disable"
                                        | "switch"
                                        | "repair"
                                        | "scan"
                                        | "reconnect"
                                        | "remove"
                                        | "allow"
                                        | "revoke",
                                    "setup"
                                )
                        )
                    {
                        return Err(Error::invalid("Invalid review target."));
                    }
                    if sessions.len() >= 2048
                        || sessions
                            .values()
                            .filter(|r| r.user == user && r.state.borrow()["phase"] != "done")
                            .count()
                            >= 8
                    {
                        return Err(Error::new(429, "Close other plugin reviews and try again."));
                    }
                    let session = Uuid::new_v4();
                    sessions.insert(
                        session,
                        Review {
                            user,
                            expires: now + TTL,
                            device: device.clone(),
                            target: json!({"action":action,"kind":kind,"id":id}),
                            state: watch::channel(json!({"phase":"opening"})).0,
                        },
                    );
                    return Ok(json!({"session":session}));
                }
                Request::Connect { session, .. }
                | Request::Ready { session, .. }
                | Request::Wait { session, .. }
                | Request::Approve { session, .. }
                | Request::Cancel { session }
                | Request::Finish { session, .. } => *session,
            };
            let review = sessions
                .get_mut(&session)
                .filter(|r| r.user == user)
                .ok_or_else(|| Error::not_found("Device review"))?;
            let current = review.state.borrow()["phase"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            match request {
                Request::Wait { phase, .. } => {
                    if current != phase || matches!(current.as_str(), "done" | "cancelled") {
                        return Ok(review.state.borrow().clone());
                    }
                    (review.state.subscribe(), review.expires)
                }
                Request::Connect { device, .. } if current == "opening" => {
                    if device != review.device {
                        review.state.send_replace(json!({"phase":"done","result":{"error":"This browser opened a different computer. Check My setup and try again."}}));
                        return Err(Error::conflict("Wrong device."));
                    }
                    review.state.send_replace(json!({"phase":"checking"}));
                    return Ok(review.target.clone());
                }
                Request::Ready { preview, .. } if current == "checking" => {
                    review
                        .state
                        .send_replace(json!({"phase":"review","preview":preview}));
                    return Ok(json!({}));
                }
                Request::Approve { sealed, .. } if current == "review" && !sealed.is_empty() => {
                    review.expires = now + TTL;
                    review
                        .state
                        .send_replace(json!({"phase":"applying","sealed":sealed}));
                    return Ok(json!({}));
                }
                Request::Cancel { .. }
                    if matches!(current.as_str(), "opening" | "checking" | "review") =>
                {
                    review.state.send_replace(json!({"phase":"cancelled"}));
                    sessions.remove(&session);
                    return Ok(json!({}));
                }
                Request::Finish { result, .. }
                    if matches!(current.as_str(), "applying" | "checking")
                        || (current == "review" && result.get("error").is_some()) =>
                {
                    review
                        .state
                        .send_replace(json!({"phase":"done","result":result}));
                    review.expires = now + Duration::from_secs(60);
                    return Ok(json!({}));
                }
                _ => {
                    return Err(Error::conflict(
                        "This review is no longer awaiting that step.",
                    ))
                }
            }
        };
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(6));
        let _ = tokio::time::timeout(wait, changes.changed()).await;
        if Instant::now() >= deadline {
            return Err(Error::conflict("This review expired."));
        }
        let state = changes.borrow().clone();
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn start(s: &Reviews) -> Uuid {
        serde_json::from_value(
            s.exchange(
                1,
                Request::Start {
                    device: "pc".into(),
                    action: "install".into(),
                    kind: "package".into(),
                    id: "team/test".into(),
                },
            )
            .await
            .unwrap()["session"]
                .clone(),
        )
        .unwrap()
    }
    #[tokio::test]
    async fn binds_user_device_and_requires_one_approval() {
        let s = Reviews::default();
        let session = start(&s).await;
        let connect = || Request::Connect {
            session,
            device: "pc".into(),
        };
        let approve = || Request::Approve {
            session,
            sealed: "decision".into(),
        };
        assert!(s.exchange(2, connect()).await.is_err());
        assert!(s.exchange(1, approve()).await.is_err());
        assert_eq!(s.exchange(1, connect()).await.unwrap()["id"], "team/test");
        assert!(s.exchange(1, connect()).await.is_err());
        s.exchange(
            1,
            Request::Ready {
                session,
                preview: "preview".into(),
            },
        )
        .await
        .unwrap();
        let (wait, ok) = tokio::join!(
            s.exchange(
                1,
                Request::Wait {
                    session,
                    phase: "review".into()
                }
            ),
            s.exchange(1, approve())
        );
        ok.unwrap();
        assert_eq!(wait.unwrap()["sealed"], "decision");
        assert!(s.exchange(1, approve()).await.is_err());
        assert!(s.exchange(1, Request::Cancel { session }).await.is_err());
        s.exchange(
            1,
            Request::Finish {
                session,
                result: json!({"ok":true}),
            },
        )
        .await
        .unwrap();
        assert!(s.exchange(1, approve()).await.is_err());
    }
    #[tokio::test]
    async fn wrong_device_cancellation_and_expiry_fail_closed() {
        let s = Reviews::default();
        for i in 0..3 {
            let session = start(&s).await;
            match i {
                0 => assert!(s
                    .exchange(
                        1,
                        Request::Connect {
                            session,
                            device: "other".into()
                        }
                    )
                    .await
                    .is_err()),
                1 => {
                    s.exchange(1, Request::Cancel { session }).await.unwrap();
                }
                _ => s.0.lock().unwrap().get_mut(&session).unwrap().expires = Instant::now(),
            }
            assert!(s
                .exchange(
                    1,
                    Request::Connect {
                        session,
                        device: "pc".into()
                    }
                )
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn finish_with_error_is_allowed_during_review_but_success_is_rejected() {
        let s = Reviews::default();
        let session = start(&s).await;
        s.exchange(
            1,
            Request::Connect {
                session,
                device: "pc".into(),
            },
        )
        .await
        .unwrap();
        s.exchange(
            1,
            Request::Ready {
                session,
                preview: "preview".into(),
            },
        )
        .await
        .unwrap();
        // A non-error finish cannot skip approval while waiting in review.
        assert!(s
            .exchange(
                1,
                Request::Finish {
                    session,
                    result: json!({"ok": true}),
                }
            )
            .await
            .is_err());
        // A helper error during review transitions cleanly to done.
        s.exchange(
            1,
            Request::Finish {
                session,
                result: json!({"error": "Transient wait failure"}),
            },
        )
        .await
        .unwrap();
        let state = s
            .exchange(
                1,
                Request::Wait {
                    session,
                    phase: "review".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(state["phase"], "done");
        assert_eq!(state["result"]["error"], "Transient wait failure");
        assert!(s
            .exchange(
                1,
                Request::Approve {
                    session,
                    sealed: "late".into(),
                }
            )
            .await
            .is_err());
    }
}
