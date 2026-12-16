# 性能基线

- `tensor_matmul.syl`：v0.2 测试版的 128×128 `f32` 矩阵乘 CPU 基线，可用于比较不同机器和后端优化前后的编译/运行耗时。

```powershell
.\target\release\sylva.exe build .\bench\tensor_matmul.syl -o .\bench\tensor_matmul.exe
Measure-Command { .\bench\tensor_matmul.exe }
```

本地参考（2026-12-16，Windows Server 2025 x64，默认 Rust 后端 `opt-level=2`）：输出
`matmul_128x128_sum=2097152`，包含进程启动的运行耗时约 20 ms。该数字仅作为冒烟基线，
不是跨机器性能承诺。
