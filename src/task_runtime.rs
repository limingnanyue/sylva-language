//! Source template of the v0.3 cooperative task runtime embedded into generated
//! programs. The template is wrapped in `mod sv_task_rt` by `rust_codegen.rs`.
//!
//! Windows uses Win32 fibers (`kernel32!CreateFiber`/`SwitchToFiber`) inside the
//! existing `no_std + alloc` runtime. Linux uses POSIX `ucontext` coroutines on
//! the `std` runtime. Both are strictly single-threaded: the process main
//! context is the scheduler and only one task runs at a time. Tasks yield
//! explicitly (`await`, `yield_now`, `sleep_ms`, I/O polling), so there are no
//! data races and no preemption.

pub const TASK_RUNTIME: &str = r####"
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::ffi::c_void;

const SV_TASK_STACK_SIZE: usize = 1024 * 1024;

struct SvSync<T>(core::cell::UnsafeCell<T>);
unsafe impl<T> Sync for SvSync<T> {}

#[cfg(windows)]
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn ConvertThreadToFiber(lp_parameter: *mut c_void) -> *mut c_void;
    fn CreateFiber(
        dw_stack_size: usize,
        lp_start_address: Option<unsafe extern "system" fn(*mut c_void)>,
        lp_parameter: *mut c_void,
    ) -> *mut c_void;
    fn SwitchToFiber(lp_fiber: *mut c_void);
    fn DeleteFiber(lp_fiber: *mut c_void);
    fn Sleep(dw_milliseconds: u32);
}

#[cfg(not(windows))]
#[repr(C, align(16))]
struct SvUContext {
    uc_flags: u64,
    uc_link: *mut SvUContext,
    uc_stack: SvStack,
    rest: [u8; 1024],
}

#[cfg(not(windows))]
#[repr(C)]
struct SvStack {
    ss_sp: *mut c_void,
    ss_flags: i32,
    ss_size: usize,
}

#[cfg(not(windows))]
extern "C" {
    fn getcontext(ucp: *mut SvUContext) -> i32;
    fn makecontext(ucp: *mut SvUContext, func: extern "C" fn(), argc: i32, ...);
    fn swapcontext(oucp: *mut SvUContext, ucp: *const SvUContext) -> i32;
}

#[cfg(not(windows))]
#[repr(C)]
struct SvOsTask {
    ctx: *mut SvUContext,
    stack: *mut u8,
}

#[cfg(not(windows))]
static mut SV_MAIN_CONTEXT: *mut SvUContext = core::ptr::null_mut();

#[cfg(windows)]
static mut SV_MAIN_FIBER: *mut c_void = core::ptr::null_mut();

static SV_TASK_RT_READY: SvSync<Cell<bool>> = SvSync(core::cell::UnsafeCell::new(Cell::new(false)));

