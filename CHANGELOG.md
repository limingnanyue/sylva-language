# 更新日志

本项目遵循语义化版本号。v0.1.0 是 Sylva 首个正式发布的语言原型版本，v0.1.1 为同日发布的问题修复版本；v0.2.0-test.1 至 test.4 为 Tensor CPU 正式版前测试预发布，v0.2.0 为 Tensor CPU 首个正式稳定版。**v0.2.1 是当前最新正式稳定版**：在 v0.2.0 基础上补齐一维向量点积、可复现 `randn`/`set_seed`、显式 dtype 转换、基础数学/激活算子与 dtype 上下文传播，并作为 v0.3 的兼容基线（发布提交 `0a3eefb`）。`v0.3` 开发计划已冻结于 `docs/v0.3-plan.md`；其协程调度、模块导入与内置 `sylva.http` 在独立测试分支迭代，不包含在本正式版中。

## [0.2.1] - 2026-12-21（正式稳定版）

### 完整版范围

- 一维向量 `@` 点积：`(K) @ (K) -> f32/f64`，支持符号维度及已知秩的动态维度；空向量返回与 dtype 一致的 `0`，静态或运行期内维不匹配时给出诊断。完全未知秩 `Tensor[f32, *]` 的 `@` 仍按动态 Tensor 结果处理，运行时若实际为两个向量会明确拒绝标量点积。
- `randn(d1, d2, ...)` CPU 标准正态初始化：默认 `f32`，可由 `Tensor[f64, ...]` 标注选择 `f64`。Windows `no_std` 与 Linux `std` 运行时使用 xorshift64* 与 Marsaglia polar 变换，所需 `sqrt`/`ln` 在生成运行时内自包含实现，不引入第三方 crate 或额外 DLL。
- 新增 `set_seed(seed)`：为当前进程锁定随机序列，同一种子的随后 `randn` 调用可复现；未调用时继续使用每进程系统熵初始化。
- 新增显式 `to_f32(x)` / `to_f64(x)`：同时支持数值标量与 Tensor，Tensor 转换保持形状、值语义和动态维度；`to_f32`/`to_f64` 可参与普通算术、`@` 与函数调用。
- 新增 Tensor 数学/激活内建：`abs`、`sqrt`、`exp`、`log`、`sigmoid`、`tanh`，均支持 `f32`/`f64`、保持形状，并处理 `NaN`/`±inf`/空 Tensor 边界。
- 修复 Tensor dtype 上下文传播：`reshape(full(...))`、带 `f64` 标注的二元表达式（如 `ones(2, 2) * 2.0`、`randn(2, 2) * 0.5`）与 `@` 两侧的显式转换/字面量推断均能正确选择 dtype；`full` 填充值经一元 `+`/`-` 表达式时也可推断 dtype。
- 新增 `examples/tensor_math.syl`，展示转换、数学/激活与 `set_seed` + `randn`；自动化测试总数增至 40 项（6 项单元/代码生成、16 项编译器/CLI、18 项 Tensor CLI）。

### 发布验证与产物

- 发布提交 `0a3eefb` 在 GitHub Actions 通过 Windows（`windows-latest`）与 Linux（`ubuntu-latest`）两个任务的 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 与 `cargo build --release`。
- Windows 独立包 `sylva-0.2.1-windows-x64.zip`（133242674 bytes）由 `scripts/package-windows.ps1` 生成；在纯系统 `PATH`、清除 Rust/Cargo/MSVC 环境变量后解压验证：`sylva --version` 输出 `sylva 0.2.1`，`hello.syl`、`language_tour.syl`、`tensor_demo.syl`、`tensor_math.syl` 均通过 `check`/`run`，生成 `.exe` 与 `.pdb` 并可直接运行；包内 `SHA256SUMS.txt` 清单 47 项全部校验一致。
- 正式 Release 同时提供 `sylva-0.2.1-windows-x64.zip`、`sylva-0.2.1-source.zip`、`sylva-0.2.1-source.tar.gz` 及各自 `.sha256` 校验文件；本版本为正式稳定版（`prerelease=false`，标记 Latest），不包含 `v0.3` 的协程、模块导入或 `sylva.http`。

## [0.2.0] - 2026-12-16

### 正式稳定版

- `v0.2.0` 在 `v0.2.0-test.4` 基础上完成正式发布前稳定性审计，将原生 `f32` / `f64` CPU Tensor、静态/符号/动态形状、广播、逐元素运算、矩阵乘、转置、归约与激活纳入稳定范围；v0.1 标量语言、引用借用检查与 C11 标量后端保持兼容。
- 集成 test.2–test.4 的全部性能与语义修复：Tensor 不可变数据/形状 `Rc` 共享、循环广播快路径、引用实参独立符号维度绑定、打印副作用快照、动态引用形状核验与 Windows `SmallestSize` 发布压缩。

