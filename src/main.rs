mod ast;
mod borrow;
mod codegen;
mod http_runtime;
mod lexer;
mod literal;
mod parser;
mod runtime_linux;
mod runtime_windows;
mod rust_codegen;
mod semantic;
mod shape;
mod task_runtime;
mod tensor_runtime;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicU64, Ordering};

static BUILD_COUNTER: AtomicU64 = AtomicU64::new(0);

fn main() -> ExitCode {
    match run_cli(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("sylva: {message}");
            ExitCode::from(1)
        }
    }
}

fn run_cli(args: Vec<String>) -> Result<(), String> {
    let Some(command) = args.first().map(String::as_str) else {
        print_usage();
        return Err("缺少命令".into());
    };
    if command == "--help" || command == "-h" || command == "help" {
        if let Some(extra) = args.get(1) {
            return Err(format!("`{command}` 不接受参数 `{extra}`"));
        }
        print_usage();
        return Ok(());
    }
    if command == "--version" || command == "-V" || command == "version" {
        if let Some(extra) = args.get(1) {
            return Err(format!("`{command}` 不接受参数 `{extra}`"));
        }
        println!("sylva {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // Validate the sub-command before touching the filesystem so that a typo
    // in the command is not reported as a missing source file.
    let known = matches!(command, "check" | "build" | "run");
    if !known {
        if command.starts_with('-') {
            return Err(format!(
                "未知选项 `{command}`。运行 `sylva --help` 查看用法"
            ));
        }
        return Err(format!(
            "未知命令 `{command}`。可用命令：check、build、run；运行 `sylva --help` 查看用法"
        ));
    }
    let Some(source) = args.get(1).filter(|arg| !arg.starts_with('-')) else {
        let usage = match command {
            "check" => "sylva check <source.syl>",
            "build" => "sylva build <source.syl> [-o <output>] [--emit-c] [--cc <compiler>]",
            _ => "sylva run <source.syl> [-o <output>]",
        };
        return Err(format!("命令 `{command}` 缺少 .syl 源文件；用法：{usage}"));
    };
    let source_path = PathBuf::from(source);
    let text = fs::read_to_string(&source_path)
        .map_err(|e| format!("无法读取 {}：{e}", source_path.display()))?;
    let program = parser::parse(&text).map_err(|e| format!("{}: {e}", source_path.display()))?;
    let checked =
        semantic::check(program).map_err(|e| format!("{}: {e}", source_path.display()))?;
    borrow::check(&checked).map_err(|e| format!("{}: {e}", source_path.display()))?;

    match command {
        "check" => {
            if let Some(extra) = args.get(2) {
                return Err(format!("`check` 不支持参数 `{extra}`"));
            }
            println!(
                "检查通过：{} 个函数，静态类型校验完成",
                checked.program.functions.len()
            );
            Ok(())
        }
        "build" => build_command(&source_path, &checked, &args[2..]).map(|_| ()),
        "run" => {
            if args[2..].iter().any(|arg| arg == "--emit-c") {
                return Err("`run` 不支持 `--emit-c`；请使用 `build --emit-c` 导出 C 源码".into());
            }
            let output = build_command(&source_path, &checked, &args[2..])?;
            let executable = if output.is_absolute() {
                output
            } else {
                env::current_dir()
                    .map_err(|e| format!("无法获取当前目录：{e}"))?
                    .join(output)
            };
            let status = Command::new(&executable)
                .status()
                .map_err(|e| format!("无法启动 {}：{e}", executable.display()))?;
            if !status.success() {
                return Err(format!(
                    "Sylva 程序退出，状态码 {}",
                    status
                        .code()
                        .map_or_else(|| "未知".into(), |c| c.to_string())
                ));
            }
            Ok(())
        }
        other => Err(format!(
            "未知命令 `{other}`。可用命令：check、build、run；运行 `sylva --help` 查看用法"
        )),
    }
}

fn build_command(
    source: &Path,
    checked: &semantic::CheckedProgram,
    args: &[String],
) -> Result<PathBuf, String> {
    let mut output = None;
    let mut compiler = None;
    let mut emit_c = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                i += 1;
                output = Some(PathBuf::from(args.get(i).ok_or("`-o` 需要输出路径")?));
            }
            "--cc" => {
                i += 1;
                compiler = Some(args.get(i).ok_or("`--cc` 需要编译器路径")?.clone());
            }
            "--emit-c" => emit_c = true,
            flag => return Err(format!("未知参数 `{flag}`")),
        }
        i += 1;
    }

    if emit_c {
        let generated = codegen::generate_c(checked)?;
        let target = output.unwrap_or_else(|| source.with_extension("c"));
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建输出目录 {}：{e}", parent.display()))?;
        }
        fs::write(&target, generated).map_err(|e| format!("无法写入 {}：{e}", target.display()))?;
        println!("已生成 C 源码：{}", target.display());
        return Ok(target);
    }

    let output = output.unwrap_or_else(|| default_output(source));
    let c_compiler = compiler
        .or_else(|| non_empty_env("SYLVA_CC"))
        .or_else(|| non_empty_env("CC"));
    let using_c_backend = c_compiler.is_some();
    let (status, temp_file) = if let Some(requested) = c_compiler {
        let compiler = find_compiler(requested)?;
        let c_file = env::temp_dir().join(format!(
            "sylva_{}_{}.c",
            std::process::id(),
            unique_build_id()
        ));
        if cfg!(windows) {
            let _ = fs::remove_file(output.with_extension("pdb"));
        }
        fs::write(&c_file, codegen::generate_c(checked)?)
            .map_err(|e| format!("无法写入临时 C 源码：{e}"))?;
        let status = invoke_compiler(&compiler, &c_file, &output)
            .map_err(|e| format!("{e}；生成的 C 源码保留在 {}", c_file.display()))?;
        (status, c_file)
    } else {
        let rustc = find_rustc()?;
        let rust_file = env::temp_dir().join(format!(
            "sylva_{}_{}.rs",
            std::process::id(),
            unique_build_id()
        ));
        let generated = rust_codegen::generate_rust(checked)?;
        if let Ok(dump) = env::var("SYLVA_DUMP_RUST") {
            let _ = fs::write(dump, &generated);
        }
        fs::write(&rust_file, generated).map_err(|e| format!("无法写入临时 Rust 源码：{e}"))?;
        let status = invoke_rustc(&rustc, &rust_file, &output)
            .map_err(|e| format!("{e}；生成的 Rust 源码保留在 {}", rust_file.display()))?;
        (status, rust_file)
    };
    if !status.success() {
        return Err(format!(
            "后端编译器退出，状态码 {}；生成源码保留在 {}",
            status
                .code()
                .map_or_else(|| "未知".into(), |c| c.to_string()),
            temp_file.display()
        ));
    }
    let _ = fs::remove_file(&temp_file);
    println!("已生成可执行文件：{}", output.display());
    if cfg!(windows) {
        let pdb = output.with_extension("pdb");
        if pdb.exists() {
            println!("已生成调试符号：{}", pdb.display());
        } else if !using_c_backend {
            return Err(format!(
                "已生成 {}，但未找到预期的 PDB 调试符号 {}",
                output.display(),
                pdb.display()
            ));
        }
    }
    Ok(output)
}