/// Suspends the current OS thread for `ms` milliseconds without yielding to the
/// task scheduler. Used for idle polling pauses and `sleep_ms` at top level.
pub(crate) fn sv_os_sleep_ms(ms: u64) {
    #[cfg(windows)]
    unsafe {
        let mut left = ms;
        while left > 0 {
            let chunk = left.min(u32::MAX as u64) as u32;
            Sleep(chunk);
            left -= chunk as u64;
        }
    }
    #[cfg(not(windows))]
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

/// Monotonic-ish millisecond clock used for timeouts and cooperative sleeps.
pub(crate) fn sv_now_ms() -> u64 {
    #[cfg(windows)]
    {
        let mut counter = 0i64;
        let mut frequency = 0i64;
        unsafe {
            super::QueryPerformanceCounter(&mut counter);
            super::QueryPerformanceFrequency(&mut frequency);
        }
        if frequency > 0 && counter > 0 {
            return (counter as u64).saturating_mul(1000) / (frequency as u64);
        }
        0
    }
    #[cfg(not(windows))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }
}

fn sv_os_init() {
    unsafe {
        if !(*SV_TASK_RT_READY.0.get()).get() {
            #[cfg(windows)]
            {
                SV_MAIN_FIBER = ConvertThreadToFiber(core::ptr::null_mut());
                if SV_MAIN_FIBER.is_null() {
                    super::sv_fail("Sylva task runtime error: 无法把主线程转换为调度器 fiber");
                }
            }
            #[cfg(not(windows))]
            {
                let layout = core::alloc::Layout::new::<SvUContext>();
                let raw = alloc::alloc::alloc_zeroed(layout) as *mut SvUContext;
                if raw.is_null() {
                    super::sv_fail("Sylva task runtime error: 无法分配调度器上下文");
                }
                if getcontext(raw) != 0 {
                    super::sv_fail("Sylva task runtime error: 无法初始化调度器上下文");
                }
                SV_MAIN_CONTEXT = raw;
            }
            (*SV_TASK_RT_READY.0.get()).set(true);
            // The OS main context is always the bottom driver on the stack.
            let main_token = sv_os_main_token();
            let sched = &mut *(*SV_SCHED.0.get()).as_ptr();
            sched.drivers.push(main_token);
            sched.running = main_token;
        }
    }
}

/// Opaque resume token of a coroutine context. Windows: fiber handle.
/// Linux: `SvUContext*` (main context or a task's context).
type SvToken = *mut c_void;

/// Token of the OS main context: the main fiber on Windows, 0 on Linux (the
/// main `SvUContext` lives in `SV_MAIN_CONTEXT`).
fn sv_os_main_token() -> SvToken {
    #[cfg(windows)]
    unsafe {
        SV_MAIN_FIBER
    }
    #[cfg(not(windows))]
    {
        core::ptr::null_mut()
    }
}

/// Maps a token to the `ucontext_t` to save into / switch to on Linux.
#[cfg(not(windows))]
unsafe fn sv_token_ctx(token: SvToken) -> *mut SvUContext {
    if token.is_null() {
        SV_MAIN_CONTEXT
    } else {
        (*(token as *mut SvOsTask)).ctx
    }
}

#[cfg(not(windows))]
struct SvLinuxStart {
    entry: unsafe extern "system" fn(*mut c_void),
    data: *mut c_void,
}

#[cfg(not(windows))]
extern "C" fn sv_linux_entry(hi: u64, lo: u64) {
    let raw = ((hi as usize) << 32) | ((lo as usize) & 0xffff_ffff);
    let start = unsafe { Box::from_raw(raw as *mut SvLinuxStart) };
    unsafe { (start.entry)(start.data) };
    super::sv_fail("Sylva task runtime error: 协程入口意外返回");
}

/// Creates a suspended task context that will begin executing `entry(data)` on
/// its first resume. Returns a null token when the OS refuses the context.
unsafe fn sv_os_create(
    entry: unsafe extern "system" fn(*mut c_void),
    data: *mut c_void,
) -> SvToken {
    #[cfg(windows)]
    {
        CreateFiber(SV_TASK_STACK_SIZE, Some(entry), data)
    }
    #[cfg(not(windows))]
    {

        let ctx_layout = core::alloc::Layout::new::<SvUContext>();
        let ctx = alloc::alloc::alloc_zeroed(ctx_layout) as *mut SvUContext;
        if ctx.is_null() {
            return core::ptr::null_mut();
        }
        // `getcontext` initialises the floating-point save area pointer and
        // other glibc-internal fields; `swapcontext` dereferences the former
        // when restoring this context, so a zeroed context must be primed
        // here before `makecontext` fills in the stack and entry registers.
        if getcontext(ctx) != 0 {
            alloc::alloc::dealloc(ctx as *mut u8, ctx_layout);
            return core::ptr::null_mut();
        }
        let stack_layout = match core::alloc::Layout::from_size_align(SV_TASK_STACK_SIZE, 16) {
            Ok(layout) => layout,
            Err(_) => {
                alloc::alloc::dealloc(ctx as *mut u8, ctx_layout);
                return core::ptr::null_mut();
            }
        };
        let stack = alloc::alloc::alloc_zeroed(stack_layout);
        if stack.is_null() {
            alloc::alloc::dealloc(ctx as *mut u8, ctx_layout);
            return core::ptr::null_mut();
        }
        let task = Box::into_raw(Box::new(SvOsTask { ctx, stack }));
        let start = Box::into_raw(Box::new(SvLinuxStart { entry, data })) as usize;
        (*ctx).uc_link = core::ptr::null_mut();
        (*ctx).uc_stack = SvStack {
            ss_sp: stack as *mut c_void,
            ss_flags: 0,
            ss_size: SV_TASK_STACK_SIZE,
        };
        // `makecontext` takes a plain `extern "C" fn()` and ignores declared
        // parameters; the ABI passes `argc` 32-bit values in registers, so the
        // two-argument entry casts to the no-argument function-pointer type.
        let entry_fn: extern "C" fn() =
            core::mem::transmute::<extern "C" fn(u64, u64), extern "C" fn()>(sv_linux_entry);
        // glibc's x86_64 `makecontext` reads every variadic argument as a full
        // 64-bit `greg_t` (`va_arg(ap, greg_t)`). Passing `u32` values leaves
        // the upper halves of `%rdx`/`%rcx` undefined, so the reconstructed
        // pointer would be garbage; pass `u64` values instead.
        makecontext(ctx, entry_fn, 2, (start >> 32) as u64, (start & 0xffff_ffff) as u64);
        // The token of a Linux task is the opaque pointer to its wrapper.
        task as SvToken
    }
}

/// Switches from the currently running context to `token`. `from` is the token
/// of the context that is executing this call (it must be captured by the
/// caller *before* `sched.running` is updated to the target task). On Linux
/// each context has its own `SvUContext` slot: the main context for the OS
/// main thread, or the task's context when a task drives a nested round.
unsafe fn sv_os_resume(from: SvToken, token: SvToken) {
    #[cfg(windows)]
    {
        let _ = from;
        SwitchToFiber(token);
    }
    #[cfg(not(windows))]
    {
        let from_ctx = sv_token_ctx(from);
        let to_ctx = sv_token_ctx(token);
        swapcontext(from_ctx, to_ctx);
    }
}

/// Resumes the scheduler context that is driving the current task. On Windows
/// this is the fiber of the driver; on Linux the running task's context is
/// saved and control returns to the driver's context.
unsafe fn sv_os_yield_to_driver(driver: SvToken) {
    #[cfg(windows)]
    {
        SwitchToFiber(driver);
    }
    #[cfg(not(windows))]
    {
        let from = sv_token_ctx(sv_sched_cell().borrow().running);
        let to = sv_token_ctx(driver);
        swapcontext(from, to);
    }
}

unsafe fn sv_os_delete(token: SvToken) {
    #[cfg(windows)]
    {
        DeleteFiber(token);
    }
    #[cfg(not(windows))]
    {
        let task = Box::from_raw(token as *mut SvOsTask);
        alloc::alloc::dealloc(
            task.stack,
            core::alloc::Layout::from_size_align_unchecked(SV_TASK_STACK_SIZE, 16),
        );
        alloc::alloc::dealloc(
            task.ctx as *mut u8,
            core::alloc::Layout::new::<SvUContext>(),
        );
    }
}
struct SvSchedEntry {
    handle: *mut c_void,
    /// Scheduler-side marker of task state. The result value itself lives in the
    /// `Rc` captured by `start.shared`; if the caller dropped its handle the Rc
    /// (and the result) is released when the task finishes.
    finished: bool,
    queued: bool,
    failed: Option<String>,
    taken: bool,
    waiters: Vec<usize>,
}

struct SvSched {
    queue: VecDeque<usize>,
    entries: Vec<SvSchedEntry>,
    current: usize,
    /// Stack of contexts that are currently driving the scheduler. The bottom
    /// entry is the OS main context; a task that itself runs a scheduling round
    /// (for example `spawn(server.listen(...))`, whose accept loop polls ready
    /// tasks) pushes its own resume token. Yielding always returns to the top.
    drivers: Vec<*mut core::ffi::c_void>,
    /// Resume token of the task that is executing right now (0 = main context).
    running: *mut core::ffi::c_void,
}

static SV_SCHED: SvSync<RefCell<SvSched>> = SvSync(core::cell::UnsafeCell::new(RefCell::new(
    SvSched {
        queue: VecDeque::new(),
        entries: Vec::new(),
        current: 0,
        drivers: Vec::new(),
        running: core::ptr::null_mut(),
    },
)));

fn sv_sched_cell() -> &'static RefCell<SvSched> {
    unsafe { &*SV_SCHED.0.get() }
}