### 正式版前补充修复与优化

- 修复 `relu` 对 `NaN` 的语义：`f32` / `f64` Tensor 的 `NaN` 现在按 IEEE 传播，不再被错误归零；负无穷仍归零，正无穷保持。
- 大矩阵 `.T` 改为 16×16 分块转置并递增目标索引；512×512 `f32` 转置循环基准由约 71 ms 改善至约 56–60 ms（约 1.2×）。
- 2D×2D 矩阵乘按 8 行输出块组织 i-k-j 循环，让同一右侧矩阵行在多个输出行间复用，改善较大矩阵的缓存局部性；128×128 基线保持稳定。
- 构建过程把 Rust 最终产物先写入临时目录，成功后再复制到目标路径：链接/编译失败不会在用户工作目录残留 `.rcgu.o` 或 `.obj`，也不会损坏已有 `.exe` / `.pdb`。MSVC C 后端显式把中间对象写入临时目录，`--emit-c` 自动创建目标父目录。
- 新增失败构建工作目录隔离与旧产物保留、`relu(NaN)`、非分块整数倍边界转置/矩阵乘及嵌套 C 导出目录回归测试；自动化测试总数增至 36 项（6 项单元/代码生成、16 项编译器/CLI、14 项 Tensor CLI）。
- 除既有 89 组差分用例外，补充 20 组奇数/空维度分块转置差分验证，并新增 `bench/tensor_transpose.syl` 可复现转置基准；最终 Windows 独立包继续使用 `SmallestSize` 压缩并通过纯系统 `PATH` 便携验证。

## [0.2.0-test.4] - 2026-12-16

### 性能与体积

- Tensor 数据缓冲改为不可变 `Rc<Vec<f32>>` / `Rc<Vec<f64>>`，形状元数据改为 `Rc<Vec<usize>>`；赋值、函数传参/返回与 `reshape` 只增加引用计数，写运算分配新缓冲并保持值语义。1024×1024 Tensor 循环复制基准由约 295 ms 降至约 97–106 ms（约 3×），100 万次小 Tensor 函数传参/返回基准由约 250 ms 降至约 21 ms（约 11×）。
- 广播逐元素运算增加连续循环快路径：当一元操作数与输出同形且另一元操作数是可线性循环的连续后缀广播时，直接用递增索引重复读取，无需逐元素推进坐标；1024×1024 矩阵加 1024 行偏置的循环基准由约 175 ms 降至约 128 ms（约 1.37×）。同形、标量及一元运算改用切片迭代/`extend`，减少显式边界检查。
- Windows 发布脚本在支持新版 Deflate 的 .NET（PowerShell 7）下使用 `SmallestSize` 压缩，并在 Windows PowerShell 5.1 的 .NET Framework 下自动回退 `Optimal`。最终发布包 zip 由约 138.43 MB（132.02 MiB）降至约 133.22 MB（127.05 MiB），减少约 5.21 MB（约 4.97 MiB / 3.76%）。
- 新增 `bench/tensor_copy.syl`、`bench/tensor_alias_dispatch.syl` 与 `bench/tensor_broadcast.syl`，与原有 `tensor_matmul.syl` 一起纳入性能基线文档。

### 逻辑修复与验证

- 修复引用实参的函数调用形状检查：每个被调用函数的符号维度现在按调用独立绑定，不再与调用者同名符号冲突；Tensor 值实参与引用实参共享同一次调用的形状绑定，引用参数不再丢失返回形状信息，并能对静态引用实参间的维度冲突直接报编译期错误。
- 新增共享缓冲值语义回归测试（覆盖普通复制、`reshape` 与函数传参/返回）、左右循环广播及空维广播测试、引用参数独立符号与跨参数/返回形状绑定测试；自动化测试总数增至 34 项（6 项单元/代码生成、15 项编译器/CLI、13 项 Tensor CLI）。
- 修复 `scripts/package-windows.ps1` 在 Windows PowerShell 5.1 下因 UTF-8 无 BOM 中文内容导致解析失败的问题；现在 Windows PowerShell 5.1 与 PowerShell 7 均可正常运行发布脚本。
- 额外以确定性随机生成的 89 组广播、矩阵乘、转置、reshape、relu、取负用例与 `softmax`、`silu` 数值结果做差分核验，全部通过。

## [0.2.0-test.3] - 2026-12-16

