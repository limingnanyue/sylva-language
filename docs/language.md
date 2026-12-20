# Sylva 语言手册（v0.3）

本文描述 Sylva v0.3（首次测试预发布 `0.3.0-test.1`）实现的完整语言子集：v0.1 标量语言与借用检查、v0.2 Tensor CPU、v0.3 轻量协程与内置 `sylva.http` 服务库。本文不把后续版本规划中的功能描述成已实现能力。

## 1. 源文件与词法

- 源码扩展名为 `.syl`，按 UTF-8 读取，可使用 UTF-8 BOM。
- 使用空格缩进表示代码块；制表符缩进会报告错误，同一块的缩进必须对齐。
- 注释：`#` 到行尾为单行注释；`/* ... */` 为可嵌套的多行注释。
- 标识符区分大小写，可包含 Unicode 字母、数字与下划线，不能以数字开头。绑定名不能使用保留关键字。
- 保留关键字：`def`、`return`、`let`、`mut`、`for`、`while`、`if`、`elif`、`else`、`break`、`continue`、`in`、`range`、`true`、`false`、`and`、`or`、`not`、`match`、`struct`、`enum`、`import`、`from`、`as`、`unsafe`、`own`、`await`、`async`。其中 `import`、`from`、`as` 与 `await` 已用于 v0.3；其余仍为保留字。

### 字面量

- 整数：十进制，以及 `0x`、`0o`、`0b` 前缀的十六进制、八进制、二进制；可使用 `_` 分隔数字。
- 浮点数：十进制小数或科学计数法，例如 `1.5`、`2.5e-3`。
- 布尔值：`true`、`false`。
- 字符串：单引号或双引号，支持 `\n`、`\r`、`\t`、`\0`、`\\`、`\'`、`\"`、`\xNN` 和 `\u{...}`。
- 原始字符串：`r"..."`、`r'...'` 或带井号的 `r#"..."#`、`r##"..."##`，不处理反斜杠转义。
- f-string：`f"..."` 或 `f'...'`。`{表达式}` 插入值，`{{` 与 `}}` 表示字面量花括号；括号必须匹配。

```sylva
let mask = 0xFF_FF
let raw = r#"C:\Sylva\examples"#
let message = f"count={3 + 4}; literal={{brace}}"
```

## 2. 类型

内建类型：

| 类型 | 说明 |
| --- | --- |
| `i32`, `i64` | 有符号 32/64 位整数 |
| `u32`, `u64` | 无符号 32/64 位整数 |
| `f32`, `f64` | 32/64 位 IEEE 浮点数 |
| `bool` | 布尔值 |
| `string` | UTF-8 字符串值 |
| `void` | 无返回值，仅用于函数返回类型 |
| `&T`, `&mut T` | 共享/可变引用，当前仅支持一层引用 |
| `Tensor[dtype, shape]` | v0.2 原生 CPU Tensor，dtype 为 `f32` 或 `f64`，shape 可为静态、符号或 `*` 动态形状 |
| `Task[T]` | v0.3 协程任务句柄，`T` 为任务结果类型（可为 `void`；不能是引用）；由 `spawn(...)` 产生 |
| `Request`、`Response`、`Server` | v0.3 `sylva.http` 句柄类型；需先导入 `sylva.http`（见第 7 节），`server` 为服务器单例 |

### 推断与函数默认类型

- `let name = expr` 从初始值推断局部变量类型；也可写作 `let name: T = expr`。
- `let mut name = expr` 被接受；当前所有非引用局部变量都可重新赋值，`mut` 目前不改变绑定可变性。
- 未标注的函数参数默认是 `i64`；未标注的返回值默认是 `i64`。无返回值函数应显式写 `-> void`。
- 非 `void` 函数必须在所有路径上显式返回；否则编译失败。
- `print`、Tensor 创建/算子内建是内置函数，不能重定义；v0.3 另有协程内建 `spawn`、`await`、`raise`、`sleep_ms`、`yield_now` 与 `sylva.http` 的导入绑定。`range` 只在 `for ... in range(...)` 中使用。
- `def` 定义的函数默认参数与返回类型为 `i64`；无返回值函数需写 `-> void`。v0.3 的处理器写法为 `def name(req: Request) -> Response`。

### 数值字面量与提升

- 整数和浮点字面量会按上下文适配目标数值类型，并在编译期检查范围。例如 `let x: u32 = 42` 将字面量定为 `u32`；`let x: f32 = 1.5` 将其定为 `f32`。
- 没有上下文的整数字面量默认 `i64`，浮点字面量默认 `f64`。`18446744073709551615` 这类超过 `i64` 的值需要 `u64` 标注。
- 允许的隐式数值提升：`i32 -> i64`、`u32 -> u64`、`i32/u32 -> i64`，以及任意数值类型到 `f64`。不会隐式截断或把 `f64` 降为 `f32`。
- 二元数值运算取公共类型：`i32` 与 `i64`、`i32` 与 `u32`、`u32` 与 `i64` 得到 `i64`；`u32` 与 `u64` 得到 `u64`；`f32` 与 `f32`（或适配的字面量）得到 `f32`；涉及 `f64` 时得到 `f64`。不能安全统一的组合（如 `u64 + i64`、`i32 + u64`）会报错。
- `+`、`-`、`*` 支持整数与浮点；`//` 与 `%` 只支持整数；`/` 为浮点除法，整数相除也产生浮点结果（默认 `f64`，两个 `f32` 操作数得到 `f32`）。
- 默认 Rust 后端在优化构建中对整数溢出采用二补码回绕，不进行溢出异常检查；除数为零等非法运算会在运行时失败。可选 C 后端对溢出的行为取决于宿主 C 编译器。

