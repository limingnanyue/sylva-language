# Release 发布清单

本仓库的发布包发布在 GitHub Releases，不把二进制、PDB 或 `dist/` 提交到源码仓库。**`v0.2.1` 是当前最新正式稳定版**（Tensor CPU 完整版；GitHub 正式 Release，`prerelease=false`，标记 Latest）。`v0.2.0` 与 `v0.1.1` 为上一稳定基线。当前 `beat/v0.3-dev` 分支处于 **`0.3.0-test.1` 测试预发布**：`beat/*` 只发布测试预发布版本（`prerelease=true`，不标记 Latest）；正式稳定版 `v0.3.0` 待验收后整理到 `main` 再发布。`v0.2.1` 为 v0.2 系列终点，不含 `v0.3` 的协程、模块导入或 `sylva.http`。

# Release 发布清单

本仓库的发布包发布在 GitHub Releases，不把二进制、PDB 或 `dist/` 提交到源码仓库。**`v0.3.0` 是当前最新正式稳定版**（GitHub 正式 Release，`prerelease=false`，标记 Latest）：在 v0.2.1 的标量语言、借用检查与 CPU Tensor 之上新增协作式协程、顶层模块导入与内置 `sylva.http` HTTP/1.1 服务器。`v0.2.1`（v0.2 系列完整版）、`v0.2.0`、`v0.1.1` 为历史稳定基线。`0.3.0-test.1` 测试预发布保留为预发布记录（`prerelease=true`，不标记 Latest）。

## v0.3.0 正式稳定版发布物（2026-12-21）

- 版本：`0.3.0`（`Cargo.toml` / `Cargo.lock`）。
- 自动化测试：**79 项**（6 项单元/代码生成、16 项编译器/CLI、39 项 HTTP/协程 CLI、18 项 Tensor CLI）。`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets`、`cargo build --release` 全部通过。
- 正式版前修复：见 `CHANGELOG.md` `[0.3.0]` 与 `docs/v0.3-plan.md` 第 9 节（嵌套调度轮次后任务身份、`spawn` 对引用计数变量按值快照、`Response.with_header` 值语义、`print`/f-string 求值顺序、`HEAD` 错误页无消息体、`debug_exchange` keep-alive 即时返回、`1xx` 处理器状态、原因短语全表、导入冲突/句柄打印/`&server` 诊断、void `return await`、CLI 校验）。
- CI 验证：修复轮次 `0.3.0-test.2`（提交 `587a984`）在 GitHub Actions `windows-latest` 与 `ubuntu-latest` 均成功（run `50666043920`）：格式、Lint、`cargo test --all-targets`（Linux 实机运行全部 79 项，含真实回环 HTTP/并发/超时/优雅关闭）与 release 构建。正式版相对该轮次仅恢复版本号为 `0.3.0` 并更新发布文档。
- Windows 独立包：`sylva-0.3.0-windows-x64.zip`（`scripts/package-windows.ps1` 生成）与 `.sha256`。便携验证在纯系统 `PATH`、清除 Rust/Cargo/MSVC 环境变量后解压执行：`sylva --version` 输出 `sylva 0.3.0`；`hello.syl`、`language_tour.syl`、`tensor_demo.syl`、`tensor_math.syl`、`tasks_demo.syl` 的 `check`/`run`；`http_hello.syl` 的 `check`/`build` 后在 `127.0.0.1:8080` 启动并发送真实 HTTP/1.1 `GET /`、`GET /health`、`GET /missing` 返回预期状态/响应头/体，结束后停止服务器进程；生成的 `.exe` 均带 `.pdb`。
- 源码归档：`sylva-0.3.0-source.zip`、`sylva-0.3.0-source.tar.gz` 及各自 `.sha256`，由 `git archive v0.3.0`（`--prefix=sylva-0.3.0/`）生成。
- GitHub 发布：稳定改动合并到 `main`，注释标签 `v0.3.0` 指向正式版提交；GitHub **正式 Release**（`prerelease=false`、标记 Latest）上传 Windows 包、两个源码归档与各自 `.sha256`，Release Notes 注明范围、审计修复、验证结果、已知限制与平台。

## v0.3.0-test.1 测试预发布（历史记录，`beat/v0.3-dev`）