### 逻辑与内容修复

- 修复 Tensor 打印 / f-string 的只读借用优化与后续用户函数副作用冲突的问题：当后续参数/插值可能调用用户函数时，先克隆当前 Tensor 作为左到右求值快照，避免 `print(a, bump(&mut a), a)` 在 `rustc` 阶段报 `E0502`，同时保持纯输出 `print(tensor)` 不克隆数据。
- 支持带动态/符号形状标注的 Tensor 引用：`&Tensor[f32,*]` / `&mut Tensor[f32,*]` 可借用任意具体形状的 Tensor；带静态或符号形状的 Tensor 引用参数与局部引用绑定在入口/初始化处执行运行期形状核验。
- 修正 [README.md](README.md) Tensor 快速上手示例的期望输出：`x @ w + bias` 的结果应为 `[[5, 7], [11, 13]]`，不是 `[[5, 6], [11, 13]]`。
- 新增 Tensor 打印 / f-string 副作用快照与动态 Tensor 引用回归测试；自动化测试总数增至 32 项（6 项单元/代码生成、15 项编译器/CLI、11 项 Tensor CLI）。

## [0.2.0-test.2] - 2026-12-16

### 性能改进

- CPU 矩阵乘内核由按 `col` 逐个内积的缓存不友好循环改为 i-k-j 顺序，并按行切片使用无额外边界检查的 zip 迭代，提升缓存局部性与自动向量化机会；128×128 `f32` 基准中位耗时由约 15–20 ms 降至约 8 ms（含进程启动，本机测量）。
- Tensor 逐元素同形运算增加直接逐元素快路径；广播路径由逐元素整除/取模坐标计算改为增量 odometer 索引，避免每个元素重复做整数除法。
- `print(tensor)` 与 f-string 插值中的 Tensor 变量改为借用 Display，不再为只读输出克隆整块 Tensor 数据。
- `softmax` 在所有行之间复用指数临时缓冲区，避免每行重复分配 `Vec<f64>`。
- 纯标量程序不再生成未使用的 Tensor 运行时模板，减少生成源码体积与 Rust 编译工作量。

### 逻辑与覆盖改进

- 函数调用形状绑定在后续参数为完全动态形状时保留先前已绑定的静态符号维度，不再把已知维度退化为动态，从而保持更精确的返回形状推导。
- 修复空的 `CC` / `SYLVA_CC` 环境变量被误当作 C 编译器路径、导致默认 Rust 后端构建失败的 CLI 逻辑问题。
- 新增 3D 广播索引回归断言、符号形状绑定精度、“仅在需要时生成 Tensor 运行时 / 打印不克隆 Tensor”代码生成测试与空 `CC` 环境变量测试；总测试数增至 30 项且全部通过。
- 重新执行 Windows 便携包验证、Linux/Windows CI 与矩阵乘性能基线。

## [0.2.0-test.1] - 2026-12-16

### 新增

- 原生 Tensor 类型 `Tensor[f32|f64, (…)]`：静态维度、符号维度、部分动态维度与完全动态 `Tensor[f32, *]`。
- 规则嵌套数值列表张量字面量，支持一维到任意静态 rank；不规则/非数值/混合深度字面量在编译期诊断。
- Tensor 创建与变形内建：`zeros`、`ones`、`full`、`reshape`，支持上下文 dtype 推断、静态元素数校验与动态运行期校验。
- Tensor 逐元素 `+ - * /`、一元 `+/-`、Tensor-标量运算、`+= -= *= /=` 与 NumPy 风格右对齐广播；静态广播错误编译期诊断，动态广播运行期诊断。
- `@` 矩阵乘（2D×2D、1D×2D、2D×1D）、二维 `.T` 转置、`sum`/`mean` 标量归约、`relu`/`silu`/`softmax` 激活，`softmax` 沿最后维并使用减最大值稳定实现。
- `Tensor` 的 `print` 与 f-string Display 格式；Tensor 值语义、函数参数/返回值及 `&Tensor`/`&mut Tensor` 引用支持。
- 符号形状函数：跨参数与返回值统一符号维度，调用时绑定实参形状并推导返回形状；动态实参在函数入口核验符号维度一致性。
- 默认 Rust 后端的 CPU Tensor 运行时：Windows `no_std + alloc` 与 Linux `std` 共用 row-major `SvTensor` 实现，包含广播、矩阵乘、转置、reshape、归约、激活与稳定 `exp`，无第三方 crate。
- C11 后端遇到 Tensor 时返回明确“仅支持默认 Rust 后端”诊断，不生成无效 C 代码。
- `examples/tensor_demo.syl` 小型 MLP 前向 Demo、`bench/tensor_matmul.syl` 128×128 CPU 基线、9 项 Tensor CLI 端到端测试与 5 项形状代数单元测试。

