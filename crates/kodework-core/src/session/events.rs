use super::*;

/// Forwards connection events to subscribers; the primary subscriber gets
/// true backpressure, mirrors use best-effort delivery with a drop counter.
pub(super) async fn pump_events(
    session: Arc<ActiveSession>,
    mut events: mpsc::Receiver<SessionEvent>,
    generation: u64,
) {
    // One reliable (backpressured) sender per channel filter; extra
    // subscribers for the same filter are best-effort mirrors.
    let mut primaries: HashMap<Option<u32>, mpsc::Sender<SessionEvent>> = HashMap::new();
    while let Some(event) = events.recv().await {
        // A reconnect installs a new transport generation while an older
        // pump may still be draining its channel. Drop stale events before
        // they can reach subscribers or the bounded pending-event replay.
        if session.controller.generation() != generation {
            continue;
        }
        let subscribers = {
            let Ok(mut guard) = session.subscribers.lock() else {
                break;
            };
            // Drop subscribers whose receiver is gone; otherwise every
            // re-subscribe (reconnect, pane switch) would leak an entry
            // and the pump would keep probing dead senders forever.
            guard.retain(|(_, sender)| !sender.is_closed());
            if let Some(channel) = session_event_channel(&event) {
                let has_pane_subscriber = guard.iter().any(|(filter, _)| *filter == Some(channel));
                if !has_pane_subscriber {
                    if let Ok(mut pending) = session.pending_events.lock() {
                        push_pending_event(&mut pending, channel, event.clone());
                    }
                }
            }
            guard.clone()
        };
        // A cached primary whose receiver died must be dropped too, or a
        // fresh subscriber would never be promoted and would lose events.
        primaries.retain(|_, sender| !sender.is_closed());
        for (filter, subscriber) in subscribers {
            let matches = match (filter, &event) {
                (None, _) => true,
                (
                    Some(channel),
                    SessionEvent::Data {
                        channel: event_channel,
                        ..
                    },
                )
                | (
                    Some(channel),
                    SessionEvent::ExtendedData {
                        channel: event_channel,
                        ..
                    },
                )
                | (
                    Some(channel),
                    SessionEvent::ExitStatus {
                        channel: event_channel,
                        ..
                    },
                )
                | (
                    Some(channel),
                    SessionEvent::ExitSignal {
                        channel: event_channel,
                        ..
                    },
                )
                | (
                    Some(channel),
                    SessionEvent::ChannelClosed {
                        channel: event_channel,
                        ..
                    },
                ) => channel == *event_channel,
                (Some(_), _) => false,
            };
            if !matches {
                continue;
            }
            match primaries.get(&filter).cloned() {
                None => {
                    if subscriber.send(event.clone()).await.is_ok() {
                        primaries.insert(filter, subscriber);
                    }
                }
                Some(primary) if primary.same_channel(&subscriber) => {
                    // Keep the designated primary on the reliable,
                    // backpressured path.  Treating it as a mirror would
                    // silently drop terminal bytes when its queue is full.
                    if subscriber.send(event.clone()).await.is_err() {
                        primaries.remove(&filter);
                    }
                }
                Some(_) => {
                    if subscriber.try_send(event.clone()).is_err() {
                        session.dropped_events.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        }
        match &event {
            SessionEvent::Disconnected { .. } | SessionEvent::Error { .. } => {
                // Only the pump of the CURRENT transport may flip the
                // state; a stale pump from an older generation must not
                // overwrite a freshly connected Ready session.
                if session.controller.generation() != generation {
                    continue;
                }
                if session.controller.state() == ConnectionState::Ready {
                    let _ = session
                        .controller
                        .transition_for_generation(generation, ConnectionState::Reconnecting);
                }
            }
            _ => {}
        }
    }
}

fn session_event_channel(event: &SessionEvent) -> Option<u32> {
    match event {
        SessionEvent::Data { channel, .. }
        | SessionEvent::ExtendedData { channel, .. }
        | SessionEvent::ExitStatus { channel, .. }
        | SessionEvent::ExitSignal { channel, .. }
        | SessionEvent::ChannelClosed { channel } => Some(*channel),
        SessionEvent::AuthBanner(_)
        | SessionEvent::Disconnected { .. }
        | SessionEvent::Error { .. } => None,
    }
}

fn session_event_size(event: &SessionEvent) -> usize {
    match event {
        SessionEvent::Data { bytes, .. } | SessionEvent::ExtendedData { bytes, .. } => bytes.len(),
        SessionEvent::ExitSignal { signal, .. } => signal.len(),
        SessionEvent::ExitStatus { .. } | SessionEvent::ChannelClosed { .. } => 1,
        SessionEvent::AuthBanner(value) => value.len(),
        SessionEvent::Disconnected { description } | SessionEvent::Error { description } => {
            description.len()
        }
    }
}

fn push_pending_event(
    pending: &mut HashMap<u32, PendingPaneEvents>,
    channel: u32,
    event: SessionEvent,
) {
    let size = session_event_size(&event);
    let entry = pending.entry(channel).or_default();
    entry.bytes = entry.bytes.saturating_add(size);
    entry.events.push_back(event);
    while entry.events.len() > MAX_PENDING_PANE_EVENTS || entry.bytes > MAX_PENDING_PANE_BYTES {
        let Some(removed) = entry.events.pop_front() else {
            break;
        };
        entry.bytes = entry.bytes.saturating_sub(session_event_size(&removed));
    }
}

/// Forwards transfer events to subscribers; the primary subscriber gets
/// true backpressure, mirrors use best-effort delivery with a drop
/// counter. Always running while the manager is alive, so the manager never
/// blocks on its event buffer. When this pump exits, it marks the manager
/// dead: in-flight workers then abort at their next chunk boundary instead
/// of blocking on a full channel while nobody drains it.
pub(super) async fn pump_transfer_events(
    mut events: mpsc::Receiver<TransferEvent>,
    subscribers: Arc<Mutex<Vec<mpsc::Sender<TransferEvent>>>>,
    dropped_events: Arc<AtomicU64>,
    manager: Arc<TransferManager>,
) {
    let mut primary: Option<mpsc::Sender<TransferEvent>> = None;
    while let Some(event) = events.recv().await {
        let mirrors = {
            let Ok(mut guard) = subscribers.lock() else {
                break;
            };
            // Same leak guard as the session pump: re-subscribes must not
            // accumulate dead senders.
            guard.retain(|sender| !sender.is_closed());
            guard.clone()
        };
        let mut send_error = false;
        for subscriber in mirrors {
            match primary.as_ref() {
                None => {
                    if subscriber.send(event.clone()).await.is_err() {
                        send_error = true;
                    } else {
                        primary = Some(subscriber);
                    }
                }
                Some(current) if current.same_channel(&subscriber) => {
                    if subscriber.send(event.clone()).await.is_err() {
                        send_error = true;
                    }
                }
                Some(_) => {
                    if subscriber.try_send(event.clone()).is_err() {
                        dropped_events.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        }
        if send_error {
            primary = None;
        }
    }
    // Nothing drains the manager's event stream any more. Tell in-flight
    // workers to stop cleanly rather than blocking on the channel forever.
    manager.event_pump_stopped();
}
