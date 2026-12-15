use crate::ast::{Expr, ExprKind, Type};

pub fn parse_integer_text(value: &str) -> Result<i128, String> {
    let clean = value.replace('_', "");
    let parsed = if let Some(rest) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        i128::from_str_radix(rest, 16)
    } else if let Some(rest) = clean
        .strip_prefix("0o")
        .or_else(|| clean.strip_prefix("0O"))
    {
        i128::from_str_radix(rest, 8)
    } else if let Some(rest) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        i128::from_str_radix(rest, 2)
    } else {
        clean.parse::<i128>()
    };
    parsed.map_err(|_| format!("整数超出可编译范围：{value}"))
}

pub fn integer_bounds(ty: &Type) -> Option<(i128, i128)> {
    match ty {
        Type::I32 => Some((i32::MIN as i128, i32::MAX as i128)),
        Type::I64 => Some((i64::MIN as i128, i64::MAX as i128)),
        Type::U32 => Some((u32::MIN as i128, u32::MAX as i128)),
        Type::U64 => Some((u64::MIN as i128, u64::MAX as i128)),
        _ => None,
    }
}

pub fn signed_integer_literal(expr: &Expr) -> Option<Result<i128, String>> {
    match &expr.kind {
        ExprKind::Int(text) => Some(parse_integer_text(text)),
        ExprKind::Unary { op, value } if op == "+" || op == "-" => {
            let ExprKind::Int(text) = &value.kind else {
                return None;
            };
            Some(parse_integer_text(text).and_then(|number| {
                if op == "-" {
                    number
                        .checked_neg()
                        .ok_or_else(|| format!("整数超出可编译范围：-{text}"))
                } else {
                    Ok(number)
                }
            }))
        }
        _ => None,
    }
}

pub fn is_integer_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Unary { op, value } if op == "+" || op == "-" => {
            matches!(value.kind, ExprKind::Int(_))
        }
        _ => false,
    }
}

pub fn is_float_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Float(_) => true,
        ExprKind::Unary { op, value } if op == "+" || op == "-" => {
            matches!(value.kind, ExprKind::Float(_))
        }
        _ => false,
    }
}

pub fn is_numeric_literal(expr: &Expr) -> bool {
    is_integer_literal(expr) || is_float_literal(expr)
}

pub fn float_literal_text(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Float(text) => Some(text.replace('_', "")),
        ExprKind::Unary { op, value } if op == "+" || op == "-" => match &value.kind {
            ExprKind::Float(text) => Some(format!("{op}{}", text.replace('_', ""))),
            _ => None,
        },
        _ => None,
    }
}

pub fn validate_float_text(text: &str, ty: &Type) -> Result<(), String> {
    let finite = match ty {
        Type::F32 => text.parse::<f32>().is_ok_and(f32::is_finite),
        Type::F64 => text.parse::<f64>().is_ok_and(f64::is_finite),
        _ => return Ok(()),
    };
    if finite {
        Ok(())
    } else {
        Err(format!("浮点字面量超出 {ty} 的可表示范围：{text}"))
    }
}
