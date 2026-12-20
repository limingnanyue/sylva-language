pub const TENSOR_RUNTIME: &str = r####"
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Clone)]
enum SvTensorData {
    F32(Rc<Vec<f32>>),
    F64(Rc<Vec<f64>>),
}

#[derive(Clone)]
struct SvTensor {
    shape: Rc<Vec<usize>>,
    data: SvTensorData,
}

fn sv_tensor_fail(message: &str) -> ! {
    let full = format!("Sylva tensor runtime error: {message}");
    sv_fail(&full)
}

fn sv_dim(value: i64) -> usize {
    if value < 0 {
        sv_tensor_fail(&format!("Tensor 维度不能为负数：{value}"));
    }
    usize::try_from(value).unwrap_or_else(|_| sv_tensor_fail("Tensor 维度超出平台范围"))
}

fn sv_tensor_numel(shape: &[usize], operation: &str) -> usize {
    let mut count = 1usize;
    for &dim in shape {
        count = count.checked_mul(dim).unwrap_or_else(|| {
            sv_tensor_fail(&format!("{operation} 的形状 {shape:?} 元素总数溢出"))
        });
    }
    count
}

fn sv_tensor_from_data_f32(shape: Vec<usize>, data: Vec<f32>) -> SvTensor {
    let expected = sv_tensor_numel(&shape, "Tensor 字面量");
    if expected != data.len() {
        sv_tensor_fail(&format!(
            "Tensor 字面量数据数量 {} 与形状 {:?} 不匹配（需要 {expected} 个元素）",
            data.len(),
            shape
        ));
    }
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F32(Rc::new(data)),
    }
}

fn sv_tensor_from_data_f64(shape: Vec<usize>, data: Vec<f64>) -> SvTensor {
    let expected = sv_tensor_numel(&shape, "Tensor 字面量");
    if expected != data.len() {
        sv_tensor_fail(&format!(
            "Tensor 字面量数据数量 {} 与形状 {:?} 不匹配（需要 {expected} 个元素）",
            data.len(),
            shape
        ));
    }
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F64(Rc::new(data)),
    }
}

fn sv_tensor_zeros_f32(shape: Vec<usize>) -> SvTensor {
    let count = sv_tensor_numel(&shape, "zeros");
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F32(Rc::new(alloc::vec![0.0f32; count])),
    }
}

fn sv_tensor_zeros_f64(shape: Vec<usize>) -> SvTensor {
    let count = sv_tensor_numel(&shape, "zeros");
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F64(Rc::new(alloc::vec![0.0f64; count])),
    }
}

fn sv_tensor_ones_f32(shape: Vec<usize>) -> SvTensor {
    let count = sv_tensor_numel(&shape, "ones");
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F32(Rc::new(alloc::vec![1.0f32; count])),
    }
}

fn sv_tensor_ones_f64(shape: Vec<usize>) -> SvTensor {
    let count = sv_tensor_numel(&shape, "ones");
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F64(Rc::new(alloc::vec![1.0f64; count])),
    }
}

fn sv_tensor_full_f32(shape: Vec<usize>, value: f32) -> SvTensor {
    let count = sv_tensor_numel(&shape, "full");
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F32(Rc::new(alloc::vec![value; count])),
    }
}

fn sv_tensor_full_f64(shape: Vec<usize>, value: f64) -> SvTensor {
    let count = sv_tensor_numel(&shape, "full");
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F64(Rc::new(alloc::vec![value; count])),
    }
}

static SV_RNG_STATE: AtomicU64 = AtomicU64::new(0);
static SV_RNG_SPARE_BITS: AtomicU64 = AtomicU64::new(0);
static SV_RNG_HAS_SPARE: AtomicBool = AtomicBool::new(false);

fn sv_rng_mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn sv_set_seed(seed: u64) {
    let mixed = sv_rng_mix(seed);
    let state = if mixed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        mixed
    };
    SV_RNG_STATE.store(state, Ordering::Relaxed);
    SV_RNG_SPARE_BITS.store(0, Ordering::Relaxed);
    SV_RNG_HAS_SPARE.store(false, Ordering::Relaxed);
}

fn sv_rng_ensure_seeded() {
    if SV_RNG_STATE.load(Ordering::Relaxed) != 0 {
        return;
    }
    let mixed = sv_rng_mix(sv_entropy_seed());
    let seed = if mixed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        mixed
    };
    let _ = SV_RNG_STATE.compare_exchange(0, seed, Ordering::Relaxed, Ordering::Relaxed);
}

fn sv_rng_next_u64() -> u64 {
    sv_rng_ensure_seeded();
    let mut current = SV_RNG_STATE.load(Ordering::Relaxed);
    loop {
        let mut next = current;
        next ^= next >> 12;
        next ^= next << 25;
        next ^= next >> 27;
        if next == 0 {
            next = 0x9e37_79b9_7f4a_7c15;
        }
        match SV_RNG_STATE.compare_exchange(
            current,
            next,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return next.wrapping_mul(0x2545_f491_4f6c_dd1d),
            Err(actual) => current = actual,
        }
    }
}

