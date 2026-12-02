use crate::error::Span;
use crate::style::NodeStyle;

/// A parsed `.blade.tv` template.
#[derive(Debug, Clone)]
pub struct Template {
    pub name: String,
    pub extends: Option<String>,
    pub props: Vec<String>,
    pub nodes: Vec<Node>,
}

/// AST node inside a `.blade.tv` template.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Node {
    Element(Element),
    Text(String),
    Interpolation(Expr),
    If {
        branches: Vec<(Expr, Vec<Node>)>,
        else_branch: Vec<Node>,
        span: Span,
    },
    ForEach {
        collection: Expr,
        item_var: String,
        index_var: Option<String>,
        body: Vec<Node>,
        span: Span,
    },
    ForElse {
        collection: Expr,
        item_var: String,
        index_var: Option<String>,
        body: Vec<Node>,
        empty: Vec<Node>,
        span: Span,
    },
    Section {
        name: String,
        body: Vec<Node>,
        span: Span,
    },
    Yield {
        name: String,
        default: Option<String>,
        span: Span,
    },
    Slot {
        name: Option<String>,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct Element {
    pub tag: String,
    pub is_component: bool,
    pub attrs: Vec<Attr>,
    pub style: NodeStyle,
    pub children: Vec<Node>,
    pub span: Span,
}

impl Element {
    pub fn static_attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find_map(|a| match a {
            Attr::Static { name: n, value } if n == name => Some(value.as_str()),
            _ => None,
        })
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.attrs.iter().any(|a| match a {
            Attr::Static { name: n, .. } | Attr::Flag { name: n } => n == name,
            _ => false,
        })
    }

    pub fn dynamic_attr(&self, name: &str) -> Option<&Expr> {
        self.attrs.iter().find_map(|a| match a {
            Attr::Dynamic { name: n, expr } if n == name => Some(expr),
            _ => None,
        })
    }

    pub fn event_attr(&self, event: &str) -> Option<&ActionExpr> {
        self.attrs.iter().find_map(|a| match a {
            Attr::Event { name, action } if name == event => Some(action),
            _ => None,
        })
    }
}

#[derive(Debug, Clone)]
pub enum Attr {
    Static { name: String, value: String },
    Flag { name: String },
    Dynamic { name: String, expr: Expr },
    Event { name: String, action: ActionExpr },
}

/// Action invoked by `@select`, `@focus`, `@back`, `@longpress`.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionExpr {
    pub name: String,
    pub args: Vec<Expr>,
}

/// Expressions used in `{{ ... }}`, `:prop="..."`, `@if (...)`, `@foreach (...)`.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Var(String),
    Field(Box<Expr>, String),
    StringLit(String),
    NumberLit(f64),
    BoolLit(bool),
    Null,
    Not(Box<Expr>),
    Concat(Box<Expr>, Box<Expr>),
    Eq(Box<Expr>, Box<Expr>),
    Neq(Box<Expr>, Box<Expr>),
    Call { name: String, args: Vec<Expr> },
}
