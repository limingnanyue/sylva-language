# 示例

- [`hello.syl`](hello.syl)：最小函数、`for range`、条件与 f-string 示例。
- [`language_tour.syl`](language_tour.syl)：v0.1 语言导览，展示引用与借用、可变解引用赋值、函数、分支、正负步长、f-string 与 raw string。
- [`tensor_demo.syl`](tensor_demo.syl)：v0.2 Tensor CPU Demo，使用符号形状函数、`@` 矩阵乘、广播、`silu` 与 `softmax` 完成一个小型 MLP 前向计算。
- [`tensor_math.syl`](tensor_math.syl)：展示显式 `f32`/`f64` 转换、`sqrt/abs/sigmoid/tanh/exp/log` 与可复现 `set_seed` + `randn`。

在仓库根目录或 Windows 发布包解压目录中运行：

```powershell
.\sylva.exe check .\examples\language_tour.syl
.\sylva.exe run .\examples\language_tour.syl
.\sylva.exe check .\examples\tensor_demo.syl
.\sylva.exe run .\examples\tensor_demo.syl
```

`bench/tensor_matmul.syl` 提供 128×128 `f32` 矩阵乘 CPU 基线。HTTP、GUI、Wasm 与自动微分示例将在对应语言里程碑和标准库实现后加入；当前不放置伪代码样例，避免读者误以为这些模块已可用。
