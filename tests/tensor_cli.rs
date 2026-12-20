use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after UNIX_EPOCH")
            .as_nanos();
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sylva_tensor_{}_{}_{}",
            std::process::id(),
            stamp,
            counter
        ));
        fs::create_dir_all(&path).expect("temporary project directory should be created");
        Self(path)
    }

    fn source(&self, contents: &str) -> PathBuf {
        let source = self.0.join("tensor.syl");
        fs::write(&source, contents).expect("Sylva tensor source should be written");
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

fn run_program(project: &TempProject, program: &str) -> String {
    let source = project.source(program);
    let output_path = project.0.join("tensor.exe");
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
    stdout(&output)
}

fn assert_runtime_tensor_error(project: &TempProject, program: &str, expected: &str) {
    let source = project.source(program);
    let output_path = project.0.join("bad-tensor.exe");
    let output = sylva(&[
        "run",
        source.to_str().expect("temporary path is UTF-8"),
        "-o",
        output_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert!(
        !output.status.success(),
        "expected runtime failure:\n{program}"
    );
    let combined = format!("{}\n{}", stdout(&output), stderr(&output));
    assert!(
        combined.contains("Sylva tensor runtime error"),
        "missing tensor runtime diagnostic:\n{combined}"
    );
    assert!(
        combined.contains(expected),
        "expected `{expected}` in tensor runtime output:\n{combined}"
    );
}

#[test]
fn tensor_types_literals_constructors_and_display() {
    let project = TempProject::new();
    let program = r#"
let matrix: Tensor[f32, (2, 3)] = [[1, 2, 3], [4, 5, 6]]
let filled: Tensor[f64, (2, 2)] = full(2, 2, 1.5)
print(matrix)
print(filled)
print(zeros(2, 2))
print(ones(2, 2))
let reshaped: Tensor[f32, (3, 2)] = reshape(matrix, 3, 2)
print(reshaped)
let cube: Tensor[f32, (2, 2, 2)] = [[[1, 2], [3, 4]], [[5, 6], [7, 8]]]
print(cube)
let empty: Tensor[f32, (2, 0)] = [[], []]
print(empty)
let empty_row: Tensor[f32, (1, 0)] = [[]]
print(empty + empty_row)
let scale: f64 = 2.5
let inferred = reshape(full(2, 3, scale), 3, 2)
print(inferred)
let negated = reshape(full(2, 2, -scale), 4)
print(negated)
let scaled: Tensor[f64, (2, 2)] = ones(2, 2) * 2.0
print(scaled)
let shifted: Tensor[f64, (2, 2)] = 1.5 + zeros(2, 2)
print(shifted)
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2, 3)>\n[[1, 2, 3],\n [4, 5, 6]]"));
    assert!(output.contains("tensor<f64, (2, 2)>\n[[1.5, 1.5],\n [1.5, 1.5]]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[0, 0],\n [0, 0]]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[1, 1],\n [1, 1]]"));
    assert!(output.contains("tensor<f32, (3, 2)>\n[[1, 2],\n [3, 4],\n [5, 6]]"));
    assert!(output.contains("tensor<f32, (2, 2, 2)>"));
    assert_eq!(output.matches("tensor<f32, (2, 0)>\n[[],\n []]").count(), 2);
    assert!(output.contains("tensor<f64, (3, 2)>\n[[2.5, 2.5],\n [2.5, 2.5],\n [2.5, 2.5]]"));
    assert!(output.contains("tensor<f64, (4)>\n[-2.5, -2.5, -2.5, -2.5]"));
    assert!(output.contains("tensor<f64, (2, 2)>\n[[2, 2],\n [2, 2]]"));
    assert!(output.contains("tensor<f64, (2, 2)>\n[[1.5, 1.5],\n [1.5, 1.5]]"));
}

#[test]
fn tensor_vector_dot_product_returns_dtype_scalars_and_checks_shapes() {
    let project = TempProject::new();
    let program = r#"
def dot_symbolic(a: Tensor[f32, (N)], b: Tensor[f32, (N)]) -> f32:
    return a @ b

let a: Tensor[f32, (3)] = [1, 2, 3]
let b: Tensor[f32, (3)] = [4, 5, 6]
let product: f32 = a @ b
print(f"dot32={product}")
let x64: Tensor[f64, (3)] = [1.5, 2.0, -1.0]
let y64: Tensor[f64, (3)] = [4.0, -2.0, 3.0]
let product64: f64 = x64 @ y64
print(f"dot64={product64}")
print(f"dot_symbolic={dot_symbolic([3, 4], [5, 6])}")
let n: i64 = 3
let dynamic_a: Tensor[f32, (*)] = full(n, 2.0)
let dynamic_b: Tensor[f32, (*)] = full(n, 3.0)
print(f"dot_dynamic={dynamic_a @ dynamic_b}")
let empty: Tensor[f32, (0)] = []
print(f"dot_empty={empty @ empty}")
"#;
    let output = run_program(&project, program);
    assert!(output.contains("dot32=32"), "{output}");
    assert!(output.contains("dot64=-1"), "{output}");
    assert!(output.contains("dot_symbolic=39"), "{output}");
    assert!(output.contains("dot_dynamic=18"), "{output}");
    assert!(output.contains("dot_empty=0"), "{output}");

    assert_runtime_tensor_error(
        &project,
        "let n: i64 = 2\nlet m: i64 = 3\nlet a: Tensor[f32, (*)] = zeros(n)\nlet b: Tensor[f32, (*)] = zeros(m)\nprint(a @ b)\n",
        "向量点积内维不匹配",
    );
    assert_runtime_tensor_error(
        &project,
        "let a: Tensor[f32, *] = [1, 2]\nlet b: Tensor[f32, *] = [3, 4]\nprint(a @ b)\n",
        "一维点积需要两侧静态秩为 1",
    );
    let static_mismatch = project.source(
        "let a: Tensor[f32, (2)] = [1, 2]\nlet b: Tensor[f32, (3)] = [1, 2, 3]\nlet c = a @ b\n",
    );
    let check = sylva(&[
        "check",
        static_mismatch.to_str().expect("temporary path is UTF-8"),
    ]);
    assert!(!check.status.success());
    assert!(stderr(&check).contains("内维不匹配"), "{}", stderr(&check));
}

#[test]
fn tensor_broadcast_scalar_ops_and_value_semantics() {
    let project = TempProject::new();
    let program = r#"
let column: Tensor[f32, (2, 1)] = [[1], [2]]
let row: Tensor[f32, (1, 3)] = [[10, 20, 30]]
let broadcast = column + row
print(broadcast)
print(100.0 - broadcast)
print(-broadcast)
let original = broadcast
let copy = original
copy += 10.0
print(original)
print(copy)
let accumulated = broadcast
accumulated += row
print(accumulated)
accumulated *= 2.0
print(accumulated)
let divisor: Tensor[f32, (2)] = [2, 4]
let dividend: Tensor[f32, (2)] = [8, 16]
print(dividend / divisor)
let scalar: f32 = 3.5
print(broadcast + scalar)
print(scalar * broadcast)
print(row + broadcast)
print(column + broadcast)
let left3: Tensor[f32, (2, 1, 2)] = [[[1, 2]], [[3, 4]]]
let right3: Tensor[f32, (1, 3, 1)] = [[[10], [20], [30]]]
print(left3 + right3)
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2, 3)>\n[[11, 21, 31],\n [12, 22, 32]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[89, 79, 69],\n [88, 78, 68]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[-11, -21, -31],\n [-12, -22, -32]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[21, 41, 61],\n [22, 42, 62]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[42, 82, 122],\n [44, 84, 124]]"));
    assert!(output.contains("tensor<f32, (2)>\n[4, 4]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[14.5, 24.5, 34.5],\n [15.5, 25.5, 35.5]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[38.5, 73.5, 108.5],\n [42, 77, 112]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[21, 41, 61],\n [22, 42, 62]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[12, 22, 32],\n [14, 24, 34]]"));
    assert!(output.contains(
        "tensor<f32, (2, 3, 2)>\n[[[11, 12],\n  [21, 22],\n  [31, 32]],\n [[13, 14],\n  [23, 24],\n  [33, 34]]]"
    ));
}

#[test]
fn tensor_matmul_transpose_reductions_and_activations() {
    let project = TempProject::new();
    let program = r#"
let x: Tensor[f32, (2, 3)] = [[1, 2, 3], [4, 5, 6]]
let w: Tensor[f32, (3, 2)] = [[1, 0], [0, 1], [1, 1]]
let y = x @ w
print(y)
let bias: Tensor[f32, (2)] = [1, 2]
let z = y + bias
print(z)
print(z.T)
print(relu(z * 2.0 - 10.0))
let logits: Tensor[f32, (2, 2)] = [[0.0, 0.0], [0.0, 1.0]]
let probabilities = softmax(logits)
print(probabilities)
print(sum(probabilities), mean(probabilities))
print(silu([0.0, 1.0]))
let nonfinite: Tensor[f32, (4)] = [0.0 / 0.0, -1.0, 2.0, 1.0 / 0.0]
let nonfinite64: Tensor[f64, (4)] = [0.0 / 0.0, -2.0, 3.0, 1.0 / 0.0]
print(relu(nonfinite))
print(relu(nonfinite64))
let matrix64: Tensor[f64, (2, 2)] = [[1, 2], [3, 4]]
let vector64: Tensor[f64, (2)] = [10, 20]
print(vector64 @ matrix64)
print(matrix64 @ vector64)
let empty_left: Tensor[f32, (2, 0)] = zeros(2, 0)
let empty_middle: Tensor[f32, (0, 3)] = zeros(0, 3)
print(empty_left @ empty_middle)
let zero_rows: Tensor[f32, (0, 3)] = zeros(0, 3)
let matrix_right: Tensor[f32, (3, 2)] = ones(3, 2)
print(zero_rows @ matrix_right)
let zero_cols: Tensor[f32, (2, 0)] = zeros(2, 0)
print(matrix_right @ zero_cols)
print(softmax([1000.0, 1000.0]))
print(softmax([-1000.0, -1000.0]))
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2, 2)>\n[[4, 5],\n [10, 11]]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[5, 7],\n [11, 13]]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[5, 11],\n [7, 13]]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[0, 4],\n [12, 16]]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[0.5, 0.5],\n [0.26894143, 0.7310586]]"));
    assert!(output.contains("2 0.5"));
    assert!(output.contains("tensor<f32, (2)>\n[0, 0.7310586]"));
    assert!(output.contains("tensor<f64, (2)>\n[70, 100]"));
    assert!(output.contains("tensor<f64, (2)>\n[50, 110]"));
    assert!(output.contains("tensor<f32, (4)>\n[NaN, 0, 2, inf]"));
    assert!(output.contains("tensor<f64, (4)>\n[NaN, 0, 3, inf]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[0, 0, 0],\n [0, 0, 0]]"));
    assert!(output.contains("tensor<f32, (0, 2)>\n[]"));
    assert!(output.contains("tensor<f32, (3, 0)>\n[[],\n [],\n []]"));
    assert!(output.contains("tensor<f32, (2)>\n[0.5, 0.5]"));
}

