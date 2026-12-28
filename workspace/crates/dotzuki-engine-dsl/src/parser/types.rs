use crate::ast::*;
use crate::hash::{HashMap, HashSet};
use crate::lexer::{SpannedToken, Token};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    UnexpectedToken {
        expected: Vec<String>,
        found: Token,
        span: SourceSpan,
    },
    MissingBlock {
        keyword: String,
        span: SourceSpan,
    },
    InvalidComponentType {
        found: String,
        valid: Vec<String>,
        span: SourceSpan,
    },
    UnclosedBlock {
        expected_close: String,
        span: SourceSpan,
    },
    IndentationError {
        msg: String,
        span: SourceSpan,
    },
    UnterminatedString {
        span: SourceSpan,
    },
    UnexpectedEof {
        expected: Vec<String>,
        span: SourceSpan,
    },
    /// A required prop of a declared custom component is missing at a use site.
    MissingRequiredProp {
        component: String,
        prop: String,
        span: SourceSpan,
    },
    /// A prop value's kind does not match the component declaration.
    PropTypeMismatch {
        component: String,
        prop: String,
        expected: String,
        span: SourceSpan,
    },
    /// A prop not present in the component declaration (and not a standard
    /// layout prop) was passed to a declared custom component.
    UnknownProp {
        component: String,
        prop: String,
        valid: Vec<String>,
        span: SourceSpan,
    },
    /// A `component` declaration with the same name appears twice.
    DuplicateComponentDecl {
        name: String,
        span: SourceSpan,
    },
}

impl core::fmt::Display for ParseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnexpectedToken {
                expected, found, ..
            } => write!(
                f,
                "expected one of [{}], found {:?}",
                expected.join(", "),
                found
            ),
            Self::MissingBlock { keyword, .. } => write!(f, "missing '{{' after {}", keyword),
            Self::InvalidComponentType { found, valid, .. } => write!(
                f,
                "'{}' is not a valid component type (valid: {})",
                found,
                valid.join(", ")
            ),
            Self::UnclosedBlock { expected_close, .. } => {
                write!(f, "unclosed block, expected {}", expected_close)
            }
            Self::IndentationError { msg, .. } => write!(f, "indentation error: {}", msg),
            Self::UnterminatedString { .. } => write!(f, "unterminated string literal"),
            Self::UnexpectedEof { expected, .. } => write!(
                f,
                "unexpected end of input, expected {}",
                expected.join(", ")
            ),
            Self::MissingRequiredProp {
                component, prop, ..
            } => write!(f, "component '{}' requires prop '{}'", component, prop),
            Self::PropTypeMismatch {
                component,
                prop,
                expected,
                ..
            } => write!(
                f,
                "prop '{}' of component '{}' expects a {} value",
                prop, component, expected
            ),
            Self::UnknownProp {
                component,
                prop,
                valid,
                ..
            } => write!(
                f,
                "component '{}' has no prop '{}' (declared: {})",
                component,
                prop,
                valid.join(", ")
            ),
            Self::DuplicateComponentDecl { name, .. } => {
                write!(f, "component '{}' is declared twice", name)
            }
        }
    }
}

impl core::error::Error for ParseError {}

#[derive(Debug, Clone, PartialEq)]
pub enum SemanticError {
    UndefinedVariable {
        name: String,
        defined_vars: Vec<String>,
        span: SourceSpan,
    },
    CircularStyleInheritance {
        chain: Vec<String>,
        span: SourceSpan,
    },
    MissingStyleParent {
        parent: String,
        span: SourceSpan,
    },
    EmptyChoice {
        span: SourceSpan,
    },
    DuplicateName {
        name: String,
        kind: String,
        span: SourceSpan,
    },
}

impl core::fmt::Display for SemanticError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UndefinedVariable { name, .. } => write!(f, "undefined variable '{}'", name),
            Self::CircularStyleInheritance { chain, .. } => {
                write!(f, "circular style inheritance: {}", chain.join(" -> "))
            }
            Self::MissingStyleParent { parent, .. } => {
                write!(f, "style parent '{}' not found", parent)
            }
            Self::EmptyChoice { .. } => write!(f, "@choice must have at least one @option"),
            Self::DuplicateName { name, kind, .. } => {
                write!(f, "duplicate {} name '{}'", kind, name)
            }
        }
    }
}

impl core::error::Error for SemanticError {}

const VALID_COMPONENT_TYPES: &[&str] = &[
    "panel",
    "container",
    "text",
    "button",
    "list",
    "image",
    "input",
    "dropdown",
    "tile",
    "divider",
    "flex_list",
    "cursor",
    "bracket",
    "pixel_rect",
];

pub struct Parser {
    tokens: Vec<SpannedToken>,
    pos: usize,
    errors: Vec<ParseError>,
    current_scope: Vec<String>,
    /// Kept for future error-context reporting; currently unused.
    _source: String,
    /// Custom component schemas usable as component types in `screen` blocks
    /// — from `component` declarations in this file plus any pre-registered
    /// set (e.g. a `components.gui` prelude) via [`Parser::with_components`].
    component_decls: HashMap<String, ComponentDecl>,
}

