use crate::ast::{AssignTarget, Expr, ExprKind, FStringPart, Function, Stmt, Type};
use crate::literal::{
    float_literal_text, is_float_literal, is_integer_literal, signed_integer_literal,
};
use crate::semantic::{numeric_promotion, CheckedProgram};
use std::cell::Cell;

const WINDOWS_RUNTIME: &str = r####"#![no_std]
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
fn panic(_info: &PanicInfo) -> ! {
    sv_write(0xFFFF_FFF4, b"Sylva runtime panic\n");
    unsafe { ExitProcess(101) }
}
"####;

const LINUX_RUNTIME: &str = r####"#![allow(dead_code, unused_imports, unused_mut, unused_parens, unused_variables, unused_assignments, unused_comparisons, arithmetic_overflow, unreachable_code)]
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
"####;

pub fn generate_rust(checked: &CheckedProgram) -> Result<String, String> {
    let mut out = String::from(if cfg!(windows) {
        WINDOWS_RUNTIME
    } else {
        LINUX_RUNTIME
    });
    out.push('\n');
    for function in &checked.program.functions {
        emit_function(&mut out, function, checked)?;
        out.push('\n');
    }
    let emitter = Emitter {
        checked,
        return_type: None,
        temp_counter: Cell::new(0),
    };
    if cfg!(windows) {
        out.push_str("#[no_mangle]\npub extern \"system\" fn mainCRTStartup() -> ! {\n");
        line(&mut out, 1, "unsafe { SetConsoleOutputCP(65001); }");
        emitter.statements(&mut out, &checked.program.statements, 1)?;
        line(&mut out, 1, "unsafe { ExitProcess(0) }");
        out.push_str("}\n");
    } else {
        out.push_str("fn main() {\n");
        emitter.statements(&mut out, &checked.program.statements, 1)?;
        out.push_str("}\n");
    }
    Ok(out)
}

