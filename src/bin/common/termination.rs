//! Shared termination flag for the standalone target processes.
use std::os::raw::c_int;
use std::sync::atomic::{AtomicBool, Ordering};

static RUNNING: AtomicBool = AtomicBool::new(true);

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

pub fn request_stop() {
    RUNNING.store(false, Ordering::Relaxed);
}

extern "C" fn stop(_: c_int) {
    request_stop();
}

pub fn install() {
    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;
    extern "C" {
        fn signal(signal: c_int, handler: usize) -> usize;
    }
    // SAFETY: stop is a static C signal handler that only stores an atomic flag.
    unsafe {
        signal(SIGINT, stop as *const () as usize);
        signal(SIGTERM, stop as *const () as usize);
    }
}