fn sv_rng_uniform_f64() -> f64 {
    const SCALE: f64 = 1.0 / 9_007_199_254_740_992.0;
    (sv_rng_next_u64() >> 11) as f64 * SCALE
}

fn sv_sqrt_f64(value: f64) -> f64 {
    if value.is_nan() || value < 0.0 {
        return f64::NAN;
    }
    if value == 0.0 || value == f64::INFINITY {
        return value;
    }
    let mut scaled = value;
    let mut correction = 1.0;
    if scaled < f64::MIN_POSITIVE {
        scaled *= 18_014_398_509_481_984.0;
        correction = 1.0 / 134_217_728.0;
    }
    let mut estimate = f64::from_bits((scaled.to_bits() >> 1) + 0x1ff8_0000_0000_0000);
    for _ in 0..5 {
        estimate = 0.5 * (estimate + scaled / estimate);
    }
    estimate * correction
}

fn sv_ln_f64(value: f64) -> f64 {
    if value.is_nan() || value < 0.0 {
        return f64::NAN;
    }
    if value == 0.0 {
        return f64::NEG_INFINITY;
    }
    if value == f64::INFINITY {
        return f64::INFINITY;
    }
    let mut scaled = value;
    let mut exponent = 0i32;
    if scaled < f64::MIN_POSITIVE {
        scaled *= 18_014_398_509_481_984.0;
        exponent -= 54;
    }
    let bits = scaled.to_bits();
    exponent += ((bits >> 52) & 0x7ff) as i32 - 1023;
    let mut mantissa =
        f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    if mantissa > 1.414_213_562_373_095_1 {
        mantissa *= 0.5;
        exponent += 1;
    }
    let z = (mantissa - 1.0) / (mantissa + 1.0);
    let z2 = z * z;
    let mut power = z;
    let mut series = z;
    let mut denominator = 3u32;
    for _ in 0..12 {
        power *= z2;
        series += power / denominator as f64;
        denominator += 2;
    }
    2.0 * series + exponent as f64 * 0.693_147_180_559_945_3
}

fn sv_expm1_f64(value: f64) -> f64 {
    if value.is_nan() {
        return value;
    }
    if value == f64::INFINITY {
        return value;
    }
    if value == f64::NEG_INFINITY {
        return -1.0;
    }
    if value == 0.0 {
        return value;
    }
    if value > -0.5 && value < 0.5 {
        let mut term = value;
        let mut series = value;
        let mut divisor = 2u32;
        for _ in 0..20 {
            term *= value / divisor as f64;
            series += term;
            divisor += 1;
        }
        return series;
    }
    sv_exp_f64(value) - 1.0
}

fn sv_sigmoid_f64(value: f64) -> f64 {
    if value.is_nan() {
        return value;
    }
    1.0 / (1.0 + sv_exp_f64(-value))
}

fn sv_tanh_f64(value: f64) -> f64 {
    if value.is_nan() {
        return value;
    }
    if value == f64::INFINITY {
        return 1.0;
    }
    if value == f64::NEG_INFINITY {
        return -1.0;
    }
    let magnitude = if value < 0.0 { -value } else { value };
    if magnitude < 0.25 {
        let expm1 = sv_expm1_f64(2.0 * value);
        return expm1 / (expm1 + 2.0);
    }
    let exp = sv_exp_f64(-2.0 * magnitude);
    let result = (1.0 - exp) / (1.0 + exp);
    if value < 0.0 {
        -result
    } else {
        result
    }
}

fn sv_rng_normal_f64() -> f64 {
    if SV_RNG_HAS_SPARE.swap(false, Ordering::Relaxed) {
        return f64::from_bits(SV_RNG_SPARE_BITS.load(Ordering::Relaxed));
    }
    loop {
        let left = sv_rng_uniform_f64() * 2.0 - 1.0;
        let right = sv_rng_uniform_f64() * 2.0 - 1.0;
        let radius = left * left + right * right;
        if radius > 0.0 && radius < 1.0 {
            let scale = sv_sqrt_f64(-2.0 * sv_ln_f64(radius) / radius);
            SV_RNG_SPARE_BITS.store((right * scale).to_bits(), Ordering::Relaxed);
            SV_RNG_HAS_SPARE.store(true, Ordering::Relaxed);
            return left * scale;
        }
    }
}

fn sv_tensor_randn_f32(shape: Vec<usize>) -> SvTensor {
    let count = sv_tensor_numel(&shape, "randn");
    let mut output = Vec::with_capacity(count);
    for _ in 0..count {
        output.push(sv_rng_normal_f64() as f32);
    }
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F32(Rc::new(output)),
    }
}

fn sv_tensor_randn_f64(shape: Vec<usize>) -> SvTensor {
    let count = sv_tensor_numel(&shape, "randn");
    let mut output = Vec::with_capacity(count);
    for _ in 0..count {
        output.push(sv_rng_normal_f64());
    }
    SvTensor {
        shape: Rc::new(shape),
        data: SvTensorData::F64(Rc::new(output)),
    }
}

