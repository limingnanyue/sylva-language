pub(crate) const LINUX_RUNTIME: &str = r#####"
#![allow(dead_code, unused_imports, unused_mut, unused_parens, unused_variables, unused_assignments, unused_comparisons, arithmetic_overflow, unreachable_code)]
extern crate alloc;
use alloc::format;
use alloc::string::String;

fn sv_print(text: &str) {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(text.as_bytes());
    let _ = lock.flush();
}

fn sv_println(text: &str) {
    sv_print(text);
    sv_print("\n");
}

fn sv_fail(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(1)
}

fn sv_eprintln(message: &str) {
    eprintln!("{message}");
}

fn sv_exit(code: u32) -> ! {
    std::process::exit(code as i32)
}

fn sv_entropy_seed() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let stack_marker = 0u8;
    now ^ (std::process::id() as u64).rotate_left(32)
        ^ (&stack_marker as *const u8 as usize as u64).rotate_left(17)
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

"#####;