struct Compiler {
    executable: String,
    kind: CompilerKind,
}

#[derive(Clone, Copy)]
enum CompilerKind {
    Msvc,
    ClangCl,
    Clang,
    Gcc,
}

fn find_compiler(executable: String) -> Result<Compiler, String> {
    let kind = compiler_kind(&executable);
    if Command::new(&executable).arg("--version").output().is_ok() {
        Ok(Compiler { executable, kind })
    } else {
        Err(format!("无法启动指定的 C 编译器 `{executable}`"))
    }
}

fn find_rustc() -> Result<PathBuf, String> {
    if let Ok(configured) = env::var("SYLVA_RUSTC") {
        if !configured.trim().is_empty() {
            return Ok(PathBuf::from(configured));
        }
    }
    if let Ok(executable) = env::current_exe() {
        if let Some(parent) = executable.parent() {
            let portable = parent.join("tools").join("bin").join(if cfg!(windows) {
                "rustc.exe"
            } else {
                "rustc"
            });
            if portable.is_file() {
                return Ok(portable);
            }
        }
    }
    if let Ok(configured) = env::var("RUSTC") {
        if !configured.trim().is_empty() {
            return Ok(PathBuf::from(configured));
        }
    }
    Ok(PathBuf::from(if cfg!(windows) {
        "rustc.exe"
    } else {
        "rustc"
    }))
}