### 比较与逻辑

- 数值类型可按公共数值类型比较。
- `bool` 只支持 `==` 与 `!=`；`string` 支持全部六种比较，按 UTF-8 字节序/字典序比较。
- `and`、`or` 两侧必须是 `bool`，生成代码短路求值；`not` 只用于 `bool`。
- 引用不能直接比较、打印或插入 f-string。

## 3. 语句与控制流

```sylva
def classify(value: i64) -> string:
    if value < 0:
        return "negative"
    elif value == 0:
        return "zero"
    else:
        return "positive"

let sum = 0
for i in range(0, 10, 2):
    if i == 4:
        continue
    sum += i

let countdown = 3
while countdown > 0:
    countdown -= 1
    if countdown == 1:
        break
```

- 支持赋值 `=`、`+=`、`-=`、`*=`、`/=`、`%=`、`//=`，以及前缀 `*ref = value` 解引用赋值。
- `/=` 只适用于浮点变量；整数除法赋值请使用 `//=`。
- `if` 条件必须是 `bool`；每个分支有自己的词法区域。
- `range(start, end)`、`range(end)`、`range(start, end, step)` 的边界和步长必须是 `i64` 或可安全提升为 `i64` 的整数（`i32`、`u32`、整数字面量），循环变量类型为 `i64`。步长为正时递增，为负时递减；字面量 `0` 在编译期拒绝，变量步长在运行时为 `0` 时程序以状态码 1 退出。
- `continue` 在 `range` 循环中仍会正确推进到下一次迭代；`range` 的起止值与步长在进入循环前各求值一次。
- `break`、`continue` 只能出现在循环中；`return` 只能出现在函数中。

### 求值顺序

默认 Rust 后端按源码从左到右求值函数调用参数、`print` 参数、f-string 插值与二元操作数：每个 `print` 实参与 f-string 插值先依次求值并绑定，再统一格式化，因此其中的函数调用、`await` 等副作用严格按书写顺序发生（v0.3.0-test.1 中 f-string 内多个 `await` 曾被 `format!` 惰性求值重排，已在正式版前修复）。对张量变量先显示再在后续实参中经 `&mut` 修改时，显示值取修改前的快照。可选 C11 后端沿用宿主编译器对 C 函数实参/二元操作数的求值顺序；涉及同一变量副作用且依赖顺序的表达式应使用默认 Rust 后端。

## 4. 字符串与输出

- `print(value1, value2, ...)` 用空格分隔参数并换行；无参数时输出空行。可打印整数、浮点、布尔、`string`、`Tensor` 与这些值的 f-string 插值；`void`、`never`、引用以及 `Task[T]`、`Request`、`Response`、`server` 句柄在编译期报错并提示可用字段（任务句柄请先 `await(task)`；`server` 可打印其属性）。
- `print(f"...")` 会直接展开 f-string；f-string 也可作为 `string` 表达式赋给变量、返回或传递。
- 字符串变量在赋值、传参、打印和比较时按值语义复制（Rust 后端使用克隆；C 后端使用只读 `const char *` 指针）。
- 当前版本不支持字符串拼接运算符 `+`，可使用 f-string 构造新字符串。
- 内置 HTTP 框架错误页文本以 `\n` 结尾（例如 `404 Not Found\n`），`print` 输出时按宿主换行显示；正常处理器返回的 `Response(body=...)` 保留调用方给出的字节。

## 5. 区域内存与借用检查

Sylva 用词法块作为区域：每个 `if`/`elif`/`else` 分支、`while`、`range` 循环体与函数体都是独立区域。局部绑定在区域结束时可安全释放；当前的标量、字符串与 Tensor 值由后端管理存储，引用只允许指向仍存活的局部变量。

### 引用语法

```sylva
let value = 10
let reader = &value        # 共享引用
print(*reader)             # 解引用读取
print(value)               # 共享借用期间仍可读取目标

let writer = &mut value    # 可变引用
*writer += 1               # 通过可变引用写入
print(*writer)
```

引用在函数参数中同样受支持：

```sylva
def increment(target: &mut i64) -> void:
    *target += 1

def read(target: &i64) -> i64:
    return *target

let x = 1
increment(&mut x)
let r = &x
print(read(r), *r)
```

### 借用规则

1. 同一时刻可以有多个共享借用 `&T`，但存在共享借用时不能修改或再次可变借用目标。
2. `&mut T` 是独占借用：在其活跃期间，不能直接读取、修改目标，也不能创建其他借用。
3. 通过当前可变引用自身读取或写入 `*r` 是允许的；将 `r` 传给 `&mut T` 或 `&T` 参数时会自动重借用。
4. 借用何时结束采用活跃性分析（NLL 风格）：局部引用变量在最后一次使用之后不再保持借用。因此可以先完成一次可变借用，再读取或重新借用目标。
5. 函数调用中的 `&变量` / `&mut 变量` 是临时借用，持续到该次调用的所有参数求值结束；同一调用的参数不能产生冲突借用，例如 `take(&mut x, x)` 会被拒绝。
6. 嵌套调用产生的临时借用只在该内层调用期间有效；外层调用已经在求值的临时借用仍然有效。

### 引用限制（v0.2）