#[test]
fn tensor_symbolic_shapes_resolve_at_function_boundaries() {
    let project = TempProject::new();
    let program = r#"
def matmul_relu(a: Tensor[f32, (M, K)], b: Tensor[f32, (K, N)], bias: Tensor[f32, (1, N)]) -> Tensor[f32, (M, N)]:
    return relu(a @ b + bias)

let x: Tensor[f32, (2, 3)] = [[1, -2, 3], [4, 5, -6]]
let w: Tensor[f32, (3, 2)] = [[1, 0], [0, 1], [1, 1]]
let bias: Tensor[f32, (1, 2)] = [[1, 0]]
let y: Tensor[f32, (2, 2)] = matmul_relu(x, w, bias)
print(y)
print(matmul_relu([[2, -1, 1]], [[1, 2], [0, 1], [1, 0]], [[0, 0]]))
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2, 2)>\n[[5, 1],\n [0, 0]]"));
    assert!(output.contains("tensor<f32, (1, 2)>\n[[3, 3]]"));
}

#[test]
fn tensor_dtype_conversions_support_scalars_tensors_and_c_backend() {
    let project = TempProject::new();
    let program = r#"
let i: i64 = 7
let wide: f64 = to_f64(i)
let narrow: f32 = to_f32(wide)
print(f"scalar={wide}:{narrow}")
let base: Tensor[f32, (2, 2)] = [[1, -2], [3, -4]]
let widened: Tensor[f64, (2, 2)] = to_f64(base)
let narrowed: Tensor[f32, (2, 2)] = to_f32(widened)
print(narrowed)
let same: Tensor[f32, (2, 2)] = to_f32(base)
let copy = same
same += 10.0
print(copy)
let n: i64 = 3
let dynamic: Tensor[f32, (*)] = ones(n)
let dynamic64: Tensor[f64, (*)] = to_f64(dynamic)
print(dynamic64)
let automatic = to_f64([1, 2]) + [3.0, 4.0]
print(automatic)
let product: f64 = to_f64([1, 2, 3]) @ [4.0, 5.0, 6.0]
print(f"dot={product}")
let automatic_dot = to_f64([1, 2, 3]) @ [4.0, 5.0, 6.0]
print(f"auto_dot={automatic_dot}")
let reverse_dot = [1.0, 2.0] @ to_f64([3.0, 4.0])
print(f"reverse_dot={reverse_dot}")
"#;
    let output = run_program(&project, program);
    assert!(output.contains("scalar=7:7"), "{output}");
    assert!(
        output.contains("tensor<f32, (2, 2)>\n[[1, -2],\n [3, -4]]"),
        "{output}"
    );
    assert!(output.contains("tensor<f64, (3)>\n[1, 1, 1]"), "{output}");
    assert!(output.contains("tensor<f64, (2)>\n[4, 6]"), "{output}");
    assert!(output.contains("dot=32"), "{output}");
    assert!(output.contains("auto_dot=32"), "{output}");
    assert!(output.contains("reverse_dot=11"), "{output}");

    let source = project.source("let value: f64 = to_f64(7)\nprint(to_f32(value))\n");
    let c_path = project.0.join("conversion.c");
    let output = sylva(&[
        "build",
        source.to_str().expect("temporary path is UTF-8"),
        "--emit-c",
        "-o",
        c_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert_success(&output);
    let generated = fs::read_to_string(&c_path).expect("C export should be UTF-8");
    assert!(generated.contains("(double)"), "{generated}");
    assert!(generated.contains("(float)"), "{generated}");

    let bad_type = project.source("let x = to_f32(\"not a number\")\n");
    let output = sylva(&["check", bad_type.to_str().expect("temporary path is UTF-8")]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("需要数值标量或 Tensor"),
        "{}",
        stderr(&output)
    );

    let bad_arity = project.source("let x = to_f64(1, 2)\n");
    let output = sylva(&[
        "check",
        bad_arity.to_str().expect("temporary path is UTF-8"),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("恰好 1 个"), "{}", stderr(&output));
}

#[test]
fn tensor_math_builtins_cover_f32_f64_and_ieee_edges() {
    let project = TempProject::new();
    let program = r#"
let roots: Tensor[f64, (4)] = [0.25, 1.0, 2.25, 4.0]
print(sqrt(roots))
let v: Tensor[f64, (4)] = [0.25, 0.5, 1.0, 3.0]
let x: Tensor[f64, (4)] = [-2.0, -0.5, 0.5, 2.0]
let sig_err = mean(abs(sigmoid(x) + sigmoid(-x) - 1.0))
let tanh_err = mean(abs(tanh(x) + tanh(-x)))
let inv_err = mean(abs(log(exp(v)) - v))
let exp_log_err = mean(abs(exp(log(v)) - v))
if sig_err < 1e-12 and tanh_err < 1e-12 and inv_err < 1e-12 and exp_log_err < 1e-12:
    print("math f64 ok")
else:
    print("math f64 bad")
print(abs([-0.0, -3.0, 2.0]))
print(sqrt([0.0 / 0.0, -1.0, 0.0, 4.0, 1.0 / 0.0]))
print(exp([0.0, -1.0, 1.0 / 0.0]))
print(log([0.0, -1.0, 1.0, 2.7182817]))
print(sigmoid([-1.0 / 0.0, 0.0, 1.0 / 0.0]))
print(tanh([-1.0 / 0.0, 0.0, 1.0 / 0.0]))
"#;
    let output = run_program(&project, program);
    assert!(
        output.contains("tensor<f64, (4)>\n[0.5, 1, 1.5, 2]"),
        "{output}"
    );
    assert!(output.contains("math f64 ok"), "{output}");
    assert!(output.contains("tensor<f32, (3)>\n[0, 3, 2]"), "{output}");
    assert!(
        output.contains("tensor<f32, (5)>\n[NaN, NaN, 0, 2, inf]"),
        "{output}"
    );
    assert!(
        output.contains("tensor<f32, (3)>\n[1, 0.36787945, inf]"),
        "{output}"
    );
    assert!(
        output.contains("tensor<f32, (4)>\n[-inf, NaN, 0, 0.99999994]"),
        "{output}"
    );
    assert!(output.contains("tensor<f32, (3)>\n[0, 0.5, 1]"), "{output}");
    assert!(output.contains("tensor<f32, (3)>\n[-1, 0, 1]"), "{output}");
}

#[test]
fn tensor_randn_supports_entropy_and_reproducible_seeding() {
    let project = TempProject::new();
    let program = r#"
let a: Tensor[f32, (64, 64)] = randn(64, 64)
let b: Tensor[f32, (64, 64)] = randn(64, 64)
let c: Tensor[f64, (2, 3)] = randn(2, 3)
let scaled: Tensor[f64, (2, 2)] = randn(2, 2) * 0.5
let n: i64 = 8
let d = randn(n)
let empty: Tensor[f32, (0, 2)] = randn(0, 2)
let mean_a = mean(a)
let var_a = mean(a * a) - mean_a * mean_a
let delta = mean((a - b) * (a - b))
if mean_a > -0.25 and mean_a < 0.25 and var_a > 0.75 and var_a < 1.25 and delta > 0.5:
    print("randn stats ok")
else:
    print("randn stats bad")
print(c)
print(scaled)
print(d)
print(empty)
"#;
    let output = run_program(&project, program);
    assert!(output.contains("randn stats ok"), "{output}");
    assert!(output.contains("tensor<f64, (2, 3)>"), "{output}");
    assert!(output.contains("tensor<f64, (2, 2)>"), "{output}");
    assert!(output.contains("tensor<f32, (8)>"), "{output}");
    assert!(output.contains("tensor<f32, (0, 2)>\n[]"), "{output}");

    let variation = "let r: Tensor[f32, (8)] = randn(8)\nprint(r)\n";
    let first = run_program(&project, variation);
    let second = run_program(&project, variation);
    assert_ne!(first, second, "randn should be freshly seeded per process");

    let seeded = r#"
set_seed(12345)
let a: Tensor[f64, (6)] = randn(6)
set_seed(12345)
let b: Tensor[f64, (6)] = randn(6)
let same = sum(abs(a - b)) == 0.0
print(f"same_seed={same}")
set_seed(-7)
let c: Tensor[f64, (6)] = randn(6)
let different = sum(abs(a - c)) > 0.0
print(f"different_seed={different}")
set_seed(99)
let x: Tensor[f32, (3)] = randn(3)
let y: Tensor[f32, (3)] = randn(3)
set_seed(99)
let z: Tensor[f32, (6)] = randn(6)
let stream_error = sum(z) - (sum(x) + sum(y))
print(f"stream_ok={stream_error > -1e-5 and stream_error < 1e-5}")
"#;
    let seeded_output = run_program(&project, seeded);
    assert!(seeded_output.contains("same_seed=true"), "{seeded_output}");
    assert!(
        seeded_output.contains("different_seed=true"),
        "{seeded_output}"
    );
    assert!(seeded_output.contains("stream_ok=true"), "{seeded_output}");

    let invalid_seed = project.source("let x = set_seed(1.5)\n");
    let check = sylva(&[
        "check",
        invalid_seed.to_str().expect("temporary path is UTF-8"),
    ]);
    assert!(!check.status.success());
    assert!(
        stderr(&check).contains("需要整数种子"),
        "{}",
        stderr(&check)
    );

    assert_runtime_tensor_error(
        &project,
        "let n: i64 = -3\nlet r = randn(n)\nprint(r)\n",
        "维度不能为负数",
    );
}

#[test]
fn tensor_supports_references_and_fstring_display() {
    let project = TempProject::new();
    let program = r#"
def bump(p: &mut Tensor[f32, (2)]) -> void:
    *p += 1.0

let original: Tensor[f32, (2)] = [1, 2]
let copy = original
copy += 10.0
bump(&mut original)
print(original)
print(copy)
print(f"value={original}")
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2)>\n[2, 3]"));
    assert!(output.contains("tensor<f32, (2)>\n[11, 12]"));
    assert!(output.contains("value=tensor<f32, (2)>\n[2, 3]"));
}

#[test]
fn tensor_print_and_fstring_snapshot_before_later_mutation() {
    let project = TempProject::new();
    let program = r#"
def bump(p: &mut Tensor[f32, (1)]) -> i64:
    *p += 1.0
    return 7

let values: Tensor[f32, (1)] = [1]
print(values, bump(&mut values), values)
let message = f"{values}:{bump(&mut values)}:{values}"
print(message)
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (1)>\n[1] 7 tensor<f32, (1)>\n[2]"));
    assert!(output.contains("tensor<f32, (1)>\n[2]:7:tensor<f32, (1)>\n[3]"));
}

#[test]
fn tensor_references_support_dynamic_shapes_with_runtime_checks() {
    let project = TempProject::new();
    let program = r#"
def show(t: &Tensor[f32, *]) -> void:
    print(*t)

def bump(t: &mut Tensor[f32, *], delta: f32) -> void:
    *t += delta

let a: Tensor[f32, (2)] = [1, 2]
show(&a)
let reader = &a
show(reader)
bump(&mut a, 3.0)
print(a)
let writer = &mut a
bump(writer, 1.0)
print(a)
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2)>\n[1, 2]"));
    assert!(output.contains("tensor<f32, (2)>\n[4, 5]"));
    assert!(output.contains("tensor<f32, (2)>\n[5, 6]"));

    assert_runtime_tensor_error(
        &project,
        "def only_two(t: &Tensor[f32, (2)]) -> void:\n    print(*t)\nlet d: Tensor[f32, *] = [1]\nonly_two(&d)\n",
        "参数 `t` 的 Tensor 形状不匹配",
    );
}

#[test]
fn tensor_shared_buffers_preserve_value_semantics() {
    let project = TempProject::new();
    let program = r#"
def passthrough(t: Tensor[f32, (2, 3)]) -> Tensor[f32, (2, 3)]:
    return t

let base: Tensor[f32, (2, 3)] = [[1, 2, 3], [4, 5, 6]]
let alias = base
alias += 10.0
let through = passthrough(alias)
through *= 2.0
let reshaped = reshape(base, 3, 2)
reshaped -= 1.0
print(base)
print(alias)
print(through)
print(reshaped)
"#;
    let output = run_program(&project, program);
    assert!(output.contains("tensor<f32, (2, 3)>\n[[1, 2, 3],\n [4, 5, 6]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[11, 12, 13],\n [14, 15, 16]]"));
    assert!(output.contains("tensor<f32, (2, 3)>\n[[22, 24, 26],\n [28, 30, 32]]"));
    assert!(output.contains("tensor<f32, (3, 2)>\n[[0, 1],\n [2, 3],\n [4, 5]]"));
}

#[test]
fn tensor_reference_calls_bind_shapes_independently_per_function() {
    let project = TempProject::new();
    let valid = r#"
def copy_ref(value: &Tensor[f32, (M)]) -> Tensor[f32, (M)]:
    return *value

def call_with_unrelated_symbol(unrelated: Tensor[f32, (M)], value: Tensor[f32, (2)]) -> Tensor[f32, (2)]:
    return copy_ref(&value)

let a: Tensor[f32, (3)] = [1, 2, 3]
let b: Tensor[f32, (2)] = [7, 8]
print(call_with_unrelated_symbol(a, b))
"#;
    let output = run_program(&project, valid);
    assert!(output.contains("tensor<f32, (2)>\n[7, 8]"));

    let mismatched_reference_args = r#"
def add_refs(a: &Tensor[f32, (N)], b: &Tensor[f32, (N)]) -> Tensor[f32, (N)]:
    return *a + *b

let x: Tensor[f32, (2)] = [1, 2]
let y: Tensor[f32, (3)] = [3, 4, 5]
print(add_refs(&x, &y))
"#;
    let source = project.source(mismatched_reference_args);
    let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("形状不匹配"),
        "{}",
        stderr(&output)
    );

    let wrong_return_shape = r#"
def add_refs(a: &Tensor[f32, (N)], b: &Tensor[f32, (N)]) -> Tensor[f32, (N)]:
    return *a + *b

let x: Tensor[f32, (2)] = [1, 2]
let y: Tensor[f32, (2)] = [3, 4]
let z: Tensor[f32, (3)] = add_refs(&x, &y)
"#;
    let source = project.source(wrong_return_shape);
    let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("形状"), "{}", stderr(&output));
}

