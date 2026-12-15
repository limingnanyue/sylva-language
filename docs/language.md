# Sylva 语言现状

本文描述仓库当前可运行原型的语法子集；它不是完整语言规范。

## 源码和词法

- 源码扩展名为 `.syl`，按 UTF-8 读取，接受 UTF-8 BOM。
- 使用空格缩进代码块；制表符缩进会报错。
- `#` 表示行注释，`/* ... */` 表示块注释。
- 标识符区分大小写，可包含 Unicode 字母、数字和下划线，不能以数字开头。
- 支持十进制、十六进制、八进制、二进制整数，十进制浮点数、布尔值和转义字符串。

## 当前语法

```sylva
def clamp(value: i64, low: i64, high: i64) -> i64:
    if value < low:
        return low
    elif value > high:
        return high
    else:
        return value

let count = 0
while count < 3:
    print(f"count={count}")
    count += 1
```

支持 `let`、`def`、`return`、`if/elif/else`、`while`、`for ... in range(...)`、`break`、`continue`、函数调用、算术/比较/布尔运算和赋值运算。`let` 变量当前都可重新赋值，`let mut` 与 `let` 等价。`range` 支持一个或两个整数参数，步长暂不支持。

## 类型

当前内建 `i64`、`f64`、`bool`、`string` 和 `void`。局部变量类型由初始值推断，也可使用类型标注。未标注函数参数和返回值按 `i64` 处理。允许 `i64` 到 `f64` 的数值提升。

字符串支持 `print` 和 f-string 插值。函数可使用参数及返回类型标注。条件表达式必须是 `bool`。

## 当前未支持

模块导入、集合与索引、`struct`/`enum`、模式匹配、泛型、原生区域/借用声明、`own`、`unsafe`、张量、异步和装饰器语义仍未实现。编译器会对一部分暂未支持的表达式给出诊断。