fn sv_tensor_reshape(tensor: &SvTensor, shape: Vec<usize>) -> SvTensor {
    let old_count = sv_tensor_numel(tensor.shape.as_slice(), "reshape");
    let new_count = sv_tensor_numel(&shape, "reshape");
    if old_count != new_count {
        sv_tensor_fail(&format!(
            "reshape 不能改变元素总数：形状 {:?} 有 {old_count} 个元素，目标形状 {:?} 需要 {new_count} 个元素",
            tensor.shape, shape
        ));
    }
    let data = match &tensor.data {
        SvTensorData::F32(values) => SvTensorData::F32(Rc::clone(values)),
        SvTensorData::F64(values) => SvTensorData::F64(Rc::clone(values)),
    };
    SvTensor { shape: Rc::new(shape), data }
}

fn sv_tensor_to_f32(tensor: &SvTensor) -> SvTensor {
    let data = match &tensor.data {
        SvTensorData::F32(values) => SvTensorData::F32(Rc::clone(values)),
        SvTensorData::F64(values) => {
            let mut output = Vec::with_capacity(values.len());
            output.extend(values.iter().map(|&value| value as f32));
            SvTensorData::F32(Rc::new(output))
        }
    };
    SvTensor {
        shape: Rc::clone(&tensor.shape),
        data,
    }
}

fn sv_tensor_to_f64(tensor: &SvTensor) -> SvTensor {
    let data = match &tensor.data {
        SvTensorData::F32(values) => {
            let mut output = Vec::with_capacity(values.len());
            output.extend(values.iter().map(|&value| value as f64));
            SvTensorData::F64(Rc::new(output))
        }
        SvTensorData::F64(values) => SvTensorData::F64(Rc::clone(values)),
    };
    SvTensor {
        shape: Rc::clone(&tensor.shape),
        data,
    }
}

fn sv_tensor_expect_shape(tensor: &SvTensor, pattern: &[usize], label: &str) {
    if tensor.shape.len() != pattern.len() {
        sv_tensor_fail(&format!(
            "{label} 的 Tensor 秩不匹配：期望 {pattern:?}，实际形状 {:?}",
            tensor.shape
        ));
    }
    for (axis, expected) in pattern.iter().enumerate() {
        if *expected != usize::MAX && tensor.shape[axis] != *expected {
            sv_tensor_fail(&format!(
                "{label} 的 Tensor 形状不匹配：第 {} 维期望 {expected}，实际形状 {:?}",
                axis + 1,
                tensor.shape
            ));
        }
    }
}

fn sv_tensor_broadcast_shape(left: &[usize], right: &[usize]) -> Vec<usize> {
    let rank = left.len().max(right.len());
    let left_padding = rank - left.len();
    let right_padding = rank - right.len();
    let mut shape = alloc::vec![1usize; rank];
    for axis in 0..rank {
        let left_dim = if axis < left_padding {
            1
        } else {
            left[axis - left_padding]
        };
        let right_dim = if axis < right_padding {
            1
        } else {
            right[axis - right_padding]
        };
        shape[axis] = if left_dim == right_dim {
            left_dim
        } else if left_dim == 1 {
            right_dim
        } else if right_dim == 1 {
            left_dim
        } else {
            sv_tensor_fail(&format!(
                "Tensor 形状 {left:?} 与 {right:?} 无法广播：第 {} 维 {left_dim} 与 {right_dim} 不兼容",
                axis + 1
            ));
        };
    }
    shape
}

fn sv_tensor_broadcast_strides(input: &[usize], output: &[usize]) -> Vec<usize> {
    let rank = output.len();
    let padding = rank - input.len();
    let mut strides = alloc::vec![0usize; rank];
    let mut stride = 1usize;
    for axis in (0..rank).rev() {
        if axis < padding {
            continue;
        }
        let dim = input[axis - padding];
        if dim == 1 {
            strides[axis] = 0;
        } else {
            strides[axis] = stride;
            stride = stride.checked_mul(dim).unwrap_or_else(|| {
                sv_tensor_fail(&format!("Tensor 形状 {input:?} 的步长计算溢出"))
            });
        }
    }
    strides
}

// True when input data repeats as one contiguous period across the output.
fn sv_tensor_is_cyclic_broadcast(input: &[usize], output: &[usize]) -> bool {
    if input.len() > output.len() {
        return false;
    }
    let padding = output.len() - input.len();
    let mut active = false;
    for axis in 0..output.len() {
        let dim = if axis < padding {
            1
        } else {
            input[axis - padding]
        };
        if !active {
            if dim == 1 {
                continue;
            }
            active = true;
        }
        if dim != output[axis] {
            return false;
        }
    }
    true
}