fn sv_task_rt_state() -> &'static mut SvSched {
    // The scheduler is only ever touched from the single OS thread, and every
    // borrow below is scoped so no reference survives an OS context switch.
    unsafe { &mut *(*SV_SCHED.0.get()).as_ptr() }
}

pub(crate) fn sv_task_current() -> usize {
    sv_sched_cell().borrow().current
}

fn sv_task_make_ready(sched: &mut SvSched, id: usize) {
    if let Some(entry) = sched.entries.get_mut(id) {
        if !entry.finished && !entry.queued {
            entry.queued = true;
            sched.queue.push_back(id);
        }
    }
}

enum SvTaskResult<T> {
    Pending,
    Done(Option<T>),
}

/// Handle to a spawned cooperative task. Handles may be awaited, cloned
/// (awaits share the same result) or simply dropped to detach the task.
pub(crate) struct SvTask<T: 'static> {
    id: usize,
    shared: Rc<RefCell<SvTaskResult<T>>>,
}

impl<T: 'static> Clone for SvTask<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            shared: self.shared.clone(),
        }
    }
}

struct SvTaskStart<T: 'static> {
    id: usize,
    shared: Rc<RefCell<SvTaskResult<T>>>,
    func: Option<Box<dyn FnOnce() -> T>>,
}