- 版本 `0.3.0-test.1`：68 项测试（28 项 HTTP/协程 CLI），CI run `50659029895` 双平台通过；发布 GitHub pre-release（`prerelease=true`，不设 Latest）。该预发布经独立审计发现并修复了上列缺陷，最终由 `v0.3.0` 正式版取代。
## v0.2.1 正式稳定版发布记录（历史，2026-12-21）

- 发布提交 `0a3eefb`；收尾提交更新发布状态文案；注释标签 `v0.2.1`；GitHub 正式 Release 标记 Latest、`prerelease=false`。
- 版本：`0.2.1`；40 项自动化测试（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）；`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets`、`cargo build --release` 全部通过。
- CI：发布提交在 GitHub Actions `windows-latest` 与 `ubuntu-latest` 两个任务均通过（run `50634333503`）。
- Windows 独立包：`sylva-0.2.1-windows-x64.zip`（133242674 bytes）与 `.sha256`（SHA-256 `6a92e9eecf1980355434ba6873683098ad50a6e44022085f011254acc55141cd`），由 `scripts/package-windows.ps1` 生成；脚本 UTF-8 BOM 保留并通过 Windows PowerShell 5.1 解析验证。
- 便携验证：解压到临时目录后，在纯系统 `PATH`（`C:\Windows\System32;C:\Windows`）、清除 Rust/Cargo/MSVC 环境变量下确认 `sylva --version` 输出 `sylva 0.2.1`；`examples/hello.syl`、`language_tour.syl`、`tensor_demo.syl`、`tensor_math.syl` 均通过 `check`/`run`，生成 `.exe` 与 `.pdb` 并可直接运行；包内 `SHA256SUMS.txt` 的 47 项文件校验全部一致。
- 源码归档：`sylva-0.2.1-source.zip`、`sylva-0.2.1-source.tar.gz` 及各自 `.sha256`，由 `git archive v0.2.1` 生成；归档含 `sylva-0.2.1/src/main.rs`、`Cargo.toml` 等 65 个条目，确认为 v0.2.1 内容（不含 `v0.3` 运行时文件）。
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

1. 在仓库根目录运行：`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test --all-targets`、`cargo build --release`。
2. 运行 `.\target\release\sylva.exe run .\examples\tensor_demo.syl`、`.\target\release\sylva.exe run .\examples\tasks_demo.syl`，并构建 `http_hello.syl` 后用真实 HTTP 客户端验证 `/` 与 `/health`。
3. 在 PowerShell 7（`pwsh`）或 Windows PowerShell 5.1 运行 `scripts/package-windows.ps1` 生成并校验压缩包（使用 `SmallestSize`，5.1 自动回退 `Optimal`）；脚本自动验证标量示例、Tensor Demo、协程示例与 `http_hello.syl` 回环服务。
4. 把压缩包解压到含空格和 Unicode 的新目录；把 `PATH` 限制为 `C:\Windows\System32;C:\Windows`，清除 `RUSTUP_HOME`、`CARGO_HOME`、`RUSTC`、`SYLVA_RUSTC`、`SYLVA_RUST_LLD`，确认 `sylva.exe --version`、`check`、`run` 仍可工作，生成的标量、Tensor、协程与 HTTP 程序均输出预期结果并带 `.pdb`，HTTP 测试结束后不留下监听进程。
5. 核对包内只含发布脚本选定的文件，没有 `.git`、`target`、源码工作树或 PRD 原稿。
6. 测试预发布：推送 `beat/*` 分支并确认 GitHub Actions 的 `windows-latest` 与 `ubuntu-latest` 任务通过，打 `vX.Y.Z-test.N` 标签并创建 GitHub **pre-release**（`prerelease=true`，不勾选 Set as latest release）。正式稳定版：将稳定改动整理到 `main`，确保全部门禁、许可证与 Windows 便携验证通过，打注释标签（如 `v0.3.0`）并创建 GitHub 正式 Release（`prerelease=false`、标记 Latest），上传 Windows 独立包、源码归档及各自 `.sha256`。

项目内的 `scripts/package-windows.ps1` 实现上述打包与便携性自动检查（Windows 便携验证覆盖标量、Tensor、`tasks_demo.syl` 与 `http_hello.syl` 真实回环请求）；`scripts/build.*` 仅用于本机构建编译器。