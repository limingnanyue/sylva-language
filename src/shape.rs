use crate::ast::{DimSpec, TensorShape};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeError {
    message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatmulShape {
    Scalar,
    Tensor(TensorShape),
}

impl ShapeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ShapeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

pub fn static_dim_values(shape: &TensorShape) -> Option<Vec<usize>> {
    match shape {
        TensorShape::Known(dims) => dims
            .iter()
            .map(|dim| match dim {
                DimSpec::Static(value) => Some(*value),
                _ => None,
            })
            .collect(),
        TensorShape::DynamicAny => None,
    }
}

pub fn collect_shape_symbols(shape: &TensorShape, symbols: &mut HashSet<String>) {
    if let TensorShape::Known(dims) = shape {
        for dim in dims {
            if let DimSpec::Symbol(name) = dim {
                symbols.insert(name.clone());
            }
        }
    }
}

pub fn substitute_symbols(shape: &TensorShape, bindings: &HashMap<String, DimSpec>) -> TensorShape {
    match shape {
        TensorShape::DynamicAny => TensorShape::DynamicAny,
        TensorShape::Known(dims) => TensorShape::Known(
            dims.iter()
                .map(|dim| match dim {
                    DimSpec::Symbol(name) => {
                        bindings.get(name).cloned().unwrap_or(DimSpec::Dynamic)
                    }
                    other => other.clone(),
                })
                .collect(),
        ),
    }
}

fn broadcast_dimension(left: &DimSpec, right: &DimSpec) -> Result<DimSpec, ()> {
    if left == right {
        return Ok(left.clone());
    }
    if *left == DimSpec::Static(1) {
        return Ok(right.clone());
    }
    if *right == DimSpec::Static(1) {
        return Ok(left.clone());
    }
    match (left, right) {
        (DimSpec::Static(value), DimSpec::Symbol(_))
        | (DimSpec::Symbol(_), DimSpec::Static(value)) => return Ok(DimSpec::Static(*value)),
        (DimSpec::Dynamic, DimSpec::Static(value)) | (DimSpec::Static(value), DimSpec::Dynamic) => {
            return Ok(DimSpec::Static(*value))
        }
        (DimSpec::Symbol(_), DimSpec::Symbol(_))
        | (DimSpec::Dynamic, DimSpec::Symbol(_))
        | (DimSpec::Symbol(_), DimSpec::Dynamic)
        | (DimSpec::Dynamic, DimSpec::Dynamic) => return Ok(DimSpec::Dynamic),
        _ => {}
    }
    Err(())
}

pub fn broadcast_shape(left: &TensorShape, right: &TensorShape) -> Result<TensorShape, ShapeError> {
    if matches!(left, TensorShape::DynamicAny) || matches!(right, TensorShape::DynamicAny) {
        return Ok(TensorShape::DynamicAny);
    }
    let (TensorShape::Known(left_dims), TensorShape::Known(right_dims)) = (left, right) else {
        unreachable!()
    };
    let rank = left_dims.len().max(right_dims.len());
    let left_padding = rank - left_dims.len();
    let right_padding = rank - right_dims.len();
    let mut result = Vec::with_capacity(rank);
    for axis in 0..rank {
        let left_dim = if axis < left_padding {
            None
        } else {
            left_dims.get(axis - left_padding)
        };
        let right_dim = if axis < right_padding {
            None
        } else {
            right_dims.get(axis - right_padding)
        };
        let one = DimSpec::Static(1);
        let left_dim = left_dim.unwrap_or(&one);
        let right_dim = right_dim.unwrap_or(&one);
        match broadcast_dimension(left_dim, right_dim) {
            Ok(dim) => result.push(dim),
            Err(()) => {
                return Err(ShapeError::new(format!(
                "形状 {left} 与 {right} 无法广播：从右对齐后维度 {left_dim} 与 {right_dim} 不兼容"
            )))
            }
        }
    }
    Ok(TensorShape::Known(result))
}

fn inner_dims_compatible(left: &DimSpec, right: &DimSpec) -> bool {
    left == right || *left == DimSpec::Dynamic || *right == DimSpec::Dynamic
}

pub fn matmul_shape(left: &TensorShape, right: &TensorShape) -> Result<MatmulShape, ShapeError> {
    if matches!(left, TensorShape::DynamicAny) || matches!(right, TensorShape::DynamicAny) {
        return Ok(MatmulShape::Tensor(TensorShape::DynamicAny));
    }
    let (TensorShape::Known(left_dims), TensorShape::Known(right_dims)) = (left, right) else {
        unreachable!()
    };
    let (result_dims, inner_left, inner_right) = match (left_dims.as_slice(), right_dims.as_slice())
    {
        ([m, k1], [k2, n]) => (Some(vec![m.clone(), n.clone()]), k1, k2),
        ([k1], [k2, n]) => (Some(vec![n.clone()]), k1, k2),
        ([m, k1], [k2]) => (Some(vec![m.clone()]), k1, k2),
        ([k1], [k2]) => (None, k1, k2),
        _ => {
            return Err(ShapeError::new(format!(
                "v0.2 @ 仅支持一维点积、二维矩阵乘及一维向量与二维矩阵相乘，收到 {left} 与 {right}"
            )))
        }
    };
    if !inner_dims_compatible(inner_left, inner_right) {
        return Err(ShapeError::new(format!(
            "矩阵乘法 {left} @ {right} 的内维不匹配：{inner_left} 与 {inner_right} 无法证明相等"
        )));
    }
    Ok(match result_dims {
        Some(dims) => MatmulShape::Tensor(TensorShape::Known(dims)),
        None => MatmulShape::Scalar,
    })
}

pub fn transpose_shape(shape: &TensorShape) -> Result<TensorShape, ShapeError> {
    match shape {
        TensorShape::DynamicAny => Ok(TensorShape::DynamicAny),
        TensorShape::Known(dims) if dims.len() == 2 => {
            Ok(TensorShape::Known(vec![dims[1].clone(), dims[0].clone()]))
        }
        TensorShape::Known(dims) => Err(ShapeError::new(format!(
            ".T 在 v0.2仅支持二维 Tensor，当前形状为 ({})",
            dims.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn static_element_count(shape: &TensorShape) -> Result<Option<usize>, ShapeError> {
    let TensorShape::Known(dims) = shape else {
        return Ok(None);
    };
    let mut count = 1usize;
    for dim in dims {
        let DimSpec::Static(value) = dim else {
            return Ok(None);
        };
        count = count
            .checked_mul(*value)
            .ok_or_else(|| ShapeError::new(format!("形状 {shape} 的元素总数超出可表示范围")))?;
    }
    Ok(Some(count))
}

pub fn validate_reshape(source: &TensorShape, target: &TensorShape) -> Result<(), ShapeError> {
    if let (Some(source_count), Some(target_count)) =
        (static_element_count(source)?, static_element_count(target)?)
    {
        if source_count != target_count {
            return Err(ShapeError::new(format!(
                "reshape 不能改变元素总数：形状 {source} 有 {source_count} 个元素，目标形状 {target} 有 {target_count} 个元素"
            )));
        }
    }
    Ok(())
}

fn merge_bound_dimension(bound: &DimSpec, actual: &DimSpec) -> Result<DimSpec, ()> {
    if bound == actual {
        return Ok(bound.clone());
    }
    if *bound == DimSpec::Dynamic {
        return Ok(actual.clone());
    }
    if *actual == DimSpec::Dynamic {
        return Ok(bound.clone());
    }
    Err(())
}

fn unify_annotation_dim(
    annotation: &DimSpec,
    actual: &DimSpec,
    rigid_symbols: &HashSet<String>,
    local_bindings: &mut HashMap<String, DimSpec>,
) -> Result<DimSpec, ShapeError> {
    if annotation == actual {
        return Ok(annotation.clone());
    }
    match annotation {
        DimSpec::Dynamic => Ok(actual.clone()),
        DimSpec::Static(expected) => match actual {
            DimSpec::Static(actual_value) if expected == actual_value => Ok(annotation.clone()),
            DimSpec::Dynamic => Ok(annotation.clone()),
            _ => Err(ShapeError::new(format!(
                "形状维度不匹配：标注为 {expected}，实际为 {actual}"
            ))),
        },
        DimSpec::Symbol(name) => {
            if rigid_symbols.contains(name) {
                return match actual {
                    DimSpec::Symbol(actual_name) if actual_name == name => Ok(annotation.clone()),
                    DimSpec::Dynamic => Ok(annotation.clone()),
                    _ => Err(ShapeError::new(format!(
                        "符号维度 {name} 与形状维度 {actual} 不一致"
                    ))),
                };
            }
            if let Some(bound) = local_bindings.get(name).cloned() {
                let merged = merge_bound_dimension(&bound, actual).map_err(|()| {
                    ShapeError::new(format!(
                        "符号维度 {name} 已绑定为 {bound}，但不能与 {actual} 统一"
                    ))
                })?;
                local_bindings.insert(name.clone(), merged.clone());
                return Ok(merged);
            }
            local_bindings.insert(name.clone(), actual.clone());
            Ok(actual.clone())
        }
    }
}

pub fn unify_annotation(
    annotation: &TensorShape,
    actual: &TensorShape,
    rigid_symbols: &HashSet<String>,
) -> Result<TensorShape, ShapeError> {
    match annotation {
        TensorShape::DynamicAny => Ok(TensorShape::DynamicAny),
        TensorShape::Known(annotation_dims) => match actual {
            TensorShape::DynamicAny => {
                if annotation_dims
                    .iter()
                    .any(|dim| matches!(dim, DimSpec::Symbol(_)))
                {
                    return Err(ShapeError::new(
                        "无法把完全动态形状的 Tensor 推断为带符号维度的标注；请先使用 reshape 或显式静态形状",
                    ));
                }
                Ok(annotation.clone())
            }
            TensorShape::Known(actual_dims) => {
                if annotation_dims.len() != actual_dims.len() {
                    return Err(ShapeError::new(format!(
                        "形状秩不匹配：标注为 {annotation}（{} 维），实际为 {actual}（{} 维）",
                        annotation_dims.len(),
                        actual_dims.len()
                    )));
                }
                let mut local_bindings = HashMap::new();
                let mut resolved = Vec::with_capacity(annotation_dims.len());
                for (index, (annotation_dim, actual_dim)) in
                    annotation_dims.iter().zip(actual_dims.iter()).enumerate()
                {
                    let dim = unify_annotation_dim(
                        annotation_dim,
                        actual_dim,
                        rigid_symbols,
                        &mut local_bindings,
                    )
                    .map_err(|err| ShapeError::new(format!("第 {} 维不匹配：{err}", index + 1)))?;
                    resolved.push(dim);
                }
                Ok(TensorShape::Known(resolved))
            }
        },
    }
}

pub fn bind_signature_shape(
    formal: &TensorShape,
    actual: &TensorShape,
    bindings: &mut HashMap<String, DimSpec>,
) -> Result<(), ShapeError> {
    match formal {
        TensorShape::DynamicAny => Ok(()),
        TensorShape::Known(formal_dims) => match actual {
            TensorShape::DynamicAny => {
                for dim in formal_dims {
                    if let DimSpec::Symbol(name) = dim {
                        bindings.entry(name.clone()).or_insert(DimSpec::Dynamic);
                    }
                }
                Ok(())
            }
            TensorShape::Known(actual_dims) => {
                if formal_dims.len() != actual_dims.len() {
                    return Err(ShapeError::new(format!(
                        "形状秩不匹配：参数需要 {formal}（{} 维），实际收到 {actual}（{} 维）",
                        formal_dims.len(),
                        actual_dims.len()
                    )));
                }
                for (index, (formal_dim, actual_dim)) in
                    formal_dims.iter().zip(actual_dims.iter()).enumerate()
                {
                    match formal_dim {
                        DimSpec::Dynamic => {}
                        DimSpec::Static(expected) => match actual_dim {
                            DimSpec::Static(value) if value == expected => {}
                            DimSpec::Dynamic => {}
                            _ => {
                                return Err(ShapeError::new(format!(
                                "第 {} 维不匹配：参数需要静态维度 {expected}，实际为 {actual_dim}",
                                index + 1
                            )))
                            }
                        },
                        DimSpec::Symbol(name) => {
                            if let Some(existing) = bindings.get(name).cloned() {
                                let merged = merge_bound_dimension(&existing, actual_dim).map_err(|()| {
                                    ShapeError::new(format!(
                                        "符号维度 {name} 已绑定为 {existing}，但另一个参数给出 {actual_dim}"
                                    ))
                                })?;
                                bindings.insert(name.clone(), merged);
                            } else {
                                bindings.insert(name.clone(), actual_dim.clone());
                            }
                        }
                    }
                }
                Ok(())
            }
        },
    }
}

pub fn literal_matches_expected(expected: &TensorShape, actual: &TensorShape) -> bool {
    match expected {
        TensorShape::DynamicAny => true,
        TensorShape::Known(expected_dims) => match actual {
            TensorShape::DynamicAny => true,
            TensorShape::Known(actual_dims) => {
                expected_dims.len() == actual_dims.len()
                    && expected_dims.iter().zip(actual_dims.iter()).all(
                        |(expected_dim, actual_dim)| match expected_dim {
                            DimSpec::Static(value) => *actual_dim == DimSpec::Static(*value),
                            DimSpec::Symbol(_) | DimSpec::Dynamic => true,
                        },
                    )
            }
        },
    }
}

pub fn tensor_shape_from_static(dims: Vec<usize>) -> TensorShape {
    TensorShape::Known(dims.into_iter().map(DimSpec::Static).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn static_shape(dims: &[usize]) -> TensorShape {
        tensor_shape_from_static(dims.to_vec())
    }

    fn symbolic_shape(dims: &[&str]) -> TensorShape {
        TensorShape::Known(
            dims.iter()
                .map(|name| DimSpec::Symbol((*name).into()))
                .collect(),
        )
    }

    #[test]
    fn broadcasts_static_shapes() {
        assert_eq!(
            broadcast_shape(&static_shape(&[2, 3]), &static_shape(&[3])).unwrap(),
            static_shape(&[2, 3])
        );
        assert_eq!(
            broadcast_shape(&static_shape(&[2, 1]), &static_shape(&[1, 3])).unwrap(),
            static_shape(&[2, 3])
        );
        assert_eq!(
            broadcast_shape(&static_shape(&[1, 3]), &static_shape(&[2, 1])).unwrap(),
            static_shape(&[2, 3])
        );
        assert!(broadcast_shape(&static_shape(&[2, 3]), &static_shape(&[4])).is_err());
    }

    #[test]
    fn broadcasts_symbolic_and_dynamic_shapes() {
        assert_eq!(
            broadcast_shape(&symbolic_shape(&["M", "N"]), &static_shape(&[3])).unwrap(),
            TensorShape::Known(vec![DimSpec::Symbol("M".into()), DimSpec::Static(3)])
        );
        assert_eq!(
            broadcast_shape(
                &TensorShape::Known(vec![DimSpec::Dynamic, DimSpec::Static(3)]),
                &static_shape(&[2, 1])
            )
            .unwrap(),
            static_shape(&[2, 3])
        );
        assert_eq!(
            broadcast_shape(&TensorShape::DynamicAny, &static_shape(&[2, 3])).unwrap(),
            TensorShape::DynamicAny
        );
    }

    #[test]
    fn checks_matmul_shapes() {
        assert_eq!(
            matmul_shape(&static_shape(&[2, 3]), &static_shape(&[3, 4])).unwrap(),
            MatmulShape::Tensor(static_shape(&[2, 4]))
        );
        assert_eq!(
            matmul_shape(&static_shape(&[3]), &static_shape(&[3, 4])).unwrap(),
            MatmulShape::Tensor(static_shape(&[4]))
        );
        assert_eq!(
            matmul_shape(&static_shape(&[2, 3]), &static_shape(&[3])).unwrap(),
            MatmulShape::Tensor(static_shape(&[2]))
        );
        assert_eq!(
            matmul_shape(&static_shape(&[3]), &static_shape(&[3])).unwrap(),
            MatmulShape::Scalar
        );
        assert!(matmul_shape(&static_shape(&[2, 3]), &static_shape(&[4, 5])).is_err());
        assert!(matmul_shape(&static_shape(&[3]), &static_shape(&[4])).is_err());
        assert_eq!(
            matmul_shape(&symbolic_shape(&["M", "K"]), &symbolic_shape(&["K", "N"])).unwrap(),
            MatmulShape::Tensor(symbolic_shape(&["M", "N"]))
        );
        assert_eq!(
            matmul_shape(&symbolic_shape(&["K"]), &symbolic_shape(&["K"])).unwrap(),
            MatmulShape::Scalar
        );
        assert!(matmul_shape(&symbolic_shape(&["K"]), &symbolic_shape(&["J"])).is_err());
        assert!(matmul_shape(&symbolic_shape(&["M", "K"]), &symbolic_shape(&["J", "N"])).is_err());
    }

    #[test]
    fn checks_transpose_and_reshape() {
        assert_eq!(
            transpose_shape(&static_shape(&[2, 3])).unwrap(),
            static_shape(&[3, 2])
        );
        assert!(transpose_shape(&static_shape(&[2, 3, 4])).is_err());
        assert_eq!(
            transpose_shape(&TensorShape::DynamicAny).unwrap(),
            TensorShape::DynamicAny
        );
        assert!(validate_reshape(&static_shape(&[2, 3]), &static_shape(&[3, 2])).is_ok());
        assert!(validate_reshape(&static_shape(&[2, 3]), &static_shape(&[4, 2])).is_err());
        assert!(validate_reshape(&TensorShape::DynamicAny, &static_shape(&[3, 2])).is_ok());
    }

    #[test]
    fn unifies_annotations_bindings_and_call_results() {
        let rigid: HashSet<String> = ["M", "K", "N"].into_iter().map(str::to_string).collect();
        let resolved = unify_annotation(
            &symbolic_shape(&["M", "N"]),
            &symbolic_shape(&["M", "N"]),
            &rigid,
        )
        .unwrap();
        assert_eq!(resolved, symbolic_shape(&["M", "N"]));

        let local = unify_annotation(
            &symbolic_shape(&["M", "N"]),
            &static_shape(&[2, 3]),
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(local, static_shape(&[2, 3]));
        assert!(unify_annotation(
            &static_shape(&[2, 3]),
            &static_shape(&[4, 3]),
            &HashSet::new()
        )
        .is_err());

        let mut bindings = HashMap::new();
        bind_signature_shape(
            &symbolic_shape(&["M", "K"]),
            &static_shape(&[2, 3]),
            &mut bindings,
        )
        .unwrap();
        bind_signature_shape(
            &symbolic_shape(&["K", "N"]),
            &static_shape(&[3, 4]),
            &mut bindings,
        )
        .unwrap();
        assert_eq!(
            substitute_symbols(&symbolic_shape(&["M", "N"]), &bindings),
            static_shape(&[2, 4])
        );
        assert!(bind_signature_shape(
            &symbolic_shape(&["K", "N"]),
            &static_shape(&[5, 4]),
            &mut bindings
        )
        .is_err());

        let mut preserved = HashMap::new();
        bind_signature_shape(&symbolic_shape(&["M"]), &static_shape(&[3]), &mut preserved).unwrap();
        bind_signature_shape(
            &symbolic_shape(&["M"]),
            &TensorShape::DynamicAny,
            &mut preserved,
        )
        .unwrap();
        assert_eq!(
            substitute_symbols(&symbolic_shape(&["M"]), &preserved),
            static_shape(&[3])
        );
    }
}
