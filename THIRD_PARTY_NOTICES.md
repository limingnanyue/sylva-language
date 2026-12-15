# 第三方依赖与许可证

## 仓库依赖

当前 `Cargo.toml` 没有第三方 Rust crate 依赖，编译器源码只使用 Rust 标准库。Rust 工具链由开发者或使用者自行安装，不随源码仓库分发；其许可证信息见 [Rust 许可证页面](https://www.rust-lang.org/policies/licenses)。

## 可选本机工具

设置 `--cc`、`SYLVA_CC` 或 `CC` 时，编译器会调用使用者提供的 C 编译器。该工具不由本项目下载或打包，使用者应遵守所选工具链及其依赖的许可证。

当前仓库不包含 LLVM、MLIR、CUDA、模型文件或第三方预编译二进制。未来如果发布包增加这些组件，将在对应版本说明中列出组件版本、来源和许可证。

## 自动化构建

GitHub Actions 工作流使用 `actions/checkout`（MIT）和 `dtolnay/rust-toolchain`（MIT）。它们只用于 CI，不作为编译器运行时依赖；具体版本由 `.github/workflows/ci.yml` 管理。

