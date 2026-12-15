# 贡献指南

感谢你愿意为 Sylva 做贡献。项目仍处于原型期，提交前请确认改动符合当前实现范围，并避免把未实现的语言特性描述成可用功能。

## 开发环境

- Rust stable 工具链和 Cargo。
- Windows 是主要验证平台；构建本地编译器：`cargo build --release`。
- 格式检查：`cargo fmt --check`。
- 本地检查：`cargo test` 和 `cargo build --release`。
- 要验证生成的 Sylva 原生程序，默认后端还需要可调用的 `rustc`。

## 代码规范

- 使用 `cargo fmt` 格式化 Rust 代码，并保持 `cargo check` 无警告。
- 解析或类型检查失败时，尽量提供源文件行列和具体原因。
- 新增语法时同步更新语言文档和可运行示例。
- 测试应覆盖用户可观察的行为、边界条件或错误诊断，避免只重复实现细节。
- 不提交构建目录、可执行文件、PDB、临时 C/Rust 文件、密钥或个人机器配置。

## Issue 与 Pull Request

1. 先搜索[已有 Issue](https://github.com/limingnanyue/sylva-language/issues)，确认没有重复讨论。
2. 缺陷报告请提供最小 `.syl` 示例、预期行为、实际行为、编译器版本和宿主平台；请勿附带密钥或私密数据。
3. 功能讨论请说明使用场景、语法或 CLI 变化，以及与当前语言行为的兼容性。
4. Pull Request 请保持主题聚焦，描述问题、行为变化、实现影响和验证命令，并关联相关 Issue。
5. 提交前运行 `cargo fmt --check`、`cargo test` 和 `cargo build --release`。

维护者会在审查后决定合并、调整或暂缓。提交代码即表示你有权按 Apache License 2.0 授权该贡献。
