//! DSL AST interpreter — executes `.scene` storylines without a JavaScript
//! engine.
//!
//! The DSL compiler emits a deliberately trivial JavaScript subset (sequential
//! `await game.x(...)` calls, `if/else` over primitive comparisons, at most
//! `let`-bindings of awaited results — see `docs/low-end-hardware-optimization.md`
//! §四). This module interprets the *source* AST (`crate::ast::GameScene`)
//! directly, mirroring the `dotzuki-engine-script` Boa runtime protocol 1:1:
//!
//! - a statement that calls an async `game.*` function produces a
//!   [`ScriptCommand`]; the driver dispatches it and later resumes via
//!   [`Interpreter::signal_done`] with the [`CommandResult`];
//! - a statement that calls a sync query (`getFlag`, `hasItem`, `getMoney`,
//!   `setFlag`, …) resolves immediately through the [`ScriptHost`];
//! - `@t("en", "中文")` i18n is resolved from the host's current language.
//!
//! The interpreter is the **canonical** scene semantics; the Boa path is a
//! legacy/dev fallback (see §四, "AST 解释器定为规范语义").
//!
//! Supported statements: `@speaker` / `@say` / `@choice` / `@option` / `@if` /
//! `@each` / bare commands / assignments. `@run` raw-JS blocks are rejected
//! with an `Unsupported` error — the only such block in pokered
//! (VermilionGym's trash-can puzzle) is ported as a native function module in
//! `pokered-core::overworld::native_script`.

use crate::hash::HashMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use dotzuki_engine_script::{CommandResult, ScriptCommand};

use crate::ast::{BinOp, Expression, LocalizedText, StoryStmt};

/// Runtime value of a DSL expression. Deliberately small — the compiled JS
/// subset only produces primitives and arrays (objects only appear inside
/// `@run`, which the interpreter rejects).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Value {
    Undefined,
    Bool(bool),
    Number(f64),
    Text(String),
    Array(Vec<Value>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::Text(_) => "string",
            Value::Array(_) => "array",
        }
    }

    /// JS `ToNumber` for the value kinds the DSL produces.
    pub fn to_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Array(_) => Value::Text(self.to_text()).to_number(),
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::Number(n) => *n,
            Value::Text(s) => {
                // JS ToNumber trims whitespace before parsing (" 42 " → 42).
                let t = s.trim();
                if t.is_empty() {
                    0.0
                } else {
                    t.parse::<f64>().unwrap_or(f64::NAN)
                }
            }
        }
    }

    /// JS `String()` for the value kinds the DSL produces.
    pub fn to_text(&self) -> String {
        match self {
            Value::Undefined => "undefined".to_string(),
            Value::Bool(b) => {
                if *b {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            Value::Number(n) if *n == 0.0 => "0".to_string(),
            Value::Number(n) if n.is_infinite() => if n.is_sign_negative() {
                "-Infinity"
            } else {
                "Infinity"
            }
            .to_string(),
            Value::Number(n) => format!("{}", n),
            Value::Text(s) => s.clone(),
            Value::Array(items) => items
                .iter()
                .map(|item| match item {
                    Value::Undefined => String::new(),
                    other => other.to_text(),
                })
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    /// JS truthiness: `undefined`, `false`, `0`/`-0`/`NaN` and `""` are
    /// falsy; everything else (including empty arrays) is truthy.
    fn is_truthy(&self) -> bool {
        match self {
            Value::Undefined => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::Text(s) => !s.is_empty(),
            Value::Array(_) => true,
        }
    }

    /// JS strict equality (`===`): same-kind comparison, never across kinds.
    /// Arrays compare by identity in JS; two separately-built arrays are
    /// never `===`, so we always answer false.
    fn strict_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::Text(a), Value::Text(b)) => a == b,
            _ => false,
        }
    }

    /// JS `ToInt32` (wrapping, `NaN`/inf → 0) for bitwise operators.
    fn to_i32(&self) -> i32 {
        let n = self.to_number();
        if n.is_nan() || n.is_infinite() {
            0
        } else {
            (n as i64).wrapping_rem_euclid(1 << 32) as u32 as i32
        }
    }
}

/// Outcome of a `game.*` call routed through the host.
#[derive(Debug, Clone, PartialEq)]
pub enum HostCall {
    /// The call issued an **async command**: the host must dispatch this
    /// [`ScriptCommand`] to the game and later resume the interpreter via
    /// [`Interpreter::signal_done`] with the command's result.
    Command(ScriptCommand),
    /// The call completed **synchronously** (a query like `getFlag` /
    /// `hasItem`, or a sync mutation like `setFlag` that the host already
    /// applied).
    Value(Value),
}

/// Game-side service the interpreter drives. Mirrors the `game` global of
/// the Boa path: async effects become [`HostCall::Command`] (→ the driver's
/// `ScriptCommand` dispatch), sync queries answer immediately.
pub trait ScriptHost {
    /// Invoke `game.<name>(args)`.
    ///
    /// Async commands return [`HostCall::Command`] — the interpreter suspends
    /// the storyline until [`Interpreter::signal_done`] delivers the outcome.
    /// Sync queries/mutations return [`HostCall::Value`].
    fn call(&mut self, name: &str, args: &[Value]) -> Result<HostCall, String>;

    /// Current language code (e.g. `"en"`, `"zh"`), used to resolve
    /// `@t("en", "中文")` literals. Defaults to `"en"`.
    fn lang(&self) -> &str {
        "en"
    }

    /// Look up a persistent host variable for `{var}` string interpolation
    /// when no local or module variable matches `name`. Defaults to `None`.
    fn get_var(&self, _name: &str) -> Option<Value> {
        None
    }

    /// Record the active dialogue portrait specified on `@speaker` / `@say`
    /// (`Some(id)` when `portrait = ...` is set, `None` otherwise) right
    /// before [`ScriptCommand::ShowText`] is yielded.
    fn set_portrait(&mut self, _portrait: Option<String>) {}

    /// Lazily resolve a sibling or `@import`ed `@storyline` subroutine by name
    /// when not pre-registered via [`Interpreter::register_function`].
    fn resolve_function(
        &mut self,
        _name: &str,
    ) -> Result<Option<alloc::borrow::Cow<'_, [StoryStmt]>>, String> {
        Ok(None)
    }
}

/// Interpreter execution state (mirrors `dotzuki_engine_script::EngineState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InterpState {
    Idle,
    Running,
    WaitingForCommand,
    Finished,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
enum Suspended {
    None,
    /// An awaited command whose result is discarded; advance the frame index
    /// on resume.
    AwaitPlain,
    /// `name = await game.x(...)`: bind the result into the frame's locals.
    AwaitAssign {
        frame: usize,
        name: String,
    },
    /// `await game.showChoice(...)`: the result picks an option body frame.
    AwaitChoice {
        frame: usize,
    },
}

/// Maximum nested cross-`@storyline` subroutine call depth.
const MAX_CALL_DEPTH: usize = 32;

/// One execution frame: a statement list with a cursor and its own `let`
/// scope (JS block scoping — reads walk outward, writes stay innermost).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Frame {
    stmts: Vec<StoryStmt>,
    index: usize,
    locals: HashMap<String, Value>,
    /// For a frame whose `stmts` ARE an `@each` body: remaining iterations.
    each: Option<EachState>,
    /// `true` for top-level / subroutine storyline entry frames (`return` exits
    /// up to and including this frame; lexical variable lookup stops here).
    #[serde(default)]
    is_function_root: bool,
    /// Pending caller variable assignment (`target = helper()`) applied when
    /// this subroutine root frame exits, matching JS `target = await helper()`.
    #[serde(default)]
    return_assign: Option<String>,
    /// Authored storyline name when this frame is a subroutine call root,
    /// recorded into `completed_subroutines` when the subroutine returns cleanly.
    #[serde(default)]
    subroutine_name: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct EachState {
    item_var: String,
    source: Vec<Value>,
    next: usize,
}

