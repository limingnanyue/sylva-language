use std::fmt;

pub type VarId = usize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub column: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TensorDtype {
    F32,
    F64,
}

impl TensorDtype {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "f32" => Some(Self::F32),
            "f64" => Some(Self::F64),
            _ => None,
        }
    }
}

impl fmt::Display for TensorDtype {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::F32 => "f32",
            Self::F64 => "f64",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DimSpec {
    Static(usize),
    Symbol(String),
    Dynamic,
}

impl fmt::Display for DimSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(value) => write!(formatter, "{value}"),
            Self::Symbol(name) => formatter.write_str(name),
            Self::Dynamic => formatter.write_str("*"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TensorShape {
    Known(Vec<DimSpec>),
    DynamicAny,
}

impl fmt::Display for TensorShape {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DynamicAny => formatter.write_str("*"),
            Self::Known(dims) => {
                formatter.write_str("(")?;
                for (index, dim) in dims.iter().enumerate() {
                    if index > 0 {
                        formatter.write_str(", ")?;
                    }
                    write!(formatter, "{dim}")?;
                }
                formatter.write_str(")")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    I32,
    I64,
    U32,
    U64,
    F32,
    F64,
    Bool,
    String,
    Void,
    Ref {
        mutable: bool,
        inner: Box<Type>,
    },
    Tensor {
        dtype: TensorDtype,
        shape: TensorShape,
    },
    Task {
        inner: Box<Type>,
    },
    Request,
    Response,
    Server,
    /// Internal type of a bare function name passed as a route handler; it is
    /// never nameable in source code.
    Handler,
    /// Internal type of `raise(...)`, which never returns a value.
    Never,
}

impl Type {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "i32" => Some(Self::I32),
            "i64" => Some(Self::I64),
            "u32" => Some(Self::U32),
            "u64" => Some(Self::U64),
            "f32" => Some(Self::F32),
            "f64" => Some(Self::F64),
            "bool" => Some(Self::Bool),
            "str" | "string" => Some(Self::String),
            "void" => Some(Self::Void),
            _ => None,
        }
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Self::I32 | Self::I64 | Self::U32 | Self::U64)
    }

    pub fn is_unsigned_integer(&self) -> bool {
        matches!(self, Self::U32 | Self::U64)
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    pub fn is_numeric(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    pub fn is_reference(&self) -> bool {
        matches!(self, Self::Ref { .. })
    }

    pub fn contains_reference(&self) -> bool {
        matches!(self, Self::Ref { .. })
    }

    pub fn is_tensor(&self) -> bool {
        matches!(self, Self::Tensor { .. })
    }

    /// Types that can be stored in variables and returned from functions: not
    /// `void`, `never`, or a plain handler reference. Task handles themselves
    /// are allowed as values.
    pub fn is_value_type(&self) -> bool {
        !matches!(self, Self::Never | Self::Handler)
    }
}

impl fmt::Display for Type {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::I32 => formatter.write_str("i32"),
            Self::I64 => formatter.write_str("i64"),
            Self::U32 => formatter.write_str("u32"),
            Self::U64 => formatter.write_str("u64"),
            Self::F32 => formatter.write_str("f32"),
            Self::F64 => formatter.write_str("f64"),
            Self::Bool => formatter.write_str("bool"),
            Self::String => formatter.write_str("string"),
            Self::Void => formatter.write_str("void"),
            Self::Ref { mutable, inner } => {
                if *mutable {
                    write!(formatter, "&mut {inner}")
                } else {
                    write!(formatter, "&{inner}")
                }
            }
            Self::Tensor { dtype, shape } => write!(formatter, "Tensor[{dtype}, {shape}]"),
            Self::Task { inner } => write!(formatter, "Task[{inner}]"),
            Self::Request => formatter.write_str("Request"),
            Self::Response => formatter.write_str("Response"),
            Self::Server => formatter.write_str("Server"),
            Self::Handler => formatter.write_str("路由处理器"),
            Self::Never => formatter.write_str("never"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Program {
    pub functions: Vec<Function>,
    pub statements: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub return_type: Option<Type>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: Option<Type>,
    pub span: Span,
    pub binding: VarId,
}

#[derive(Clone, Debug)]
pub enum AssignTarget {
    Name {
        name: String,
        binding: VarId,
    },
    Deref(Box<Expr>),
    /// Member assignment such as `server.max_body = 4096`.
    Member {
        object: Box<Expr>,
        name: String,
    },
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<Type>,
        value: Expr,
        span: Span,
        binding: VarId,
    },
    Assign {
        target: AssignTarget,
        op: String,
        value: Expr,
        span: Span,
    },
    Expr(Expr),
    Return(Option<Expr>, Span),
    Import {
        module: String,
        names: Vec<(String, Option<String>)>,
        span: Span,
        /// Filled by semantic analysis: local binding id for each imported value.
        bindings: Vec<(String, VarId)>,
    },
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        otherwise: Option<Vec<Stmt>>,
    },
    While {
        condition: Expr,
        body: Vec<Stmt>,
    },
    ForRange {
        name: String,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        body: Vec<Stmt>,
        span: Span,
        binding: VarId,
    },
    Break(Span),
    Continue(Span),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
    pub ty: Option<Type>,
    pub binding: Option<VarId>,
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self {
            kind,
            span,
            ty: None,
            binding: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum FStringPart {
    Text(String),
    Value(Expr),
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(String),
    Float(String),
    Bool(bool),
    String(String),
    FString(Vec<FStringPart>),
    Name(String),
    Unary {
        op: String,
        value: Box<Expr>,
    },
    Binary {
        left: Box<Expr>,
        op: String,
        right: Box<Expr>,
    },
    Ref {
        mutable: bool,
        value: Box<Expr>,
    },
    Deref {
        value: Box<Expr>,
    },
    TensorLiteral(Vec<Expr>),
    Transpose {
        value: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    /// A plain argument or `name=value` keyword argument; `name` is `None` for positional.
    Arg {
        name: Option<String>,
        value: Box<Expr>,
    },
    Member {
        object: Box<Expr>,
        name: String,
    },
    MethodCall {
        object: Box<Expr>,
        name: String,
        args: Vec<Expr>,
    },
}