unsafe extern "system" fn sv_task_entry<T: 'static>(param: *mut c_void) {
    let mut start = Box::from_raw(param as *mut SvTaskStart<T>);
    let id = start.id;
    let result = match start.func.take() {
        Some(func) => func(),
        None => super::sv_fail("Sylva task runtime error: 协程入口缺失"),
    };
    *start.shared.borrow_mut() = SvTaskResult::Done(Some(result));
    sv_task_finish(id, None);
}

/// Marks the current task as finished (successfully or with a failure), wakes
/// every task waiting on it and transfers control back to the scheduler. This
/// function never returns to its caller.
fn sv_task_finish(id: usize, failure: Option<String>) -> ! {
    let driver;
    {
        let sched = sv_task_rt_state();
        let waiters = core::mem::take(&mut sched.entries[id].waiters);
        if let Some(message) = failure {
            sched.entries[id].failed = Some(message);
        }
        sched.entries[id].finished = true;
        sched.entries[id].queued = false;
        for waiter in waiters {
            sv_task_make_ready(sched, waiter);
        }
        driver = sched
            .drivers
            .last()
            .copied()
            .unwrap_or_else(sv_os_main_token);
    }
    // Control returns to the driver that resumed this task; `sv_task_run_one`
    // pops its stack frame, resets `current`/`running` and reaps the context.
    unsafe { sv_os_yield_to_driver(driver) };
    super::sv_fail("Sylva task runtime error: 已结束的协程意外恢复执行");
}

/// Fails the currently running coroutine with `message`; the scheduler never
/// resumes it again. Used by `raise(...)` inside a task and by `await` when a
/// waited task has failed.
pub(crate) fn sv_task_fail_current(message: String) -> ! {
    let id = sv_sched_cell().borrow().current;
    if id == 0 {
        super::sv_fail(&format!("Sylva task runtime error: {message}"));
    }
    sv_task_finish(id, Some(message));
}

/// Builtin `raise(message)`: fails the current task, or exits with a clear
/// diagnostic when called outside any task.
pub(crate) fn sv_task_raise(message: String) -> ! {
    sv_task_fail_current(message)
}

/// Cooperatively yields the current task to the back of the ready queue.
pub(crate) fn sv_task_yield() {
    let current = sv_task_current();
    if current == 0 {
        return;
    }
    {
        let sched = sv_task_rt_state();
        sv_task_make_ready(sched, current);
    }
    sv_task_suspend_current();
}

/// Yields after a short pause; used by non-blocking I/O polling loops so idle
/// waiting tasks do not burn CPU or starve the accept loop.
pub(crate) fn sv_task_pause() {
    sv_os_sleep_ms(1);
    sv_task_yield();
}

/// Builtin `sleep_ms(ms)`: waits at least `ms` milliseconds. Inside a task the
/// wait is cooperative (other tasks keep running); at top level it sleeps the
/// OS thread.
pub(crate) fn sv_sleep_ms(ms: i64) {
    if ms < 0 {
        sv_task_raise(format!("sleep_ms 需要非负毫秒数，收到 {ms}"));
    }
    if sv_task_current() == 0 {
        sv_os_sleep_ms(ms as u64);
        return;
    }
    let deadline = sv_now_ms().saturating_add(ms as u64);

    loop {
        let now = sv_now_ms();
        if now >= deadline {
            return;
        }
        sv_task_yield();
        let after = sv_now_ms();
        if after < deadline && after == now {
            sv_os_sleep_ms(1);
        }
    }
}

fn sv_task_next_ready() -> Option<(usize, SvToken)> {
    let sched = sv_task_rt_state();
    while let Some(id) = sched.queue.pop_front() {
        if let Some(entry) = sched.entries.get_mut(id) {
            entry.queued = false;
            if !entry.finished && !entry.handle.is_null() {
                return Some((id, entry.handle));
            }
        }
    }
    None
}

