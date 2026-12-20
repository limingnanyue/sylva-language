pub(crate) const WINDOWS_RUNTIME: &str = r#####"
#![no_std]
#![no_main]
#![allow(dead_code, unused_imports, unused_mut, unused_parens, unused_variables, unused_assignments, unused_comparisons, arithmetic_overflow, unreachable_code, unsafe_op_in_unsafe_fn)]
extern crate alloc;
use alloc::format;
use alloc::string::String;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::global_asm;
use core::panic::PanicInfo;

#[no_mangle]
pub static _fltused: i32 = 0;

global_asm!(r#"
.text
.global memcpy
memcpy:
    mov rax, rcx
    test r8, r8
    jz .Lsv_memcpy_done
    xor r9d, r9d
.Lsv_memcpy_loop:
    mov r10b, byte ptr [rdx + r9]
    mov byte ptr [rcx + r9], r10b
    inc r9
    cmp r9, r8
    jb .Lsv_memcpy_loop
.Lsv_memcpy_done:
    ret

.global memset
memset:
    mov rax, rcx
    test r8, r8
    jz .Lsv_memset_done
    xor r9d, r9d
.Lsv_memset_loop:
    mov byte ptr [rcx + r9], dl
    inc r9
    cmp r9, r8
    jb .Lsv_memset_loop
.Lsv_memset_done:
    ret

.global memmove
memmove:
    mov rax, rcx
    test r8, r8
    jz .Lsv_memmove_done
    cmp rcx, rdx
    je .Lsv_memmove_done
    jb .Lsv_memmove_forward
    mov r9, rdx
    add r9, r8
    cmp rcx, r9
    jae .Lsv_memmove_forward
    mov r9, r8
.Lsv_memmove_backward_loop:
    dec r9
    mov r10b, byte ptr [rdx + r9]
    mov byte ptr [rcx + r9], r10b
    test r9, r9
    jnz .Lsv_memmove_backward_loop
    ret
.Lsv_memmove_forward:
    xor r9d, r9d
.Lsv_memmove_forward_loop:
    cmp r9, r8
    jae .Lsv_memmove_done
    mov r10b, byte ptr [rdx + r9]
    mov byte ptr [rcx + r9], r10b
    inc r9
    jmp .Lsv_memmove_forward_loop
.Lsv_memmove_done:
    ret

.global memcmp
memcmp:
    xor eax, eax
    test r8, r8
    jz .Lsv_memcmp_done
    xor r9d, r9d
.Lsv_memcmp_loop:
    movzx eax, byte ptr [rcx + r9]
    movzx r10d, byte ptr [rdx + r9]
    sub eax, r10d
    jnz .Lsv_memcmp_done
    inc r9
    cmp r9, r8
    jb .Lsv_memcmp_loop
.Lsv_memcmp_done:
    ret

.global bcmp
bcmp:
    jmp memcmp

.global strlen
strlen:
    xor eax, eax
.Lsv_strlen_loop:
    cmp byte ptr [rcx + rax], 0
    je .Lsv_strlen_done
    inc rax
    jmp .Lsv_strlen_loop
.Lsv_strlen_done:
    ret

.global __CxxFrameHandler3
__CxxFrameHandler3:
    ret

# MSVC-style stack probe used by rustc for frames larger than one page.
# rax holds the frame size; the routine touches each page below the caller's
# stack pointer in order, preserves rax (the caller subtracts it afterwards)
# and never moves rsp. Mirrors the mingw-w64 x64 chkstk implementation.
.global __chkstk
__chkstk:
    push rcx
    push rax
    cmp rax, 0x1000
    lea rcx, [rsp + 24]
    jb .Lsv_chkstk_done
.Lsv_chkstk_loop:
    sub rcx, 0x1000
    test byte ptr [rcx], 0
    sub rax, 0x1000
    cmp rax, 0x1000
    ja .Lsv_chkstk_loop
.Lsv_chkstk_done:
    sub rcx, rax
    test byte ptr [rcx], 0
    pop rax
    pop rcx
    ret
"#);

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetStdHandle(n_std_handle: u32) -> isize;
    fn WriteFile(
        h_file: isize,
        buffer: *const u8,
        bytes_to_write: u32,
        bytes_written: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
    fn ExitProcess(exit_code: u32) -> !;
    fn GetProcessHeap() -> *mut core::ffi::c_void;
    fn HeapAlloc(heap: *mut core::ffi::c_void, flags: u32, bytes: usize) -> *mut u8;
    fn HeapFree(heap: *mut core::ffi::c_void, flags: u32, memory: *mut u8) -> i32;
    fn SetConsoleOutputCP(code_page: u32) -> i32;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn QueryPerformanceCounter(performance_count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(performance_frequency: *mut i64) -> i32;
}

struct WinHeap;

unsafe impl GlobalAlloc for WinHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let heap = GetProcessHeap();
        if layout.align() <= 16 {
            HeapAlloc(heap, 0, layout.size().max(1))
        } else {
            let total = layout
                .size()
                .saturating_add(layout.align())
                .saturating_add(core::mem::size_of::<usize>());
            let raw = HeapAlloc(heap, 0, total);
            if raw.is_null() {
                return core::ptr::null_mut();
            }
            let addr = raw as usize + core::mem::size_of::<usize>();
            let aligned = (addr + layout.align() - 1) & !(layout.align() - 1);
            (aligned as *mut usize).write(raw as usize);
            aligned as *mut u8
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let raw = if layout.align() <= 16 {
            ptr
        } else {
            (*(ptr as *mut usize).sub(1)) as *mut u8
        };
        HeapFree(GetProcessHeap(), 0, raw);
    }
}

#[global_allocator]
static ALLOCATOR: WinHeap = WinHeap;

fn sv_write(handle: u32, bytes: &[u8]) {
    let mut offset = 0usize;
    while offset < bytes.len() {
        let remaining = bytes.len() - offset;
        let chunk = remaining.min(u32::MAX as usize) as u32;
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                GetStdHandle(handle),
                bytes.as_ptr().add(offset),
                chunk,
                &mut written,
                core::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            break;
        }
        offset += written as usize;
    }
}

