//! Best of up to N wall times and the peak heap of one run, per subject.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    fmt,
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use crate::subjects::Subject;

/// System allocator that tracks live and peak heap bytes.
pub struct PeakAllocator {
    live: AtomicUsize,
    peak: AtomicUsize,
}

impl PeakAllocator {
    pub const fn new() -> Self {
        Self {
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }

    fn reset_peak(&self) -> usize {
        let live = self.live.load(Ordering::SeqCst);
        self.peak.store(live, Ordering::SeqCst);
        live
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }

    /// How much more heap than before `run` takes.
    pub fn peak_of(&self, run: impl FnOnce()) -> usize {
        let base = self.reset_peak();
        run();
        self.peak().saturating_sub(base)
    }

    fn grow(&self, bytes: usize) {
        let live = self.live.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak.fetch_max(live, Ordering::Relaxed);
    }

    fn shrink(&self, bytes: usize) {
        self.live.fetch_sub(bytes, Ordering::Relaxed);
    }
}

// SAFETY: every call delegates to `System` with the caller's layout.
unsafe impl GlobalAlloc for PeakAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            self.grow(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(pointer, layout) };
        self.shrink(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let moved = unsafe { System.realloc(pointer, layout, size) };
        if !moved.is_null() {
            if size > layout.size() {
                self.grow(size - layout.size());
            } else {
                self.shrink(layout.size() - size);
            }
        }
        moved
    }
}

/// Best of up to N times and the peak heap growth of one run of one subject.
pub struct Measurement {
    operation: &'static str,
    subject: Subject,
    best: Duration,
    peak_bytes: usize,
    input_bytes: usize,
    /// Quads read, or quads written, by the subject.
    pub quads: usize,
}

impl Measurement {
    const RUNS: usize = 5;
    /// No further run starts after this time. One competitor needs half a
    /// minute for each.
    const ENOUGH: Duration = Duration::from_secs(10);
    pub const HEADER: &str = "operation            subject                    best ms     MB/s   peak heap MiB     quads";
    pub const TSV_HEADER: &str = "operation\tsubject\tside\tnanos\tpeak_bytes\n";

    /// Measure `run`, which returns its quad count, on `input_bytes` of input.
    pub fn take(
        allocator: &PeakAllocator,
        operation: &'static str,
        subject: Subject,
        input_bytes: usize,
        mut run: impl FnMut() -> usize,
    ) -> Self {
        let base = allocator.reset_peak();
        let quads = black_box(run());
        let peak_bytes = allocator.peak().saturating_sub(base);
        let started = Instant::now();
        let mut best = Duration::MAX;
        for _ in 0..Self::RUNS {
            let start = Instant::now();
            black_box(run());
            best = best.min(start.elapsed());
            if started.elapsed() > Self::ENOUGH {
                break;
            }
        }
        Self {
            operation,
            subject,
            best,
            peak_bytes,
            input_bytes,
            quads,
        }
    }

    /// One `BENCH_RESULTS` row.
    pub fn tsv(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\n",
            self.operation,
            self.subject.name(),
            self.subject.side(),
            self.best.as_nanos(),
            self.peak_bytes
        )
    }
}

impl fmt::Display for Measurement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.best.as_secs_f64();
        write!(
            f,
            "{:<20} {:<24} {:>9.1} {:>8.1} {:>15.2} {:>9}",
            self.operation,
            self.subject.name(),
            seconds * 1e3,
            self.input_bytes as f64 / seconds / 1e6,
            self.peak_bytes as f64 / (1 << 20) as f64,
            self.quads,
        )
    }
}