macro_rules! sv_define_binary_tensor_op {
    ($name:ident, $variant:ident, $op:tt) => {
        fn $name(left: &SvTensor, right: &SvTensor) -> SvTensor {
            let shape = sv_tensor_broadcast_shape(left.shape.as_slice(), right.shape.as_slice());
            let count = sv_tensor_numel(&shape, "Tensor 逐元素运算");
            let (left_data, right_data) = match (&left.data, &right.data) {
                (SvTensorData::$variant(left_values), SvTensorData::$variant(right_values)) => {
                    (left_values, right_values)
                }
                _ => sv_tensor_fail("Tensor 逐元素运算两侧 dtype 不一致"),
            };
            let left_data = left_data.as_slice();
            let right_data = right_data.as_slice();
            let mut output = Vec::with_capacity(count);
            if left.shape.as_slice() == right.shape.as_slice() {
                for (&left_value, &right_value) in left_data.iter().zip(right_data.iter()) {
                    output.push(left_value $op right_value);
                }
            } else if left.shape.as_slice() == shape.as_slice()
                && sv_tensor_is_cyclic_broadcast(right.shape.as_slice(), &shape)
            {
                let mut right_index = 0usize;
                let period = right_data.len();
                for &left_value in left_data {
                    output.push(left_value $op right_data[right_index]);
                    right_index += 1;
                    if right_index == period {
                        right_index = 0;
                    }
                }
            } else if right.shape.as_slice() == shape.as_slice()
                && sv_tensor_is_cyclic_broadcast(left.shape.as_slice(), &shape)
            {
                let mut left_index = 0usize;
                let period = left_data.len();
                for &right_value in right_data {
                    output.push(left_data[left_index] $op right_value);
                    left_index += 1;
                    if left_index == period {
                        left_index = 0;
                    }
                }
            } else {
                let left_strides = sv_tensor_broadcast_strides(left.shape.as_slice(), &shape);
                let right_strides = sv_tensor_broadcast_strides(right.shape.as_slice(), &shape);
                let mut coordinates = alloc::vec![0usize; shape.len()];
                let mut left_index = 0usize;
                let mut right_index = 0usize;
                for _ in 0..count {
                    output.push(left_data[left_index] $op right_data[right_index]);
                    for axis in (0..shape.len()).rev() {
                        coordinates[axis] += 1;
                        left_index += left_strides[axis];
                        right_index += right_strides[axis];
                        if coordinates[axis] < shape[axis] {
                            break;
                        }
                        coordinates[axis] = 0;
                        left_index -= left_strides[axis] * shape[axis];
                        right_index -= right_strides[axis] * shape[axis];
                    }
                }
            }
            SvTensor {
                shape: Rc::new(shape),
                data: SvTensorData::$variant(Rc::new(output)),
            }
        }
    };
}

sv_define_binary_tensor_op!(sv_tensor_add_f32, F32, +);
sv_define_binary_tensor_op!(sv_tensor_sub_f32, F32, -);
sv_define_binary_tensor_op!(sv_tensor_mul_f32, F32, *);
sv_define_binary_tensor_op!(sv_tensor_div_f32, F32, /);
sv_define_binary_tensor_op!(sv_tensor_add_f64, F64, +);
sv_define_binary_tensor_op!(sv_tensor_sub_f64, F64, -);
sv_define_binary_tensor_op!(sv_tensor_mul_f64, F64, *);
sv_define_binary_tensor_op!(sv_tensor_div_f64, F64, /);

macro_rules! sv_define_scalar_tensor_op {
    ($name:ident, $variant:ident, $ty:ty, $op:tt, $scalar_left:expr) => {
        fn $name(tensor: &SvTensor, scalar: $ty) -> SvTensor {
            let values = match &tensor.data {
                SvTensorData::$variant(values) => values,
                _ => sv_tensor_fail("Tensor 标量运算 dtype 不一致"),
            };
            let values = values.as_slice();
            let mut output = Vec::with_capacity(values.len());
            output.extend(values.iter().map(|&value| {
                if $scalar_left {
                    scalar $op value
                } else {
                    value $op scalar
                }
            }));
            SvTensor {
                shape: Rc::clone(&tensor.shape),
                data: SvTensorData::$variant(Rc::new(output)),
            }
        }
    };
}

sv_define_scalar_tensor_op!(sv_tensor_add_scalar_f32, F32, f32, +, false);
sv_define_scalar_tensor_op!(sv_tensor_sub_scalar_f32, F32, f32, -, false);
sv_define_scalar_tensor_op!(sv_tensor_rsub_scalar_f32, F32, f32, -, true);
sv_define_scalar_tensor_op!(sv_tensor_mul_scalar_f32, F32, f32, *, false);
sv_define_scalar_tensor_op!(sv_tensor_div_scalar_f32, F32, f32, /, false);
sv_define_scalar_tensor_op!(sv_tensor_rdiv_scalar_f32, F32, f32, /, true);
sv_define_scalar_tensor_op!(sv_tensor_add_scalar_f64, F64, f64, +, false);
sv_define_scalar_tensor_op!(sv_tensor_sub_scalar_f64, F64, f64, -, false);
sv_define_scalar_tensor_op!(sv_tensor_rsub_scalar_f64, F64, f64, -, true);
sv_define_scalar_tensor_op!(sv_tensor_mul_scalar_f64, F64, f64, *, false);
sv_define_scalar_tensor_op!(sv_tensor_div_scalar_f64, F64, f64, /, false);
sv_define_scalar_tensor_op!(sv_tensor_rdiv_scalar_f64, F64, f64, /, true);

