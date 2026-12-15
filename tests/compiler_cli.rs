use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempProject(PathBuf);

impl TempProject {
    fn new() -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after UNIX_EPOCH")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("sylva_cli_{}_{}", std::process::id(), stamp));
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

#[test]
fn check_accepts_utf8_bom_functions_and_control_flow() {
    let project = TempProject::new();
    let source = project.source(
        "\u{feff}def add(a: i64, b: i64) -> i64:\n    return a + b\n\nlet sum = 0\nfor i in range(3):\n    sum += i\nif sum == 3:\n    print(f\"sum={sum}; add={add(sum, 2)}\")\n",
    );
    let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);

    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("检查通过"));
}

#[test]
fn check_reports_invalid_loop_control_with_source_location() {
    let project = TempProject::new();
    let source = project.source("break\n");
    let output = sylva(&["check", source.to_str().expect("temporary path is UTF-8")]);

    assert!(!output.status.success());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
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

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("answer=42"));
    assert!(output_path.exists());
    #[cfg(windows)]
    assert!(output_path.with_extension("pdb").exists());
}