/// Result of evaluating an expression: either a plain value or an async
/// command that the caller must suspend on.
enum Eval {
    Value(Value),
    Command(ScriptCommand),
}

/// Statement-level outcome of one interpreter step.
enum StepOutcome {
    /// A command was issued; the storyline is suspended until `signal_done`.
    Command(ScriptCommand),
    /// The step consumed no frames; keep running.
    Continue,
}

mod serde_functions {
    use super::{HashMap, StoryStmt};
    use alloc::collections::BTreeMap;
    use alloc::rc::Rc;
    use alloc::string::String;
    use alloc::vec::Vec;
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(
        map: &HashMap<String, Rc<[StoryStmt]>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut ser_map = serializer.serialize_map(Some(map.len()))?;
        for (k, v) in map {
            ser_map.serialize_entry(k, &**v)?;
        }
        ser_map.end()
    }

    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<HashMap<String, Rc<[StoryStmt]>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = <BTreeMap<String, Vec<StoryStmt>>>::deserialize(deserializer)?;
        Ok(raw.into_iter().map(|(k, v)| (k, v.into())).collect())
    }
}

/// A suspended-statement interpreter for one storyline function.
///
/// `load_function` starts a fresh execution (fresh locals — same as calling
/// an exported JS async function); `tick` runs it until the next `await`
/// (or completion); `signal_done` delivers the awaited result and resumes.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Interpreter<H: ScriptHost> {
    host: H,
    state: InterpState,
    stack: Vec<Frame>,
    suspended: Suspended,
    pending_command: Option<ScriptCommand>,
    #[serde(default)]
    module_vars: HashMap<String, Value>,
    #[serde(default)]
    completed_subroutines: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "HashMap::is_empty",
        with = "serde_functions"
    )]
    functions: HashMap<String, alloc::rc::Rc<[StoryStmt]>>,
}

