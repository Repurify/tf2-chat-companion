//! Windows scheduling helpers: keep the companion app out of TF2's way while it runs.
//! The process is lowered to below-normal priority and marked as a background / efficiency
//! (EcoQoS) process, and background worker threads run at below-normal thread priority, so a
//! foreground game always wins CPU/GPU scheduling time.

#[cfg(windows)]
pub fn tune_process_for_background() {
    #[repr(C)]
    struct PowerThrottlingState {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetPriorityClass(h_process: *mut std::ffi::c_void, class: u32) -> i32;
        fn SetProcessInformation(
            h_process: *mut std::ffi::c_void,
            class: i32,
            info: *mut std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    unsafe {
        // BELOW_NORMAL_PRIORITY_CLASS (0x4000): the game and normal apps preempt us.
        SetPriorityClass(GetCurrentProcess(), 0x0000_4000);
        // ProcessPowerThrottling = 4, PROCESS_POWER_THROTTLING_EXECUTION_SPEED = 1:
        // lets Windows schedule the app as background work (efficiency cores, lower clocks).
        let mut state = PowerThrottlingState { version: 1, control_mask: 1, state_mask: 1 };
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            4,
            &mut state as *mut PowerThrottlingState as *mut std::ffi::c_void,
            std::mem::size_of::<PowerThrottlingState>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn tune_process_for_background() {}

/// Lowers the calling thread to THREAD_PRIORITY_BELOW_NORMAL. Call at the start of background
/// threads (engine tick, console.log tail, translation workers, RCON helpers).
#[cfg(windows)]
pub fn lower_current_thread_priority() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(h_thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    unsafe {
        SetThreadPriority(GetCurrentThread(), -1);
    }
}

#[cfg(not(windows))]
pub fn lower_current_thread_priority() {}

#[cfg(test)]
mod tests {
    #[test]
    fn helpers_are_callable() {
        super::lower_current_thread_priority();
        super::tune_process_for_background();
    }
}