fn find_rust_lld(rustc: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    if let Ok(configured) = env::var("SYLVA_RUST_LLD") {
        let configured = PathBuf::from(configured);
        if configured.is_file() {
            return Some(configured);
        }
    }
    if let Some(parent) = rustc
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let sibling = parent.join("rust-lld.exe");
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let sysroot_output = Command::new(rustc)
        .arg("--print")
        .arg("sysroot")
        .output()
        .ok()?;
    if !sysroot_output.status.success() {
        return None;
    }
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot_output.stdout).trim());
    let mut candidates = vec![
        sysroot.join("bin").join("rust-lld.exe"),
        sysroot
            .join("lib")
            .join("rustlib")
            .join("x86_64-pc-windows-msvc")
            .join("bin")
            .join("rust-lld.exe"),
    ];
    if let Ok(verbose) = Command::new(rustc).arg("-vV").output() {
        if verbose.status.success() {
            let text = String::from_utf8_lossy(&verbose.stdout);
            if let Some(host) = text
                .lines()
                .find_map(|line| line.strip_prefix("host: "))
                .map(str::trim)
            {
                candidates.push(
                    sysroot
                        .join("lib")
                        .join("rustlib")
                        .join(host)
                        .join("bin")
                        .join("rust-lld.exe"),
                );
            }
        }
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

fn absolute_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        env::current_dir()
            .map(|current| current.join(path))
            .map_err(|e| format!("无法获取当前目录：{e}"))
    }
}

fn copy_artifact(staged: &Path, destination: &Path) -> Result<(), String> {
    fs::copy(staged, destination)
        .map_err(|e| format!("无法写入输出文件 {}：{e}", destination.display()))?;
    let _ = fs::remove_file(staged);
    Ok(())
}

fn invoke_rustc(
    rustc: &Path,
    source: &Path,
    output: &Path,
) -> Result<std::process::ExitStatus, String> {
    let source = absolute_path(source)?;
    let output = absolute_path(output)?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建输出目录 {}：{e}", parent.display()))?;
    }
    let staged_output = source.with_extension(if cfg!(windows) {
        "sylva.exe"
    } else {
        "sylva.out"
    });
    let _ = fs::remove_file(&staged_output);
    let _ = fs::remove_file(staged_output.with_extension("pdb"));
    let mut command = Command::new(rustc);
    command
        .arg("--edition=2021")
        .arg("--crate-type=bin")
        .arg("-g")
        .arg("-C")
        .arg("opt-level=2")
        .arg("-C")
        .arg("panic=abort");
    if cfg!(windows) {
        let lld = find_rust_lld(rustc).ok_or_else(|| {
            "找不到 rust-lld.exe；请设置 SYLVA_RUST_LLD，或使用内置工具链的 Windows 发布包"
                .to_string()
        })?;
        command
            .arg("-C")
            .arg(format!("linker={}", lld.display()))
            .arg("-C")
            .arg("link-arg=/nodefaultlib")
            .arg("-C")
            .arg("link-arg=/entry:mainCRTStartup")
            .arg("-C")
            .arg("link-arg=/subsystem:console")
            .arg("-C")
            .arg("link-arg=/debug");
    }
    let result = command
        .arg(&source)
        .arg("-o")
        .arg(&staged_output)
        .output()
        .map_err(|e| format!("无法启动 Rust 编译器 `{}`：{e}", rustc.display()))?;
    if !result.stdout.is_empty() {
        print!("{}", String::from_utf8_lossy(&result.stdout));
    }
    if !result.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&result.stderr));
    }
    if result.status.success() {
        copy_artifact(&staged_output, &output)?;
        if cfg!(windows) {
            let staged_pdb = staged_output.with_extension("pdb");
            let final_pdb = output.with_extension("pdb");
            if staged_pdb.is_file() {
                copy_artifact(&staged_pdb, &final_pdb)?;
            } else {
                let _ = fs::remove_file(final_pdb);
            }
        }
    }
    Ok(result.status)
}

fn compiler_kind(executable: &str) -> CompilerKind {
    let name = Path::new(executable)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(executable)
        .to_ascii_lowercase();
    if name == "cl" {
        CompilerKind::Msvc
    } else if name == "clang-cl" {
        CompilerKind::ClangCl
    } else if name == "clang" {
        CompilerKind::Clang
    } else {
        CompilerKind::Gcc
    }
}

