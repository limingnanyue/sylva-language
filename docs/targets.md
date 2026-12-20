# 编译目标

## v0.2 支持矩阵（v0.2.1 正式稳定版）

| 目标 | 编译器宿主 | 生成程序 | 发布包 | 状态 |
| --- | --- | --- | --- | --- |
| Windows x64（`x86_64-pc-windows-msvc`） | 支持 | 原生 `.exe` + `.pdb` | 独立 zip | 主要目标，已在 Windows Server 2025 x64 验证标量与 CPU Tensor |
| Linux x64（`x86_64-unknown-linux-gnu`） | 支持 | 原生 ELF 可执行文件 | 源码构建 | 通过 CI 验证标量与 CPU Tensor |
| macOS | 不支持 | — | — | 不在当前支持范围 |
| WebAssembly (`wasm32`) | 不支持 | — | — | 后续里程碑方向 |

`v0.2.1` 正式稳定版沿用 `v0.2.0` 的 Windows/Linux 支持矩阵，并已重新通过两平台 CI 门禁（`windows-latest`、`ubuntu-latest`）与 Windows 便携验证。`v0.3` 计划继续以 Windows x64 为主、Linux x64 由 CI 验证，并增加 HTTP/协程所需的 `ws2_32`/宿主网络支持；这些 v0.3 能力不在 `v0.2.1` 稳定版中。

CLI 暂不提供独立 `--target` 选项。默认后端按宿主工具链目标编译，`--emit-c` 导出 C11 源码（Tensor 仅支持默认 Rust CPU 后端）。Windows 发布包内置固定版本的 `rustc`、`rust-lld` 与最小 `core/alloc/compiler_builtins` 库，不需要外部 MSVC 链接器。

## 后续目标

- 在 Windows x64 与 Linux x64 上继续稳定 CPU Tensor 与标量语言。
- 自举编译器与 LLVM/MLIR 工具链成熟后再提供交叉编译和更多官方预编译包，并扩展 GPU/Wasm 等目标。
- 不把 PRD 中提及的每一个平台都描述为当前版本已支持；支持状态以本表为准。
