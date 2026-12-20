# 贡献指南

感谢你愿意为 Sylva 做贡献。`v0.2.1` 是当前已发布的最新正式稳定版（Tensor CPU 完整版），`v0.2.0` 是首个 Tensor CPU 稳定版，`v0.1.1` 是更早的稳定基线；`v0.3` 的协程、模块导入与 `sylva.http` 尚在规划/测试中，尚未纳入稳定版。项目仍处于早期阶段，提交前请确认改动符合当前实现范围，并避免把未实现的语言特性描述成可用功能。

## 开发环境

- Rust stable 工具链和 Cargo（建议附带 `rustfmt` 与 `clippy` 组件）。
- Windows x64 是主要验证平台，Linux 由 GitHub Actions 做宿主验证。
- 构建本地编译器：`cargo build --release`。
- 格式检查：`cargo fmt --check`。
- 静态检查：`cargo clippy --all-targets -- -D warnings`。
- 测试：`cargo test`。
- 要验证生成的 Sylva 原生程序，Windows 上的默认后端需要可调用的 `rustc` 与 `rust-lld`（rustup stable 工具链自带；发布包则内置最小工具链）。
- 在 Windows 上生成发布包并执行便携验证：`pwsh -NoProfile -File scripts/package-windows.ps1`。

## 代码规范

- 使用 `cargo fmt` 格式化 Rust 代码，并保持 `cargo check` 与 `clippy -D warnings` 无警告。
- 解析、类型检查或借用检查失败时，提供源文件行列与具体的中文原因。
- 新增语法或类型规则时同步更新语言手册、更新日志和可运行示例。
- 新增标量代码生成能力时同步更新 Rust 后端与可选的 C 后端；v0.2.1 的 Tensor/随机 CPU 运行时仅支持默认 Rust 后端，C 后端对含 Tensor 或 `set_seed` 的程序必须返回明确诊断而不是生成错误代码。
- 测试应覆盖用户可观察的行为、边界条件、借用冲突或错误诊断，避免只重复实现细节。
- 不提交构建目录、可执行文件、PDB、临时 C/Rust 文件、密钥、个人路径或本地机器配置。

## Issue 与 Pull Request

1. 先搜索[已有 Issue](https://github.com/limingnanyue/sylva-language/issues)，确认没有重复讨论。
2. 缺陷报告请提供最小 `.syl` 示例、预期行为、实际行为、`sylva --version` 和宿主平台；请勿附带密钥或私密数据。
3. 功能讨论请说明使用场景、语法或 CLI 变化，以及是否属于当前 v0.2 系列范围（`v0.2.1` 已发布为最新正式稳定版；`v0.3` 的协程、模块导入与 `sylva.http` 仍在规划与开发中）。
4. Pull Request 请保持主题聚焦，描述问题、行为变化、实现影响和验证命令，并关联相关 Issue。
5. 提交前运行 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings` 与 `cargo test`；涉及发布或平台时再运行 `scripts/package-windows.ps1`。

维护者会在审查后决定合并、调整或暂缓。提交代码即表示你有权按 Apache License 2.0 授权该贡献。