fn invoke_compiler(
    compiler: &Compiler,
    c_file: &Path,
    output: &Path,
) -> Result<std::process::ExitStatus, String> {
    let c_file = absolute_path(c_file)?;
    let output = absolute_path(output)?;
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建输出目录 {}：{e}", parent.display()))?;
    }
    let mut command = Command::new(&compiler.executable);
    match compiler.kind {
        CompilerKind::Msvc | CompilerKind::ClangCl => {
            command
                .arg("/nologo")
                .arg("/std:c11")
                .arg("/W4")
                .arg("/O2")
                .arg("/Zi")
                .arg(format!("/Fe:{}", output.display()));
            let pdb = output.with_extension("pdb");
            let compiler_pdb = c_file.with_extension("compiler.pdb");
            let compiler_object = c_file.with_extension("obj");
            command
                .arg(format!("/Fd:{}", compiler_pdb.display()))
                .arg(format!("/Fo:{}", compiler_object.display()))
                .arg(&c_file);
            command
                .arg("/link")
                .arg("/DEBUG")
                .arg("/INCREMENTAL:NO")
                .arg(format!("/PDB:{}", pdb.display()));
        }
        CompilerKind::Clang => {
            command
                .arg("-std=c11")
                .arg("-Wall")
                .arg("-O2")
                .arg("-g")
                .arg(&c_file)
                .arg("-o")
                .arg(output);
            if cfg!(windows) {
                command.arg("-gcodeview");
            }
        }
        CompilerKind::Gcc => {
            command
                .arg("-std=c11")
                .arg("-Wall")
                .arg("-O2")
                .arg("-g")
                .arg(&c_file)
                .arg("-o")
                .arg(output);
        }
    }
    let result = command.output();
    if matches!(compiler.kind, CompilerKind::Msvc | CompilerKind::ClangCl) {
        let _ = fs::remove_file(c_file.with_extension("compiler.pdb"));
        let _ = fs::remove_file(c_file.with_extension("obj"));
    }
    let result = result.map_err(|e| format!("启动 {} 失败：{e}", compiler.executable))?;
    if !result.stdout.is_empty() {
        print!("{}", String::from_utf8_lossy(&result.stdout));
    }
    if !result.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&result.stderr));
    }
    Ok(result.status)
}

fn default_output(source: &Path) -> PathBuf {
    if cfg!(windows) {
        source.with_extension("exe")
    } else {
        source.with_extension("out")
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn unique_build_id() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let counter = BUILD_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{stamp}_{counter}")
}
fn print_usage() {
    println!(
        "Sylva {version} — Read and write like Python, control like Rust, run like C++.\n\n用法：\n  sylva --version\n  sylva check <source.syl>\n  sylva build <source.syl> [-o <output>] [--cc <compiler>] [--emit-c]\n  sylva run <source.syl> [-o <output>] [--cc <compiler>]\n\n默认使用随附或本机的 Rust CPU 后端生成原生程序；指定 `--cc` 后使用可选 C11 标量后端。\nWindows x64 默认生成 .exe 和 PDB 调试符号；发布版无需单独安装 Rust 或 MSVC。\n支持：i32/i64/u32/u64/f32/f64/bool/string、引用与借用检查、函数、if/elif/else、while、range（含步长）、print、f-string、raw string，以及 Tensor[f32|f64, shape]、广播、@（含一维点积）、.T、zeros/ones/full/reshape/randn/set_seed、to_f32/to_f64、abs/sqrt/exp/log/sigmoid/tanh、sum/mean/relu/silu/softmax。\nv0.3 新增：轻量协程 spawn/await/raise/sleep_ms/yield_now（单线程协作式调度）与内置模块 sylva.http（import sylva.http as http、from sylva.http import Request, Response, server；server.route/listen/shutdown/debug_exchange，Request/Response 访问器，404/405/500/400/408/413/431/501 等 HTTP/1.1 状态）。\nTensor/随机、协程与 sylva.http 运行时仅支持默认 Rust 后端；C11 后端支持标量并会对 Tensor、set_seed、协程或 HTTP 返回明确诊断。",
        version = env!("CARGO_PKG_VERSION")
    );
}