- 只能借用变量名，不支持借用临时表达式或解引用结果作为新绑定。
- 引用变量不能重新绑定，也不能直接复制已有引用；请直接使用该引用变量或将其传给引用参数。
- 不支持嵌套引用 `&&T`，也不支持函数返回引用；违反时在编译期拒绝，从规则上避免返回悬垂引用。
- `&T` 不能作为赋值目标；`*r = ...` 要求 `r` 是 `&mut T`。
- 引用不能用于 `print` 或 f-string 插值，须先解引用为具体值。

## 6. Tensor（v0.2）

v0.2.0 提供原生 CPU Tensor 类型、静态/符号/动态形状检查、广播、逐元素运算、矩阵乘、二维转置、归约与激活；v0.2.1 完整版补齐一维向量点积、可复现 `randn`、显式 dtype 转换与基础数学/激活内建。Tensor 当前只支持默认 Rust CPU 后端；可选 C11 后端遇到 Tensor 或 `set_seed` 会给出明确的不支持诊断。

### 6.1 类型与形状

```sylva
let a: Tensor[f32, (2, 3)] = zeros(2, 3)
let b: Tensor[f64, (2, 3)] = ones(2, 3)
let dynamic: Tensor[f32, *] = reshape(a, 3, 2)
```

- dtype 仅支持 `f32`、`f64`；Tensor 之间不做隐式 dtype 混合或转换。
- 形状 `(2, 3)` 表示静态二维；`(4)` 或 `(4,)` 表示一维；`(M, N)` 表示符号维度；`(2, *)` 表示部分动态维度；`*` 表示完全动态形状（运行期才知道 rank 与维度）。
- 函数签名可以共享符号维度，调用时由实参绑定并检查一致性：

```sylva
def linear(a: Tensor[f32, (M, K)], w: Tensor[f32, (K, N)], bias: Tensor[f32, (1, N)]) -> Tensor[f32, (M, N)]:
    return a @ w + bias
```

- 完全动态形状或运行期维度构造的值在标注静态形状时会在运行时检查；`Tensor[f32, *]` 可传给需要动态/符号形状的函数，符号维度约束在函数入口做运行期核验。
- `&Tensor[f32, *]` / `&mut Tensor[f32, *]` 引用可借用任意具体形状的 Tensor；标为静态或符号形状的 Tensor 引用参数会在函数入口对实际形状做运行期核验。
- 符号维度名按每次函数调用独立绑定，不与其他函数的同名符号冲突；Tensor 值实参与引用实参共同参与本次调用的形状绑定和返回形状推导。
- Tensor 是值语义：赋值、传参和返回得到独立值；运行时通过共享不可变数据缓冲与形状元数据避免深拷贝，修改运算生成新缓冲，因此原值不会被后续写入影响。`&T` / `&mut T` 引用遵循与标量相同的借用规则，可显式修改 Tensor 变量。

### 6.2 字面量与创建内建

```sylva
let matrix: Tensor[f32, (2, 2)] = [[1, 2], [3, 4]]
let vector: Tensor[f64, (3)] = [1.5, 2.5, 3.5]
let cube: Tensor[f32, (2, 2, 2)] = [[[1, 2], [3, 4]], [[5, 6], [7, 8]]]

let z = zeros(2, 3)                               # 默认 f32，静态形状 (2, 3)
let o: Tensor[f64, (2, 3)] = ones(2, 3)           # 标注上下文选择 f64
let f: Tensor[f32, (2, 3)] = full(2, 3, 7.0)
let r: Tensor[f32, (3, 2)] = reshape(f, 3, 2)
set_seed(2026)
let w: Tensor[f64, (2, 3)] = randn(2, 3)           # 标准正态，标注选择 f64
```

- 嵌套数值列表必须是规则矩形；可以包含可转换为目标 dtype 的标量表达式，不允许混合不同嵌套深度或非数值结果。
- Tensor 字面量无上下文时默认 `f32`；标注 `Tensor[f64, ...]` 时采用 `f64`。
- `zeros(d1, d2, ...)`、`ones(d1, d2, ...)`、`full(d1, d2, ..., value)` 与 `randn(d1, d2, ...)` 的维度参数必须是可安全提升为 `i64` 的非负整数；未标注 dtype 的构造默认 `f32`，带 `Tensor[f64, ...]` 标注时采用 `f64`。`full` 的填充值可用标注或 `f64/f32` 变量及其一元 `+/-` 表达式推断 dtype。
- `randn` 生成标准正态分布 `N(0, 1)` 元素：运行时以 Marsaglia polar 变换生成样本，再转换为目标 dtype；维度为 0 时返回空 Tensor，负维度或元素总数溢出在运行期报错。Windows `no_std` 与 Linux `std` 生成运行时从系统熵初始化每进程 PRNG，同进程内的连续 `randn` 调用共享并推进伪随机序列。
- `set_seed(seed)` 设置当前进程的伪随机状态并清空正态采样缓存；此后使用相同种子重复执行相同调用序列会得到相同结果。`seed` 接受整数类型，未调用 `set_seed` 时 `randn` 从系统熵初始化。
- `to_f32(x)` / `to_f64(x)` 执行显式 dtype 转换：`x` 可为数值标量或 Tensor；Tensor 转换保持原形状与动态维度，返回目标 dtype 的新值（同 dtype 时共享不可变缓冲）。转换后可参与普通算术、`@` 和函数调用；Tensor 之间仍不做隐式 dtype 混合。
- `reshape(tensor, d1, d2, ...)` 保持元素总数与 dtype；静态可证明元素数不一致时编译失败，动态维度则在运行期检查。未标注结果类型时，dtype 从源表达式推断，因此 `reshape(full(2, 3, scale_f64), 3, 2)` 保持 `f64`。
- dtype 上下文会传播到带字面量的 Tensor 二元表达式：例如在 `Tensor[f64, (2, 2)]` 标注下，`ones(2, 2) * 2.0` 与 `randn(2, 2) * 0.5` 采用 `f64`；显式 `f32` 变量与 `f64` 标注不会隐式改变变量类型。
- 维度为字面量时得到静态维度；维度为运行期表达式时得到动态维度；负的运行期维度以状态码 1 退出。

