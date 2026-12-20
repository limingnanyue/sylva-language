use crate::ast::{
    AssignTarget, DimSpec, Expr, ExprKind, FStringPart, Function, Stmt, TensorDtype, TensorShape,
    Type,
};
use crate::literal::{
    float_literal_text, is_float_literal, is_integer_literal, signed_integer_literal,
};
use crate::semantic::{is_tensor_builtin, numeric_promotion, CheckedProgram};
use crate::shape;
use crate::tensor_runtime::TENSOR_RUNTIME;
use std::cell::Cell;
use std::collections::HashMap;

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
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn QueryPerformanceCounter(performance_count: *mut i64) -> i32;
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
"####;

pub fn generate_rust(checked: &CheckedProgram) -> Result<String, String> {
    let mut out = String::from(if cfg!(windows) {
        WINDOWS_RUNTIME
    } else {
        LINUX_RUNTIME
    });
    out.push('\n');
    if crate::semantic::program_uses_tensor(checked) {
        out.push_str(TENSOR_RUNTIME);
        out.push('\n');
    }
    for function in &checked.program.functions {
        emit_function(&mut out, function, checked)?;
        out.push('\n');
    }
    let emitter = Emitter {
        checked,
        return_type: None,
        temp_counter: Cell::new(0),
        symbol_locals: HashMap::new(),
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
    for (index, param) in function.params.iter().enumerate() {
        let (shape, place) = match &param_types[index] {
            Type::Tensor { shape, .. } => (shape, ident(param.binding)),
            Type::Ref { inner, .. } => match inner.as_ref() {
                Type::Tensor { shape, .. } => (shape, format!("(*{})", ident(param.binding))),
                _ => continue,
            },
            _ => continue,
        };
        if let Some(pattern) = tensor_shape_pattern(shape) {
            let label = format!("函数 `{}` 的参数 `{}`", function.name, param.name);
            line(
                out,
                1,
                &format!(
                    "sv_tensor_expect_shape(&{place}, &{pattern}, {});",
                    rust_string(&label)
                ),
            );
        }
    }
    let mut symbol_locals: HashMap<String, String> = HashMap::new();
    for (index, param) in function.params.iter().enumerate() {
        let (shape, place) = match &param_types[index] {
            Type::Tensor { shape, .. } => (shape, ident(param.binding)),
            Type::Ref { inner, .. } => match inner.as_ref() {
                Type::Tensor { shape, .. } => (shape, format!("(*{})", ident(param.binding))),
                _ => continue,
            },
            _ => continue,
        };
        let TensorShape::Known(dims) = shape else {
            continue;
        };
        for (axis, dim) in dims.iter().enumerate() {
            let DimSpec::Symbol(name) = dim else {
                continue;
            };
            let access = format!("({place}).shape[{axis}]");
            if let Some(existing) = symbol_locals.get(name) {
                let message = format!(
                    "函数 `{}` 的符号维度 `{name}` 在参数间不一致",
                    function.name
                );
                line(
                    out,
                    1,
                    &format!(
                        "if {access} != {existing} {{ sv_tensor_fail({}); }}",
                        rust_string(&message)
                    ),
                );
            } else {
                let local = format!("sv_symbol_dim_{}", symbol_locals.len());
                line(out, 1, &format!("let {local} = {access};"));
                symbol_locals.insert(name.clone(), local);
            }
        }
    }
    let emitter = Emitter {
        checked,
        return_type: Some(return_type.clone()),
        temp_counter: Cell::new(0),
        symbol_locals,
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
    symbol_locals: HashMap<String, String>,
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
                let binding_type = self.binding(*binding)?.ty.clone();
                let tensor_binding = match &binding_type {
                    Type::Tensor { shape, .. } => Some((shape, ident(*binding))),
                    Type::Ref { inner, .. } => match inner.as_ref() {
                        Type::Tensor { shape, .. } => {
                            Some((shape, format!("(*{})", ident(*binding))))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((shape, place)) = tensor_binding {
                    if let Some(pattern) = tensor_shape_pattern(shape) {
                        line(
                            out,
                            depth,
                            &format!(
                                "sv_tensor_expect_shape(&{place}, &{pattern}, {});",
                                rust_string("变量形状标注")
                            ),
                        );
                    }
                    self.emit_tensor_symbol_checks(out, depth, shape, &place, "变量形状标注");
                }
            }
            Stmt::Assign {
                target, op, value, ..
            } => {
                let (place, target_type) = match target {
                    AssignTarget::Name { binding, .. } => {
                        let info = self.binding(*binding)?;
                        (ident(*binding), info.ty.clone())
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
                        (format!("(*{})", ident(ref_id)), target_ty.as_ref().clone())
                    }
                };
                if target_type.is_tensor() {
                    let rhs = if op == "=" {
                        let text = self.expr(value)?;
                        self.coerce(text, value.ty.as_ref(), &target_type)?
                    } else {
                        self.tensor_compound_expression(&place, &target_type, op, value)?
                    };
                    line(out, depth, &format!("{place} = {rhs};"));
                    if let Type::Tensor { shape, .. } = &target_type {
                        if let Some(pattern) = tensor_shape_pattern(shape) {
                            line(
                                out,
                                depth,
                                &format!(
                                    "sv_tensor_expect_shape(&{place}, &{pattern}, {});",
                                    rust_string("赋值结果")
                                ),
                            );
                        }
                        self.emit_tensor_symbol_checks(out, depth, shape, &place, "赋值结果");
                    }
                } else {
                    let operator = if op == "//=" { "/=" } else { op.as_str() };
                    let rhs = self.expr(value)?;
                    let rhs = self.coerce(rhs, value.ty.as_ref(), &target_type)?;
                    line(out, depth, &format!("{place} {operator} {rhs};"));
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
                    if let Type::Tensor { shape, .. } = target {
                        if let Some(pattern) = tensor_shape_pattern(shape) {
                            let temporary = self.fresh_temp();
                            line(out, depth, &format!("let {temporary} = {text};"));
                            line(
                                out,
                                depth,
                                &format!(
                                    "sv_tensor_expect_shape(&{temporary}, &{pattern}, {});",
                                    rust_string("函数返回值")
                                ),
                            );
                            self.emit_tensor_symbol_checks(
                                out,
                                depth,
                                shape,
                                &temporary,
                                "函数返回值",
                            );
                            line(out, depth, &format!("return {temporary};"));
                        } else {
                            line(out, depth, &format!("return {text};"));
                        }
                    } else {
                        line(out, depth, &format!("return {text};"));
                    }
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
                if matches!(
                    expression.ty,
                    Some(Type::String) | Some(Type::Tensor { .. })
                ) {
                    Ok(format!("{name}.clone()"))
                } else {
                    Ok(name)
                }
            }
            ExprKind::Unary { op, value } => {
                if value.ty.as_ref().is_some_and(Type::is_tensor) {
                    let Type::Tensor { dtype, .. } = value.ty.as_ref().unwrap() else {
                        unreachable!()
                    };
                    return match op.as_str() {
                        "-" => {
                            let operand = self.tensor_operand_ref(value)?;
                            Ok(format!(
                                "sv_tensor_neg_{}({operand})",
                                tensor_dtype_suffix(dtype)
                            ))
                        }
                        "+" => self.expr(value),
                        other => Err(format!("内部错误：Tensor 不支持一元运算符 `{other}`")),
                    };
                }
                let text = self.expr(value)?;
                match op.as_str() {
                    "not" => Ok(format!("(!{text})")),
                    "+" => Ok(format!("({text})")),
                    "-" => Ok(format!("(-{text})")),
                    other => Err(format!("内部错误：不支持的一元运算符 `{other}`")),
                }
            }
            ExprKind::Binary { left, op, right } => {
                if matches!(op.as_str(), "and" | "or") {
                    let left_text = self.expr(left)?;
                    let right_text = self.expr(right)?;
                    let operator = if op == "and" { "&&" } else { "||" };
                    return Ok(format!("({left_text} {operator} {right_text})"));
                }
                if matches!(op.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=") {
                    let left_text = self.expr(left)?;
                    let right_text = self.expr(right)?;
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
                    let left_operand = self.tensor_operand_ref(left)?;
                    let right_operand = self.tensor_operand_ref(right)?;
                    let aggregate = match expression.ty.as_ref() {
                        Some(Type::Tensor { .. }) => "matmul",
                        Some(Type::F32) => "dot_f32",
                        Some(Type::F64) => "dot_f64",
                        other => {
                            return Err(format!(
                                "内部错误：Tensor 矩阵乘法结果类型为 {other:?}，不是 Tensor、f32 或 f64"
                            ))
                        }
                    };
                    return Ok(format!(
                        "sv_tensor_{aggregate}({left_operand}, {right_operand})"
                    ));
                }
                if left.ty.as_ref().is_some_and(Type::is_tensor)
                    || right.ty.as_ref().is_some_and(Type::is_tensor)
                {
                    return self.tensor_binary_expression(left, op, right);
                }
                let left_text = self.expr(left)?;
                let right_text = self.expr(right)?;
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
                if **inner == Type::String || inner.is_tensor() {
                    Ok(format!("{text}.clone()"))
                } else {
                    Ok(text)
                }
            }
            ExprKind::TensorLiteral(_) => self.tensor_literal_expression(expression),
            ExprKind::Transpose { value } => {
                let operand = self.tensor_operand_ref(value)?;
                Ok(format!("sv_tensor_transpose({operand})"))
            }
            ExprKind::Call { name, args } if name == "print" => self.print_expr(args),
            ExprKind::Call { name, args } if is_tensor_builtin(name) => {
                self.tensor_builtin_expression(name, args, expression)
            }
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

    fn tensor_operand_ref(&self, expression: &Expr) -> Result<String, String> {
        match &expression.kind {
            ExprKind::Name(_) => {
                let binding = expression
                    .binding
                    .ok_or_else(|| "内部错误：Tensor 变量缺少绑定".to_string())?;
                Ok(format!("&{}", ident(binding)))
            }
            ExprKind::Deref { value } => {
                let binding = value
                    .binding
                    .ok_or_else(|| "内部错误：Tensor 解引用缺少绑定".to_string())?;
                Ok(format!("&(*{})", ident(binding)))
            }
            _ => {
                let text = self.expr(expression)?;
                Ok(format!("&{{{text}}}"))
            }
        }
    }

    fn emit_tensor_symbol_checks(
        &self,
        out: &mut String,
        depth: usize,
        shape: &TensorShape,
        place: &str,
        label: &str,
    ) {
        let TensorShape::Known(dims) = shape else {
            return;
        };
        for (axis, dim) in dims.iter().enumerate() {
            let DimSpec::Symbol(name) = dim else {
                continue;
            };
            let Some(local) = self.symbol_locals.get(name) else {
                continue;
            };
            let message = format!("{label}的符号维度 `{name}` 与函数参数约束不一致");
            line(
                out,
                depth,
                &format!(
                    "if ({place}).shape[{axis}] != {local} {{ sv_tensor_fail({}); }}",
                    rust_string(&message)
                ),
            );
        }
    }

    fn display_expr(&self, expression: &Expr, allow_borrow: bool) -> Result<String, String> {
        if allow_borrow && expression.ty.as_ref().is_some_and(Type::is_tensor) {
            match &expression.kind {
                ExprKind::Name(_) => {
                    let binding = expression
                        .binding
                        .ok_or_else(|| "内部错误：Tensor 打印变量缺少绑定".to_string())?;
                    return Ok(format!("&{}", ident(binding)));
                }
                ExprKind::Deref { value } => {
                    let binding = value
                        .binding
                        .ok_or_else(|| "内部错误：Tensor 打印引用缺少绑定".to_string())?;
                    return Ok(format!("&(*{})", ident(binding)));
                }
                _ => {}
            }
        }
        self.expr(expression)
    }

    fn flatten_tensor_literal(
        &self,
        expression: &Expr,
        output: &mut Vec<String>,
    ) -> Result<(), String> {
        if let ExprKind::TensorLiteral(items) = &expression.kind {
            for item in items {
                self.flatten_tensor_literal(item, output)?;
            }
            return Ok(());
        }
        output.push(self.expr(expression)?);
        Ok(())
    }

    fn tensor_literal_expression(&self, expression: &Expr) -> Result<String, String> {
        let Some(Type::Tensor { dtype, shape }) = &expression.ty else {
            return Err("内部错误：Tensor 字面量缺少类型".into());
        };
        let Some(dims) = shape::static_dim_values(shape) else {
            return Err("内部错误：Tensor 字面量缺少静态形状".into());
        };
        let mut values = Vec::new();
        self.flatten_tensor_literal(expression, &mut values)?;
        let shape_text = dims
            .iter()
            .map(|dim| format!("{dim}usize"))
            .collect::<Vec<_>>()
            .join(", ");
        let suffix = tensor_dtype_suffix(dtype);
        Ok(format!(
            "sv_tensor_from_data_{suffix}(alloc::vec![{shape_text}], alloc::vec![{}])",
            values.join(", ")
        ))
    }

    fn dim_vec_expression(&self, args: &[Expr]) -> Result<String, String> {
        let mut dims = Vec::with_capacity(args.len());
        for arg in args {
            let text = self.expr(arg)?;
            let text = self.coerce(text, arg.ty.as_ref(), &Type::I64)?;
            dims.push(format!("sv_dim({text})"));
        }
        Ok(format!("alloc::vec![{}]", dims.join(", ")))
    }

    fn tensor_builtin_expression(
        &self,
        name: &str,
        args: &[Expr],
        result: &Expr,
    ) -> Result<String, String> {
        if name == "set_seed" {
            let seed = self.expr(&args[0])?;
            return Ok(format!("sv_set_seed({seed} as u64)"));
        }
        if matches!(name, "to_f32" | "to_f64") {
            let target_dtype = if name == "to_f32" {
                TensorDtype::F32
            } else {
                TensorDtype::F64
            };
            let target_scalar = scalar_type_for_dtype(&target_dtype);
            let source_type = args[0]
                .ty
                .as_ref()
                .ok_or_else(|| "内部错误：dtype 转换参数缺少类型".to_string())?;
            return match source_type {
                Type::Tensor { dtype, .. } => {
                    if *dtype == target_dtype {
                        self.expr(&args[0])
                    } else {
                        let operand = self.tensor_operand_ref(&args[0])?;
                        Ok(format!(
                            "sv_tensor_to_{}({operand})",
                            tensor_dtype_suffix(&target_dtype)
                        ))
                    }
                }
                ty if ty.is_numeric() => {
                    let text = self.expr(&args[0])?;
                    self.coerce(text, Some(ty), &target_scalar)
                }
                other => Err(format!(
                    "内部错误：dtype 转换参数类型为 {other}，不是数值或 Tensor"
                )),
            };
        }
        let (dtype, suffix) = match name {
            "sum" | "mean" => match result.ty.as_ref() {
                Some(Type::F32) => (TensorDtype::F32, "f32"),
                Some(Type::F64) => (TensorDtype::F64, "f64"),
                other => {
                    return Err(format!(
                        "内部错误：Tensor 归约结果类型为 {other:?}，不是 f32/f64"
                    ))
                }
            },
            _ => match result.ty.as_ref() {
                Some(Type::Tensor { dtype, .. }) => (dtype.clone(), tensor_dtype_suffix(dtype)),
                other => {
                    return Err(format!(
                        "内部错误：Tensor 内建 `{name}` 的结果类型为 {other:?}"
                    ))
                }
            },
        };
        match name {
            "zeros" => Ok(format!(
                "sv_tensor_zeros_{suffix}({})",
                self.dim_vec_expression(args)?
            )),
            "ones" => Ok(format!(
                "sv_tensor_ones_{suffix}({})",
                self.dim_vec_expression(args)?
            )),
            "randn" => Ok(format!(
                "sv_tensor_randn_{suffix}({})",
                self.dim_vec_expression(args)?
            )),
            "full" => {
                let (dims, fill) = args.split_at(args.len() - 1);
                let scalar_type = scalar_type_for_dtype(&dtype);
                let fill_text = self.expr(&fill[0])?;
                let fill_text = self.coerce(fill_text, fill[0].ty.as_ref(), &scalar_type)?;
                Ok(format!(
                    "sv_tensor_full_{suffix}({}, {fill_text})",
                    self.dim_vec_expression(dims)?
                ))
            }
            "reshape" => {
                let source = self.tensor_operand_ref(&args[0])?;
                let dims = self.dim_vec_expression(&args[1..])?;
                Ok(format!("sv_tensor_reshape({source}, {dims})"))
            }
            "sum" | "mean" | "relu" | "silu" | "softmax" | "abs" | "sqrt" | "exp" | "log"
            | "sigmoid" | "tanh" => {
                let argument = self.tensor_operand_ref(&args[0])?;
                Ok(format!("sv_tensor_{name}_{suffix}({argument})"))
            }
            _ => Err(format!("内部错误：未知 Tensor 内建 `{name}`")),
        }
    }

    fn tensor_compound_expression(
        &self,
        place: &str,
        target: &Type,
        op: &str,
        value: &Expr,
    ) -> Result<String, String> {
        let Type::Tensor { dtype, .. } = target else {
            return Err("内部错误：Tensor 复合赋值目标类型错误".into());
        };
        let suffix = tensor_dtype_suffix(dtype);
        let operation = match op {
            "+=" => "add",
            "-=" => "sub",
            "*=" => "mul",
            "/=" => "div",
            other => return Err(format!("内部错误：不支持的 Tensor 复合赋值 `{other}`")),
        };
        if value.ty.as_ref().is_some_and(|ty| ty.is_tensor()) {
            let rhs = self.tensor_operand_ref(value)?;
            Ok(format!("sv_tensor_{operation}_{suffix}(&{place}, {rhs})"))
        } else {
            let scalar_type = scalar_type_for_dtype(dtype);
            let scalar = self.expr(value)?;
            let scalar = self.coerce(scalar, value.ty.as_ref(), &scalar_type)?;
            Ok(format!(
                "sv_tensor_{operation}_scalar_{suffix}(&{place}, {scalar})"
            ))
        }
    }

    fn tensor_binary_expression(
        &self,
        left: &Expr,
        op: &str,
        right: &Expr,
    ) -> Result<String, String> {
        let left_type = left
            .ty
            .as_ref()
            .ok_or_else(|| "内部错误：Tensor 二元运算左值缺少类型".to_string())?;
        let right_type = right
            .ty
            .as_ref()
            .ok_or_else(|| "内部错误：Tensor 二元运算右值缺少类型".to_string())?;
        match (left_type, right_type) {
            (
                Type::Tensor {
                    dtype: left_dtype, ..
                },
                Type::Tensor {
                    dtype: right_dtype, ..
                },
            ) => {
                if left_dtype != right_dtype {
                    return Err("内部错误：Tensor 二元运算两侧 dtype 不一致".into());
                }
                let operation = match op {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    "/" => "div",
                    other => return Err(format!("内部错误：Tensor 不支持运算符 `{other}`")),
                };
                let left_operand = self.tensor_operand_ref(left)?;
                let right_operand = self.tensor_operand_ref(right)?;
                Ok(format!(
                    "sv_tensor_{operation}_{}({left_operand}, {right_operand})",
                    tensor_dtype_suffix(left_dtype)
                ))
            }
            (Type::Tensor { dtype, .. }, scalar) if scalar.is_numeric() => {
                let scalar_type = scalar_type_for_dtype(dtype);
                let scalar_text = self.expr(right)?;
                let scalar_text = self.coerce(scalar_text, right.ty.as_ref(), &scalar_type)?;
                let operation = match op {
                    "+" => "add_scalar",
                    "-" => "sub_scalar",
                    "*" => "mul_scalar",
                    "/" => "div_scalar",
                    other => return Err(format!("内部错误：Tensor 不支持运算符 `{other}`")),
                };
                let tensor = self.tensor_operand_ref(left)?;
                Ok(format!(
                    "sv_tensor_{operation}_{}({tensor}, {scalar_text})",
                    tensor_dtype_suffix(dtype)
                ))
            }
            (scalar, Type::Tensor { dtype, .. }) if scalar.is_numeric() => {
                let scalar_type = scalar_type_for_dtype(dtype);
                let scalar_text = self.expr(left)?;
                let scalar_text = self.coerce(scalar_text, left.ty.as_ref(), &scalar_type)?;
                let operation = match op {
                    "+" => "add_scalar",
                    "-" => "rsub_scalar",
                    "*" => "mul_scalar",
                    "/" => "rdiv_scalar",
                    other => return Err(format!("内部错误：Tensor 不支持运算符 `{other}`")),
                };
                let tensor = self.tensor_operand_ref(right)?;
                Ok(format!(
                    "sv_tensor_{operation}_{}({tensor}, {scalar_text})",
                    tensor_dtype_suffix(dtype)
                ))
            }
            _ => Err(format!(
                "内部错误：不支持的 Tensor 二元运算 {left_type} `{op}` {right_type}"
            )),
        }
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
        for (index, arg) in args.iter().enumerate() {
            let name = self.fresh_temp();
            let later_may_call = args[index + 1..].iter().any(expr_may_call_user_function);
            let expression = self.display_expr(arg, !later_may_call)?;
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
        for (part_index, part) in parts.iter().enumerate() {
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
                    let later_may_call = parts[part_index + 1..].iter().any(|later| match later {
                        FStringPart::Value(value) => expr_may_call_user_function(value),
                        FStringPart::Text(_) => false,
                    });
                    let expression = self.display_expr(value, !later_may_call)?;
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
        if let (
            Type::Tensor {
                dtype: source_dtype,
                ..
            },
            Type::Tensor {
                dtype: target_dtype,
                ..
            },
        ) = (source, target)
        {
            if source_dtype == target_dtype {
                return Ok(expression);
            }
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

fn expr_may_call_user_function(expression: &Expr) -> bool {
    match &expression.kind {
        ExprKind::Call { name, args } => {
            (name != "print" && !is_tensor_builtin(name))
                || args.iter().any(expr_may_call_user_function)
        }
        ExprKind::Unary { value, .. }
        | ExprKind::Ref { value, .. }
        | ExprKind::Deref { value }
        | ExprKind::Transpose { value } => expr_may_call_user_function(value),
        ExprKind::Binary { left, right, .. } => {
            expr_may_call_user_function(left) || expr_may_call_user_function(right)
        }
        ExprKind::TensorLiteral(items) => items.iter().any(expr_may_call_user_function),
        ExprKind::FString(parts) => parts.iter().any(|part| match part {
            FStringPart::Text(_) => false,
            FStringPart::Value(value) => expr_may_call_user_function(value),
        }),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::Name(_) => false,
    }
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
        Type::Tensor { .. } => "SvTensor".into(),
        Type::Ref { mutable, inner } => {
            if *mutable {
                format!("&mut {}", rust_type(inner))
            } else {
                format!("&{}", rust_type(inner))
            }
        }
    }
}

fn tensor_dtype_suffix(dtype: &TensorDtype) -> &'static str {
    match dtype {
        TensorDtype::F32 => "f32",
        TensorDtype::F64 => "f64",
    }
}

fn scalar_type_for_dtype(dtype: &TensorDtype) -> Type {
    match dtype {
        TensorDtype::F32 => Type::F32,
        TensorDtype::F64 => Type::F64,
    }
}

fn tensor_shape_pattern(shape: &TensorShape) -> Option<String> {
    let TensorShape::Known(dims) = shape else {
        return None;
    };
    let pattern = dims
        .iter()
        .map(|dim| match dim {
            DimSpec::Static(value) => format!("{value}usize"),
            DimSpec::Symbol(_) | DimSpec::Dynamic => "usize::MAX".to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("[{pattern}]"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parser, semantic};

    fn checked(source: &str) -> CheckedProgram {
        let program = parser::parse(source).expect("test source should parse");
        semantic::check(program).expect("test source should pass semantic checks")
    }

    #[test]
    fn emits_tensor_runtime_only_when_needed_and_does_not_clone_for_print() {
        let scalar = generate_rust(&checked("let value = 1\nprint(value)\n"))
            .expect("scalar program should generate");
        assert!(!scalar.contains("struct SvTensor"));
        assert!(!scalar.contains("sv_tensor_add_f32"));

        let tensor = generate_rust(&checked(
            "let values: Tensor[f32, (2)] = [1, 2]\nprint(values)\n",
        ))
        .expect("tensor program should generate");
        assert!(tensor.contains("struct SvTensor"));
        assert!(tensor.contains("sv_tensor_from_data_f32"));
        assert!(tensor.contains("let sv_tmp_0 = &sv_v_0;"));
    }
}
