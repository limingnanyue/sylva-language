# Release 发布清单

本仓库的发布包发布在 GitHub Releases，不把二进制、PDB 或 `dist/` 提交到源码仓库。**`v0.2.1` 是当前最新正式稳定版**（Tensor CPU 完整版），发布为正式 GitHub Release（`prerelease=false`，标记 Latest）；上一稳定基线为 `v0.2.0` 与 `v0.1.1`。`v0.3` 的协程、模块导入与 `sylva.http` 尚在规划/测试分支中，不包含在 `v0.2.1` 中。下列清单记录 `v0.2.1` 正式版发布物与验证结果，并保留 `v0.2.0` 作为上一版记录。

## v0.2.1 正式稳定版发布物（2026-12-21）

- 发布提交：`0a3eefb`（`main`，`feat: complete v0.2.1 Tensor CPU and plan v0.3`）；收尾提交更新本清单、README、CHANGELOG 与 ROADMAP 的发布状态。
- 标签：`v0.2.1`（注释标签，指向发布提交）；GitHub Release 标记为 Latest、`prerelease=false`。
- 自动化测试：40 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）；`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`、`cargo build --release` 全部通过。
- CI：发布提交在 GitHub Actions 的 `windows-latest` 与 `ubuntu-latest` 两个任务均通过（run 50634333503）。
- Windows 独立包：`sylva-0.2.1-windows-x64.zip`（133242674 bytes）与 `sylva-0.2.1-windows-x64.zip.sha256`，由 `scripts/package-windows.ps1` 生成；脚本 UTF-8 BOM 已保留并通过 Windows PowerShell 5.1 解析验证。
- 便携验证：解压到临时目录后，在纯系统 `PATH`（`C:\Windows\System32;C:\Windows`）、清除 Rust/Cargo/MSVC 环境变量下确认 `sylva --version` 输出 `sylva 0.2.1`；`examples/hello.syl`、`language_tour.syl`、`tensor_demo.syl`、`tensor_math.syl` 均通过 `check`/`run`，生成 `.exe` 与 `.pdb` 并可直接运行；包内 `SHA256SUMS.txt` 的 47 项文件校验全部一致。
- 源码归档：`sylva-0.2.1-source.zip`、`sylva-0.2.1-source.tar.gz` 及各自 `.sha256`，由 `git archive v0.2.1` 生成。
- 包内容：`sylva.exe`、`tools/bin/`（`rustc.exe`、`rustc_driver-*.dll`、`rust-lld.exe`）、`tools/lib/rustlib/x86_64-pc-windows-msvc/lib/`（`libcore`、`liballoc`、`libcompiler_builtins`）、`docs/`、`examples/`、`README.md`、`CHANGELOG.md`、`ROADMAP.md`、`LICENSE`、`NOTICE`、`THIRD_PARTY_NOTICES.md`、`licenses/` 与 `SHA256SUMS.txt`；不含 `.git`、`target`、源码工作树或 PRD 原稿。
## v0.2.0 正式版发布物（上一稳定版记录）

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

1. 在仓库根目录运行：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`、`cargo build --release`。
2. 运行 `.\target\release\sylva.exe run .\examples\tensor_demo.syl` 与 `bench\tensor_matmul.syl`，确认 Tensor 数值和性能基线。
3. 在 PowerShell 7（`pwsh`）或 Windows PowerShell 5.1 运行 `scripts/package-windows.ps1` 生成并校验压缩包（使用 `SmallestSize`；5.1 会自动回退 `Optimal`）；脚本自动验证标量示例、Tensor Demo 与 Tensor 数学示例。
4. 把压缩包解压到含空格和 Unicode 的新目录；把 `PATH` 限制为 `C:\Windows\System32;C:\Windows`，清除 `RUSTUP_HOME`、`CARGO_HOME`、`RUSTC`、`SYLVA_RUSTC`、`SYLVA_RUST_LLD`，确认 `sylva.exe --version`、`check`、`run` 仍可工作，生成的标量与 Tensor 程序均输出预期结果并带 `.pdb`。
5. 核对包内只含发布脚本选定的文件，没有 `.git`、`target`、源码工作树或 PRD 原稿。
6. 确认许可证文件完整，打注释标签（如 `v0.2.1`）并创建 GitHub **正式 Release**（`prerelease=false`、标记 Latest）、上传 Windows 独立包、源码归档及各自 `.sha256`。

项目内的 `scripts/package-windows.ps1` 实现上述打包与便携性自动检查；`scripts/build.*` 仅用于本机构建编译器。
