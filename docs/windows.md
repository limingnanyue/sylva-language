# Windows 开发说明

Windows 是当前主要开发与验证平台。仓库提供的 PowerShell 和批处理脚本可构建 Sylva 编译器本身。

## 前置条件

- Rust stable 和 Cargo：用于构建编译器。
- `rustc`：默认后端编译 `.syl` 程序并生成调试信息。
- 可选：Visual Studio C++ Build Tools 或 `clang-cl`，用于 `--cc` C 后端。

当前原型尚未内置 LLVM、MLIR 或链接器，也不能独立解压运行；不要将本地工具链版本视为正式兼容承诺。

## 命令

```powershell
scripts\build.ps1
target\release\sylva.exe check examples\hello.syl
target\release\sylva.exe build examples\hello.syl -o hello.exe
target\release\sylva.exe run examples\hello.syl
```

源文件路径支持 Unicode 和空格；建议使用 UTF-8 编码。默认后端通过 `rustc -g` 生成 PDB。C 后端支持 `cl.exe`、`clang-cl` 及类 Unix `clang`/`gcc` 参数形式；C 后端目前未随仓库打包。