#[test]
fn tensor_blocked_kernels_cover_non_multiple_dimensions() {
    let project = TempProject::new();
    let program = r#"
let wide: Tensor[f32, (2, 17)] = [[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17], [18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34]]
print(wide.T)
let tall = reshape(wide, 17, 2)
print(tall.T)
let empty: Tensor[f32, (0, 5)] = zeros(0, 5)
print(empty.T)
let a: Tensor[f64, (9, 3)] = full(9, 3, 1.0)
let b: Tensor[f64, (3, 2)] = full(3, 2, 1.0)
print(a @ b)
"#;
    let output = run_program(&project, program);
    assert!(output.contains(
        "tensor<f32, (17, 2)>\n[[1, 18],\n [2, 19],\n [3, 20],\n [4, 21],\n [5, 22],\n [6, 23],\n [7, 24],\n [8, 25],\n [9, 26],\n [10, 27],\n [11, 28],\n [12, 29],\n [13, 30],\n [14, 31],\n [15, 32],\n [16, 33],\n [17, 34]]"
    ));
    assert!(output.contains(
        "tensor<f32, (2, 17)>\n[[1, 3, 5, 7, 9, 11, 13, 15, 17, 19, 21, 23, 25, 27, 29, 31, 33],\n [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32, 34]]"
    ));
    assert!(output.contains("tensor<f32, (5, 0)>\n[[],\n [],\n [],\n [],\n []]"));
    assert!(output.contains(
        "tensor<f64, (9, 2)>\n[[3, 3],\n [3, 3],\n [3, 3],\n [3, 3],\n [3, 3],\n [3, 3],\n [3, 3],\n [3, 3],\n [3, 3]]"
    ));
}