fn sv_print(text: &str) {
    sv_write(0xFFFF_FFF5, text.as_bytes());
}

fn sv_println(text: &str) {
    sv_print(text);
    sv_print("\n");
}

fn sv_fail(message: &str) -> ! {
    sv_write(0xFFFF_FFF4, message.as_bytes());
    sv_write(0xFFFF_FFF4, b"\n");
    unsafe { ExitProcess(1) }
}

fn sv_eprintln(message: &str) {
    sv_write(0xFFFF_FFF4, message.as_bytes());
    sv_write(0xFFFF_FFF4, b"\n");
}

fn sv_exit(code: u32) -> ! {
    unsafe { ExitProcess(code) }
}

fn sv_entropy_seed() -> u64 {
    let mut performance_count = 0i64;
    let stack_marker = 0u8;
    let _ = unsafe { QueryPerformanceCounter(&mut performance_count) };
    let mut seed = performance_count as u64;
    seed ^= (unsafe { GetCurrentProcessId() } as u64).rotate_left(32);
    seed ^= (unsafe { GetCurrentThreadId() } as u64).rotate_left(17);
    seed ^= (&stack_marker as *const u8 as usize as u64).rotate_left(7);
    seed
}

struct SvRange {
    current: i64,
    end: i64,
    step: i64,
    done: bool,
}

impl SvRange {
    fn new(current: i64, end: i64, step: i64) -> Self {
        if step == 0 {
            sv_fail("Sylva runtime error: range step cannot be zero");
        }
        Self {
            current,
            end,
            step,
            done: false,
        }
    }
}

impl Iterator for SvRange {
    type Item = i64;

    fn next(&mut self) -> Option<i64> {
        if self.done {
            return None;
        }
        let proceed = if self.step > 0 {
            self.current < self.end
        } else {
            self.current > self.end
        };
        if !proceed {
            self.done = true;
            return None;
        }
        let value = self.current;
        match self.current.checked_add(self.step) {
            Some(next) => self.current = next,
            None => self.done = true,
        }
        Some(value)
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    sv_write(0xFFFF_FFF4, b"Sylva runtime panic");
    if let Some(location) = info.location() {
        let _ = core::fmt::Write::write_fmt(
            &mut SvStderrWriter,
            format_args!(" at {}:{}", location.file(), location.line()),
        );
    }
    sv_write(0xFFFF_FFF4, b"\n");
    unsafe { ExitProcess(101) }
}

struct SvStderrWriter;

impl core::fmt::Write for SvStderrWriter {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        sv_write(0xFFFF_FFF4, text.as_bytes());
        Ok(())
    }
}

"#####;
