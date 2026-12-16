# 性能基线

`bench/` 提供五个可复现的 CPU Tensor 冒烟基准：

| 文件 | 场景 | 预期输出 | v0.2.0 本机参考 |
| --- | --- | --- | --- |
| `tensor_matmul.syl` | 128×128 `f32` 矩阵乘 | `matmul_128x128_sum=2097152` | 中位约 9.6 ms；进程启动约 9 ms，计算净增量约 0.5 ms |
| `tensor_copy.syl` | 64 次 1024×1024 Tensor 值复制 | `copy_sum=67108864` | 约 97–106 ms；旧深拷贝约 295 ms，约 3× 提升 |
| `tensor_alias_dispatch.syl` | 100 万次函数按值传参与返回小 Tensor | `dispatch_sum=1000000` | 约 21 ms；旧实现约 250 ms，约 11× 提升 |
| `tensor_broadcast.syl` | 32 次 1024×1024 矩阵 + 1024 行偏置 | `broadcast_sum=67108864` | 约 128 ms；逐元素坐标路径约 175 ms，约 1.37× 提升 |
| `tensor_transpose.syl` | 32 次 512×512 `f32` 转置 | `transpose_sum=8388608` | 约 56–60 ms；原跨步写入约 71 ms，约 1.2× 提升 |

这些数字来自 2026-12-16 的 Windows Server 2025 x64 本机交替测量（默认 Rust 后端 `opt-level=2`，含进程启动，取预热后中位数），仅用于冒烟回归，不是跨机器性能承诺。

```powershell
$benchmarks = 'tensor_matmul', 'tensor_copy', 'tensor_alias_dispatch', 'tensor_broadcast', 'tensor_transpose'
foreach ($name in $benchmarks) {
    .\target\release\sylva.exe build ".\bench\$name.syl" -o ".\bench\$name.exe"
    $samples = @()
    1..8 | ForEach-Object {
        $sw = [Diagnostics.Stopwatch]::StartNew()
        & ".\bench\$name.exe"
        $sw.Stop()
        if ($_ -gt 1) { $samples += $sw.Elapsed.TotalMilliseconds }
    }
    $sorted = $samples | Sort-Object
    "{0}: median {1:F2} ms" -f $name, (($sorted[2] + $sorted[3]) / 2)
}
```

实现说明：

- Tensor 数据缓冲和形状元数据使用不可变 `Rc` 共享；逻辑复制、函数传参/返回和 `reshape` 只增加引用计数，所有修改运算生成新缓冲，因此值语义保持不变。
- 同形逐元素运算走直接迭代路径；连续循环广播（例如矩阵加一维向量或 `(1, N)` 行偏置）走线性索引快路径；一般右对齐广播使用增量 odometer，避免逐元素整除。
- 矩阵乘按 8 行输出块组织 i-k-j 循环，让同一右侧矩阵行在多个输出行间复用；大矩阵转置按 16×16 分块并递增目标索引，提升缓存局部性。