### 6.3 运算与广播

逐元素运算支持同 dtype Tensor 之间以及 Tensor 与兼容数值标量之间的 `+`、`-`、`*`、`/`、一元 `+`/`-`。标量整数字面量在上下文中转换为 Tensor 的浮点 dtype；`f64` Tensor 可接受可安全提升的标量，`f32` Tensor 接受 `f32` 或可适配字面量。混用 `f32` / `f64` 时先用 `to_f32` / `to_f64` 显式转换；Tensor 不支持 `//` 与 `%`；Tensor 比较在 v0.2 未实现。

复合赋值 `+=`、`-=`、`*=`、`/=` 会先按广播规则计算结果形状，并要求结果不能改变静态目标的秩/形状：

```sylva
let x: Tensor[f32, (2, 3)] = zeros(2, 3)
let bias: Tensor[f32, (3)] = [1, 2, 3]
x += bias       # 结果形状 (2, 3)
x *= 2.0
```

广播按 NumPy 规则从右向左对齐：

```text
(2, 3) + (2, 3) -> (2, 3)
(2, 3) + (3)    -> (2, 3)
(2, 1) + (1, 3) -> (2, 3)
(2, 3) + (4)    -> shape error
```

维度相等、一边为 `1` 时可广播；符号维度可借助相同符号或静态 `1`/已知规模推导，不能静态证明或运行期不匹配时报告形状错误。

矩阵乘 `@` 支持：

```text
(M, K) @ (K, N) -> (M, N)
(K)    @ (K, N) -> (N)
(M, K) @ (K)    -> (M)
(K)    @ (K)    -> f32 或 f64 标量
```

一维点积 `(K) @ (K)` 返回与 Tensor dtype 一致的 `f32`/`f64` 标量；静态维或符号维在编译期检查，已知秩但维度为运行期动态（例如 `Tensor[f32, (*)]`）时在运行期检查两侧长度，空向量返回 `0`。完全未知秩 `Tensor[f32, *]` 的 `@` 仍按动态 Tensor 结果处理：实际为兼容矩阵时正常计算，实际为两个一维向量时明确拒绝标量点积，因为静态结果类型无法表示标量。

内维不一致在编译期（静态已知时）或运行期（动态形状/维度时）报错。v0.2 不支持三维及以上批量矩阵乘、自动展平高维 Tensor，也不支持在完全未知秩 `Tensor[f32,*]` 上返回点积标量。`.T` 后置转置当前仅支持二维 Tensor；动态 Tensor 在运行期检查 rank。

### 6.4 归约、数学、激活与输出

- `sum(t)` / `mean(t)`：对全部元素归约，返回与 Tensor dtype 一致的 `f32` / `f64` 标量。空 Tensor `sum` 返回 `0`，空 Tensor `mean` 在运行期报错。
- `abs(t)`：逐元素绝对值，清除 `-0` 的符号；`sqrt(t)`、`exp(t)`、`log(t)` 分别计算平方根、自然指数和自然对数，保持 dtype 与形状。
- `sigmoid(t)`：逐元素 `1 / (1 + exp(-x))`；`tanh(t)`：逐元素双曲正切。实现对小量、溢出和 `±inf` 做稳定处理。
- `relu(t)`：逐元素 `max(x, 0)`，保持 dtype 与形状。
- `silu(t)`：逐元素 `x / (1 + exp(-x))`，保持 dtype 与形状。
- `softmax(t)`：沿最后一维计算，使用减最大值稳定算法；最后一维为 `0` 时运行期报错。`f32`/`f64` 均可使用。
- Tensor 浮点除零与非有限值遵循 IEEE 754（可能产生 `inf` / `NaN`）：`sqrt` 对负数返回 `NaN`，`log(0)` 返回 `-inf`，`exp(+inf)` 返回 `inf`；`relu` 保留 `NaN` 并把负无穷归零；softmax 在归一化失败时以运行期错误退出。
- `print(tensor)` 与 f-string 插值使用 `Display` 输出 dtype、形状和嵌套数据：

```text
tensor<f32, (2, 2)>
[[1, 2],
 [3, 4]]
```

### 6.5 运行期错误与后端

- 静态形状错误发生在 `check` / `build` 前的语义分析阶段，包含源文件行列和期望/实际形状。
- 动态错误输出 `Sylva tensor runtime error: ...` 到标准错误并返回状态码 1，不产生未定义行为。
- 默认 Rust 后端在 Windows 使用 `no_std + alloc` 的连续 row-major `SvTensor` 运行时，在 Linux 使用同源 `std` 运行时；不可变数据缓冲与形状元数据按 `Rc` 共享，不引入第三方 crate。
- 可选 C11 后端仅在纯标量程序上可用；含 Tensor 或 `set_seed` 的 `--emit-c` 或 `--cc` 构建返回“仅支持默认 Rust 后端”的明确诊断。