macro_rules! sv_define_tensor_unary_op {
    ($name:ident, $variant:ident, $body:expr) => {
        fn $name(tensor: &SvTensor) -> SvTensor {
            let values = match &tensor.data {
                SvTensorData::$variant(values) => values,
                _ => sv_tensor_fail("Tensor 一元运算 dtype 不一致"),
            };
            let values = values.as_slice();
            let mut output = Vec::with_capacity(values.len());
            output.extend(values.iter().map(|&value| ($body)(value)));
            SvTensor {
                shape: Rc::clone(&tensor.shape),
                data: SvTensorData::$variant(Rc::new(output)),
            }
        }
    };
}

sv_define_tensor_unary_op!(sv_tensor_neg_f32, F32, |value: f32| -value);
sv_define_tensor_unary_op!(sv_tensor_neg_f64, F64, |value: f64| -value);
sv_define_tensor_unary_op!(sv_tensor_relu_f32, F32, |value: f32| if value > 0.0 || value.is_nan() { value } else { 0.0 });
sv_define_tensor_unary_op!(sv_tensor_relu_f64, F64, |value: f64| if value > 0.0 || value.is_nan() { value } else { 0.0 });
sv_define_tensor_unary_op!(sv_tensor_abs_f32, F32, |value: f32| if value.is_sign_negative() { -value } else { value });
sv_define_tensor_unary_op!(sv_tensor_abs_f64, F64, |value: f64| if value.is_sign_negative() { -value } else { value });
sv_define_tensor_unary_op!(sv_tensor_sqrt_f32, F32, |value: f32| sv_sqrt_f64(value as f64) as f32);
sv_define_tensor_unary_op!(sv_tensor_sqrt_f64, F64, |value: f64| sv_sqrt_f64(value));
sv_define_tensor_unary_op!(sv_tensor_exp_f32, F32, |value: f32| sv_exp_f64(value as f64) as f32);
sv_define_tensor_unary_op!(sv_tensor_exp_f64, F64, |value: f64| sv_exp_f64(value));
sv_define_tensor_unary_op!(sv_tensor_log_f32, F32, |value: f32| sv_ln_f64(value as f64) as f32);
sv_define_tensor_unary_op!(sv_tensor_log_f64, F64, |value: f64| sv_ln_f64(value));
sv_define_tensor_unary_op!(sv_tensor_sigmoid_f32, F32, |value: f32| sv_sigmoid_f64(value as f64) as f32);
sv_define_tensor_unary_op!(sv_tensor_sigmoid_f64, F64, |value: f64| sv_sigmoid_f64(value));
sv_define_tensor_unary_op!(sv_tensor_tanh_f32, F32, |value: f32| sv_tanh_f64(value as f64) as f32);
sv_define_tensor_unary_op!(sv_tensor_tanh_f64, F64, |value: f64| sv_tanh_f64(value));

fn sv_tensor_transpose(tensor: &SvTensor) -> SvTensor {
    if tensor.shape.len() != 2 {
        sv_tensor_fail(&format!(
            ".T 在 v0.2仅支持二维 Tensor，实际形状 {:?}",
            tensor.shape
        ));
    }
    let rows = tensor.shape[0];
    let cols = tensor.shape[1];
    let count = rows
        .checked_mul(cols)
        .unwrap_or_else(|| sv_tensor_fail("Tensor 转置元素总数溢出"));
    const BLOCK: usize = 16;
    let data = match &tensor.data {
        SvTensorData::F32(values) => {
            let values = values.as_slice();
            let mut output = alloc::vec![0.0f32; count];
            let mut row_base = 0usize;
            while row_base < rows {
                let row_end = (row_base + BLOCK).min(rows);
                let mut col_base = 0usize;
                while col_base < cols {
                    let col_end = (col_base + BLOCK).min(cols);
                    for row in row_base..row_end {
                        let source = &values[row * cols + col_base..row * cols + col_end];
                        let mut output_index = col_base * rows + row;
                        for &value in source {
                            output[output_index] = value;
                            output_index += rows;
                        }
                    }
                    col_base = col_end;
                }
                row_base = row_end;
            }
            SvTensorData::F32(Rc::new(output))
        }
        SvTensorData::F64(values) => {
            let values = values.as_slice();
            let mut output = alloc::vec![0.0f64; count];
            let mut row_base = 0usize;
            while row_base < rows {
                let row_end = (row_base + BLOCK).min(rows);
                let mut col_base = 0usize;
                while col_base < cols {
                    let col_end = (col_base + BLOCK).min(cols);
                    for row in row_base..row_end {
                        let source = &values[row * cols + col_base..row * cols + col_end];
                        let mut output_index = col_base * rows + row;
                        for &value in source {
                            output[output_index] = value;
                            output_index += rows;
                        }
                    }
                    col_base = col_end;
                }
                row_base = row_end;
            }
            SvTensorData::F64(Rc::new(output))
        }
    };
    SvTensor {
        shape: Rc::new(alloc::vec![cols, rows]),
        data,
    }
}