#[test]
fn tensor_static_shape_and_literal_diagnostics() {
    let cases = [
        ("let x: Tensor[i64, (2)] = [1, 2]\n", "仅支持 f32 或 f64"),
        ("let x: Tensor[f32, ()] = []\n", "维度列表不能为空"),
        ("let x: Tensor[f32, (2, 2)] = [[1, 2], [3]]\n", "各行形状必须一致"),
        ("let x = [[1, 2], 3]\n", "嵌套深度必须一致"),
        ("let x = [true, false]\n", "必须是可转换为 f32 的数值"),
        (
            "let a: Tensor[f32, (2, 3)] = zeros(2, 3)\nlet b: Tensor[f32, (4)] = zeros(4)\nlet c = a + b\n",
            "无法广播",
        ),
        (
            "let a: Tensor[f32, (2, 3)] = zeros(2, 3)\nlet b: Tensor[f32, (4, 5)] = zeros(4, 5)\nlet c = a @ b\n",
            "内维不匹配",
        ),
        (
            "let a: Tensor[f32, (2, 3)] = zeros(2, 3)\nlet b = reshape(a, 4, 2)\n",
            "不能改变元素总数",
        ),
        (
            "let a: Tensor[f32, (2, 2, 2)] = zeros(2, 2, 2)\nlet b = a.T\n",
            "仅支持二维 Tensor",
        ),
        (
            "let a: Tensor[f32, (2)] = zeros(2)\nlet b: Tensor[f64, (2)] = zeros(2)\nlet c = a + b\n",
            "元素类型必须一致",
        ),
        (
            "let a: Tensor[f32, (2)] = zeros(2)\nlet s: f64 = 2.0\nlet c = a + s\n",
            "标量可转换为 f32",
        ),
        (
            "let a: Tensor[f32, (2)] = [1, 2]\nlet b: Tensor[f32, (2, 2)] = zeros(2, 2)\na += b\n",
            "不能赋回类型",
        ),
        ("let a = zeros(2, -1)\n", "维度不能为负数"),
        ("let a = randn(2, -1)\n", "维度不能为负数"),
        ("def zeros(x: i64) -> i64:\n    return x\n", "内置函数"),
    ];
    let project = TempProject::new();
    for (program, expected) in cases {
        let source = project.source(program);
        let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);
        assert!(!output.status.success(), "expected failure for:\n{program}");
        let diagnostic = stderr(&output);
        assert!(
            diagnostic.contains(expected),
            "expected `{expected}` in diagnostic:\n{diagnostic}"
        );
    }
}