## 7. 模块导入（v0.3）

```sylva
import sylva.http                         # 让 Request/Response/Server 类型名可用
import sylva.http as http                 # 模块别名：http.Request、http.Response(...)、http.server.route(...)
from sylva.http import Request, Response, Server, server
from sylva.http import Response as R       # 类型或 server 别名
```

- 模块名固定为 `sylva.http`；v0.3 仅提供这一个编译器内置模块，不读取磁盘模块或第三方包。未知模块、未知导出、重复导入/别名冲突在编译期报错。
- `import` / `from ... import ...` 只能出现在文件顶层（函数、分支、循环体内导入报错）。导入可以写在 `def` 之前或之后；`sylva.http` 的名称在函数签名、处理器与顶层语句中按模块范围可见。
- `Request`、`Response`、`Server` 是 `sylva.http` 的句柄类型；未导入时在签名中使用会报“未知类型”并提示导入。`Request` 只能由服务器根据连接构造，用户代码不能调用 `Request(...)`；`Server` 不能实例化，使用导入的 `server` 单例。
- `server` 是零大小服务器对象，`from sylva.http import server` 或 `import sylva.http as http` 后的 `http.server` 都可访问；可起别名（`server as srv`），但不作为普通变量存储（`let s = server` 会报未定义）。`http.Response(...)` / `http.Response` 注解同理按模块别名解析。
- 模块别名（`http`）本身不是值，不能单独打印或传参；它只用于成员访问。
- 同一模块别名不能被第二条 `import sylva.http as ...` 重复声明，也不能与类型名、`server` 单例或另一别名重名；导入后的模块别名与 `server` 单例对全文件生效，之后不能用 `let`/赋值重新绑定同名变量（编译期报“已被导入的模块别名/服务器单例占用”）。
- `Task`、`Request`、`Response`、`server` 句柄值没有文本表示：`print(task)`、`print(req)`、`print(resp)`、`print(server)` 及对应 f-string 插值在 `check` 阶段报错并提示可打印的字段（如 `await(task)`、`req.method`、`resp.status`、`server.routes`）。`server` 是零大小单例，不能被借用（`&server`、`&mut server`、`&Server` 形参传 `&server` 均给出“不能借用 server 单例”的诊断）。
- 响应值遵循值语义：读取 `Response`/`Request`/`Task` 变量得到共享句柄的克隆；`resp.with_header(name, value)` 借用原值并返回带新头的新 `Response`，原 `Response` 不变、仍可继续使用；`resp.set_header(name, value)` 原地修改该变量。

## 8. 协程任务（v0.3）

v0.3 提供单线程、协作式的轻量任务，不引入线程、抢占或第三方运行时。Windows 上基于 `kernel32` fiber（`CreateFiber`/`SwitchToFiber`），在既有 `no_std + alloc` 生成程序内运行；Linux 上使用 `ucontext` 协程。两者共用同一份调度器源码（`src/task_runtime.rs`）。

### 8.1 内建语法与语义

| 内建 | 签名 | 说明 |
| --- | --- | --- |
| `spawn(expr)` | `spawn(T) -> Task[T]` | 创建任务并入队；`expr` 通常是函数调用。任务在当前任务/主程序下一次让出调度时开始执行；`expr` 为 `void` 时得到 `Task[void]` |
| `await(task)` | `await(Task[T]) -> T` | 挂起当前任务直到目标任务完成并取回结果；任务失败时把失败传播给等待者（顶层 `await` 失败则进程以状态码 1 退出）。结果是按值移动的一次性值；`T` 为 `void` 时可用于 `await(task)` 语句或 void 函数中的 `return await(task)` |
| `raise(message)` | `raise(string) -> never` | 让当前任务失败；在顶层或非任务位置调用时输出 `Sylva task runtime error: ...` 并以状态码 1 退出。`never` 类型可用于返回函数的最后一条语句 |
| `sleep_ms(ms)` | `sleep_ms(i64) -> void` | 至少等待 `ms` 毫秒；在任务内为协作等待（其他就绪任务继续运行），顶层调用则阻塞线程。负数在运行期报错 |
| `yield_now()` | `yield_now() -> void` | 把当前任务放到就绪队列末尾，让出给其他任务；在顶层调用无效果 |