macro_rules! sv_define_tensor_matmul {
    ($name:ident, $variant:ident, $ty:ty) => {
        fn $name(left: &SvTensor, right: &SvTensor) -> SvTensor {
            let (left_data, right_data) = match (&left.data, &right.data) {
                (SvTensorData::$variant(left_values), SvTensorData::$variant(right_values)) => {
                    (left_values, right_values)
                }
                _ => sv_tensor_fail("矩阵乘法 @ 两侧 dtype 不一致"),
            };
            let left_data = left_data.as_slice();
            let right_data = right_data.as_slice();
            match (left.shape.as_slice(), right.shape.as_slice()) {
                ([m, k1], [k2, n]) => {
                    let (m, k, n) = (*m, *k1, *n);
                    if k != *k2 {
                        sv_tensor_fail(&format!(
                            "矩阵乘法内维不匹配：形状 {:?} @ {:?}（{k} != {}）",
                            left.shape, right.shape, *k2
                        ));
                    }
                    let count = m
                        .checked_mul(n)
                        .unwrap_or_else(|| sv_tensor_fail("矩阵乘法输出元素总数溢出"));
                    let zero: $ty = 0.0;
                    let mut output = alloc::vec![zero; count];
                    const ROW_BLOCK: usize = 8;
                    let mut row_base = 0usize;
                    while row_base < m {
                        let row_end = (row_base + ROW_BLOCK).min(m);
                        for inner in 0..k {
                            let right_row = &right_data[inner * n..(inner + 1) * n];
                            for row in row_base..row_end {
                                let left_value = left_data[row * k + inner];
                                let output_row = &mut output[row * n..(row + 1) * n];
                                for (output_value, &right_value) in
                                    output_row.iter_mut().zip(right_row.iter())
                                {
                                    *output_value += left_value * right_value;
                                }
                            }
                        }
                        row_base = row_end;
                    }
                    SvTensor {
                        shape: Rc::new(alloc::vec![m, n]),
                        data: SvTensorData::$variant(Rc::new(output)),
                    }
                }
                ([k1], [k2, n]) => {
                    let (k, n) = (*k1, *n);
                    if k != *k2 {
                        sv_tensor_fail(&format!(
                            "矩阵乘法内维不匹配：形状 {:?} @ {:?}（{k} != {}）",
                            left.shape, right.shape, *k2
                        ));
                    }
                    let zero: $ty = 0.0;
                    let mut output = alloc::vec![zero; n];
                    let output_row = &mut output[..n];
                    for inner in 0..k {
                        let left_value = left_data[inner];
                        let right_row = &right_data[inner * n..(inner + 1) * n];
                        for (output_value, &right_value) in
                            output_row.iter_mut().zip(right_row.iter())
                        {
                            *output_value += left_value * right_value;
                        }
                    }
                    SvTensor {
                        shape: Rc::new(alloc::vec![n]),
                        data: SvTensorData::$variant(Rc::new(output)),
                    }
                }
                ([m, k1], [k2]) => {
                    let (m, k) = (*m, *k1);
                    if k != *k2 {
                        sv_tensor_fail(&format!(
                            "矩阵乘法内维不匹配：形状 {:?} @ {:?}（{k} != {}）",
                            left.shape, right.shape, *k2
                        ));
                    }
                    let zero: $ty = 0.0;
                    let mut output = alloc::vec![zero; m];
                    for row in 0..m {
                        let left_row = &left_data[row * k..(row + 1) * k];
                        let mut sum: $ty = 0.0;
                        for (&left_value, &right_value) in
                            left_row.iter().zip(right_data.iter())
                        {
                            sum += left_value * right_value;
                        }
                        output[row] = sum;
                    }
                    SvTensor {
                        shape: Rc::new(alloc::vec![m]),
                        data: SvTensorData::$variant(Rc::new(output)),
                    }
                }
                _ => sv_tensor_fail(&format!(
                    "矩阵乘法 @ 仅支持二维矩阵以及一维向量与二维矩阵相乘；一维点积需要两侧静态秩为 1，实际形状 {:?} @ {:?}",
                    left.shape, right.shape
                )),
            }
        }
    };
}


macro_rules! sv_define_tensor_dot {
    ($name:ident, $variant:ident, $ty:ty) => {
        fn $name(left: &SvTensor, right: &SvTensor) -> $ty {
            let (left_data, right_data) = match (&left.data, &right.data) {
                (SvTensorData::$variant(left_values), SvTensorData::$variant(right_values)) => {
                    (left_values, right_values)
                }
                _ => sv_tensor_fail("向量点积 @ 两侧 dtype 不一致"),
            };
            if left.shape.len() != 1 || right.shape.len() != 1 {
                sv_tensor_fail(&format!(
                    "向量点积 @ 需要两侧都是一维 Tensor，实际形状 {:?} @ {:?}",
                    left.shape, right.shape
                ));
            }
            if left.shape[0] != right.shape[0] {
                sv_tensor_fail(&format!(
                    "向量点积内维不匹配：形状 {:?} @ {:?}（{} != {}）",
                    left.shape, right.shape, left.shape[0], right.shape[0]
                ));
            }
            let mut total: $ty = 0.0;
            for (&left_value, &right_value) in left_data.iter().zip(right_data.iter()) {
                total += left_value * right_value;
            }
            total
        }
    };
}