impl<H: ScriptHost> Interpreter<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            state: InterpState::Idle,
            stack: Vec::new(),
            suspended: Suspended::None,
            pending_command: None,
            module_vars: HashMap::default(),
            completed_subroutines: Vec::new(),
            functions: HashMap::default(),
        }
    }

    /// Register a callable sibling/imported `@storyline` body by its authored
    /// storyline name verbatim (for example from [`crate::ast::Storyline::name`]),
    /// so `@storyline("help")` and `@storyline("storyline_help")` retain distinct
    /// callable identities (`help()` vs `storyline_help()`).
    pub fn register_function(&mut self, name: impl Into<String>, stmts: Vec<StoryStmt>) {
        self.functions.insert(name.into(), stmts.into());
    }

    /// Register all authored `@storyline` blocks from a parsed scene AST.
    pub fn register_scene_storylines(&mut self, storylines: &[crate::ast::Storyline]) {
        for st in storylines {
            self.register_function(st.name.clone(), st.statements.clone());
        }
    }

    /// Register a compiled `storyline_<authored>` export entry (stripping one
    /// leading `"storyline_"` prefix so `storyline_help` registers authored
    /// `"help"` and `storyline_storyline_help` registers authored `"storyline_help"`).
    /// Returns `false` if `export_name` is not a `storyline_`-prefixed export
    /// (for example `<Scene>OnLoad`).
    pub fn register_exported_function(&mut self, export_name: &str, stmts: Vec<StoryStmt>) -> bool {
        if let Some(authored) = export_name.strip_prefix("storyline_") {
            self.functions.insert(authored.to_string(), stmts.into());
            true
        } else {
            false
        }
    }

    /// Resolve a subroutine storyline body from `self.functions` or lazily from
    /// `self.host` strictly by authored storyline name.
    fn lookup_subroutine(&mut self, name: &str) -> Result<Option<Frame>, String> {
        if let Some(stmts) = self.functions.get(name).cloned() {
            let mut frame = self.build_function_frame(&stmts);
            frame.subroutine_name = Some(name.to_string());
            return Ok(Some(frame));
        }
        let resolved = self
            .host
            .resolve_function(name)?
            .map(|cow| cow.into_owned());
        Ok(resolved.map(|stmts| {
            let mut frame = self.build_function_frame(&stmts);
            frame.subroutine_name = Some(name.to_string());
            frame
        }))
    }

    /// Authored storyline subroutines that completed without error during the
    /// current top-level invocation.
    pub fn completed_subroutines(&self) -> &[String] {
        &self.completed_subroutines
    }

    /// Drain authored storyline subroutines that completed without error during
    /// the current top-level invocation.
    pub fn take_completed_subroutines(&mut self) -> Vec<String> {
        core::mem::take(&mut self.completed_subroutines)
    }

    /// Clear all registered subroutine storylines.
    pub fn clear_functions(&mut self) {
        self.functions.clear();
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn state(&self) -> InterpState {
        self.state
    }

    pub fn is_idle(&self) -> bool {
        self.state == InterpState::Idle
    }

    pub fn is_waiting(&self) -> bool {
        self.state == InterpState::WaitingForCommand
    }

    /// Build a hoisted function frame for `stmts`, excluding `self.module_vars`
    /// from local `let` shadowing so mutations to `@variables` persist across
    /// subroutine calls.
    fn build_function_frame(&self, stmts: &[StoryStmt]) -> Frame {
        let is_plain_assign = |stmt: &StoryStmt| {
            matches!(stmt, StoryStmt::Assign { .. })
                && !matches!(
                    stmt,
                    StoryStmt::Assign {
                        value: Expression::Call { .. },
                        ..
                    }
                )
        };
        let mut body: Vec<StoryStmt> = Vec::with_capacity(stmts.len());
        // Hoist plain assignments (mirrors the codegen's `decls` partition).
        for stmt in stmts {
            if is_plain_assign(stmt) {
                body.push(stmt.clone());
            }
        }
        // Then the remaining statements in order (call-assigns stay put).
        for stmt in stmts {
            if !is_plain_assign(stmt) {
                body.push(stmt.clone());
            }
        }

        let mut names = Vec::new();
        crate::ast::collect_assign_names(stmts, &mut names);
        Frame {
            stmts: body,
            index: 0,
            locals: names
                .into_iter()
                .filter(|name| !self.module_vars.contains_key(name))
                .map(|name| (name, Value::Undefined))
                .collect(),
            each: None,
            is_function_root: true,
            return_assign: None,
            subroutine_name: None,
        }
    }

    /// Start executing a storyline function. Resets all execution state;
    /// plain (non-call) top-level assignments are hoisted to the function
    /// top, exactly like the JS codegen (`compile_named_block`).
    pub fn load_function(&mut self, stmts: &[StoryStmt]) {
        self.module_vars.clear();
        self.load_function_with_current_module(stmts);
    }

    fn load_function_with_current_module(&mut self, stmts: &[StoryStmt]) {
        self.stack.clear();
        self.completed_subroutines.clear();
        self.suspended = Suspended::None;
        self.pending_command = None;
        let frame = self.build_function_frame(stmts);
        self.stack.push(frame);
        self.state = InterpState::Running;
    }

    /// Start a fresh scene activation with its module variables initialized in source order.
    pub fn load_scene_function(
        &mut self,
        stmts: &[StoryStmt],
        variables: &[crate::ast::VariableDecl],
    ) -> Result<(), String> {
        self.module_vars.clear();
        if variables.is_empty() {
            self.load_function_with_current_module(stmts);
            return Ok(());
        }
        self.load_function_with_current_module(&[]);
        for decl in variables {
            let Eval::Value(value) = self.eval(&decl.value)? else {
                return Err(format!(
                    "async initializer for scene variable '{}'",
                    decl.name
                ));
            };
            self.module_vars.insert(decl.name.clone(), value);
        }
        self.load_function_with_current_module(stmts);
        Ok(())
    }

    /// Advance the interpreter: returns the next pending command, or `None`
    /// when the storyline is idle/finished. Called every frame by the driver
    /// (mirrors `ScriptEngine::tick`).
    pub fn tick(&mut self) -> Result<Option<ScriptCommand>, String> {
        match self.state {
            InterpState::WaitingForCommand => Ok(self.pending_command.clone()),
            InterpState::Idle | InterpState::Finished => Ok(None),
            InterpState::Running => self.run_until_blocked(),
        }
    }

    /// Deliver the result of the last dispatched command and resume the
    /// storyline, returning the next command (if the storyline immediately
    /// awaits another one). No-op (returns `Ok(None)`) when not waiting.
    pub fn signal_done(&mut self, result: CommandResult) -> Result<Option<ScriptCommand>, String> {
        if self.state != InterpState::WaitingForCommand {
            return Ok(None);
        }
        self.pending_command = None;
        let value = match result {
            CommandResult::Void => Value::Undefined,
            CommandResult::Bool(b) => Value::Bool(b),
            CommandResult::Number(n) => Value::Number(n),
            CommandResult::Text(s) => Value::Text(s),
        };
        let suspended = core::mem::replace(&mut self.suspended, Suspended::None);
        if let Err(e) = self.resume(suspended, &value) {
            self.state = InterpState::Finished;
            return Err(e);
        }
        self.state = InterpState::Running;
        self.run_until_blocked()
    }

    // ── execution core ────────────────────────────────────────────────────

    fn resume(&mut self, suspended: Suspended, value: &Value) -> Result<(), String> {
        match suspended {
            Suspended::None => Ok(()),
            Suspended::AwaitPlain => {
                let frame = self.stack.last_mut().ok_or("resume: no active frame")?;
                frame.index += 1;
                Ok(())
            }
            Suspended::AwaitAssign { frame, name } => {
                self.bind_local(name, value.clone());
                self.stack
                    .get_mut(frame)
                    .ok_or("resume: frame vanished")?
                    .index += 1;
                Ok(())
            }
            Suspended::AwaitChoice { frame } => {
                let options = {
                    let f = self.stack.get_mut(frame).ok_or("resume: frame vanished")?;
                    f.index += 1;
                    match f.stmts.get(f.index - 1) {
                        Some(StoryStmt::Choice { options, .. }) => options.clone(),
                        _ => Vec::new(),
                    }
                };
                if options.is_empty() {
                    return Ok(());
                }
                // The codegen emits `if (choice === 0) … else if … else { last }`:
                // any out-of-range result falls through to the LAST option.
                let idx = match value {
                    Value::Number(n) if *n >= 0.0 => *n as usize,
                    _ => options.len() - 1,
                };
                let chosen = idx.min(options.len() - 1);
                self.stack.push(Frame {
                    stmts: options[chosen].body.clone(),
                    index: 0,
                    locals: HashMap::default(),
                    each: None,
                    is_function_root: false,
                    return_assign: None,
                    subroutine_name: None,
                });
                Ok(())
            }
        }
    }

    /// Run statement-by-statement until a command is emitted or the story
    /// completes. On a command: state → WaitingForCommand, returns it.
    fn run_until_blocked(&mut self) -> Result<Option<ScriptCommand>, String> {
        loop {
            // Frame completion: iterate the next @each element, pop, or stop.
            match self.stack.last() {
                None => {
                    self.state = InterpState::Idle;
                    self.suspended = Suspended::None;
                    self.pending_command = None;
                    return Ok(None);
                }
                Some(top) if top.index < top.stmts.len() => {}
                Some(top) if top.each.as_ref().is_some_and(|e| e.next < e.source.len()) => {
                    // Next loop iteration: re-run the body with the item var
                    // rebound in a fresh scope.
                    let (item_var, value) = {
                        let top = self.stack.last().unwrap();
                        let each = top.each.as_ref().unwrap();
                        (each.item_var.clone(), each.source[each.next].clone())
                    };
                    let frame = self.stack.last_mut().unwrap();
                    frame.locals.clear();
                    frame.locals.insert(item_var, value);
                    frame.index = 0;
                    frame.each.as_mut().unwrap().next += 1;
                    continue;
                }
                Some(_) => {
                    if let Some(popped) = self.stack.pop() {
                        if let Some(sub_name) = popped.subroutine_name {
                            self.completed_subroutines.push(sub_name);
                        }
                        if let Some(target) = popped.return_assign {
                            self.bind_local(target, Value::Undefined);
                        }
                    }
                    continue;
                }
            }

            let stmt = {
                let top = self.stack.last().unwrap();
                top.stmts[top.index].clone()
            };
            match self.step(stmt) {
                Ok(StepOutcome::Command(cmd)) => {
                    self.pending_command = Some(cmd.clone());
                    self.state = InterpState::WaitingForCommand;
                    return Ok(Some(cmd));
                }
                Ok(StepOutcome::Continue) => {}
                Err(e) => {
                    self.state = InterpState::Finished;
                    return Err(e);
                }
            }
        }
    }

    fn step(&mut self, stmt: StoryStmt) -> Result<StepOutcome, String> {
        match stmt {
            StoryStmt::Speaker {
                name,
                portrait,
                texts,
                ..
            }
            | StoryStmt::Say {
                name,
                portrait,
                texts,
                ..
            } => {
                // Only direct string literals interpolate `{var}` placeholders,
                // matching `speaker_text`'s `name` attribute and JS codegen's
                // `compile_speaker` 1:1 (dynamic variable/call expressions pass
                // their evaluated string value verbatim without second-pass interpolation).
                let resolved_portrait = match portrait {
                    Some(Expression::StringLit(s)) => Some(self.interpolate(&s)),
                    Some(expr) => {
                        let raw = match self.eval(&expr)? {
                            Eval::Value(v) => v.to_text(),
                            Eval::Command(cmd) => {
                                return Err(format!(
                                    "async command in speaker portrait ({:?})",
                                    core::mem::discriminant(&cmd)
                                ))
                            }
                        };
                        Some(raw)
                    }
                    None => None,
                };
                let text = self.speaker_text(&name, &texts)?;
                self.host.set_portrait(resolved_portrait);
                self.suspended = Suspended::AwaitPlain;
                Ok(StepOutcome::Command(ScriptCommand::ShowText { text }))
            }
            StoryStmt::Choice { options, .. } => {
                let labels: Vec<String> = options
                    .iter()
                    .map(|o| self.localized_text(&o.label))
                    .collect();
                self.suspended = Suspended::AwaitChoice {
                    frame: self.stack.len() - 1,
                };
                Ok(StepOutcome::Command(ScriptCommand::ShowChoice {
                    options: labels,
                }))
            }
            StoryStmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let cond = match self.eval(&condition)? {
                    Eval::Value(v) => v,
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command in @if condition ({:?}); only sync queries (getFlag, hasItem, …) are allowed in conditions",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                self.advance_top_index();
                if cond.is_truthy() {
                    if !then_branch.is_empty() {
                        self.push_block(then_branch);
                    }
                } else if !else_branch.is_empty() {
                    self.push_block(else_branch);
                }
                Ok(StepOutcome::Continue)
            }
            StoryStmt::Each {
                item_var,
                source,
                body,
                ..
            } => {
                let arr = match self.eval(&source)? {
                    Eval::Value(Value::Array(items)) => items,
                    Eval::Value(other) => {
                        return Err(format!(
                            "@each source must be an array, got {}",
                            other.type_name()
                        ))
                    }
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command in @each source ({:?}); only sync queries are allowed",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                self.advance_top_index();
                if arr.is_empty() {
                    return Ok(StepOutcome::Continue);
                }
                let first = arr[0].clone();
                let mut locals = HashMap::default();
                locals.insert(item_var.clone(), first);
                self.stack.push(Frame {
                    stmts: body.clone(),
                    index: 0,
                    locals,
                    each: Some(EachState {
                        item_var: item_var.clone(),
                        source: arr,
                        next: 1,
                    }),
                    is_function_root: false,
                    return_assign: None,
                    subroutine_name: None,
                });
                Ok(StepOutcome::Continue)
            }
            StoryStmt::Run { js, .. } => Err(format!(
                "unsupported statement: @run raw-JS blocks cannot run in the native interpreter \
                 (this scene has `@run {{ … }}` starting {:?}); port it to DSL or a native function",
                js.trim().chars().take(40).collect::<String>()
            )),
            StoryStmt::Return { .. } => {
                // Exit only the current storyline function (returning control
                // to any caller storyline on the stack, recording subroutine
                // completion, and applying any deferred `target = callee()`
                // assignment on return).
                while let Some(popped) = self.stack.pop() {
                    if popped.is_function_root {
                        if let Some(sub_name) = popped.subroutine_name {
                            self.completed_subroutines.push(sub_name);
                        }
                        if let Some(target) = popped.return_assign {
                            self.bind_local(target, Value::Undefined);
                        }
                        break;
                    }
                }
                self.suspended = Suspended::None;
                self.pending_command = None;
                Ok(StepOutcome::Continue)
            }
            StoryStmt::Assign { name, value, .. } => {
                if let Expression::Call { callee, args } = &value {
                    if let Some(mut sub_frame) = self.lookup_subroutine(callee)? {
                        for arg in args {
                            if let Eval::Command(cmd) = self.eval(arg)? {
                                return Err(format!(
                                    "async command in call arguments ({:?}); only sync queries are allowed in expressions",
                                    core::mem::discriminant(&cmd)
                                ));
                            }
                        }
                        let depth = self.stack.iter().filter(|f| f.is_function_root).count();
                        if depth >= MAX_CALL_DEPTH {
                            return Err(format!(
                                "maximum storyline call depth ({MAX_CALL_DEPTH}) exceeded calling '{callee}'"
                            ));
                        }
                        self.advance_top_index();
                        sub_frame.return_assign = Some(name);
                        self.stack.push(sub_frame);
                        return Ok(StepOutcome::Continue);
                    }
                }
                match self.eval(&value)? {
                    Eval::Command(cmd) => {
                        self.suspended = Suspended::AwaitAssign {
                            frame: self.stack.len() - 1,
                            name,
                        };
                        Ok(StepOutcome::Command(cmd))
                    }
                    Eval::Value(v) => {
                        self.bind_local(name, v);
                        self.advance_top_index();
                        Ok(StepOutcome::Continue)
                    }
                }
            }
            StoryStmt::Command { name, args, .. } => {
                let mut values = Vec::with_capacity(args.len());
                for arg in &args {
                    match self.eval(arg)? {
                        Eval::Value(v) => values.push(v),
                        Eval::Command(cmd) => {
                            return Err(format!(
                                "async command in call arguments ({:?}); only sync queries are allowed in expressions",
                                core::mem::discriminant(&cmd)
                            ))
                        }
                    }
                }
                if let Some(sub_frame) = self.lookup_subroutine(&name)? {
                    let depth = self.stack.iter().filter(|f| f.is_function_root).count();
                    if depth >= MAX_CALL_DEPTH {
                        return Err(format!(
                            "maximum storyline call depth ({MAX_CALL_DEPTH}) exceeded calling '{name}'"
                        ));
                    }
                    self.advance_top_index();
                    self.stack.push(sub_frame);
                    return Ok(StepOutcome::Continue);
                }
                match self.host.call(&name, &values)? {
                    HostCall::Command(cmd) => {
                        self.suspended = Suspended::AwaitPlain;
                        Ok(StepOutcome::Command(cmd))
                    }
                    HostCall::Value(_) => {
                        self.advance_top_index();
                        Ok(StepOutcome::Continue)
                    }
                }
            }
        }
    }

    /// Resolve `@speaker`/`@say` to the exact text the JS codegen produces:
    /// a non-empty string-literal name is prefixed `"Name: "`, an empty name
    /// is the narrator form (verbatim), per-language lines joined with `\n`,
    /// localized lines resolved through `game.t` (host lang).
    fn speaker_text(
        &mut self,
        name: &Expression,
        texts: &[LocalizedText],
    ) -> Result<String, String> {
        let name_str = match name {
            Expression::StringLit(s) => Some(s.clone()),
            _ => None,
        };
        let body = |lang: &str| -> String {
            texts
                .iter()
                .map(|t| match t {
                    LocalizedText::Plain(s) => s.clone(),
                    LocalizedText::Localized(pairs) => pairs
                        .iter()
                        .find(|(l, _)| *l == lang)
                        .map(|(_, s)| s.clone())
                        .unwrap_or_else(|| t.default_text().to_string()),
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let lang = self.host.lang().to_string();
        let rendered = self.interpolate(&body(&lang));
        Ok(match name_str {
            Some(n) if n.is_empty() => rendered,
            Some(n) => format!("{}: {}", self.interpolate(&n), rendered),
            None => {
                let rendered_name = match self.eval(name)? {
                    Eval::Value(v) => v,
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command in speaker name ({:?})",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                format!("{}: {}", rendered_name.to_text(), rendered)
            }
        })
    }

    fn localized_text(&mut self, text: &LocalizedText) -> String {
        let raw = match text {
            LocalizedText::Plain(s) => s.clone(),
            LocalizedText::Localized(pairs) => {
                let lang = self.host.lang().to_string();
                pairs
                    .iter()
                    .find(|(l, _)| *l == lang)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_else(|| text.default_text().to_string())
            }
        };
        self.interpolate(&raw)
    }

    /// Replace `{var}` placeholders with live variable values from `self.vars`.
    /// Unknown `{names}` are left intact; `{{` and `}}` escape literal braces.
    fn interpolate(&self, text: &str) -> String {
        if !text.contains('{') && !text.contains('}') {
            return text.to_string();
        }
        let bytes = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'{' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                    out.push('{');
                    i += 2;
                    continue;
                }
                if let Some(rel_end) = text[i + 1..].find('}') {
                    let key = &text[i + 1..i + 1 + rel_end];
                    if !key.is_empty()
                        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        if let Some(val) = self.lookup(key).or_else(|| self.host.get_var(key)) {
                            out.push_str(&val.to_text());
                            i += rel_end + 2;
                            continue;
                        }
                    }
                }
            } else if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                out.push('}');
                i += 2;
                continue;
            }
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    /// Single-pass expression evaluation. Async command calls surface as
    /// [`Eval::Command`] so the caller can suspend (JS: the generated code
    /// `await`s calls in assignments and bare statements).
    fn eval(&mut self, expr: &Expression) -> Result<Eval, String> {
        match expr {
            Expression::StringLit(s) => Ok(Eval::Value(Value::Text(s.clone()))),
            Expression::Localized(pairs) => {
                let lang = self.host.lang().to_string();
                let text = pairs
                    .iter()
                    .find(|(l, _)| *l == lang)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_else(|| {
                        pairs
                            .iter()
                            .find(|(l, _)| l == "en")
                            .or_else(|| pairs.first())
                            .map(|(_, s)| s.clone())
                            .unwrap_or_default()
                    });
                Ok(Eval::Value(Value::Text(text)))
            }
            Expression::NumberLit(n) => Ok(Eval::Value(Value::Number(*n))),
            Expression::BoolLit(b) => Ok(Eval::Value(Value::Bool(*b))),
            Expression::Variable(name) => self
                .lookup(name)
                .map(Eval::Value)
                .ok_or_else(|| format!("variable '{}' is not defined", name)),
            Expression::ArrayLit(elements) => {
                let mut items = Vec::with_capacity(elements.len());
                for e in elements {
                    match self.eval(e)? {
                        Eval::Value(v) => items.push(v),
                        Eval::Command(cmd) => {
                            return Err(format!(
                                "async command in array literal ({:?}); only sync queries are allowed in expressions",
                                core::mem::discriminant(&cmd)
                            ))
                        }
                    }
                }
                Ok(Eval::Value(Value::Array(items)))
            }
            Expression::ObjectLit(_) => Err(
                "unsupported expression: object literals only appear in @run blocks, \
                 which the native interpreter rejects"
                    .to_string(),
            ),
            Expression::Call { callee, args } => {
                if self.functions.contains_key(callee)
                    || self.host.resolve_function(callee)?.is_some()
                {
                    return Err(format!(
                        "storyline '{callee}' is async and cannot be called inside a synchronous expression"
                    ));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    match self.eval(arg)? {
                        Eval::Value(v) => values.push(v),
                        Eval::Command(cmd) => {
                            return Err(format!(
                                "async command inside call arguments ({:?}); only sync queries are allowed in expressions",
                                core::mem::discriminant(&cmd)
                            ))
                        }
                    }
                }
                match self.host.call(callee, &values)? {
                    HostCall::Command(cmd) => Ok(Eval::Command(cmd)),
                    HostCall::Value(v) => Ok(Eval::Value(v)),
                }
            }
            Expression::UnaryOp { op, operand } => {
                let v = match self.eval(operand)? {
                    Eval::Value(v) => v,
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command inside unary expression ({:?}); only sync queries are allowed",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                Ok(Eval::Value(match op {
                    crate::ast::UnaryOp::Not => Value::Bool(!v.is_truthy()),
                    crate::ast::UnaryOp::Neg => Value::Number(-v.to_number()),
                }))
            }
            Expression::BinaryOp { op, left, right } => {
                let l = match self.eval(left)? {
                    Eval::Value(v) => v,
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command inside binary expression ({:?}); only sync queries are allowed",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                // Short-circuit: JS && / || return one of the operands.
                match op {
                    BinOp::And => {
                        if !l.is_truthy() {
                            return Ok(Eval::Value(l));
                        }
                        return self.eval(right);
                    }
                    BinOp::Or => {
                        if l.is_truthy() {
                            return Ok(Eval::Value(l));
                        }
                        return self.eval(right);
                    }
                    _ => {}
                }
                let r = match self.eval(right)? {
                    Eval::Value(v) => v,
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command inside binary expression ({:?}); only sync queries are allowed",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                Ok(Eval::Value(eval_binop(*op, &l, &r)))
            }
            Expression::TernaryOp {
                condition,
                then_expr,
                else_expr,
            } => {
                let c = match self.eval(condition)? {
                    Eval::Value(v) => v,
                    Eval::Command(cmd) => {
                        return Err(format!(
                            "async command inside ternary condition ({:?}); only sync queries are allowed",
                            core::mem::discriminant(&cmd)
                        ))
                    }
                };
                if c.is_truthy() {
                    self.eval(then_expr)
                } else {
                    self.eval(else_expr)
                }
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<Value> {
        for f in self.stack.iter().rev() {
            if let Some(val) = f.locals.get(name) {
                return Some(val.clone());
            }
            if f.is_function_root {
                break;
            }
        }
        self.module_vars.get(name).cloned()
    }

    fn bind_local(&mut self, name: String, value: Value) {
        // Function bindings outlive branches, but an @each item shadows them.
        // Stop at the current function root so a subroutine never mutates its
        // caller's private locals; module `@variables` fall through below.
        for f in self.stack.iter_mut().rev() {
            if f.locals.contains_key(&name) {
                f.locals.insert(name, value);
                return;
            }
            if f.is_function_root {
                break;
            }
        }
        if self.module_vars.contains_key(&name) {
            self.module_vars.insert(name, value);
        }
    }

    fn advance_top_index(&mut self) {
        if let Some(frame) = self.stack.last_mut() {
            frame.index += 1;
        }
    }

    fn push_block(&mut self, stmts: Vec<StoryStmt>) {
        self.stack.push(Frame {
            stmts,
            index: 0,
            locals: HashMap::default(),
            each: None,
            is_function_root: false,
            return_assign: None,
            subroutine_name: None,
        });
    }
}

fn eval_binop(op: BinOp, l: &Value, r: &Value) -> Value {
    match op {
        BinOp::Add => {
            if matches!(l, Value::Text(_)) || matches!(r, Value::Text(_)) {
                Value::Text(format!("{}{}", l.to_text(), r.to_text()))
            } else {
                Value::Number(l.to_number() + r.to_number())
            }
        }
        BinOp::Sub => Value::Number(l.to_number() - r.to_number()),
        BinOp::Mul => Value::Number(l.to_number() * r.to_number()),
        BinOp::Div => Value::Number(l.to_number() / r.to_number()),
        BinOp::Eq => Value::Bool(l.strict_eq(r)),
        BinOp::Neq => Value::Bool(!l.strict_eq(r)),
        BinOp::Gt => Value::Bool(l.to_number() > r.to_number()),
        BinOp::Lt => Value::Bool(l.to_number() < r.to_number()),
        BinOp::Gte => Value::Bool(l.to_number() >= r.to_number()),
        BinOp::Lte => Value::Bool(l.to_number() <= r.to_number()),
        // Handled with short-circuiting in `eval`; unreachable here.
        BinOp::And | BinOp::Or => Value::Bool(false),
        BinOp::BitOr => Value::Number((l.to_i32() | r.to_i32()) as f64),
        BinOp::BitAnd => Value::Number((l.to_i32() & r.to_i32()) as f64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeHost {
        lang: String,
        calls: Vec<(String, Vec<Value>)>,
        commands: HashMap<String, Vec<ScriptCommand>>,
        sync: HashMap<String, Value>,
    }

    impl FakeHost {
        fn new() -> Self {
            Self {
                lang: "en".into(),
                calls: Vec::new(),
                commands: HashMap::default(),
                sync: HashMap::default(),
            }
        }
        fn with_sync(name: &str, v: Value) -> Self {
            let mut s = Self::new();
            s.sync.insert(name.to_string(), v);
            s
        }
        fn enqueue(&mut self, name: &str, cmd: ScriptCommand) {
            self.commands.entry(name.to_string()).or_default().push(cmd);
        }
    }

    impl ScriptHost for FakeHost {
        fn call(&mut self, name: &str, args: &[Value]) -> Result<HostCall, String> {
            self.calls.push((name.to_string(), args.to_vec()));
            if let Some(v) = self.sync.get(name) {
                return Ok(HostCall::Value(v.clone()));
            }
            if let Some(cmds) = self.commands.get_mut(name) {
                if !cmds.is_empty() {
                    return Ok(HostCall::Command(cmds.remove(0)));
                }
            }
            Err(format!("unknown fn {}", name))
        }
        fn lang(&self) -> &str {
            &self.lang
        }
    }

    fn span() -> crate::ast::SourceSpan {
        crate::ast::SourceSpan::point("test.scene", 1, 0)
    }

    fn text_stmt(s: &str) -> StoryStmt {
        StoryStmt::Speaker {
            name: Expression::StringLit("".into()),
            portrait: None,
            texts: vec![s.into()],
            span: span(),
        }
    }

    fn cmd_stmt(name: &str, args: Vec<Expression>) -> StoryStmt {
        StoryStmt::Command {
            name: name.into(),
            args,
            span: span(),
        }
    }

    #[test]
    fn sequential_commands_flow() {
        let mut host = FakeHost::new();
        host.enqueue("showText", ScriptCommand::ShowText { text: "hi".into() });
        host.enqueue("delay", ScriptCommand::Delay { frames: 5 });
        let mut interp = Interpreter::new(host);
        interp.load_function(&[
            text_stmt("hi"),
            cmd_stmt("delay", vec![Expression::NumberLit(5.0)]),
        ]);
        let cmd = interp.tick().unwrap().expect("first command");
        assert_eq!(cmd, ScriptCommand::ShowText { text: "hi".into() });
        assert!(interp.is_waiting());
        // tick while waiting returns the same command (mirrors Boa).
        assert_eq!(interp.tick().unwrap(), Some(cmd.clone()));
        let next = interp
            .signal_done(CommandResult::Void)
            .unwrap()
            .expect("second command");
        assert_eq!(next, ScriptCommand::Delay { frames: 5 });
        assert!(interp.is_waiting());
        assert!(interp.signal_done(CommandResult::Void).unwrap().is_none());
        assert!(interp.is_idle());
        // signal_done when idle is a no-op.
        assert!(interp.signal_done(CommandResult::Void).unwrap().is_none());
    }

    #[test]
    fn return_exits_the_storyline_without_calling_later_commands() {
        let mut host = FakeHost::new();
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: "late".into(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Return { span: span() }, text_stmt("late")]);

        assert!(interp.tick().unwrap().is_none());
        assert!(interp.is_idle());
        assert!(interp.host().calls.is_empty());
    }

    #[test]
    fn if_condition_on_sync_query() {
        let mut host = FakeHost::with_sync("getFlag", Value::Bool(true));
        host.enqueue("showText", ScriptCommand::ShowText { text: "A".into() });
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::If {
            condition: Expression::Call {
                callee: "getFlag".into(),
                args: vec![Expression::StringLit("X".into())],
            },
            then_branch: vec![text_stmt("A")],
            else_branch: vec![text_stmt("B")],
            span: span(),
        }]);
        let cmd = interp.tick().unwrap().expect("then branch text");
        assert_eq!(cmd, ScriptCommand::ShowText { text: "A".into() });
    }

    #[test]
    fn if_else_taken_on_false_query() {
        let mut host = FakeHost::with_sync("hasItem", Value::Bool(false));
        host.enqueue("showText", ScriptCommand::ShowText { text: "no".into() });
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::If {
            condition: Expression::Call {
                callee: "hasItem".into(),
                args: vec![Expression::StringLit("POTION".into())],
            },
            then_branch: vec![text_stmt("yes")],
            else_branch: vec![text_stmt("no")],
            span: span(),
        }]);
        let cmd = interp.tick().unwrap().expect("else branch text");
        assert_eq!(cmd, ScriptCommand::ShowText { text: "no".into() });
    }

    #[test]
    fn choice_routes_option_body() {
        let mut host = FakeHost::new();
        host.enqueue(
            "showChoice",
            ScriptCommand::ShowChoice {
                options: vec!["A".into(), "B".into()],
            },
        );
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: "picked B".into(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Choice {
            options: vec![
                crate::ast::ChoiceOption {
                    label: "A".into(),
                    body: vec![text_stmt("picked A")],
                    span: span(),
                },
                crate::ast::ChoiceOption {
                    label: "B".into(),
                    body: vec![text_stmt("picked B")],
                    span: span(),
                },
            ],
            span: span(),
        }]);
        let cmd = interp.tick().unwrap().expect("choice command");
        assert_eq!(
            cmd,
            ScriptCommand::ShowChoice {
                options: vec!["A".into(), "B".into()]
            }
        );
        let next = interp
            .signal_done(CommandResult::Number(1.0))
            .unwrap()
            .expect("option body");
        assert_eq!(
            next,
            ScriptCommand::ShowText {
                text: "picked B".into()
            }
        );
        assert!(interp.signal_done(CommandResult::Void).unwrap().is_none());
    }

    #[test]
    fn out_of_range_choice_hits_last_option() {
        let mut host = FakeHost::new();
        host.enqueue(
            "showChoice",
            ScriptCommand::ShowChoice {
                options: vec!["A".into(), "B".into(), "C".into()],
            },
        );
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: "body2".into(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Choice {
            options: (0..3)
                .map(|i| crate::ast::ChoiceOption {
                    label: format!("{}", i).into(),
                    body: vec![text_stmt(&format!("body{}", i))],
                    span: span(),
                })
                .collect(),
            span: span(),
        }]);
        interp.tick().unwrap();
        let next = interp
            .signal_done(CommandResult::Number(7.0))
            .unwrap()
            .expect("fallback");
        assert_eq!(
            next,
            ScriptCommand::ShowText {
                text: "body2".into()
            }
        );
    }

    #[test]
    fn assignment_binds_awaited_result() {
        let mut host = FakeHost::new();
        host.enqueue(
            "startBattle",
            ScriptCommand::StartBattle {
                trainer_id: "RIVAL".into(),
            },
        );
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: "result: win".into(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[
            StoryStmt::Assign {
                name: "r".into(),
                value: Expression::Call {
                    callee: "startBattle".into(),
                    args: vec![Expression::StringLit("RIVAL".into())],
                },
                span: span(),
            },
            StoryStmt::If {
                condition: Expression::BinaryOp {
                    op: BinOp::Eq,
                    left: Box::new(Expression::Variable("r".into())),
                    right: Box::new(Expression::StringLit("win".into())),
                },
                then_branch: vec![text_stmt("result: win")],
                else_branch: vec![],
                span: span(),
            },
        ]);
        let cmd = interp.tick().unwrap().expect("battle command");
        assert_eq!(
            cmd,
            ScriptCommand::StartBattle {
                trainer_id: "RIVAL".into()
            }
        );
        let next = interp
            .signal_done(CommandResult::Text("win".into()))
            .unwrap()
            .expect("branch");
        assert_eq!(
            next,
            ScriptCommand::ShowText {
                text: "result: win".into()
            }
        );
    }

    #[test]
    fn sync_assignment_binds_immediately() {
        let mut host = FakeHost::with_sync("getMoney", Value::Number(5000.0));
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: "rich".into(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[
            StoryStmt::Assign {
                name: "m".into(),
                value: Expression::Call {
                    callee: "getMoney".into(),
                    args: vec![],
                },
                span: span(),
            },
            StoryStmt::If {
                condition: Expression::BinaryOp {
                    op: BinOp::Gte,
                    left: Box::new(Expression::Variable("m".into())),
                    right: Box::new(Expression::NumberLit(1000.0)),
                },
                then_branch: vec![text_stmt("rich")],
                else_branch: vec![],
                span: span(),
            },
        ]);
        let cmd = interp.tick().unwrap().expect("no suspension");
        assert_eq!(
            cmd,
            ScriptCommand::ShowText {
                text: "rich".into()
            }
        );
    }

    #[test]
    fn hoisted_plain_assignments_visible_in_branches() {
        let mut host = FakeHost::new();
        host.enqueue("placeholder", ScriptCommand::Delay { frames: 0 });
        host.enqueue("showText", ScriptCommand::ShowText { text: "500".into() });
        let mut interp = Interpreter::new(host);
        interp.load_function(&[
            cmd_stmt("placeholder", vec![Expression::NumberLit(1.0)]),
            StoryStmt::Assign {
                name: "gold".into(),
                value: Expression::NumberLit(500.0),
                span: span(),
            },
            StoryStmt::If {
                condition: Expression::Variable("gold".into()),
                then_branch: vec![text_stmt("500")],
                else_branch: vec![],
                span: span(),
            },
        ]);
        // Hoisting puts `gold = 500` first; the placeholder command runs
        // next, then the branch text.
        let cmd = interp.tick().unwrap().expect("placeholder");
        assert_eq!(cmd, ScriptCommand::Delay { frames: 0 });
        let next = interp
            .signal_done(CommandResult::Void)
            .unwrap()
            .expect("branch");
        assert_eq!(next, ScriptCommand::ShowText { text: "500".into() });
    }

    #[test]
    fn speaker_name_prefix_and_localized() {
        let mut host = FakeHost::new();
        host.lang = "zh".into();
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: String::new(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Speaker {
            name: Expression::StringLit("PROF".into()),
            portrait: None,
            texts: vec![crate::ast::LocalizedText::Localized(vec![
                ("en".into(), "Hi".into()),
                ("zh".into(), "你好".into()),
            ])],
            span: span(),
        }]);
        let cmd = interp.tick().unwrap().expect("speaker");
        assert_eq!(
            cmd,
            ScriptCommand::ShowText {
                text: "PROF: 你好".into()
            }
        );
    }

    #[test]
    fn each_iterates_and_rebinds() {
        let host = FakeHost::new();
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Each {
            item_var: "item".into(),
            source: Expression::ArrayLit(vec![
                Expression::StringLit("a".into()),
                Expression::StringLit("b".into()),
            ]),
            body: vec![StoryStmt::Speaker {
                name: Expression::Variable("item".into()),
                portrait: None,
                texts: vec!["x".into()],
                span: span(),
            }],
            span: span(),
        }]);
        let c1 = interp.tick().unwrap().expect("first iteration");
        assert_eq!(
            c1,
            ScriptCommand::ShowText {
                text: "a: x".into()
            }
        );
        let c2 = interp
            .signal_done(CommandResult::Void)
            .unwrap()
            .expect("second iteration");
        assert_eq!(
            c2,
            ScriptCommand::ShowText {
                text: "b: x".into()
            }
        );
        assert!(interp.signal_done(CommandResult::Void).unwrap().is_none());
        assert!(interp.is_idle());
    }

    #[test]
    fn each_with_statements_after_loop() {
        let host = FakeHost::new();
        let mut interp = Interpreter::new(host);
        interp.load_function(&[
            StoryStmt::Each {
                item_var: "item".into(),
                source: Expression::ArrayLit(vec![Expression::StringLit("a".into())]),
                body: vec![text_stmt("in loop")],
                span: span(),
            },
            text_stmt("after"),
        ]);
        let c1 = interp.tick().unwrap().expect("loop body");
        assert_eq!(
            c1,
            ScriptCommand::ShowText {
                text: "in loop".into()
            }
        );
        let c2 = interp
            .signal_done(CommandResult::Void)
            .unwrap()
            .expect("after loop");
        assert_eq!(
            c2,
            ScriptCommand::ShowText {
                text: "after".into()
            }
        );
    }

    #[test]
    fn run_block_is_rejected() {
        let host = FakeHost::new();
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Run {
            js: "let x = 1;".into(),
            span: span(),
        }]);
        let err = interp.tick().unwrap_err();
        assert!(err.contains("unsupported"), "got: {}", err);
        assert_eq!(interp.state(), InterpState::Finished);
    }

    #[test]
    fn js_truthiness_zero_is_falsy() {
        let mut host = FakeHost::with_sync("getMoney", Value::Number(0.0));
        host.enqueue(
            "showText",
            ScriptCommand::ShowText {
                text: "poor".into(),
            },
        );
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::If {
            condition: Expression::Call {
                callee: "getMoney".into(),
                args: vec![],
            },
            then_branch: vec![text_stmt("rich")],
            else_branch: vec![text_stmt("poor")],
            span: span(),
        }]);
        let cmd = interp.tick().unwrap().expect("else branch");
        assert_eq!(
            cmd,
            ScriptCommand::ShowText {
                text: "poor".into()
            }
        );
    }

    #[test]
    fn strict_equality_across_kinds_is_false() {
        assert!(!Value::Number(1.0).strict_eq(&Value::Bool(true)));
        assert!(Value::Number(1.0).strict_eq(&Value::Number(1.0)));
        assert!(!Value::Text("1".into()).strict_eq(&Value::Number(1.0)));
    }

    #[test]
    fn short_circuit_or_returns_operand() {
        let host = FakeHost::with_sync("getMoney", Value::Number(0.0));
        let mut interp = Interpreter::new(host);
        interp.load_function(&[StoryStmt::Assign {
            name: "m".into(),
            value: Expression::BinaryOp {
                op: BinOp::Or,
                left: Box::new(Expression::Call {
                    callee: "getMoney".into(),
                    args: vec![],
                }),
                right: Box::new(Expression::NumberLit(100.0)),
            },
            span: span(),
        }]);
        // The assignment is a plain (non-call) assign → hoisted; the sync
        // call is evaluated during execution. Verify no error and idle.
        assert!(interp.tick().unwrap().is_none());
        assert!(interp.is_idle());
        let calls: Vec<String> = interp.host().calls.iter().map(|(n, _)| n.clone()).collect();
        assert_eq!(calls, vec!["getMoney"]);
    }

    #[test]
    fn cross_storyline_subroutine_call_and_early_return_resume_caller() {
        struct PortraitVarHost {
            portraits: Vec<Option<String>>,
            persistent: HashMap<String, Value>,
        }
        impl ScriptHost for PortraitVarHost {
            fn call(&mut self, name: &str, args: &[Value]) -> Result<HostCall, String> {
                Err(format!("unexpected host call {name}({args:?})"))
            }
            fn get_var(&self, name: &str) -> Option<Value> {
                self.persistent.get(name).cloned()
            }
            fn set_portrait(&mut self, portrait: Option<String>) {
                self.portraits.push(portrait);
            }
        }

        let mut host = PortraitVarHost {
            portraits: Vec::new(),
            persistent: HashMap::default(),
        };
        host.persistent
            .insert("questStep".into(), Value::Number(3.0));
        let mut interp = Interpreter::new(host);

        // Register a subroutine storyline that updates a shared @variables binding,
        // speaks with a portrait, and executes an early `return` before a skipped line.
        interp.register_function(
            "sub_heal",
            vec![
                StoryStmt::Assign {
                    name: "sharedCount".into(),
                    value: Expression::BinaryOp {
                        op: BinOp::Add,
                        left: Box::new(Expression::Variable("sharedCount".into())),
                        right: Box::new(Expression::NumberLit(1.0)),
                    },
                    span: span(),
                },
                StoryStmt::Speaker {
                    name: Expression::StringLit("Aria".into()),
                    portrait: Some(Expression::StringLit("aria_smile".into())),
                    texts: vec!["Step {questStep}, count {sharedCount}".into()],
                    span: span(),
                },
                StoryStmt::Return { span: span() },
                text_stmt("never reached"),
            ],
        );

        let main_stmts = vec![
            cmd_stmt("sub_heal", vec![]),
            StoryStmt::Speaker {
                name: Expression::StringLit("Guide".into()),
                portrait: None,
                texts: vec!["After sub: {sharedCount}, unknown {keepMe}".into()],
                span: span(),
            },
        ];
        let vars = vec![crate::ast::VariableDecl {
            name: "sharedCount".into(),
            value: Expression::NumberLit(10.0),
            span: span(),
        }];
        interp.load_scene_function(&main_stmts, &vars).unwrap();

        let c1 = interp.tick().unwrap().expect("subroutine line");
        assert_eq!(
            c1,
            ScriptCommand::ShowText {
                text: "Aria: Step 3, count 11".into()
            }
        );
        let c2 = interp
            .signal_done(CommandResult::Void)
            .unwrap()
            .expect("caller resumed after subroutine return");
        assert_eq!(
            c2,
            ScriptCommand::ShowText {
                text: "Guide: After sub: 11, unknown {keepMe}".into()
            }
        );
        assert!(interp.signal_done(CommandResult::Void).unwrap().is_none());
        assert_eq!(
            interp.host().portraits,
            vec![Some("aria_smile".to_string()), None]
        );
    }

    #[test]
    fn assign_from_storyline_subroutine_defers_binding_until_callee_returns() {
        let mut interp = Interpreter::new(FakeHost::new());
        // `helper` reads module variable `score` before returning; in JS
        // (`score = await storyline_helper()`), `helper` observes the pre-call
        // value `10`, and only upon return is `score` overwritten with `undefined`.
        interp.register_exported_function(
            "storyline_helper",
            vec![
                StoryStmt::Assign {
                    name: "score".into(),
                    value: Expression::BinaryOp {
                        op: BinOp::Add,
                        left: Box::new(Expression::Variable("score".into())),
                        right: Box::new(Expression::NumberLit(5.0)),
                    },
                    span: span(),
                },
                StoryStmt::Speaker {
                    name: Expression::StringLit("Helper".into()),
                    portrait: None,
                    texts: vec!["saw {score}".into()],
                    span: span(),
                },
            ],
        );

        let main_stmts = vec![
            StoryStmt::Assign {
                name: "score".into(),
                value: Expression::Call {
                    callee: "helper".into(),
                    args: vec![],
                },
                span: span(),
            },
            StoryStmt::Speaker {
                name: Expression::StringLit("Caller".into()),
                portrait: None,
                texts: vec!["after {score}".into()],
                span: span(),
            },
        ];
        let vars = vec![crate::ast::VariableDecl {
            name: "score".into(),
            value: Expression::NumberLit(10.0),
            span: span(),
        }];
        interp.load_scene_function(&main_stmts, &vars).unwrap();

        let c1 = interp.tick().unwrap().expect("helper spoke");
        assert_eq!(
            c1,
            ScriptCommand::ShowText {
                text: "Helper: saw 15".into()
            }
        );
        let c2 = interp
            .signal_done(CommandResult::Void)
            .unwrap()
            .expect("caller resumed");
        assert_eq!(
            c2,
            ScriptCommand::ShowText {
                text: "Caller: after undefined".into()
            }
        );
        assert!(interp.signal_done(CommandResult::Void).unwrap().is_none());
    }

    #[test]
    fn register_function_keeps_authored_storyline_prefix_distinct_from_export_alias() {
        for help_first in [true, false] {
            // 1. Authored AST registration (`register_function` preserves exact authored names):
            let mut ast_interp = Interpreter::new(FakeHost::new());
            let help_body = vec![StoryStmt::Speaker {
                name: Expression::StringLit("Sys".into()),
                portrait: None,
                texts: vec!["ran help".into()],
                span: span(),
            }];
            let prefixed_body = vec![StoryStmt::Speaker {
                name: Expression::StringLit("Sys".into()),
                portrait: None,
                texts: vec!["ran storyline_help".into()],
                span: span(),
            }];
            if help_first {
                ast_interp.register_function("help", help_body.clone());
                ast_interp.register_function("storyline_help", prefixed_body.clone());
            } else {
                ast_interp.register_function("storyline_help", prefixed_body.clone());
                ast_interp.register_function("help", help_body.clone());
            }

            let caller = vec![
                StoryStmt::Command {
                    name: "help".into(),
                    args: vec![],
                    span: span(),
                },
                StoryStmt::Command {
                    name: "storyline_help".into(),
                    args: vec![],
                    span: span(),
                },
            ];
            ast_interp.load_scene_function(&caller, &[]).unwrap();
            assert_eq!(
                ast_interp.tick().unwrap(),
                Some(ScriptCommand::ShowText {
                    text: "Sys: ran help".into()
                }),
                "authored order help_first={help_first}"
            );
            assert_eq!(
                ast_interp.signal_done(CommandResult::Void).unwrap(),
                Some(ScriptCommand::ShowText {
                    text: "Sys: ran storyline_help".into()
                }),
                "authored order help_first={help_first}"
            );
            assert!(ast_interp
                .signal_done(CommandResult::Void)
                .unwrap()
                .is_none());

            // 2. Compiled export registration (`register_exported_function` strips one `storyline_`):
            let mut exp_interp = Interpreter::new(FakeHost::new());
            if help_first {
                assert!(exp_interp.register_exported_function("storyline_help", help_body));
                assert!(exp_interp
                    .register_exported_function("storyline_storyline_help", prefixed_body));
            } else {
                assert!(exp_interp
                    .register_exported_function("storyline_storyline_help", prefixed_body));
                assert!(exp_interp.register_exported_function("storyline_help", help_body));
            }
            assert!(!exp_interp.register_exported_function("TownOnLoad", vec![]));

            exp_interp.load_scene_function(&caller, &[]).unwrap();
            assert_eq!(
                exp_interp.tick().unwrap(),
                Some(ScriptCommand::ShowText {
                    text: "Sys: ran help".into()
                }),
                "export order help_first={help_first}"
            );
            assert_eq!(
                exp_interp.signal_done(CommandResult::Void).unwrap(),
                Some(ScriptCommand::ShowText {
                    text: "Sys: ran storyline_help".into()
                }),
                "export order help_first={help_first}"
            );
            assert!(exp_interp
                .signal_done(CommandResult::Void)
                .unwrap()
                .is_none());
        }

        // When ONLY `@storyline("help")` (`storyline_help`) is registered via
        // `register_exported_function`, calling `storyline_help()` must NOT alias
        // `help` (matching JS/Boa where only authored storyline names are callable).
        let mut only_help = Interpreter::new(FakeHost::new());
        assert!(only_help.register_exported_function(
            "storyline_help",
            vec![StoryStmt::Speaker {
                name: Expression::StringLit("Sys".into()),
                portrait: None,
                texts: vec!["ran help".into()],
                span: span(),
            }],
        ));
        let unaliased_call = vec![StoryStmt::Command {
            name: "storyline_help".into(),
            args: vec![],
            span: span(),
        }];
        only_help.load_scene_function(&unaliased_call, &[]).unwrap();
        let err = only_help
            .tick()
            .expect_err("generated export name storyline_help() must not alias authored help()");
        assert!(err.contains("storyline_help"), "got: {err}");
        assert!(only_help.completed_subroutines().is_empty());
    }

    #[test]
    fn registered_subroutines_survive_interpreter_serialization_round_trip() {
        #[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
        struct SerdeHost;

        impl ScriptHost for SerdeHost {
            fn call(&mut self, name: &str, args: &[Value]) -> Result<HostCall, String> {
                if let Some(cmd) = crate::core_host::dispatch_core_async(name, args)? {
                    return Ok(HostCall::Command(cmd));
                }
                Err(format!(
                    "unexpected host call '{name}' (subroutine was dropped!)"
                ))
            }
        }

        let src = r#"game_scene SubSerde {
  @variables {
    counter = 10
  }

  @storyline("helper_bonus") {
    counter = counter + 5
    @say("Helper") { "Bonus is {counter}!" }
    return
  }

  @storyline("main") {
    @say("Main") { "Suspending before helper..." }
    res = helper_bonus()
    @say("Main") { "Counter after helper is {counter}." }
  }
}
"#;
        let tokens = crate::lexer::Lexer::new(src, "sub_serde.scene")
            .tokenize()
            .unwrap();
        let (doc, errs, _) = crate::parser::parse_and_validate(tokens, src);
        assert!(errs.is_empty(), "parse errors: {errs:?}");
        let Some(crate::ast::Document::Scene(scene)) = doc else {
            panic!("expected GameScene");
        };

        let mut interp = Interpreter::new(SerdeHost);
        interp.register_scene_storylines(&scene.storylines);
        let main_stmts = &scene
            .storylines
            .iter()
            .find(|s| s.name == "main")
            .unwrap()
            .statements;
        let var_decls = scene
            .variables
            .as_ref()
            .map_or(&[][..], |v| v.decls.as_slice());
        interp.load_scene_function(main_stmts, var_decls).unwrap();

        // Advance to the first `@say` suspension BEFORE `helper_bonus()` has been called.
        assert_eq!(
            interp.tick().unwrap(),
            Some(ScriptCommand::ShowText {
                text: "Main: Suspending before helper...".into()
            })
        );

        // Serialize and deserialize the suspended `Interpreter`: registered
        // subroutines (`helper_bonus`) MUST survive and execute on resume!
        let snapshot = serde_json::to_string(&interp).unwrap();
        let mut restored: Interpreter<SerdeHost> = serde_json::from_str(&snapshot).unwrap();

        assert_eq!(
            restored.signal_done(CommandResult::Void).unwrap(),
            Some(ScriptCommand::ShowText {
                text: "Helper: Bonus is 15!".into()
            })
        );
        assert_eq!(
            restored.signal_done(CommandResult::Void).unwrap(),
            Some(ScriptCommand::ShowText {
                text: "Main: Counter after helper is 15.".into()
            })
        );
        assert_eq!(restored.signal_done(CommandResult::Void).unwrap(), None);
        assert_eq!(
            restored.completed_subroutines(),
            &["helper_bonus".to_string()]
        );
    }
}
