use std::collections::BTreeMap;

use opentv_blade::Expr;

/// Lightweight dynamic value used for reactive Blade screen state & props.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

impl Value {
    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::String(s) => !s.is_empty(),
            Value::List(v) => !v.is_empty(),
            Value::Map(m) => !m.is_empty(),
        }
    }

    pub fn to_display_string(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => {
                if n.fract() == 0.0 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n:.1}")
                }
            }
            Value::String(s) => s.clone(),
            Value::List(v) => format!("[{} items]", v.len()),
            Value::Map(m) => format!("{{{} keys}}", m.len()),
        }
    }

    pub fn get(&self, field: &str) -> Value {
        match self {
            Value::Map(m) => m.get(field).cloned().unwrap_or(Value::Null),
            Value::List(v) if field == "len" || field == "length" => Value::Number(v.len() as f64),
            _ => Value::Null,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn object<I, K>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, Value)>,
        K: Into<String>,
    {
        let mut map = BTreeMap::new();
        for (k, v) in pairs {
            map.insert(k.into(), v);
        }
        Value::Map(map)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::String(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::String(s)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<i32> for Value {
    fn from(n: i32) -> Self {
        Value::Number(n as f64)
    }
}

impl From<usize> for Value {
    fn from(n: usize) -> Self {
        Value::Number(n as f64)
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Number(n)
    }
}

impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Self {
        Value::List(v.into_iter().map(Into::into).collect())
    }
}

/// Lexical variable scope for evaluating Blade expressions & loops.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    frames: Vec<BTreeMap<String, Value>>,
}

impl Scope {
    pub fn new() -> Self {
        Self {
            frames: vec![BTreeMap::new()],
        }
    }

    pub fn set(&mut self, key: impl Into<String>, val: impl Into<Value>) {
        if let Some(top) = self.frames.last_mut() {
            top.insert(key.into(), val.into());
        }
    }

    pub fn get(&self, key: &str) -> Value {
        for frame in self.frames.iter().rev() {
            if let Some(v) = frame.get(key) {
                return v.clone();
            }
        }
        Value::Null
    }

    pub fn push_frame(&mut self) {
        self.frames.push(BTreeMap::new());
    }

    pub fn pop_frame(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }
}

pub fn eval_expr(expr: &Expr, scope: &Scope) -> Value {
    match expr {
        Expr::Var(name) => scope.get(name),
        Expr::Field(obj, field) => eval_expr(obj, scope).get(field),
        Expr::StringLit(s) => Value::String(s.clone()),
        Expr::NumberLit(n) => Value::Number(*n),
        Expr::BoolLit(b) => Value::Bool(*b),
        Expr::Null => Value::Null,
        Expr::Not(inner) => Value::Bool(!eval_expr(inner, scope).is_truthy()),
        Expr::Concat(a, b) => {
            let sa = eval_expr(a, scope).to_display_string();
            let sb = eval_expr(b, scope).to_display_string();
            Value::String(format!("{sa}{sb}"))
        }
        Expr::Eq(a, b) => Value::Bool(eval_expr(a, scope) == eval_expr(b, scope)),
        Expr::Neq(a, b) => Value::Bool(eval_expr(a, scope) != eval_expr(b, scope)),
        Expr::Call { name, args } => {
            // Built-in pure template helpers
            let vals: Vec<Value> = args.iter().map(|a| eval_expr(a, scope)).collect();
            match name.as_str() {
                "upper" => vals
                    .first()
                    .map(|v| Value::String(v.to_display_string().to_uppercase()))
                    .unwrap_or(Value::Null),
                "lower" => vals
                    .first()
                    .map(|v| Value::String(v.to_display_string().to_lowercase()))
                    .unwrap_or(Value::Null),
                "count" => match vals.first() {
                    Some(Value::List(l)) => Value::Number(l.len() as f64),
                    _ => Value::Number(0.0),
                },
                _ => Value::Null,
            }
        }
    }
}