fn sv_task_reap(id: usize) {
    let finished_handle = {
        let sched = sv_task_rt_state();
        let entry = &mut sched.entries[id];
        if entry.finished && !entry.handle.is_null() {
            let raw = entry.handle;
            entry.handle = core::ptr::null_mut();
            Some(raw)
        } else {
            None
        }
    };
    if let Some(raw) = finished_handle {
        unsafe { sv_os_delete(raw) };
    }
}

/// Runs exactly one ready task until it finishes or yields. May be called from
/// the main context or from inside a task (for example the HTTP accept loop
/// spawned as `spawn(server.listen(...))`): the caller's context becomes the
/// top driver on the scheduler stack and is resumed whenever the task yields.
/// Returns `false` when no task is ready.
pub(crate) fn sv_task_run_one() -> bool {
    sv_os_init();
    let Some((id, handle)) = sv_task_next_ready() else {
        return false;
    };
    let (caller_running, caller_current) = {
        let sched = sv_task_rt_state();
        // The context that is executing this call becomes the driver: either
        // the main context (current == 0) or an outer task running a nested
        // scheduling round (current == that task's id, e.g. the task executing
        // `server.listen(...)`). Both pieces of state must be restored when
        // control comes back here, otherwise the outer task would keep running
        // with `current == 0` and be mistaken for top-level code.
        let caller = sched.running;
        let caller_current = sched.current;
        sched.drivers.push(caller);
        sched.current = id;
        sched.running = handle;
        (caller, caller_current)
    };
    unsafe { sv_os_resume(caller_running, handle) };
    let finished = {
        let sched = sv_task_rt_state();
        sched.drivers.pop();
        // Control is back in the caller's context: restore it as the running one.
        sched.running = caller_running;
        sched.current = caller_current;
        sched.entries[id].finished
    };
    if finished {
        sv_task_reap(id);
    }
    true
}

/// Runs one scheduling round: each task that was ready when the round started
/// is resumed at most once. Tasks spawned or re-queued during the round wait
/// for the next round, which keeps the accept loop and polling fair.
pub(crate) fn sv_task_run_round() -> usize {
    let ready = sv_sched_cell().borrow().queue.len();
    let mut processed = 0usize;
    for _ in 0..ready {
        if sv_task_run_one() {
            processed += 1;
        } else {
            break;
        }
    }
    processed
}

/// Slot 0 of the scheduler table is reserved for the top-level (main) context;
/// real tasks are numbered from 1, so `current == 0` unambiguously means "not
/// inside any task" and `await` at top level drives the scheduler itself.
fn sv_sched_init() {
    let sched = sv_task_rt_state();
    if sched.entries.is_empty() {
        sched.entries.push(SvSchedEntry {
            handle: core::ptr::null_mut(),
            finished: true,
            queued: false,
            failed: None,
            taken: true,
            waiters: Vec::new(),
        });
    }
}

pub(crate) fn sv_task_spawn<T: 'static, F: FnOnce() -> T + 'static>(func: F) -> SvTask<T> {
    sv_os_init();
    let shared = Rc::new(RefCell::new(SvTaskResult::Pending));
    sv_sched_init();
    let id = {
        let sched = sv_task_rt_state();
        sched.entries.push(SvSchedEntry {
            handle: core::ptr::null_mut(),
            finished: false,
            queued: false,
            failed: None,
            taken: false,
            waiters: Vec::new(),
        });
        sched.entries.len() - 1
    };
    let start = Box::new(SvTaskStart {
        id,
        shared: shared.clone(),
        func: Some(Box::new(func)),
    });
    let handle = unsafe { sv_os_create(sv_task_entry::<T>, Box::into_raw(start) as *mut c_void) };
    if handle.is_null() {
        sv_sched_cell().borrow_mut().entries[id].finished = true;
        super::sv_fail("Sylva task runtime error: 无法创建协程（系统资源不足）");
    }
    {
        let sched = sv_task_rt_state();
        sched.entries[id].handle = handle;
        sv_task_make_ready(sched, id);
    }
    SvTask { id, shared }
}