fn emit_function(
    out: &mut String,
    function: &Function,
    checked: &CheckedProgram,
) -> Result<(), String> {
    let (param_types, return_type) = &checked.function_types[&function.name];
    let params = function
        .params
        .iter()
        .enumerate()
        .map(|(index, param)| {
            format!(
                "mut {}: {}",
                ident(param.binding),
                rust_type(&param_types[index])
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let ret = if *return_type == Type::Void {
        String::new()
    } else {
        format!(" -> {}", rust_type(return_type))
    };
    line(
        out,
        0,
        &format!("fn {}({params}){ret} {{", function_name(&function.name)),
    );
    let emitter = Emitter {
        checked,
        return_type: Some(return_type.clone()),
        temp_counter: Cell::new(0),
    };
    emitter.statements(out, &function.body, 1)?;
    if *return_type != Type::Void {
        line(
            out,
            1,
            "sv_fail(\"Sylva internal error: function exited without return\");",
        );
    }
    line(out, 0, "}");
    Ok(())
}

struct Emitter<'a> {
    checked: &'a CheckedProgram,
    return_type: Option<Type>,
    temp_counter: Cell<usize>,
}

impl Emitter<'_> {
    fn statements(
        &self,
        out: &mut String,
        statements: &[Stmt],
        depth: usize,
    ) -> Result<(), String> {
        for statement in statements {
            self.statement(out, statement, depth)?;
        }
        Ok(())
    }

    fn statement(&self, out: &mut String, statement: &Stmt, depth: usize) -> Result<(), String> {
        match statement {
            Stmt::Let {
                binding, ty, value, ..
            } => {
                let declared = ty
                    .clone()
                    .or_else(|| value.ty.clone())
                    .ok_or_else(|| "内部错误：let 缺少类型信息".to_string())?;
                let initializer = if declared.is_reference() {
                    self.ref_expr(value, &declared)?
                } else {
                    let text = self.expr(value)?;
                    self.coerce(text, value.ty.as_ref(), &declared)?
                };
                line(
                    out,
                    depth,
                    &format!(
                        "let mut {}: {} = {initializer};",
                        ident(*binding),
                        rust_type(&declared)
                    ),
                );
            }
            Stmt::Assign {
                target, op, value, ..
            } => {
                let operator = if op == "//=" { "/=" } else { op.as_str() };
                match target {
                    AssignTarget::Name { binding, .. } => {
                        let info = self.binding(*binding)?;
                        let rhs = self.expr(value)?;
                        let rhs = self.coerce(rhs, value.ty.as_ref(), &info.ty)?;
                        line(
                            out,
                            depth,
                            &format!("{} {operator} {rhs};", ident(*binding)),
                        );
                    }
                    AssignTarget::Deref(inner) => {
                        let Some(ref_id) = inner.binding else {
                            return Err("内部错误：解引用赋值缺少引用绑定".into());
                        };
                        let ref_info = self.binding(ref_id)?;
                        let Type::Ref {
                            inner: target_ty, ..
                        } = &ref_info.ty
                        else {
                            return Err("内部错误：解引用目标不是引用类型".into());
                        };
                        let rhs = self.expr(value)?;
                        let rhs = self.coerce(rhs, value.ty.as_ref(), target_ty)?;
                        line(
                            out,
                            depth,
                            &format!("(*{}) {operator} {rhs};", ident(ref_id)),
                        );
                    }
                }
            }
            Stmt::Expr(expression) => {
                line(out, depth, &format!("{};", self.expr(expression)?));
            }
            Stmt::Return(value, _) => {
                if let Some(value) = value {
                    let text = self.expr(value)?;
                    let target = self
                        .return_type
                        .as_ref()
                        .ok_or_else(|| "内部错误：return 缺少函数返回类型".to_string())?;
                    let text = self.coerce(text, value.ty.as_ref(), target)?;
                    line(out, depth, &format!("return {text};"));
                } else {
                    line(out, depth, "return;");
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (index, (condition, body)) in branches.iter().enumerate() {
                    let keyword = if index == 0 { "if" } else { "else if" };
                    line(
                        out,
                        depth,
                        &format!("{keyword} {} {{", self.expr(condition)?),
                    );
                    self.statements(out, body, depth + 1)?;
                    line(out, depth, "}");
                }
                if let Some(body) = otherwise {
                    line(out, depth, "else {");
                    self.statements(out, body, depth + 1)?;
                    line(out, depth, "}");
                }
            }
            Stmt::While { condition, body } => {
                line(out, depth, &format!("while {} {{", self.expr(condition)?));
                self.statements(out, body, depth + 1)?;
                line(out, depth, "}");
            }
            Stmt::ForRange {
                binding,
                start,
                end,
                step,
                body,
                ..
            } => {
                let prefix = format!("sv_range_{}", binding);
                let start_text = self.expr(start)?;
                let start_text = self.coerce(start_text, start.ty.as_ref(), &Type::I64)?;
                let end_text = self.expr(end)?;
                let end_text = self.coerce(end_text, end.ty.as_ref(), &Type::I64)?;
                let step_text = if let Some(step) = step {
                    let text = self.expr(step)?;
                    self.coerce(text, step.ty.as_ref(), &Type::I64)?
                } else {
                    "1i64".to_string()
                };
                line(
                    out,
                    depth,
                    &format!("let {prefix}_start: i64 = {start_text};"),
                );
                line(out, depth, &format!("let {prefix}_end: i64 = {end_text};"));
                line(
                    out,
                    depth,
                    &format!("let {prefix}_step: i64 = {step_text};"),
                );
                line(
                    out,
                    depth,
                    &format!(
                        "for mut {} in SvRange::new({prefix}_start, {prefix}_end, {prefix}_step) {{",
                        ident(*binding)
                    ),
                );
                self.statements(out, body, depth + 1)?;
                line(out, depth, "}");
            }
            Stmt::Break(_) => line(out, depth, "break;"),
            Stmt::Continue(_) => line(out, depth, "continue;"),
        }
        Ok(())
    }

    fn binding(&self, id: usize) -> Result<&crate::semantic::BindingInfo, String> {
        self.checked
            .bindings
            .get(&id)
            .ok_or_else(|| format!("内部错误：找不到变量绑定 {id}"))
    }

    fn expr(&self, expression: &Expr) -> Result<String, String> {
        if is_integer_literal(expression) {
            return integer_literal_expr(expression);
        }
        if is_float_literal(expression) {
            return float_literal_expr(expression);
        }
        match &expression.kind {
            ExprKind::Int(_) | ExprKind::Float(_) => unreachable!(),
            ExprKind::Bool(value) => Ok(value.to_string()),
            ExprKind::String(value) => Ok(format!("String::from({})", rust_string(value))),
            ExprKind::FString(parts) => self.format_expr(parts),
            ExprKind::Name(_) => {
                let Some(binding) = expression.binding else {
                    return Err("内部错误：变量引用缺少绑定".into());
                };
                let name = ident(binding);
                if expression.ty == Some(Type::String) {
                    Ok(format!("{name}.clone()"))
                } else {
                    Ok(name)
                }
            }
            ExprKind::Unary { op, value } => {
                let text = self.expr(value)?;
                match op.as_str() {
                    "not" => Ok(format!("(!{text})")),
                    "+" => Ok(format!("({text})")),
                    "-" => Ok(format!("(-{text})")),
                    other => Err(format!("内部错误：不支持的一元运算符 `{other}`")),
                }
            }
            ExprKind::Binary { left, op, right } => {
                let left_text = self.expr(left)?;
                let right_text = self.expr(right)?;
                if matches!(op.as_str(), "and" | "or") {
                    let operator = if op == "and" { "&&" } else { "||" };
                    return Ok(format!("({left_text} {operator} {right_text})"));
                }
                if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") {
                    let left_ty = left
                        .ty
                        .as_ref()
                        .ok_or_else(|| "内部错误：比较左值缺少类型".to_string())?;
                    let right_ty = right
                        .ty
                        .as_ref()
                        .ok_or_else(|| "内部错误：比较右值缺少类型".to_string())?;
                    if left_ty.is_numeric() && right_ty.is_numeric() {
                        let target = numeric_promotion(left_ty, right_ty)
                            .ok_or_else(|| "内部错误：比较数值没有公共类型".to_string())?;
                        let left_text = self.coerce(left_text, Some(left_ty), &target)?;
                        let right_text = self.coerce(right_text, Some(right_ty), &target)?;
                        return Ok(format!("({left_text} {op} {right_text})"));
                    }
                    return Ok(format!("({left_text} {op} {right_text})"));
                }
                if op == "@" {
                    return Err("不支持矩阵运算符 `@`".into());
                }
                let target = expression
                    .ty
                    .as_ref()
                    .ok_or_else(|| "内部错误：二元表达式缺少结果类型".to_string())?;
                let left_text = self.coerce(left_text, left.ty.as_ref(), target)?;
                let right_text = self.coerce(right_text, right.ty.as_ref(), target)?;
                let operator = match op.as_str() {
                    "//" => "/",
                    other => other,
                };
                Ok(format!("({left_text} {operator} {right_text})"))
            }
            ExprKind::Ref { .. } => Err("内部错误：引用表达式出现在值上下文".into()),
            ExprKind::Deref { value } => {
                let Some(ref_id) = value.binding else {
                    return Err("内部错误：解引用缺少引用绑定".into());
                };
                let info = self.binding(ref_id)?;
                let Type::Ref { inner, .. } = &info.ty else {
                    return Err("内部错误：解引用目标不是引用类型".into());
                };
                let text = format!("(*{})", ident(ref_id));
                if **inner == Type::String {
                    Ok(format!("{text}.clone()"))
                } else {
                    Ok(text)
                }
            }
            ExprKind::Call { name, args } if name == "print" => self.print_expr(args),
            ExprKind::Call { name, args } => {
                let params = self
                    .checked
                    .function_types
                    .get(name)
                    .map(|(params, _)| params.clone())
                    .ok_or_else(|| format!("内部错误：找不到函数 `{name}`"))?;
                let mut rendered = Vec::new();
                for (arg, param) in args.iter().zip(params.iter()) {
                    if param.is_reference() {
                        rendered.push(self.ref_argument(arg, param)?);
                    } else {
                        let text = self.expr(arg)?;
                        rendered.push(self.coerce(text, arg.ty.as_ref(), param)?);
                    }
                }
                Ok(format!("{}({})", function_name(name), rendered.join(", ")))
            }
        }
    }

    fn ref_expr(&self, expression: &Expr, target: &Type) -> Result<String, String> {
        let Type::Ref { mutable, .. } = target else {
            return Err("内部错误：引用初始化目标不是引用类型".into());
        };
        match &expression.kind {
            ExprKind::Ref { value, .. } => {
                let ExprKind::Name(_) = &value.kind else {
                    return Err("内部错误：借用目标不是变量".into());
                };
                let Some(binding) = value.binding else {
                    return Err("内部错误：借用目标缺少绑定".into());
                };
                if *mutable {
                    Ok(format!("&mut {}", ident(binding)))
                } else {
                    Ok(format!("&{}", ident(binding)))
                }
            }
            ExprKind::Name(_) => {
                let Some(binding) = expression.binding else {
                    return Err("内部错误：引用重借用缺少绑定".into());
                };
                if *mutable {
                    Ok(format!("&mut *{}", ident(binding)))
                } else {
                    Ok(format!("&*{}", ident(binding)))
                }
            }
            _ => Err("内部错误：引用初始化表达式形态无效".into()),
        }
    }

    fn ref_argument(&self, argument: &Expr, target: &Type) -> Result<String, String> {
        self.ref_expr(argument, target)
    }

    fn fresh_temp(&self) -> String {
        let index = self.temp_counter.get();
        self.temp_counter.set(index + 1);
        format!("sv_tmp_{index}")
    }

    fn print_expr(&self, args: &[Expr]) -> Result<String, String> {
        if let [Expr {
            kind: ExprKind::FString(parts),
            ..
        }] = args
        {
            let formatted = self.format_expr(parts)?;
            return Ok(format!("sv_println(&{formatted})"));
        }
        if args.is_empty() {
            return Ok("sv_println(\"\")".into());
        }
        let format = (0..args.len()).map(|_| "{}").collect::<Vec<_>>().join(" ");
        let mut bindings = Vec::new();
        let mut names = Vec::new();
        for arg in args {
            let name = self.fresh_temp();
            let expression = self.expr(arg)?;
            names.push(name.clone());
            bindings.push((name, expression));
        }
        let tail = format!(
            "sv_println(&format!({}, {}));",
            rust_string(&format),
            names.join(", ")
        );
        Ok(block_expression(&bindings, tail))
    }

    fn format_expr(&self, parts: &[FStringPart]) -> Result<String, String> {
        let mut format = String::new();
        let mut bindings = Vec::new();
        let mut names = Vec::new();
        for part in parts {
            match part {
                FStringPart::Text(text) => {
                    for ch in text.chars() {
                        if ch == '{' || ch == '}' {
                            format.push(ch);
                        }
                        format.push(ch);
                    }
                }
                FStringPart::Value(value) => {
                    format.push_str("{}");
                    let name = self.fresh_temp();
                    let expression = self.expr(value)?;
                    names.push(name.clone());
                    bindings.push((name, expression));
                }
            }
        }
        let tail = format!("format!({}{})", rust_string(&format), format_args(names));
        Ok(block_expression(&bindings, tail))
    }

    fn coerce(
        &self,
        expression: String,
        source: Option<&Type>,
        target: &Type,
    ) -> Result<String, String> {
        let Some(source) = source else {
            return Ok(expression);
        };
        if source == target {
            return Ok(expression);
        }
        if source.is_numeric() && target.is_numeric() {
            return Ok(format!("({expression} as {})", rust_type(target)));
        }
        Err(format!("内部错误：无法从 {source} 转换到 {target}"))
    }
}

fn block_expression(bindings: &[(String, String)], tail: String) -> String {
    if bindings.is_empty() {
        return tail;
    }
    let mut out = String::from("{ ");
    for (name, expression) in bindings {
        out.push_str(&format!("let {name} = {expression}; "));
    }
    out.push_str(&tail);
    out.push_str(" }");
    out
}

fn format_args(values: Vec<String>) -> String {
    if values.is_empty() {
        String::new()
    } else {
        format!(", {}", values.join(", "))
    }
}

fn integer_literal_expr(expression: &Expr) -> Result<String, String> {
    let value = match signed_integer_literal(expression) {
        Some(result) => result?,
        None => return Err("内部错误：不是整数常量".into()),
    };
    let ty = expression
        .ty
        .as_ref()
        .ok_or_else(|| "内部错误：整数常量缺少类型".to_string())?;
    match ty {
        Type::I32 if value == i32::MIN as i128 => Ok("i32::MIN".into()),
        Type::I64 if value == i64::MIN as i128 => Ok("i64::MIN".into()),
        Type::I32 => Ok(format!("({value}i32)")),
        Type::I64 => Ok(format!("({value}i64)")),
        Type::U32 => Ok(format!("({value}u32)")),
        Type::U64 => Ok(format!("({value}u64)")),
        Type::F32 | Type::F64 => Ok(format!("(({value}i128) as {})", rust_type(ty))),
        _ => Err(format!("内部错误：整数常量类型为 {ty}")),
    }
}

fn float_literal_expr(expression: &Expr) -> Result<String, String> {
    let mut text =
        float_literal_text(expression).ok_or_else(|| "内部错误：不是浮点常量".to_string())?;
    if let Some(stripped) = text.strip_prefix('+') {
        text = stripped.to_string();
    }
    let ty = expression
        .ty
        .as_ref()
        .ok_or_else(|| "内部错误：浮点常量缺少类型".to_string())?;
    match ty {
        Type::F32 => Ok(format!("({text}f32)")),
        Type::F64 => Ok(format!("({text}f64)")),
        _ => Err(format!("内部错误：浮点常量类型为 {ty}")),
    }
}

fn rust_type(ty: &Type) -> String {
    match ty {
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::F32 => "f32".into(),
        Type::F64 => "f64".into(),
        Type::Bool => "bool".into(),
        Type::String => "String".into(),
        Type::Void => "()".into(),
        Type::Ref { mutable, inner } => {
            if *mutable {
                format!("&mut {}", rust_type(inner))
            } else {
                format!("&{}", rust_type(inner))
            }
        }
    }
}

fn ident(binding: usize) -> String {
    format!("sv_v_{binding}")
}

fn function_name(name: &str) -> String {
    format!(
        "sylva_fn_{}",
        name.as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

fn rust_string(value: &str) -> String {
    format!("{value:?}")
}

fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"    ".repeat(depth));
    out.push_str(text);
    out.push('\n');
}
