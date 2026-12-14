//! Server-Sent Events stream for real-time dashboard updates (Phase 3).
//!
//! The stream starts with a `snapshot` event containing every monitor and its
//! latest heartbeat, then forwards confirmed `UP`/`DOWN` transitions from the
//! monitoring worker. A `lagged` event tells the client that it missed
//! transitions, so it can refetch the snapshot instead of silently drifting.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream, StreamExt};
use tokio::sync::broadcast::error::RecvError;

use crate::api::monitors::list_with_status;
use crate::api::{ApiError, AppState};
use crate::worker::StatusTransition;

/// `GET /api/events` — authenticated SSE stream.
pub async fn events(
    State(state): State<Arc<AppState>>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let snapshot = list_with_status(&state.pool).await?;
    let snapshot_event = Event::default()
        .event("snapshot")
        .json_data(snapshot)
        .map_err(|error| ApiError::internal(format!("failed to encode SSE snapshot: {error}")))?;

    let initial = stream::once(async move { Ok::<_, Infallible>(snapshot_event) });
    let transitions = stream::unfold(state.worker.subscribe(), |mut receiver| async move {
        match receiver.recv().await {
            Ok(transition) => Some((Ok::<_, Infallible>(status_event(transition)), receiver)),
            Err(RecvError::Lagged(skipped)) => {
                Some((Ok::<_, Infallible>(lagged_event(skipped)), receiver))
            }
            Err(RecvError::Closed) => None,
        }
    });

    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(15))
        .text("keep-alive");

    Ok(Sse::new(initial.chain(transitions)).keep_alive(keep_alive))
}

fn status_event(transition: StatusTransition) -> Event {
    Event::default()
        .event("status")
        .json_data(transition)
        .unwrap_or_else(|_| {
            Event::default()
                .event("error")
                .data("failed to encode status transition")
        })
}

fn lagged_event(skipped: u64) -> Event {
    Event::default()
        .event("lagged")
        .json_data(serde_json::json!({ "skipped": skipped }))
        .unwrap_or_else(|_| Event::default().event("lagged").data(skipped.to_string()))
}
