//! Connection state and transport generation have a single synchronization boundary.

use kodework_domain::ConnectionState;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConnectionRuntimeSnapshot {
    pub state: ConnectionState,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateTransitionError {
    Invalid {
        from: ConnectionState,
        to: ConnectionState,
    },
    StaleGeneration {
        expected: u64,
        actual: u64,
    },
}

impl std::fmt::Display for StateTransitionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { from, to } => {
                write!(
                    formatter,
                    "invalid connection transition: {from:?} -> {to:?}"
                )
            }
            Self::StaleGeneration { expected, actual } => write!(
                formatter,
                "stale connection generation: expected {expected}, current {actual}"
            ),
        }
    }
}

impl std::error::Error for StateTransitionError {}

/// Authoritative lifecycle state. Generation checks and state changes are
/// atomic with respect to one another; a stale event cannot win a check/write race.
pub struct ConnectionStateController {
    current: Mutex<ConnectionRuntimeSnapshot>,
}

impl Default for ConnectionStateController {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectionStateController {
    #[must_use]
    pub fn new() -> Self {
        Self {
            current: Mutex::new(ConnectionRuntimeSnapshot {
                state: ConnectionState::Disconnected,
                generation: 0,
            }),
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> ConnectionRuntimeSnapshot {
        match self.current.lock() {
            Ok(current) => *current,
            Err(poisoned) => ConnectionRuntimeSnapshot {
                state: ConnectionState::Disconnected,
                generation: poisoned.into_inner().generation,
            },
        }
    }

    #[must_use]
    pub fn state(&self) -> ConnectionState {
        self.snapshot().state
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.snapshot().generation
    }

    pub fn transition(&self, to: ConnectionState) -> Result<(), StateTransitionError> {
        let mut current = self
            .current
            .lock()
            .map_err(|_| StateTransitionError::Invalid {
                from: ConnectionState::Failed,
                to,
            })?;
        Self::apply_transition(&mut current, to)
    }

    pub fn transition_for_generation(
        &self,
        generation: u64,
        to: ConnectionState,
    ) -> Result<(), StateTransitionError> {
        let mut current = self
            .current
            .lock()
            .map_err(|_| StateTransitionError::Invalid {
                from: ConnectionState::Failed,
                to,
            })?;
        if current.generation != generation {
            return Err(StateTransitionError::StaleGeneration {
                expected: generation,
                actual: current.generation,
            });
        }
        Self::apply_transition(&mut current, to)
    }

    fn apply_transition(
        current: &mut ConnectionRuntimeSnapshot,
        to: ConnectionState,
    ) -> Result<(), StateTransitionError> {
        if current.state != to && !kodework_domain::connection_transition(current.state, to) {
            return Err(StateTransitionError::Invalid {
                from: current.state,
                to,
            });
        }
        current.state = to;
        Ok(())
    }

    /// Reserve the next generation without changing the lifecycle state.
    pub fn reserve_generation(&self) -> u64 {
        let mut current = self
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        current.generation = current.generation.saturating_add(1);
        current.generation
    }

    /// Install a generation without ever allowing it to move backwards.
    pub fn install_generation(&self, generation: u64) -> Result<(), StateTransitionError> {
        let mut current = self
            .current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if generation < current.generation {
            return Err(StateTransitionError::StaleGeneration {
                expected: generation,
                actual: current.generation,
            });
        }
        current.generation = generation;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn concurrent_reservations_are_unique_and_monotonic() {
        let controller = ConnectionStateController::new();
        let start = Barrier::new(8);
        let mut generations = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        (0..100)
                            .map(|_| controller.reserve_generation())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().unwrap_or_else(|_| unreachable!()))
                .collect::<Vec<_>>()
        });
        generations.sort_unstable();
        assert_eq!(generations, (1..=800).collect::<Vec<_>>());
        assert_eq!(controller.generation(), 800);
    }

    #[test]
    fn old_generation_cannot_change_current_snapshot() {
        let controller = ConnectionStateController::new();
        let old = controller.reserve_generation();
        let current = controller.reserve_generation();
        let before = controller.snapshot();
        assert!(matches!(
            controller.transition_for_generation(old, ConnectionState::ResolvingAddress),
            Err(StateTransitionError::StaleGeneration { .. })
        ));
        assert!(controller.install_generation(old).is_err());
        assert_eq!(controller.snapshot(), before);
        assert!(controller
            .transition_for_generation(current, ConnectionState::ResolvingAddress)
            .is_ok());
        assert_eq!(
            controller.snapshot(),
            ConnectionRuntimeSnapshot {
                state: ConnectionState::ResolvingAddress,
                generation: current,
            }
        );
    }
}
