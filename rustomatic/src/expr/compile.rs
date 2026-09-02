use std::fmt;

use crate::automata::{Dfa, Nfa};

use super::parse::Parser;

/// Resource limits applied while compiling an expression.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Maximum number of DFA states any intermediate or final automaton may
    /// have. Exceeding it produces an "expression too complex" error instead
    /// of consuming unbounded memory.
    pub max_states: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_states: 2_000_000 }
    }
}

/// An error compiling an expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExprError {
    pub message: String,
    /// Byte offset into the expression where the problem was detected.
    pub position: usize,
}

impl ExprError {
    pub fn new(message: impl Into<String>, position: usize) -> ExprError {
        ExprError { message: message.into(), position }
    }

    pub fn too_complex(position: usize) -> ExprError {
        ExprError::new("expression too complex (too many automaton states)", position)
    }
}

impl fmt::Display for ExprError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at position {}", self.message, self.position)
    }
}

impl std::error::Error for ExprError {}

/// Compile an expression to a minimal DFA using default limits.
pub fn compile(expr: &str) -> Result<Dfa, ExprError> {
    compile_with_limits(expr, &Limits::default())
}

/// Compile an expression to a minimal DFA.
pub fn compile_with_limits(expr: &str, limits: &Limits) -> Result<Dfa, ExprError> {
    let mut parser = Parser::new(expr, limits);
    let nfa = parser.parse_all()?;
    determinize(&nfa, limits, expr.len())
}

/// Determinize and minimize, enforcing the state limit.
pub(crate) fn determinize(nfa: &Nfa, limits: &Limits, position: usize) -> Result<Dfa, ExprError> {
    if nfa.is_minimal_dfa() {
        return Ok(Dfa::from_deterministic_nfa(nfa));
    }
    match Dfa::from_nfa_limited(nfa, limits.max_states) {
        Some(dfa) => Ok(dfa.minimized()),
        None => Err(ExprError::too_complex(position)),
    }
}
