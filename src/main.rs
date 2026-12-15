mod ast;
mod codegen;
mod lexer;
mod parser;
mod rust_codegen;
mod semantic;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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
        return Err("????".into());
    };
    if command == "--help" || command == "-h" || command == "help" {
        print_usage();
        return Ok(());
    }
    let source = args
        .get(1)
        .filter(|arg| !arg.starts_with('-'))
        .ok_or_else(|| format!("?? `{command}` ?? .syl ???"))?;
    let source_path = PathBuf::from(source);
    let text = fs::read_to_string(&source_path)
        .map_err(|e| format!("???? {}:{e}", source_path.display()))?;
    let program = parser::parse(&text).map_err(|e| format!("{}: {e}", source_path.display()))?;
    let checked =
        semantic::check(program).map_err(|e| format!("{}: {e}", source_path.display()))?;

    match command {
        "check" => {
            println!(
                "????:{} ???,????????",
                checked.program.functions.len()
            );
            Ok(())
        }
        "build" => build_command(&source_path, &checked, &args[2..]).map(|_| ()),
        "run" => {
            if args[2..].iter().any(|arg| arg == "--emit-c") {
                return Err("`run` ??? `--emit-c`;??? `build --emit-c` ?? C ??".into());
            }
            let output = build_command(&source_path, &checked, &args[2..])?;
            let status = Command::new(&output)
                .status()
                .map_err(|e| format!("???? {}:{e}", output.display()))?;
            if !status.success() {
                return Err(format!(
                    "Sylva ????,??? {}",
                    status
                        .code()
                        .map_or_else(|| "??".into(), |c| c.to_string())
                ));
            }
            Ok(())
        }
        other => Err(format!("???? `{other}`??? `sylva --help` ????")),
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
                output = Some(PathBuf::from(args.get(i).ok_or("`-o` ??????")?));
            }
            "--cc" => {
                i += 1;
                compiler = Some(args.get(i).ok_or("`--cc` ???????")?.clone());
            }
            "--emit-c" => emit_c = true,
            flag => return Err(format!("???? `{flag}`")),
        }
        i += 1;
    }

    if emit_c {
        let generated = codegen::generate_c(checked)?;
        let target = output.unwrap_or_else(|| source.with_extension("c"));
        fs::write(&target, generated).map_err(|e| format!("???? {}:{e}", target.display()))?;
        println!("??? C ??:{}", target.display());
        return Ok(target);
    }

    let output = output.unwrap_or_else(|| default_output(source));
    let c_compiler = compiler
        .or_else(|| env::var("SYLVA_CC").ok())
        .or_else(|| env::var("CC").ok());
    let (status, temp_file) = if let Some(requested) = c_compiler {
        let compiler = find_compiler(requested)?;
        let c_file = env::temp_dir().join(format!(
            "sylva_{}_{}.c",
            std::process::id(),
            unique_suffix()
        ));
        fs::write(&c_file, codegen::generate_c(checked)?)
            .map_err(|e| format!("?????? C ??:{e}"))?;
        let status = invoke_compiler(&compiler, &c_file, &output)
            .map_err(|e| format!("{e};??? C ????? {}", c_file.display()))?;
        (status, c_file)
    } else {
        let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
        let rust_file = env::temp_dir().join(format!(
            "sylva_{}_{}.rs",
            std::process::id(),
            unique_suffix()
        ));
        fs::write(&rust_file, rust_codegen::generate_rust(checked)?)
            .map_err(|e| format!("?????? Rust ??:{e}"))?;
        let status = invoke_rustc(&rustc, &rust_file, &output)
            .map_err(|e| format!("{e};??? Rust ????? {}", rust_file.display()))?;
        (status, rust_file)
    };
    if !status.success() {
        return Err(format!(
            "???????,??? {};??????? {}",
            status
                .code()
                .map_or_else(|| "??".into(), |c| c.to_string()),
            temp_file.display()
        ));
    }
    let _ = fs::remove_file(&temp_file);
    println!("????????:{}", output.display());
    if cfg!(windows) {
        let pdb = output.with_extension("pdb");
        if pdb.exists() {
            println!("???????:{}", pdb.display());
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
        Err(format!("??????? C ??? `{executable}`"))
    }
}

fn invoke_rustc(
    rustc: &str,
    source: &Path,
    output: &Path,
) -> Result<std::process::ExitStatus, String> {
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("???????? {}:{e}", parent.display()))?;
    }
    let result = Command::new(rustc)
        .arg("--edition=2021")
        .arg("-g")
        .arg("-C")
        .arg("opt-level=2")
        .arg(source)
        .arg("-o")
        .arg(output)
        .output()
        .map_err(|e| format!("???? Rust ??? `{rustc}`:{e}"))?;
    if !result.stdout.is_empty() {
        print!("{}", String::from_utf8_lossy(&result.stdout));
    }
    if !result.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&result.stderr));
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
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("???????? {}:{e}", parent.display()))?;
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
            command
                .arg(format!("/Fd:{}", compiler_pdb.display()))
                .arg(c_file);
            if matches!(compiler.kind, CompilerKind::Msvc) {
                command
                    .arg("/link")
                    .arg("/DEBUG")
                    .arg("/INCREMENTAL:NO")
                    .arg(format!("/PDB:{}", pdb.display()));
            } else {
                command
                    .arg("/link")
                    .arg("/DEBUG")
                    .arg("/INCREMENTAL:NO")
                    .arg(format!("/PDB:{}", pdb.display()));
            }
        }
        CompilerKind::Clang => {
            command
                .arg("-std=c11")
                .arg("-Wall")
                .arg("-O2")
                .arg("-g")
                .arg(c_file)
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
                .arg(c_file)
                .arg("-o")
                .arg(output);
        }
    }
    let result = command
        .output()
        .map_err(|e| format!("?? {} ??:{e}", compiler.executable))?;
    if matches!(compiler.kind, CompilerKind::Msvc | CompilerKind::ClangCl) {
        let _ = fs::remove_file(c_file.with_extension("compiler.pdb"));
    }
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
fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}
fn print_usage() {
    println!("Sylva 0.1 ?????\n\n??:\n  sylva check <source.syl>\n  sylva build <source.syl> [-o <output>] [--cc <compiler>] [--emit-c]\n  sylva run <source.syl> [-o <output>] [--cc <compiler>]\n\n???? Rust ?????????;--cc ?? C ?????? C ???Windows ??????????\n??:i64/f64/bool/string????if/elif/else?while?range ???print ? f-string?");
}
