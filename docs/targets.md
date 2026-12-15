# 编译目标

## 当前原型

默认 Rust 后端和可选 C 后端都按宿主工具链的默认目标编译。Windows x64 是主要验证目标；当前 CLI 尚无独立 `--target` 选项，也没有随仓库分发的交叉工具链。

## 规划目标

- `x86_64-pc-windows-msvc`：Windows 桌面与后端程序。
- `x86_64-unknown-linux-gnu`：Linux 服务和工具。
- `aarch64-apple-darwin`：Apple Silicon macOS。
- `wasm32-unknown-unknown`：浏览器端程序和基础 DOM 绑定。

目标名称仅表达规划方向，支持状态需以未来版本的构建文档为准。