#[test]
fn tensor_dynamic_shapes_work_and_fail_at_runtime_when_invalid() {
    let project = TempProject::new();
    let valid = r#"
let dynamic: Tensor[f32, *] = zeros(2, 3)
let concrete: Tensor[f32, (2, 3)] = dynamic
print(concrete + ones(2, 3))
let flat = reshape(dynamic, 3, 2)
print(flat)
let n: i64 = 4
print(ones(n))
let a: Tensor[f32, *] = [[1, 2], [3, 4]]
let b: Tensor[f32, *] = [[1, 0], [0, 1]]
print(a @ b)
let empty: Tensor[f32, (0)] = []
print(sum(empty))
print(empty)
"#;
    let output = run_program(&project, valid);
    assert!(output.contains("tensor<f32, (2, 3)>\n[[1, 1, 1],\n [1, 1, 1]]"));
    assert!(output.contains("tensor<f32, (3, 2)>\n[[0, 0],\n [0, 0],\n [0, 0]]"));
    assert!(output.contains("tensor<f32, (4)>\n[1, 1, 1, 1]"));
    assert!(output.contains("tensor<f32, (2, 2)>\n[[1, 2],\n [3, 4]]"));
    assert!(output.contains("0\ntensor<f32, (0)>\n[]"));

    assert_runtime_tensor_error(
        &project,
        "let dynamic: Tensor[f32, *] = zeros(2, 3)\nlet bad: Tensor[f32, (3, 2)] = dynamic\nprint(bad)\n",
        "形状不匹配",
    );
    assert_runtime_tensor_error(
        &project,
        "let a: Tensor[f32, *] = zeros(2, 3)\nlet b = reshape(a, 4, 2)\nprint(b)\n",
        "reshape 不能改变元素总数",
    );
    assert_runtime_tensor_error(
        &project,
        "let a: Tensor[f32, *] = zeros(2, 3)\nlet b = a @ a\nprint(b)\n",
        "内维不匹配",
    );
    assert_runtime_tensor_error(
        &project,
        "let a: Tensor[f32, *] = [1, 2]\nlet b = a.T\nprint(b)\n",
        "仅支持二维 Tensor",
    );
    assert_runtime_tensor_error(
        &project,
        "let n: i64 = -2\nlet a = zeros(n)\nprint(a)\n",
        "维度不能为负数",
    );
    assert_runtime_tensor_error(
        &project,
        "def same(a: Tensor[f32, (M)], b: Tensor[f32, (M)]) -> Tensor[f32, (M)]:\n    return a\nlet x: Tensor[f32, *] = [1, 2]\nlet y: Tensor[f32, *] = [1, 2, 3]\nprint(same(x, y))\n",
        "符号维度 `M` 在参数间不一致",
    );
    assert_runtime_tensor_error(
        &project,
        "let empty: Tensor[f32, (0)] = []\nprint(mean(empty))\n",
        "mean 不能作用于空 Tensor",
    );
    assert_runtime_tensor_error(
        &project,
        "let empty: Tensor[f32, (2, 0)] = zeros(2, 0)\nprint(softmax(empty))\n",
        "softmax 最后一维不能为 0",
    );
}