- `Task[T]` 是任务句柄类型，可作为变量、参数或函数返回值（`def f(...) -> Task[i64]`）；结果类型不能是引用。`spawn`/`await`/`raise`/`sleep_ms`/`yield_now` 是内建函数，不能重定义；`await` 同时是保留关键字，不能作函数名。
- 任务结果按值移动：第一次成功 `await` 后结果槽为空，再次 `await` 同一句柄会得到“任务结果已经被取走，不能重复 await”的错误。因此一次性等待应直接 `await(task)`；若把 `await(task)` 写在 `while` 条件等会被重复求值的位置，结果为 `true` 时下一轮条件求值必然失败（与 Python 生成器/一次性 future 类似，语言不做隐式缓存）。需要重复观察状态时请等待任务完成后把结果存入普通变量。
- 任务句柄可作参数、返回值或存入变量；读取 `Task[T]` 变量（包括传给函数、放进 `spawn(...)` 表达式）按共享句柄克隆，多个子任务可持有同一句柄；但共享的结果只能被成功取走一次。
- 失败的传播：任务内 `raise(msg)` 或子任务 `await` 失败会把当前任务标记为失败并记录消息；正在 `await` 它的任务被唤醒后会收到该消息并同样失败，形成链式传播；顶层 `await` 失败立即向标准错误打印 `Sylva task runtime error: 等待任务失败：<原因>` 并以状态码 1 退出。
- 任务句柄可以被丢弃（例如 `let _t = spawn(work())`）：任务仍留在调度器中运行，主程序在到达顶层末尾（或 `server.listen` 正常停止）后排空调度器。未被 `await` 的失败任务在程序结束时由调度器报告 `Sylva task runtime error: 任务 #N 失败：<原因>` 并以状态码 1 退出。
- 求值时机与捕获：`spawn(expr)` 创建任务时只创建协程上下文并入队；`expr` 在任务首次被调度时求值（对直接函数调用 `spawn(f(a))`，实参在任务启动时求值）。任务按值捕获 `expr` 中引用的局部变量：标量（整数、浮点、布尔）按值复制；引用计数类型的值（`string`、`Tensor`、`Task[T]`、`Response`、`Request`）在 `spawn` 执行时克隆到一个任务私有的快照，调用方原变量保持不变并可继续使用（之后修改原变量不会影响任务内快照，反之亦然）。若 `expr` 使用 `await(other)`，被等待的任务句柄同样被克隆并共享同一结果。
- 任务中可正常使用所有标量与 Tensor 运算、函数调用、`print` 与 `sylva.http` API。调度是单线程的：任务只在 `await`、`sleep_ms`、`yield_now` 及内部 I/O 轮询暂停点让出控制权，因此不存在数据竞争。

### 8.2 借用与任务边界

- 任务只能按值捕获；禁止把引用带入任务表达式：`spawn(&x)`、`spawn(&mut x)`、`spawn(*r)`、`spawn(r)`（`r` 为引用变量）、`spawn(inc(&mut x))` 以及在 `spawn(...)` 表达式内读取被捕获的引用变量，都会在借用分析阶段报“任务边界只能按值捕获”。
- 任务返回类型不能为引用；普通引用规则不变（共享/可变引用、NLL 活跃性、重借用、函数引用参数）。

### 8.3 调度模型

- 每个任务有独立上下文（Windows fiber 栈 / Linux `ucontext` 栈，1 MiB），调度器槽位 0 保留给主上下文。就绪队列为 FIFO；`sv_task_run_round` 每轮只恢复本轮开始时已就绪的任务各一次，新 `spawn` 或重新入队的任务留到下一轮，避免一个忙循环任务饿死 I/O。
- 主程序顶层 `await(task)` 在等待期间主动驱动调度器；若当前没有就绪任务（目标任务在 `sleep_ms` 或 I/O 等待中），主上下文短暂睡眠后继续轮询，不会误报“没有可运行的任务”。
- 任务内也可以调用需要驱动调度器的阻塞式 API，例如 `spawn(server.listen(...))`：嵌套的调度轮次把驱动者上下文压入栈，任务让出时总是返回到栈顶驱动者；`server.listen` 的内部 accept 轮询不会丢失外层 `await` 的控制权。
- 协程上下文在任务结束（或主程序结束时的清理阶段）释放；没有跨进程任务恢复或持久化队列。

## 9. `sylva.http` 服务库（v0.3）

### 9.1 服务器对象

```sylva
from sylva.http import Request, Response, server

def index(req: Request) -> Response:
    return Response(status=200, body="Hello Sylva")

def health(req: Request) -> Response:
    let resp = Response(status=200, body="ok")
    return resp.with_header("X-Engine", "sylva-http")

server.max_body = 65536          # 1..=16777216，默认 65536 字节
server.timeout_ms = 5000         # 1..=600000，默认 5000 毫秒
server.keepalive = true          # 默认 true
server.route("GET", "/", index)
server.route("GET", "/health", health)
server.listen("127.0.0.1:8080")
```

| 成员 | 类型 | 说明 |
| --- | --- | --- |
| `server.route(method, path, handler)` | `void` | 注册静态路由。`method` 字符串须为 `GET/POST/PUT/DELETE/PATCH/HEAD/OPTIONS` 之一；`path` 必须以 `/` 开头且不含 `?`、`#`、空格；`handler` 必须是已定义函数名，签名恰为 `(Request) -> Response`。同一方法+路径重复注册在编译期报错（字面量）或运行期报错（变量），`GET` 路由自动支持 `HEAD` |
| `server.listen(address)` | `void` | 在 IPv4 地址（`127.0.0.1:8080` 或 `localhost:8080`，允许 `0.0.0.0`）阻塞服务直到 `server.shutdown()` 被调用；成功启动时打印 `Sylva HTTP server listening on http://<address>`，停止时打印 `Sylva HTTP server stopped (<address>)`。字面量地址在 `check` 阶段校验格式；运行期绑定失败（端口占用等）打印 `Sylva http runtime error: ...` 并以状态码 1 退出 |
| `server.shutdown()` | `void` | 请求优雅停止：停止接受新连接，等待在途请求完成后返回 `listen`；在处理器内调用时，当前响应仍完整发送 |
| `server.reset()` | `void` | 清空路由、恢复默认配置与关闭标志（测试/复用服务器） |
| `server.debug_exchange(raw_request)` | `string` | 在内存中执行一次完整 HTTP 交换（解析→路由→处理器→序列化），返回原始响应文本（非 UTF-8 字节以 U+FFFD 有损显示）；不打开套接字，适合确定性测试 |
| `server.routes` | `i64` | 当前已注册路由数量（只读） |
| `server.max_body` | `i64` | 可赋值的最大请求体字节数（含 `Content-Length` 声明），默认 65536，范围 `1..=16777216`；赋值越界在运行期报错，字面量越界在编译期报错 |
| `server.timeout_ms` | `i64` | 可赋值的请求读取超时（毫秒），默认 5000，范围 `1..=600000` |
| `server.keepalive` | `bool` | 可赋值，是否允许 HTTP/1.1 持久连接，默认 `true` |
| `server.shutdown` | `bool` | 只读，是否已请求停止 |