sv_define_tensor_dot!(sv_tensor_dot_f32, F32, f32);
sv_define_tensor_dot!(sv_tensor_dot_f64, F64, f64);

sv_define_tensor_matmul!(sv_tensor_matmul_f32, F32, f32);
sv_define_tensor_matmul!(sv_tensor_matmul_f64, F64, f64);

fn sv_tensor_matmul(left: &SvTensor, right: &SvTensor) -> SvTensor {
    match (&left.data, &right.data) {
        (SvTensorData::F32(_), SvTensorData::F32(_)) => sv_tensor_matmul_f32(left, right),
        (SvTensorData::F64(_), SvTensorData::F64(_)) => sv_tensor_matmul_f64(left, right),
        _ => sv_tensor_fail("矩阵乘法 @ 两侧 dtype 不一致"),
    }
}

macro_rules! sv_define_tensor_reductions {
    ($sum:ident, $mean:ident, $variant:ident, $ty:ty) => {
        fn $sum(tensor: &SvTensor) -> $ty {
            let values = match &tensor.data {
                SvTensorData::$variant(values) => values,
                _ => sv_tensor_fail("Tensor sum dtype 错误"),
            };
            let values = values.as_slice();
            let mut total: $ty = 0.0;
            for &value in values {
                total += value;
            }
            total
        }

        fn $mean(tensor: &SvTensor) -> $ty {
            let values = match &tensor.data {
                SvTensorData::$variant(values) => values,
                _ => sv_tensor_fail("Tensor mean dtype 错误"),
            };
            let values = values.as_slice();
            if values.is_empty() {
                sv_tensor_fail("mean 不能作用于空 Tensor");
            }
            let mut total: $ty = 0.0;
            for &value in values {
                total += value;
            }
            total / (values.len() as $ty)
        }
    };
}

sv_define_tensor_reductions!(sv_tensor_sum_f32, sv_tensor_mean_f32, F32, f32);
sv_define_tensor_reductions!(sv_tensor_sum_f64, sv_tensor_mean_f64, F64, f64);

fn sv_exp_f64(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x > 709.782_712_893_384 {
        return f64::INFINITY;
    }
    if x < -745.133_219_101_941_1 {
        return 0.0;
    }
    const LN2: f64 = 0.693_147_180_559_945_3;
    let mut exponent = (x / LN2) as i64;
    let mut reduced = x - (exponent as f64) * LN2;
    if reduced > LN2 / 2.0 {
        exponent += 1;
        reduced -= LN2;
    } else if reduced < -LN2 / 2.0 {
        exponent -= 1;
        reduced += LN2;
    }
    let r = reduced;
    let mut polynomial = 1.0 / 6_227_020_800.0;
    polynomial = 1.0 / 479_001_600.0 + r * polynomial;
    polynomial = 1.0 / 39_916_800.0 + r * polynomial;
    polynomial = 1.0 / 3_628_800.0 + r * polynomial;
    polynomial = 1.0 / 362_880.0 + r * polynomial;
    polynomial = 1.0 / 40_320.0 + r * polynomial;
    polynomial = 1.0 / 5_040.0 + r * polynomial;
    polynomial = 1.0 / 720.0 + r * polynomial;
    polynomial = 1.0 / 120.0 + r * polynomial;
    polynomial = 1.0 / 24.0 + r * polynomial;
    polynomial = 1.0 / 6.0 + r * polynomial;
    polynomial = 0.5 + r * polynomial;
    polynomial = 1.0 + r * polynomial;
    polynomial = 1.0 + r * polynomial;
    if exponent > 1023 {
        return f64::INFINITY;
    }
    if exponent < -1022 {
        return 0.0;
    }
    let scale = f64::from_bits(((exponent + 1023) as u64) << 52);
    polynomial * scale
}

fn sv_tensor_silu_f32(tensor: &SvTensor) -> SvTensor {
    let values = match &tensor.data {
        SvTensorData::F32(values) => values,
        _ => sv_tensor_fail("silu dtype 错误"),
    };
    let values = values.as_slice();
    let mut output = Vec::with_capacity(values.len());
    for &value in values {
        let x = value as f64;
        output.push((x / (1.0 + sv_exp_f64(-x))) as f32);
    }
    SvTensor {
        shape: Rc::clone(&tensor.shape),
        data: SvTensorData::F32(Rc::new(output)),
    }
}

fn sv_tensor_silu_f64(tensor: &SvTensor) -> SvTensor {
    let values = match &tensor.data {
        SvTensorData::F64(values) => values,
        _ => sv_tensor_fail("silu dtype 错误"),
    };
    let values = values.as_slice();
    let mut output = Vec::with_capacity(values.len());
    for &value in values {
        output.push(value / (1.0 + sv_exp_f64(-value)));
    }
    SvTensor {
        shape: Rc::clone(&tensor.shape),
        data: SvTensorData::F64(Rc::new(output)),
    }
}

