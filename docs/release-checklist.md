# Release 发布清单

本仓库的发布包发布在 GitHub Releases，不把二进制、PDB 或 `dist/` 提交到源码仓库。`v0.2.0` 是当前稳定 Tensor CPU 正式版，发布为正式 GitHub Release（`prerelease=false`），并标记为 Latest；上一稳定基线为 `v0.1.1`。仓库源码当前已完成 `v0.2.1` 完整版功能范围，尚未发布；下列 `v0.2.0` 产物清单作为上一版发布记录，发布 `v0.2.1` 时按相同项目替换版本号、测试计数与校验值。

## v0.2.1 发布候选

- 版本：`0.2.1`；源码已完成 40 项自动化测试（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。
- Windows 候选包：`sylva-0.2.1-windows-x64.zip`，由 `scripts/package-windows.ps1` 生成；脚本 UTF-8 BOM 已保留并通过 Windows PowerShell 5.1 解析验证。
- 候选包在纯系统 `PATH` 下完成 `sylva --version`、标量示例、MLP Tensor Demo、Tensor 数学示例的 `check/run` 与 `.exe`/`.pdb` 验证。
- `v0.3` 开发计划已冻结于 `docs/v0.3-plan.md`；正式发布 `v0.2.1` 后从该提交创建 `codex/v0.3-dev` 分支。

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

1. 在仓库根目录运行：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`、`cargo build --release`。
2. 运行 `.\target\release\sylva.exe run .\examples\tensor_demo.syl` 与 `bench\tensor_matmul.syl`，确认 Tensor 数值和性能基线。
3. 在 PowerShell 7（`pwsh`）运行 `scripts/package-windows.ps1` 生成并校验压缩包（使用 `SmallestSize`；Windows PowerShell 5.1 会自动回退 `Optimal`）；脚本自动验证标量示例和 Tensor Demo。
4. 把压缩包解压到含空格和 Unicode 的新目录；把 `PATH` 限制为 `C:\Windows\System32;C:\Windows`，清除 `RUSTUP_HOME`、`CARGO_HOME`、`RUSTC`、`SYLVA_RUSTC`、`SYLVA_RUST_LLD`，确认 `sylva.exe --version`、`check`、`run` 仍可工作，生成的标量与 Tensor 程序均输出预期结果并带 `.pdb`。
5. 核对包内只含发布脚本选定的文件，没有 `.git`、`target`、源码工作树或 PRD 原稿。
6. 确认许可证文件完整，再打 `v0.2.0` 标签并创建 GitHub **正式 Release**（`prerelease=false`、标记 Latest）、上传所有产物与校验值。

项目内的 `scripts/package-windows.ps1` 实现上述打包与便携性自动检查；`scripts/build.*` 仅用于本机构建编译器。
