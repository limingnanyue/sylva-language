# 第三方依赖与许可证

## 源码仓库

当前 `Cargo.toml` 没有第三方 Rust crate 依赖，编译器源码只使用 Rust 标准库。Rust 工具链由开发者自行安装，不随源码仓库分发。

## Windows x64 发布包内置工具链

为满足 v0.3“解压即用、无需单独安装 Rust/MSVC”的发布目标，`sylva-0.3.0-windows-x64.zip`（当前正式稳定版；此前的 `sylva-0.2.1-windows-x64.zip` 与 `sylva-0.2.0-windows-x64.zip` 内置同一固定版本工具链子集）内含未修改的固定版本 Rust 工具链组件子集（版本与提交号记录在包内 `licenses/RUST-TOOLCHAIN.txt`）：

| 组件 | 发布包内文件 | 来源项目 | 许可证/声明 |
| --- | --- | --- | --- |
| Rust 编译器前端/驱动 | `tools/bin/rustc.exe`、`tools/bin/rustc_driver-*.dll` | Rust Project | Apache-2.0 OR MIT，并受 Rust `COPYRIGHT` 声明约束 |
| Rust LLVM 链接器 | `tools/bin/rust-lld.exe` | Rust Project / LLVM | Apache-2.0 WITH LLVM-exception；Rust/LLVM 上游声明 |
| Rust 核心/分配库 | `libcore-*`、`liballoc-*`（`.rlib`/`.rmeta`） | Rust Project | Apache-2.0 OR MIT；详见包内 `COPYRIGHT-library.html` |
| 编译器内建库 | `libcompiler_builtins-*`（`.rlib`/`.rmeta`） | Rust Project / compiler-builtins | Apache-2.0 OR MIT；详见包内 `COPYRIGHT-library.html` 与随附许可证 |

发布包 `licenses/` 目录包含上游 Rust 发行版自带的许可证原文（Apache-2.0、MIT、LLVM-exception 等）、`COPYRIGHT.html`、`COPYRIGHT-library.html` 与由打包脚本生成的 `RUST-TOOLCHAIN.txt`。这些第三方组件只出现在 GitHub Release 的二进制发布包中，不提交到源码仓库。

Rust 项目主页：<https://www.rust-lang.org/>
Rust 许可证说明：<https://www.rust-lang.org/policies/licenses>

## 可选本机工具

设置 `--cc`、`SYLVA_CC` 或 `CC` 时，编译器会调用使用者提供的 C 编译器；该工具不随 Sylva 发布包下载或打包，使用者应遵守其自身许可证。普通源码构建还需要用户本机的 Rust/Cargo 工具链，其许可证由相应安装来源提供。

当前源码仓库不包含 LLVM、MLIR、CUDA、模型文件或第三方预编译二进制；未来若扩展这些依赖，将在对应版本说明与 `licenses/` 中列出组件版本、来源与许可证。

## 自动化构建

GitHub Actions 工作流使用 `actions/checkout`（MIT）与 `dtolnay/rust-toolchain`（MIT）。它们只用于 CI，不作为编译器或发布程序的运行时依赖；具体版本由 `.github/workflows/ci.yml` 管理。
