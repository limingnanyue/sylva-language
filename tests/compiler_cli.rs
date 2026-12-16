use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        Self::named("")
    }

    fn named(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after UNIX_EPOCH")
            .as_nanos();
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut path = std::env::temp_dir().join(format!(
            "sylva_cli_{}_{}_{}",
            std::process::id(),
            stamp,
            counter
        ));
        if !label.is_empty() {
            path.push(label);
        }
        fs::create_dir_all(&path).expect("temporary project directory should be created");
        Self(path)
    }

    fn source(&self, contents: &str) -> PathBuf {
        let source = self.0.join("main.syl");
        fs::write(&source, contents).expect("Sylva source should be written");
        source
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sylva(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sylva"))
        .args(args)
        .output()
        .expect("Sylva CLI should start")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

fn run_program(project: &TempProject, source: &str) -> (String, PathBuf) {
    let source = project.source(source);
    let output_path = project.0.join("program.exe");
    let output = sylva(&[
        "run",
        source.to_str().expect("temporary path is UTF-8"),
        "-o",
        output_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert_success(&output);
    assert!(output_path.exists());
    #[cfg(windows)]
    assert!(output_path.with_extension("pdb").exists());
    (stdout(&output), output_path)
}

#[test]
fn check_accepts_utf8_bom_functions_and_control_flow() {
    let project = TempProject::new();
    let source = project.source(
        "\u{feff}def add(a: i64, b: i64) -> i64:\n    return a + b\n\nlet sum = 0\nfor i in range(3):\n    sum += i\nif sum == 3:\n    print(f\"sum={sum}; add={add(sum, 2)}\")\n",
    );
    let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);

    assert_success(&output);
    assert!(stdout(&output).contains("检查通过"));
}

#[test]
fn check_reports_invalid_loop_control_with_source_location() {
    let project = TempProject::new();
    let source = project.source("break\n");
    let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);

    assert!(!output.status.success());
    let diagnostic = stderr(&output);
    assert!(diagnostic.contains("1:1"));
    assert!(diagnostic.contains("只能出现在循环中"));
}

#[test]
fn run_compiles_and_executes_a_sylva_program() {
    let project = TempProject::new();
    let source = project.source("let value = 6 * 7\nprint(f\"answer={value}\")\n");
    let output_path = project.0.join("answer.exe");
    let output = sylva(&[
        "run",
        source.to_str().expect("temporary path is UTF-8"),
        "-o",
        output_path.to_str().expect("temporary path is UTF-8"),
    ]);

    assert_success(&output);
    assert!(stdout(&output).contains("answer=42"));
    assert!(output_path.exists());
    #[cfg(windows)]
    assert!(output_path.with_extension("pdb").exists());
}

#[test]
fn empty_cc_environment_variables_are_ignored() {
    let project = TempProject::new();
    let source = project.source("print(f\"answer={6 * 7}\")\n");
    let output_path = project.0.join("answer.exe");
    let output = Command::new(env!("CARGO_BIN_EXE_sylva"))
        .arg("run")
        .arg(&source)
        .arg("-o")
        .arg(&output_path)
        .env("CC", "")
        .env("SYLVA_CC", "   ")
        .output()
        .expect("Sylva CLI should start");
    assert_success(&output);
    assert!(stdout(&output).contains("answer=42"));
    assert!(output_path.exists());
}

#[test]
fn run_supports_all_v01_scalar_types_promotions_and_literal_radices() {
    let project = TempProject::new();
    let program = r#"
let i32_min: i32 = -2147483648
let i32_max: i32 = 2147483647
let i64_min: i64 = -9223372036854775808
let i64_max: i64 = 9223372036854775807
let u32_max: u32 = 4294967295
let u64_max: u64 = 18446744073709551615
let f32v: f32 = 1.25
let f64v: f64 = 2.5
print(i32_min, i32_max, i64_min, i64_max, u32_max, u64_max)
let small: i32 = 7
let widened: i64 = small + 3
let mixed1 = small + 2
let mixed2 = widened + small
let mixed3 = u32_max + small
let flt1 = f32v + 2.0
let flt2: f32 = 1 + 2
let flt3: f64 = small + f32v
let div1 = 7 / 2
let div2 = f32v / 2.0
let div3 = small / 2
print(widened, mixed1, mixed2, mixed3, flt1, flt2, flt3, div1, div2, div3)
print(0xFF, 0o17, 0b1010, 1_000_000, 1.5e2)
let a: i32 = 3
let b: u64 = 4
print(a < widened, b > 2, a == 3, f32v < f64v)
let wrap: i32 = 2147483647
wrap += 1
print(wrap)
"#;
    let (output, _) = run_program(&project, program);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(
        &lines[lines.len() - 5..],
        [
            "-2147483648 2147483647 -9223372036854775808 9223372036854775807 4294967295 18446744073709551615",
            "10 9 17 4294967302 3.25 3 8.25 3.5 0.625 3.5",
            "255 15 10 1000000 150",
            "true true true true",
            "-2147483648",
        ]
    );
}

#[test]
fn references_follow_nll_and_support_reborrow_and_deref_assignment() {
    let project = TempProject::new();
    let program = r#"
def inc(p: &mut i64) -> void:
    *p += 1

def read(p: &i64) -> i64:
    return *p

let x = 10
inc(&mut x)
let r = &mut x
*r += 1
inc(r)
print(*r)
print(x)
let shared = &x
print(read(shared), *shared)
let s = &mut x
*s += 1
print(*s)
print(x)
"#;
    let (output, _) = run_program(&project, program);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(&lines[lines.len() - 5..], ["13", "13", "13 13", "14", "14"]);
}

#[test]
fn run_supports_recursion_and_multiple_reference_parameters() {
    let project = TempProject::new();
    let program = r#"
def swap(a: &mut i64, b: &mut i64) -> void:
    let temp = *a
    *a = *b
    *b = temp

def factorial(n: i64) -> i64:
    if n <= 1:
        return 1
    else:
        return n * factorial(n - 1)

let a = 3
let b = 8
swap(&mut a, &mut b)
print(a, b, factorial(5))
"#;
    let (output, _) = run_program(&project, program);
    assert!(output.contains("8 3 120"), "{output}");
}

#[test]
fn print_and_fstring_evaluate_arguments_left_to_right() {
    let project = TempProject::new();
    let program = r#"
def bump(p: &mut i64) -> i64:
    *p += 1
    return *p

let x = 0
print(bump(&mut x), x)
let message = f"{bump(&mut x)}:{x}"
print(message, x)
print(bump(&mut x), bump(&mut x), x)
let total = bump(&mut x) + x
print(total)
"#;
    let (output, _) = run_program(&project, program);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(&lines[lines.len() - 4..], ["1 1", "2:2 2", "3 4 4", "10"]);
}

#[test]
fn run_supports_raw_strings_fstrings_percent_text_and_unicode() {
    let project = TempProject::new();
    let program = r##"
let name = "世界"
let n = 42
let msg = f"100% {name}: {n + 1}"
print(msg)
let s = f"{{literal}} {1.5}"
print(s, true, false)
print(f"half={1 / 2}")
print(f"{'{'}-{'}'}", f"{'a}b'}")
let raw = r#"line\n {name}"#
print(raw)
print("abc" < "abd", "中文" == "中文", 100 % 7, 17 // 5)
"##;
    let (output, _) = run_program(&project, program);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(
        &lines[lines.len() - 6..],
        [
            "100% 世界: 43",
            "{literal} 1.5 true false",
            "half=0.5",
            "{-} a}b",
            r"line\n {name}",
            "true true 2 3",
        ]
    );
}

#[test]
fn run_supports_range_steps_while_break_and_continue() {
    let project = TempProject::new();
    let program = r#"
for i in range(3, 0, -1):
    if i == 2:
        continue
    print(i)
for i in range(0, 5, 2):
    print(i)
let step = 2
for i in range(1, 7, step):
    if i == 3:
        continue
    print(i)
let total = 0
let i = 0
while i < 4:
    i += 1
    if i == 2:
        continue
    total += i
print(total)
"#;
    let (output, _) = run_program(&project, program);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(
        &lines[lines.len() - 8..],
        ["3", "1", "0", "2", "4", "1", "5", "8"]
    );
}

#[test]
fn runtime_rejects_zero_variable_range_step() {
    let project = TempProject::new();
    let source = project.source("let step = 0\nfor i in range(0, 3, step):\n    print(i)\n");
    let output_path = project.0.join("zero_step.exe");
    let output = sylva(&[
        "run",
        source.to_str().expect("temporary path is UTF-8"),
        "-o",
        output_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert!(!output.status.success());
    let combined = format!("{}\n{}", stdout(&output), stderr(&output));
    assert!(combined.contains("range step cannot be zero"), "{combined}");
}

#[test]
fn borrow_checker_rejects_conflicting_borrows() {
    let cases = [
        (
            "let x = 0\nlet r = &x\nlet s = &mut x\nprint(*r)\nprint(*s)\n",
            "不能再次可变借用",
        ),
        (
            "let x = 0\nlet r = &mut x\nprint(x)\nprint(*r)\n",
            "不能读取",
        ),
        (
            "def take(a: &mut i64, b: i64) -> void:\n    *a += b\nlet x = 0\ntake(&mut x, x)\n",
            "不能读取",
        ),
        (
            "def twice(a: &mut i64, b: &mut i64) -> void:\n    *a += 1\n    *b += 1\nlet x = 0\nlet r = &mut x\ntwice(r, r)\n",
            "不能再次可变借用",
        ),
        (
            "let x = 0\nlet r = &mut x\nwhile x < 3:\n    *r += 1\n",
            "不能读取",
        ),
        (
            "let x = 0\nlet r = &mut x\nif true:\n    x = 5\nprint(*r)\n",
            "不能修改",
        ),
    ];
    let project = TempProject::new();
    for (program, expected) in cases {
        let source = project.source(program);
        let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);
        assert!(!output.status.success(), "expected failure for:\n{program}");
        let diagnostic = stderr(&output);
        assert!(diagnostic.contains("借用"), "{diagnostic}");
        assert!(diagnostic.contains(expected), "{diagnostic}");
    }
}

#[test]
fn diagnostics_cover_contract_literal_and_escape_errors() {
    let cases = [
        ("let x = 9223372036854775808\n", "超出 i64"),
        ("let x: u32 = -1\n", "超出 u32"),
        ("def f(x: i64) -> i64:\n    print(x)\n", "没有返回值的路径"),
        (
            "def f(x: &i64) -> &i64:\n    return x\n",
            "不允许函数返回引用",
        ),
        ("let x = 1\nlet y = 2\nlet r = &x\nr = &y\n", "不能重新绑定"),
        ("let x = 1\nlet r = &x\n*r = 2\n", "不能通过共享引用"),
        ("for i in range(0, 10, 0):\n    print(i)\n", "步长不能为 0"),
        ("let x = 1\nprint(f\"value={missing}\")\n", "2:16"),
        ("print(f\"bad}\")\n", "没有对应的 `{`"),
        (
            "let x: u64 = 1\nlet y: i64 = 2\nprint(x + y)\n",
            "不能混合运算",
        ),
    ];
    let project = TempProject::new();
    for (program, expected) in cases {
        let source = project.source(program);
        let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);
        assert!(!output.status.success(), "expected failure for:\n{program}");
        let diagnostic = stderr(&output);
        assert!(
            diagnostic.contains(expected),
            "expected `{expected}` in: {diagnostic}"
        );
    }
}

#[test]
fn cli_exposes_help_version_and_c_export() {
    let version = sylva(&["--version"]);
    assert_success(&version);
    assert_eq!(
        stdout(&version).trim(),
        format!("sylva {}", env!("CARGO_PKG_VERSION"))
    );

    let help = sylva(&["--help"]);
    assert_success(&help);
    assert!(stdout(&help).contains("sylva build"));
    assert!(stdout(&help).contains("引用与借用检查"));

    let project = TempProject::new();
    let source = project.source("print(f\"value={6 * 7}\")\n");
    let c_path = project.0.join("nested 输出").join("program.c");
    let output = sylva(&[
        "build",
        source.to_str().expect("temporary path is UTF-8"),
        "--emit-c",
        "-o",
        c_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert_success(&output);
    let generated = fs::read_to_string(&c_path).expect("C export should be UTF-8");
    assert!(generated.contains("char *sv_format(const char *format, ...)"));
    assert!(generated.contains("int main(void)"));
    assert!(generated.contains("sv_format("));
}

#[test]
fn build_and_run_handle_unicode_and_space_paths() {
    let project = TempProject::named("Sylva 发布 测试");
    let source_dir = project.0.join("示例 目录");
    let output_dir = project.0.join("输出 目录");
    fs::create_dir_all(&source_dir).expect("source directory should be created");
    let source = source_dir.join("你好 世界.syl");
    fs::write(&source, "\u{feff}let 值 = 6 * 7\nprint(f\"答案={值}\")\n")
        .expect("Unicode source should be written");
    let output_path = output_dir.join("程序 结果.exe");
    let output = sylva(&[
        "run",
        source.to_str().expect("Unicode path is UTF-8"),
        "-o",
        output_path.to_str().expect("Unicode path is UTF-8"),
    ]);
    assert_success(&output);
    assert!(stdout(&output).contains("答案=42"));
    assert!(output_path.exists());
    #[cfg(windows)]
    assert!(output_path.with_extension("pdb").exists());
}

#[cfg(windows)]
#[test]
fn failed_rust_link_does_not_leave_intermediates_in_working_directory() {
    let project = TempProject::new();
    fs::write(project.0.join("probe.syl"), "print(1)\n").expect("probe source should be written");
    let bad_linker = project.0.join("bad-linker.exe");
    fs::write(&bad_linker, b"not an executable linker").expect("fake linker should be written");
    fs::write(project.0.join("out.exe"), b"previous executable")
        .expect("previous executable should be written");
    fs::write(project.0.join("out.pdb"), b"previous symbols")
        .expect("previous symbols should be written");
    let output = Command::new(env!("CARGO_BIN_EXE_sylva"))
        .current_dir(&project.0)
        .env("SYLVA_RUST_LLD", &bad_linker)
        .args(["build", "probe.syl", "-o", "out.exe"])
        .output()
        .expect("Sylva CLI should start");
    assert!(!output.status.success(), "linker failure should propagate");
    let mut names = fs::read_dir(&project.0)
        .expect("project directory should be readable")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, ["bad-linker.exe", "out.exe", "out.pdb", "probe.syl"]);
    assert_eq!(
        fs::read(project.0.join("out.exe")).expect("previous executable should remain"),
        b"previous executable"
    );
    assert_eq!(
        fs::read(project.0.join("out.pdb")).expect("previous symbols should remain"),
        b"previous symbols"
    );
}
#[cfg(not(windows))]
#[test]
fn c_backend_matches_rust_backend_when_cc_is_available() {
    let compiler = ["cc", "gcc"].into_iter().find(|candidate| {
        Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    });
    let Some(compiler) = compiler else {
        return;
    };
    let project = TempProject::new();
    let program = r#"
def inc(p: &mut i64) -> void:
    *p += 1

let x = 40
inc(&mut x)
let name = "C"
for i in range(2):
    x += 1
let r = &x
print(f"answer={x} name={name} ref={*r}")
"#;
    let source = project.source(program);
    let output_path = project.0.join("program-c.exe");
    let output = sylva(&[
        "run",
        source.to_str().expect("temporary path is UTF-8"),
        "-o",
        output_path.to_str().expect("temporary path is UTF-8"),
        "--cc",
        compiler,
    ]);
    assert_success(&output);
    assert!(stdout(&output).contains("answer=43 name=C ref=43"));
}