fn sv_tensor_softmax_f32(tensor: &SvTensor) -> SvTensor {
    let values = match &tensor.data {
        SvTensorData::F32(values) => values,
        _ => sv_tensor_fail("softmax dtype 错误"),
    };
    let values = values.as_slice();
    let Some(last) = tensor.shape.last().copied() else {
        sv_tensor_fail("softmax 需要至少 1 维 Tensor");
    };
    if last == 0 {
        sv_tensor_fail("softmax 最后一维不能为 0");
    }
    let rows = values.len() / last;
    let mut output = Vec::with_capacity(values.len());
    let mut exps = Vec::with_capacity(last);
    for row in 0..rows {
        let row_values = &values[row * last..(row + 1) * last];
        let mut maximum = row_values[0];
        for &value in row_values {
            if value > maximum {
                maximum = value;
            }
        }
        let mut sum = 0.0f64;
        exps.clear();
        for &value in row_values {
            let exp = sv_exp_f64(value as f64 - maximum as f64);
            sum += exp;
            exps.push(exp);
        }
        if sum == 0.0 || sum.is_nan() {
            sv_tensor_fail("softmax 归一化失败");
        }
        for &exp in &exps {
            output.push((exp / sum) as f32);
        }
    }
    SvTensor {
        shape: Rc::clone(&tensor.shape),
        data: SvTensorData::F32(Rc::new(output)),
    }
}

fn sv_tensor_softmax_f64(tensor: &SvTensor) -> SvTensor {
    let values = match &tensor.data {
        SvTensorData::F64(values) => values,
        _ => sv_tensor_fail("softmax dtype 错误"),
    };
    let values = values.as_slice();
    let Some(last) = tensor.shape.last().copied() else {
        sv_tensor_fail("softmax 需要至少 1 维 Tensor");
    };
    if last == 0 {
        sv_tensor_fail("softmax 最后一维不能为 0");
    }
    let rows = values.len() / last;
    let mut output = Vec::with_capacity(values.len());
    let mut exps = Vec::with_capacity(last);
    for row in 0..rows {
        let row_values = &values[row * last..(row + 1) * last];
        let mut maximum = row_values[0];
        for &value in row_values {
            if value > maximum {
                maximum = value;
            }
        }
        let mut sum = 0.0f64;
        exps.clear();
        for &value in row_values {
            let exp = sv_exp_f64(value - maximum);
            sum += exp;
            exps.push(exp);
        }
        if sum == 0.0 || sum.is_nan() {
            sv_tensor_fail("softmax 归一化失败");
        }
        for &exp in &exps {
            output.push(exp / sum);
        }
    }
    SvTensor {
        shape: Rc::clone(&tensor.shape),
        data: SvTensorData::F64(Rc::new(output)),
    }
}

fn sv_display_values_f32(
    formatter: &mut fmt::Formatter<'_>,
    values: &[f32],
    shape: &[usize],
    dimension: usize,
    offset: &mut usize,
) -> fmt::Result {
    if dimension == shape.len() {
        let value = values[*offset];
        *offset += 1;
        return write!(formatter, "{value}");
    }
    write!(formatter, "[")?;
    for index in 0..shape[dimension] {
        if index > 0 {
            if dimension + 1 == shape.len() {
                write!(formatter, ", ")?;
            } else {
                write!(formatter, ",\n")?;
                for _ in 0..dimension + 1 {
                    write!(formatter, " ")?;
                }
            }
        }
        sv_display_values_f32(formatter, values, shape, dimension + 1, offset)?;
    }
    write!(formatter, "]")
}

fn sv_display_values_f64(
    formatter: &mut fmt::Formatter<'_>,
    values: &[f64],
    shape: &[usize],
    dimension: usize,
    offset: &mut usize,
) -> fmt::Result {
    if dimension == shape.len() {
        let value = values[*offset];
        *offset += 1;
        return write!(formatter, "{value}");
    }
    write!(formatter, "[")?;
    for index in 0..shape[dimension] {
        if index > 0 {
            if dimension + 1 == shape.len() {
                write!(formatter, ", ")?;
            } else {
                write!(formatter, ",\n")?;
                for _ in 0..dimension + 1 {
                    write!(formatter, " ")?;
                }
            }
        }
        sv_display_values_f64(formatter, values, shape, dimension + 1, offset)?;
    }
    write!(formatter, "]")
}

impl fmt::Display for SvTensor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dtype = match &self.data {
            SvTensorData::F32(_) => "f32",
            SvTensorData::F64(_) => "f64",
        };
        write!(formatter, "tensor<{dtype}, (")?;
        for (index, dim) in self.shape.iter().enumerate() {
            if index > 0 {
                write!(formatter, ", ")?;
            }
            write!(formatter, "{dim}")?;
        }
        write!(formatter, ")>\n")?;
        let mut offset = 0usize;
        match &self.data {
            SvTensorData::F32(values) => {
                sv_display_values_f32(formatter, values.as_slice(), self.shape.as_slice(), 0, &mut offset)
            }
            SvTensorData::F64(values) => {
                sv_display_values_f64(formatter, values.as_slice(), self.shape.as_slice(), 0, &mut offset)
            }
        }
    }
}
"####;
