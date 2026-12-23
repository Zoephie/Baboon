//! Independent sampling catches short overlaps between editor phase marks.
//! Hold only numeric samples and format them after the timed work finishes.
use super::{Instant, counting_alloc};
use std::sync::mpsc;
use std::time::Duration;

pub(super) struct Samples {
    stop: mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<Vec<Sample>>>,
}

impl Samples {
    pub(super) fn start(start: Instant) -> Self {
        let (stop, done) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut records = Vec::with_capacity(1024);
            while let Err(mpsc::RecvTimeoutError::Timeout) = done.recv_timeout(Duration::from_millis(50)) {
                records.push(sample(start));
            }
            records
        });
        Self { stop, worker: Some(worker) }
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take()
            && let Ok(records) = worker.join()
        {
            for record in records {
                let mut row = serde_json::json!({"ms": record.ms, "rust_net": record.net});
                record.add_to(&mut row);
                println!("process_sample {row}");
            }
        }
    }
}

pub(super) struct Sample {
    ms: u64,
    net: isize,
    rss: Option<u64>,
    footprint: Option<u64>,
    private_commit: Option<u64>,
    disk_read: Option<u64>,
    disk_write: Option<u64>,
}

impl Sample {
    pub(super) fn add_to(&self, row: &mut serde_json::Value) {
        for (key, value) in [
            ("rss", self.rss), ("footprint", self.footprint), ("private_commit", self.private_commit),
            ("disk_read", self.disk_read), ("disk_write", self.disk_write),
        ] {
            if let Some(value) = value {
                row[key] = value.into();
            }
        }
    }
}

pub(super) fn sample(start: Instant) -> Sample {
    let mut record = Sample {
        ms: start.elapsed().as_millis() as u64, net: counting_alloc::requested_bytes().0,
        rss: None, footprint: None, private_commit: None, disk_read: None, disk_write: None,
    };
    collect(&mut record);
    record
}

#[cfg(target_os = "macos")]
fn collect(record: &mut Sample) {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
    // SAFETY: the flavor matches the output structure and the kernel
    // initializes it on success. Query only this benchmark process.
    if unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast()) } == 0 {
        // SAFETY: the call succeeded.
        let usage = unsafe { usage.assume_init() };
        record.footprint = Some(usage.ri_phys_footprint);
        record.rss = Some(usage.ri_resident_size);
        record.disk_read = Some(usage.ri_diskio_bytesread);
        record.disk_write = Some(usage.ri_diskio_byteswritten);
    }
}

#[cfg(windows)]
fn collect(record: &mut Sample) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX { cb: size, ..Default::default() };
    // SAFETY: the API accepts an extended output with its full byte size.
    // The process pseudo-handle is valid without a matching CloseHandle.
    if unsafe { GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::from_mut(&mut counters).cast(), size) }.is_ok() {
        record.rss = Some(counters.WorkingSetSize as u64);
        record.private_commit = Some(counters.PrivateUsage as u64);
    }
}

#[cfg(target_os = "linux")]
fn collect(record: &mut Sample) {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        record.rss = status.lines().find_map(|line| {
            line.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024)
        });
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn collect(_: &mut Sample) {}