- 配置属性只支持 `=` 简单赋值（`server.max_body += 1` 报错）；未知属性、只读属性赋值、错误类型均在编译期报错。
- `listen` 是阻塞式事件循环：每个连接是一个协作任务，`listen` 所在上下文充当调度器；处理器内部可继续 `spawn`/`await`/`sleep_ms`，长期等待的处理器不会阻塞其他连接。最多同时跟踪 256 个连接，达到上限时暂停接受新连接。
- 每个连接任务在独立子任务中运行处理器；处理器内 `raise(...)`、未捕获的失败 `await` 使该请求得到 `500 Internal Server Error`（`Connection: close`），错误详情以 `Sylva http runtime error: 路由 <METHOD> <path> 的处理器执行失败（返回 500，故障任务已隔离）：<原因>` 记录到标准错误，服务器与其他连接继续工作。

### 9.2 Request 与 Response

`Request`（由服务器构造，处理器参数）：

| 成员 | 类型 | 说明 |
| --- | --- | --- |
| `req.method` | `string` | 大写请求方法，如 `"GET"` |
| `req.path` | `string` | 请求路径，查询串已分离，百分号转义已解码为 UTF-8 |
| `req.query` | `string` | `?` 之后的原始查询串（不含 `?`），无查询串时为空字符串 |
| `req.version` | `string` | `"HTTP/1.1"` 或 `"HTTP/1.0"` |
| `req.target` | `string` | 原始请求目标（含查询串） |
| `req.peer` | `string` | 对端地址（`ip:port`；内存交换为 `memory`） |
| `req.body` | `string` | 请求体按 UTF-8 有损解码为字符串（空体为 `""`） |
| `req.body_hex` | `string` | 请求体原始字节的小写十六进制串（二进制安全） |
| `req.body_len` | `i64` | 请求体字节数 |
| `req.header(name)` / `req.get_header(name)` | `string` | 大小写不敏感读取请求头；多个同名头以 `", "` 连接，不存在返回 `""` |

`Response`：

| 成员 | 类型 | 说明 |
| --- | --- | --- |
| `Response(status=200, body="text")` | `Response` | `status` 为最终响应的整数状态码 `200..=999`（常见注册状态码映射到标准原因短语，其余为 `Unknown`；`1xx` 是临时响应，处理器返回时按无效响应记为 `500`）；`body` 为 UTF-8 文本，空字符串返回空体。位置参数 `Response(200, "text")` 等价 |
| `Response(status=200, body_hex="00ff")` | `Response` | 与 `body` 二选一：`body_hex` 为偶数长度十六进制串（大小写均可），生成原始二进制响应体；奇数长度或非法字符在运行期报错。`Response` 暂不支持 `headers=` 关键字参数（编译期报错） |
| `resp.status` / `resp.body` / `resp.body_hex` / `resp.body_len` | `i64`/`string`/`string`/`i64` | 只读访问器（`body` 为有损 UTF-8；二进制用 `body_hex`/`body_len`） |
| `resp.header(name)` | `string` | 读取已设置的响应头（大小写不敏感，未设置返回 `""`） |
| `resp.set_header(name, value)` | `void` | 原地设置/覆盖响应头（名称大小写不敏感地匹配已有头，同名单值覆盖；要发送多个 `Set-Cookie` 等重复头目前不支持，每个名称只保留最后设置的值）；名称必须是 HTTP token，值不能含 CR/LF/NUL 等控制字符，否则运行期报错并使该请求返回 `500` |
| `resp.with_header(name, value)` | `Response` | 借用原值并返回带该响应头的新 `Response`（原值不变，值语义），可链式调用 |

框架错误页：`404`→`404 Not Found\n`、`405`→`405 Method Not Allowed\n`（带 `Allow` 头）、`408`、`413`、`431` 等由服务器自动生成的文本响应，统一为 `Content-Type: text/plain; charset=utf-8`、`Content-Length`、`Connection: close`。对 `HEAD` 请求，包括解析阶段拒绝（400/408/413/414/431/501/505）与序列化失败（500）在内的所有框架错误页都只发送头部与 `Content-Length`，不发送消息体（RFC 9110 §9.3.2）。

### 9.3 HTTP/1.1 行为与限制

