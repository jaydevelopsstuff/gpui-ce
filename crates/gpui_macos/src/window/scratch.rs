//! One-shot cleanup for idle Metal intermediates. A parked window has no
//! frame callback on which to evict them.
use super::MacWindowState;
use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_memorypressure, _dispatch_source_type_timer, DispatchObject,
    DispatchQueue, DispatchRetained, DispatchSource, DispatchTime, MainThreadBound,
    dispatch_source_memorypressure_flags_t as Pressure,
};
use objc2::MainThreadMarker;
use parking_lot::Mutex;
use std::{sync::Arc, time::Instant};

pub(super) struct Cleanup {
    timer: DispatchRetained<DispatchSource>,
    pressure: DispatchRetained<DispatchSource>,
    deadline: Instant,
}

impl Cleanup {
    pub(super) fn sync(
        window: &Arc<Mutex<MacWindowState>>,
        state: &mut MacWindowState,
        mtm: MainThreadMarker,
    ) {
        let Some(deadline) = state.renderer.scratch_deadline() else {
            state.cleanup = None;
            return;
        };
        if state
            .cleanup
            .as_ref()
            .is_some_and(|cleanup| cleanup.deadline == deadline)
        {
            return;
        }

        let source = |pressure: bool| {
            let weak = MainThreadBound::new(Arc::downgrade(window), mtm);
            let handler = RcBlock::new(move || {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let Some(window) = weak.get(mtm).upgrade() else {
                    return;
                };
                let mut state = window.lock();
                if state.released {
                    return;
                }
                // A queued timer can be early or superseded. Recheck current
                // demand and schedule any remaining deadlines.
                state.cleanup = None;
                state.renderer.trim_scratch(Instant::now(), pressure);
                Self::sync(&window, &mut state, mtm);
            });
            let (kind, mask) = if pressure {
                (
                    &raw const _dispatch_source_type_memorypressure,
                    Pressure::DISPATCH_MEMORYPRESSURE_WARN.0
                        | Pressure::DISPATCH_MEMORYPRESSURE_CRITICAL.0,
                )
            } else {
                (&raw const _dispatch_source_type_timer, 0)
            };
            // SAFETY: both sources use a zero handle and run on the main queue.
            // Dispatch copies the block. It owns only a weak reference, and
            // every source is resumed before it can be cancelled or released.
            unsafe {
                let source = DispatchSource::new(
                    kind.cast_mut(),
                    0,
                    mask as usize,
                    Some(DispatchQueue::main()),
                );
                source.set_event_handler_with_block(RcBlock::as_ptr(&handler));
                if !pressure {
                    let delay = deadline.saturating_duration_since(Instant::now());
                    source.set_timer(DispatchTime::NOW.time(delay.as_nanos() as i64), u64::MAX, 0);
                }
                source.resume();
                source
            }
        };
        state.cleanup = Some(Self {
            timer: source(false),
            pressure: source(true),
            deadline,
        });
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.timer.cancel();
        self.pressure.cancel();
    }
}