#[test]
fn tensor_c_backend_reports_clear_unsupported_diagnostic() {
    let project = TempProject::new();
    let source = project.source("let a: Tensor[f32, (2)] = [1, 2]\nprint(a)\n");
    let c_path = project.0.join("tensor.c");
    let output = sylva(&[
        "build",
        source.to_str().expect("temporary path is UTF-8"),
        "--emit-c",
        "-o",
        c_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert!(!output.status.success());
    let diagnostic = stderr(&output);
    assert!(diagnostic.contains("仅支持默认 Rust 后端"), "{diagnostic}");
    assert!(diagnostic.contains("C11"), "{diagnostic}");
    assert!(!c_path.exists());
}

#[test]
fn tensor_demo_example_runs_and_reports_shapes() {
    let project = TempProject::new();
    let output_path = project.0.join("tensor-demo.exe");
    let demo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("tensor_demo.syl");
    let output = sylva(&[
        "run",
        demo.to_str().expect("workspace path is UTF-8"),
        "-o",
        output_path.to_str().expect("temporary path is UTF-8"),
    ]);
    assert_success(&output);
    let output_text = stdout(&output);
    assert!(output_text.contains("tensor<f32, (2, 4)>"), "{output_text}");
    assert!(output_text.contains("tensor<f32, (2, 2)>"), "{output_text}");
    assert!(output_text.contains("batch_sum="), "{output_text}");

    let math_demo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("tensor_math.syl");
    let output = sylva(&[
        "run",
        math_demo.to_str().expect("workspace path is UTF-8"),
        "-o",
        project
            .0
            .join("tensor-math.exe")
            .to_str()
            .expect("temporary path is UTF-8"),
    ]);
    assert_success(&output);
    let output_text = stdout(&output);
    assert!(output_text.contains("tensor<f64, (4)>"), "{output_text}");
    assert!(output_text.contains("tensor<f32, (2, 3)>"), "{output_text}");
    assert!(output_text.contains("mean="), "{output_text}");
}