### 测试版限制

- Tensor 仅支持 `f32`/`f64` 与默认 Rust CPU 后端；不支持整数/布尔 Tensor、GPU/NPU、自动微分、MLIR/LLVM、随机初始化、复杂切片/视图别名、一维点积与高维批量矩阵乘。
- `.T` 仅支持二维；`@` 仅支持 2D×2D、1D×2D、2D×1D；C11 后端仅支持标量。
- 这是 pre-release 测试版；稳定 v0.2 正式版仍需测试反馈与后续 CPU 优化。

## [0.1.1] - 2026-12-16

### 修复

- 修复 f-string 插值表达式包含字符串字面量花括号（如 `f"{'{'}-{'}'}"`）时括号匹配错误的问题。
- 修复 Rust 后端将 `print` / f-string 参数直接嵌入 `format!` 导致合法借用程序在 `rustc` 阶段报 `E0502` 的问题；现在按源码从左到右用独立临时量求值。
- 修复 C 后端把超出有符号 64 位范围的负整数字面量转换为浮点常量时的后缀问题。
- 增加上述场景的端到端回归测试，测试总数增至 14 项；同步记录 C11 后端的求值顺序边界。

## [0.1.0] - 2026-12-16

### 新增

- 完整的 Rust 引导编译器 CLI：`check`、`build`、`run`、`--version`、`--help`。
- 缩进敏感的 `.syl` 词法/语法前端：UTF-8 BOM、Unicode 标识符、`#` 与可嵌套 `/* ... */` 注释、Python 风格缩进与制表符诊断。
- 八种标量类型：`i32`、`i64`、`u32`、`u64`、`f32`、`f64`、`bool`、`string`；`void` 仅用于函数返回。
- 上下文数值字面量、范围检查与数值提升；十进制/十六进制/八进制/二进制整数、下划线分隔、科学计数法浮点数。
- 转义字符串、raw string（`r"..."`、`r#"..."#`）与 f-string（含 `{{`/`}}`、百分号文本与 Unicode 输出）。
- 函数、递归、显式返回路径检查、`if/elif/else`、`while`、`range` 一至三参数循环、正负步长、`break`、`continue`。
- `&T` / `&mut T` 共享与可变引用、解引用读写、函数引用参数、隐式重借用与基于 CFG 活跃性的 NLL 风格借用检查；禁止悬垂引用返回与冲突借用。
- 默认 Rust 代码生成的后端支持：Windows x64 生成仅依赖 `kernel32.dll` 的 `no_std + alloc` 原生程序并输出 `.exe` / `.pdb`；Linux 宿主使用标准库后端通过 CI。
- Windows 发布包内置最小固定 Rust 工具链子集（`rustc`、`rustc_driver`、`rust-lld`、`libcore`/`liballoc`/`libcompiler_builtins`），终端用户无需安装 Rust 或 MSVC。
- 可选 C11 后端与 `--emit-c` 源码导出，同步支持新类型、引用、range 步长与 f-string。
- 面向类型推断、借用冲突、运行时边界、Unicode/空格路径、CLI 与 C 后端的自动化测试及 Windows 打包脚本。

### 修复与改进

- 临时编译文件名使用进程内原子计数，避免并行测试/构建时碰撞。
- 统一 `run` 的输出定位与嵌套输出目录创建；Windows 下默认校验 PDB 是否生成。
- 诊断覆盖行列定位、f-string 内部表达式位置、无效字面量、缺失返回、引用规则与借用冲突。
- Windows 编译器本体默认静态链接 C 运行库，减少发布包对外部 DLL 的依赖。
- 文档、示例、贡献指南、第三方声明与 Release 清单更新至 v0.1.0 实际能力。

### 已知限制

- 仍是基础语言原型：无模块导入、集合、`struct`/`enum`/`match`、泛型、trait、闭包、`own`、`unsafe`、FFI、异步、Tensor、GUI、HTTP、Wasm、LSP 或内置测试框架。
- 无函数返回类型/参数类型自动推导：未标注函数签名按 `i64` 处理，无返回值函数需写 `-> void`。
- 引用仅支持一层、不能返回、不能复制/重新绑定，且不能直接打印。
- 默认后端生成程序依赖随包分发的 Rust 工具链子集；完整 LLVM/MLIR 后端与自举尚未实现。
- 不正式支持 macOS；Linux 仅提供源码构建与 CI 验证，不发布独立二进制包。
