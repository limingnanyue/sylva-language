# Release 发布清单

本仓库的发布包发布在 GitHub Releases，不把二进制、PDB 或 `dist/` 提交到源码仓库。`v0.2.0` 是当前最新正式稳定版（GitHub Release，`prerelease=false`，标记 Latest）；上一稳定基线为 `v0.1.1`。`v0.2.1` 完整版源码已完成但尚未单独发布。当前 `beat/v0.3-dev` 分支处于 **`0.3.0-test.1` 测试预发布**：`beat/*` 只发布测试预发布版本（`prerelease=true`，不标记 Latest），正式稳定版 `v0.3.0` 待 M5 验收后整理到 `main` 再发布。下列 `v0.2.0` 产物清单作为上一版发布记录，后续版本按相同项目替换版本号、测试计数与校验值。

## v0.3.0-test.1 测试预发布（`beat/v0.3-dev`）

- 版本：`0.3.0-test.1`（Cargo.toml / Cargo.lock）；`cargo test --all-targets` 68 项通过（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI、28 项 HTTP/协程 CLI）；`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo build --release` 通过。
- 候选包：`dist/sylva-0.3.0-test.1-windows-x64.zip` 与 `.sha256`，由 `scripts/package-windows.ps1` 生成（Windows PowerShell 5.1 下自动回退 `Optimal` 压缩；脚本文件保持 UTF-8 BOM）。
- 便携验证（脚本在纯系统 `PATH`、清除 Rust/Cargo/MSVC 环境变量后对解压包自动执行）：`sylva --version` 显示 `sylva 0.3.0-test.1`；标量、Tensor Demo、`tasks_demo.syl` 的 `check`/`run`；`http_hello.syl` 的 `check`/`build` 后在 `127.0.0.1:8080` 启动并发送真实 HTTP/1.1 GET `/`、GET `/health`（含 `X-Sylva-Health: ok`）、GET `/missing`（404），随后结束服务器进程；生成的 `.exe` 均带 `.pdb`。
- Linux 门禁：生成运行时（标量 + Tensor + 任务 + HTTP）已通过 `rustc --edition=2021 --target x86_64-unknown-linux-gnu --emit=metadata` 交叉类型检查；推送到 GitHub 后由 `.github/workflows/ci.yml` 的 `ubuntu-latest` 任务执行 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`（含真实回环 HTTP 测试）与 `cargo build --release`。本机 Windows 主机无法直接运行 Linux 内核上的测试。
- GitHub 发布：`beat/v0.3-dev` 分支推送与 `v0.3.0-test.1` 标签在具备远端写入凭证后推送；GitHub pre-release（`prerelease=true`、不设为 Latest）上传候选 zip、`.sha256` 与自动生成的源码归档。当前环境缺少 `gh` CLI，需用 `git push` + GitHub REST API 或网页完成。
- 不发布正式稳定版：`v0.3.0` 正式版需等待 Linux CI 实机门禁结果与全部验收确认，并将稳定改动整理到 `main`。

## v0.2.1 发布候选（历史基线）

- 版本：`0.2.1`；源码已完成 40 项自动化测试（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。
- Windows 候选包：`sylva-0.2.1-windows-x64.zip`，由 `scripts/package-windows.ps1` 生成；脚本 UTF-8 BOM 已保留并通过 Windows PowerShell 5.1 解析验证。
- 候选包在纯系统 `PATH` 下完成 `sylva --version`、标量示例、MLP Tensor Demo、Tensor 数学示例的 `check/run` 与 `.exe`/`.pdb` 验证。
- `v0.3` 开发计划已冻结于 `docs/v0.3-plan.md`；正式发布 `v0.2.1` 后从该提交创建 `beat/v0.3-dev` 分支。后调整为以 `0a3eefb`（v0.2.1 候选）为基线直接开发 v0.3。

## v0.2.0 正式版发布物

- `sylva-0.2.0-windows-x64.zip`：解压即用的 Windows x64 编译器与 Tensor CPU 运行时，使用 Deflate `SmallestSize` 压缩以限制发布体积。
  - `sylva.exe`
  - `tools/bin/rustc.exe`、`rustc_driver-*.dll`、`rust-lld.exe`
  - `tools/lib/rustlib/x86_64-pc-windows-msvc/lib/` 下的 `libcore`、`liballoc`、`libcompiler_builtins`（`.rlib` 与 `.rmeta`）
  - `docs/`、`examples/`（含 `tensor_demo.syl`）、`README.md`、`CHANGELOG.md`、`ROADMAP.md`、`LICENSE`、`NOTICE`、`THIRD_PARTY_NOTICES.md`
  - `licenses/`：Rust/LLVM 及相关库许可证文本与工具链版本说明
  - `SHA256SUMS.txt`：包内文件校验清单
- `sylva-0.2.0-windows-x64.zip.sha256`：压缩包 SHA-256。
- `sylva-0.2.0-source.zip` / `sylva-0.2.0-source.tar.gz`：对应 `v0.2.0` 标签的源码归档与校验值。
- Release Notes 列出版本变化、验证结果、已知限制、支持平台、工具链版本与许可证来源，并明确标注正式稳定版。

## 发布前验证

1. 在仓库根目录运行：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets`、`cargo build --release`。
2. 运行 `.\target\release\sylva.exe run .\examples\tensor_demo.syl`、`.\target\release\sylva.exe run .\examples\tasks_demo.syl`，并构建 `http_hello.syl` 后用真实 HTTP 客户端验证 `/` 与 `/health`。
3. 在 PowerShell 7（`pwsh`）或 Windows PowerShell 5.1 运行 `scripts/package-windows.ps1` 生成并校验压缩包（使用 `SmallestSize`，5.1 自动回退 `Optimal`）；脚本自动验证标量示例、Tensor Demo、协程示例与 `http_hello.syl` 回环服务。
4. 把压缩包解压到含空格和 Unicode 的新目录；把 `PATH` 限制为 `C:\Windows\System32;C:\Windows`，清除 `RUSTUP_HOME`、`CARGO_HOME`、`RUSTC`、`SYLVA_RUSTC`、`SYLVA_RUST_LLD`，确认 `sylva.exe --version`、`check`、`run` 仍可工作，生成的标量、Tensor、协程与 HTTP 程序均输出预期结果并带 `.pdb`，HTTP 测试结束后不留下监听进程。
5. 核对包内只含发布脚本选定的文件，没有 `.git`、`target`、源码工作树或 PRD 原稿。
6. 对测试预发布：推送 `beat/v0.3-dev`，确认 GitHub Actions 的 `windows-latest` 与 `ubuntu-latest` 两个任务均通过（Linux 任务实际运行全部 68 项测试，包括回环 HTTP）；再打 `v0.3.0-test.1` 标签并创建 GitHub **pre-release**（`prerelease=true`、不勾选 Set as latest release），上传 zip、`.sha256` 与源码归档。对正式稳定版：待验收后整理到 `main`，确认全部门禁与许可证完整，再打 `v0.3.0` 标签并创建 GitHub 正式 Release（`prerelease=false`、标记 Latest）。

项目内的 `scripts/package-windows.ps1` 实现上述打包与便携性自动检查；`scripts/build.*` 仅用于本机构建编译器。