- 支持方法：`GET`、`POST`、`PUT`、`DELETE`、`PATCH`、`HEAD`、`OPTIONS`；其他大写方法返回 `501 Not Implemented`；未知路径 `404`；路径存在但方法不匹配 `405` 并带 `Allow` 头（列出该路径已注册的方法，`GET` 自动附带 `HEAD`）。`HEAD` 命中 `GET` 路由时不发送响应体，保留 `Content-Length`。
- 请求目标必须以 `/` 开头；查询串不参与路由匹配；静态路由按解码后的路径精确匹配。百分号转义无效、解码出控制字符或非 UTF-8 返回 `400`。
- 请求头：`HTTP/1.1` 必须带 `Host`；头名必须是 token（冒号前空白会 `400`）；值不能含控制字符；同名 `Content-Length` 值不一致 `400`；单个无效 `Content-Length` `400`。`Transfer-Encoding`（含 `chunked`）返回 `501`；仅支持 `HTTP/1.0` 与 `HTTP/1.1`（其它 `HTTP/x` 返回 `505`）。`Expect: 100-continue` 在读取请求体前发送 `HTTP/1.1 100 Continue`。
- 上限：请求行 ≤ 4096 字节（超限 `414`）；单个请求头行 ≤ 8192 字节、请求头数量 ≤ 100、请求头块总计 ≤ 32 KiB（超限 `431`）；请求体按 `server.max_body`（硬上限 16 MiB）拒绝为 `413`，并在读取请求体前检查 `Content-Length`。
- `server.debug_exchange(raw)` 面向确定性的内存测试：输入缓冲区耗尽即视为 EOF，因此只有一次请求的 keep-alive 响应会立即返回而不会等待 `server.timeout_ms`；同一字符串里用 `Connection: keep-alive` 分隔的多个流水线请求会依次得到响应，空字符串输入返回空字符串并安静结束。调试交换仍会执行真实的解析/路由/处理器/序列化与上述错误诊断（诊断写到标准错误）。\n- 持久连接：HTTP/1.1 默认 `Connection: keep-alive`，客户端 `Connection: close` 或处理器/框架返回 `Connection: close` 时关闭；HTTP/1.0 仅在显式 `Connection: keep-alive` 且 `server.keepalive` 为真时保持。`server.keepalive = false` 时总在响应后关闭。`5xx` 响应关闭连接。响应中的 `Content-Length`、`Connection`、`Transfer-Encoding` 由运行时掌管，处理器设置的同名头被忽略；不实现分块响应编码。
- 响应序列化：`HTTP/1.1 <status> <reason>\r\n`，保留用户头（`set_header`/`with_header`），若响应体非空且未设置 `Content-Type` 则补 `text/plain; charset=utf-8`，`Content-Length` 按字节数输出；`204`/`304` 不输出 `Content-Length` 与响应体（处理器给出的 `body` 被丢弃）。状态码超出 `200..=999`、处理器返回 `1xx` 临时状态码或非法响应头会产生运行期错误（记录 `Sylva http runtime error: 来自 <peer> 的响应无效（已改为返回 500）：…`）并改为 `500`、关闭连接。`100 Continue` 只由运行时在 `Expect: 100-continue` 且存在非空请求体时自动发送。
- 超时：`server.timeout_ms` 是不完整请求头与不完整请求体各自的读取预算；超时后若尚未收到任何字节则安静关闭空闲连接，否则返回 `408 Request Timeout` 并记录诊断。发送响应单次预算 15 秒，客户端提前断开或发送中途断开均不导致服务器崩溃。
- 套接字错误/端口占用等绑定失败在 `listen` 调用处以 `Sylva http runtime error: 无法监听 <地址>：<原因>` 报告并以状态码 1 退出；畸形/超限请求以 `Sylva http runtime error: 来自 <peer> 的请求被拒绝：<状态> <原因短语>（<细节>）` 记录到标准错误并返回对应 4xx/5xx 响应。所有长度计算使用 checked/饱和运算，不使用 `panic!`。
- 平台：Windows 生成程序保持 `no_std + alloc`，通过 `raw-dylib` 链接系统 `ws2_32.dll`（Winsock `socket/bind/listen/accept/recv/send/WSAPoll` 等）并使用非阻塞套接字 + 轮询；Linux 生成程序使用宿主 `std::net` 非阻塞流，`listen` 的阻塞 `accept` 由辅助线程完成并把连接交给单线程协作调度器。不引入第三方 crate；不实现 TLS/HTTPS、HTTP/2、WebSocket、分块编码、反向代理或完整中间件生态。
- C11 后端（`--emit-c` 或 `--cc`）对使用协程内建或 `sylva.http` 的程序返回“仅支持默认 Rust 后端”的明确编译错误，不生成 C 代码。

## 10. 当前未实现

v0.3 已实现基础 Tensor CPU 运算、显式 dtype 转换、一维点积、可复现随机初始化、基础数学/激活函数、轻量协程（`spawn`/`await`/`raise`/`sleep_ms`/`yield_now`）与内置 `sylva.http` HTTP/1.1 静态路由服务器；当前尚未实现：整数/布尔/复数 Tensor、稀疏张量、复杂索引切片与视图别名、高维轴操作、三维及以上批量矩阵乘、GPU/NPU（`@cuda`/`@vulkan`/`@npu`）、`backward` 自动微分、算子融合、MLIR/LLVM 内建后端、Wasm、GUI、数据库、FFI、通用包管理器、LSP、调试器与内置测试框架。TLS/HTTPS、HTTP/2、WebSocket、分块传输、路径参数模板、JSON 标准库、中间件与静态文件托管尚未实现。`struct`/`enum`/`match`、泛型、trait、闭包、`own`、`unsafe` 与手工内存管理同样尚未实现。除 `sylva.http` 外的模块导入（其它内置模块或磁盘模块）尚未实现。编译器仍由 Rust 引导编写，后续版本将逐步替换为 Sylva 自举编译器与 LLVM/MLIR 后端。