/// Suspends the currently running task and transfers control to the context
/// that is driving the scheduler on its behalf (the main loop, or the outer
/// task that called `sv_task_run_round`).
fn sv_task_suspend_current() {
    let (driver, _current) = {
        let sched = sv_task_rt_state();
        let driver = sched
            .drivers
            .last()
            .copied()
            .unwrap_or_else(sv_os_main_token);
        (driver, sched.current)
    };
    unsafe { sv_os_yield_to_driver(driver) };
}

pub(crate) fn sv_task_wait<T: 'static>(task: &SvTask<T>) -> Result<T, String> {
    sv_os_init();
    let current = sv_task_current();
    let mut registered_waiter = false;
    loop {
        {
            let sched = sv_sched_cell().borrow();
            let entry = &sched.entries[task.id];
            if let Some(message) = &entry.failed {
                let message = message.clone();
                drop(sched);
                sv_sched_cell().borrow_mut().entries[task.id].taken = true;
                return Err(message);
            }
        }
        {
            let mut state = task.shared.borrow_mut();
            if let SvTaskResult::Done(slot) = &mut *state {
                return match slot.take() {
                    Some(value) => Ok(value),
                    None => Err("任务结果已经被取走，不能重复 await".into()),
                };
            }
        }
        if current == 0 {
            if !sv_task_run_one() {
                // Nothing runnable right now. Top-level code awaiting a task
                // that is parked cooperatively (sleep_ms / I/O polling) must
                // keep driving time forward instead of giving up.
                sv_os_sleep_ms(1);
            }
        } else {
            let handle;
            {
                let sched = sv_task_rt_state();
                let entry = &mut sched.entries[task.id];
                if !entry.finished && !entry.waiters.contains(&current) {
                    entry.waiters.push(current);
                    registered_waiter = true;
                }
                handle = sched.entries[task.id].handle;
            }
            // The awaited task may have produced its result between the check
            // above and registering as a waiter (single thread, but a finished
            // task is not resumed again by the scheduler): never block in that
            // case, and otherwise clear the waiter mark once resumed because
            // both success and failure wake every registered waiter.
            if sv_sched_cell().borrow().entries[task.id].finished {
                if registered_waiter {
                    let sched = sv_task_rt_state();
                    sched.entries[task.id].waiters.retain(|id| *id != current);
                }
                continue;
            }
            let _ = handle;
            sv_task_suspend_current();
            if registered_waiter {
                // We were woken because the task finished (either outcome);
                // loop around to collect the result or the failure message.
                let sched = sv_task_rt_state();
                sched.entries[task.id].waiters.retain(|id| *id != current);
                registered_waiter = false;
            }
        }
    }
}

/// Implements `await(task)`: returns the task result, or fails the awaiting
/// task. Top-level await failures terminate the program with exit code 1 and a
/// diagnostic; failures inside another task propagate to that task.
pub(crate) fn sv_task_await_or_fail<T: 'static>(task: &SvTask<T>) -> T {
    match sv_task_wait(task) {
        Ok(value) => value,
        Err(message) => {
            if sv_task_current() == 0 {
                super::sv_fail(&format!("Sylva task runtime error: 等待任务失败：{message}"));
            }
            sv_task_fail_current(format!("等待任务失败：{message}"));
        }
    }
}

/// Runs every ready task until the queue is empty. Called by `server.listen`
/// for graceful draining.
pub(crate) fn sv_task_drain() {
    while sv_task_run_one() {}
}

/// Releases task contexts left suspended at program exit, reports failures that
/// nobody awaited and exits non-zero when any task was left in a failed state.
/// Called once at the end of `main` after the final drain.
pub(crate) fn sv_task_shutdown() {
    let mut problems: Vec<String> = Vec::new();
    let mut leftovers: Vec<SvToken> = Vec::new();
    {
        let sched = sv_task_rt_state();
        for (id, entry) in sched.entries.iter_mut().enumerate() {
            if id == 0 {
                continue;
            }
            if entry.finished {
                if let Some(message) = &entry.failed {
                    if !entry.taken {
                        problems.push(format!("任务 #{id} 失败：{message}"));
                    }
                }
            } else if !entry.handle.is_null() {
                leftovers.push(entry.handle);
                entry.handle = core::ptr::null_mut();
                entry.finished = true;
            }
        }
    }
    for handle in leftovers {
        unsafe { sv_os_delete(handle) };
    }
    if !problems.is_empty() {
        for problem in &problems {
            super::sv_eprintln(&format!("Sylva task runtime error: {problem}"));
        }
        super::sv_exit(1);
    }
}
"####;
