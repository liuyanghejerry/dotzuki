//! Scene activation shared by the native and JavaScript backends.
use crate::save::SaveVar;
use crate::LoadedProject;
use dotzuki_engine_dsl::ast::{Expression, GameScene, StoryStmt, VariableDecl};
use dotzuki_engine_dsl::core_host::{
    dispatch_core_async, is_core_function, CORE_ASYNC_FUNCTIONS, CORE_STATEFUL_FUNCTIONS,
};
use dotzuki_engine_dsl::interpreter::{HostCall, Interpreter, ScriptHost, Value};
#[cfg(feature = "script-boa")]
use dotzuki_engine_script::ScriptEngine;
use dotzuki_engine_script::{CommandResult, SceneFlags, ScriptCommand};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct NativeScene<F> {
    functions: BTreeMap<String, F>,
    variables: Vec<VariableDecl>,
}

impl NativeScene<Vec<StoryStmt>> {
    pub(crate) fn from_ast(scene: GameScene) -> Option<Self> {
        let known_storylines: HashSet<String> =
            scene.storylines.iter().map(|s| s.name.clone()).collect();
        let variables = scene.variables.map(|v| v.decls).unwrap_or_default();
        if !variables
            .iter()
            .all(|d| native_expression(&d.value, true, &known_storylines))
        {
            return None;
        }
        let mut functions = BTreeMap::new();
        for story in scene.storylines {
            if !native_block(&story.statements, &known_storylines) {
                return None;
            }
            functions.insert(format!("storyline_{}", story.name), story.statements);
        }
        if let Some(on_load) = scene.on_load {
            if !native_block(&on_load.statements, &known_storylines) {
                return None;
            }
            functions.insert(format!("{}OnLoad", scene.name), on_load.statements);
        }
        Some(Self {
            functions,
            variables,
        })
    }
}

impl<F> NativeScene<F> {
    pub(crate) fn map_functions<T, E>(
        self,
        mut convert: impl FnMut(F) -> Result<T, E>,
    ) -> Result<NativeScene<T>, E> {
        let functions = self
            .functions
            .into_iter()
            .map(|(name, body)| Ok((name, convert(body)?)))
            .collect::<Result<_, E>>()?;
        Ok(NativeScene {
            variables: self.variables,
            functions,
        })
    }

    pub(crate) fn map<T>(self, convert: impl Fn(F) -> T) -> NativeScene<T> {
        let Ok(scene) = self.map_functions(|body| Ok::<_, std::convert::Infallible>(convert(body)));
        scene
    }

    pub(crate) fn function(&self, name: &str) -> Option<&F> {
        self.functions
            .get(name)
            .or_else(|| self.functions.get(&format!("storyline_{name}")))
    }

    pub(crate) fn exact_function(&self, name: &str) -> Option<&F> {
        self.functions.get(name)
    }

    pub(crate) fn has_exact_function(&self, name: &str) -> bool {
        self.functions.contains_key(name)
    }
}

const RUNNER_SYNC_FUNCTIONS: &[&str] = &[
    "hasItem",
    "itemCount",
    "getMoney",
    "inParty",
    "partySize",
    "getVar",
    "getNumVar",
    "getStrVar",
    "isLinkConnected",
];

const RUNNER_ASYNC_FUNCTIONS: &[&str] = &[
    "startBattle",
    "startWildBattle",
    "setWeather",
    "clearWeather",
    "giveItem",
    "takeItem",
    "giveMoney",
    "takeMoney",
    "giveMonster",
    "joinParty",
    "device",
    "leaveParty",
    "setVar",
    "addVar",
    "delVar",
    "equipItem",
    "unequipSlot",
    "openLinkRoom",
    "closeLinkRoom",
    "setPortrait",
    "clearPortrait",
    "setMusicVolume",
    "setSfxVolume",
    "setAmbientTint",
    "clearAmbientTint",
];

fn native_call(name: &str, args: &[Expression], known_storylines: &HashSet<String>) -> bool {
    if known_storylines.contains(name) {
        return true;
    }
    if CORE_ASYNC_FUNCTIONS.contains(&name) {
        // When all arguments are literals, validate them eagerly so mismatched
        // types (e.g. delay("2")) keep their Boa coercion fallback; when an
        // argument is a runtime expression/variable, accept it in the native
        // AST interpreter as long as every argument expression itself is native.
        if let Some(values) = args.iter().map(literal_value).collect::<Option<Vec<_>>>() {
            return dispatch_core_async(name, &values).is_ok();
        }
        return true;
    }
    name != "getPlayerPosition"
        && (is_core_function(name)
            || RUNNER_SYNC_FUNCTIONS.contains(&name)
            || RUNNER_ASYNC_FUNCTIONS.contains(&name))
}

fn literal_value(expr: &Expression) -> Option<Value> {
    Some(match expr {
        Expression::StringLit(s) => Value::Text(s.clone()),
        Expression::Localized(pairs) => Value::Text(pairs.first()?.1.clone()),
        Expression::NumberLit(n) => Value::Number(*n),
        Expression::BoolLit(b) => Value::Bool(*b),
        Expression::ArrayLit(xs) => {
            Value::Array(xs.iter().map(literal_value).collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

fn native_expression(
    expr: &Expression,
    synchronous: bool,
    known_storylines: &HashSet<String>,
) -> bool {
    use Expression::*;
    match expr {
        Call { callee, args } => {
            native_call(callee, args, known_storylines)
                && (!synchronous
                    || (callee != "showRandomText"
                        && !known_storylines.contains(callee.as_str())
                        && (CORE_STATEFUL_FUNCTIONS.contains(&callee.as_str())
                            || RUNNER_SYNC_FUNCTIONS.contains(&callee.as_str()))))
                && args
                    .iter()
                    .all(|e| native_expression(e, true, known_storylines))
        }
        ObjectLit(_) => false,
        ArrayLit(values) => values
            .iter()
            .all(|e| native_expression(e, true, known_storylines)),
        UnaryOp { operand, .. } => native_expression(operand, true, known_storylines),
        BinaryOp { left, right, .. } => {
            native_expression(left, true, known_storylines)
                && native_expression(right, true, known_storylines)
        }
        TernaryOp {
            condition,
            then_expr,
            else_expr,
        } => [condition, then_expr, else_expr]
            .iter()
            .all(|e| native_expression(e, true, known_storylines)),
        StringLit(_) | Localized(_) | NumberLit(_) | BoolLit(_) | Variable(_) => true,
    }
}

fn native_block(body: &[StoryStmt], known_storylines: &HashSet<String>) -> bool {
    body.iter().all(|stmt| match stmt {
        StoryStmt::Run { .. } => false,
        StoryStmt::Speaker { name, portrait, .. } | StoryStmt::Say { name, portrait, .. } => {
            native_expression(name, true, known_storylines)
                && portrait
                    .as_ref()
                    .is_none_or(|p| native_expression(p, true, known_storylines))
        }
        StoryStmt::Assign { value, .. } => native_expression(value, false, known_storylines),
        StoryStmt::Command { name, args, .. } => {
            native_call(name, args, known_storylines)
                && args
                    .iter()
                    .all(|e| native_expression(e, true, known_storylines))
        }
        StoryStmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            native_expression(condition, true, known_storylines)
                && native_block(then_branch, known_storylines)
                && native_block(else_branch, known_storylines)
        }
        StoryStmt::Each { source, body, .. } => {
            native_expression(source, true, known_storylines)
                && native_block(body, known_storylines)
        }
        StoryStmt::Choice { options, .. } => options
            .iter()
            .all(|o| native_block(&o.body, known_storylines)),
        StoryStmt::Return { .. } => true,
    })
}

#[derive(Clone, Default)]
pub(crate) struct SceneQueryState {
    pub money: u32,
    pub inventory: Rc<HashMap<String, u32>>,
    pub party_ids: Rc<Vec<String>>,
    pub vars: Rc<HashMap<String, SaveVar>>,
    pub link_connected: bool,
}

pub(crate) struct RunnerHost {
    flags: SceneFlags,
    lang: String,
    position: (u8, u8),
    rng: dotzuki_engine_script::ScriptRng,
    query: SceneQueryState,
    pending_portrait: Option<String>,
    native_scene: Option<(
        Rc<NativeScene<crate::compiled_scenes::FunctionBody>>,
        std::sync::Arc<dyn crate::ProjectFiles>,
    )>,
}

impl ScriptHost for RunnerHost {
    fn lang(&self) -> &str {
        // Compiled @t literals go through game.t(en, zh).
        if self.lang == "zh" {
            "zh"
        } else {
            "en"
        }
    }

    fn get_var(&self, name: &str) -> Option<Value> {
        match self.query.vars.get(name) {
            Some(SaveVar::Number(n)) => Some(Value::Number(*n)),
            Some(SaveVar::Text(s)) => Some(Value::Text(s.clone())),
            None => None,
        }
    }

    fn set_portrait(&mut self, portrait: Option<String>) {
        self.pending_portrait = portrait;
    }

    fn resolve_function(
        &mut self,
        name: &str,
    ) -> Result<Option<std::borrow::Cow<'_, [StoryStmt]>>, String> {
        let Some((scene, files)) = &self.native_scene else {
            return Ok(None);
        };
        // Resolve strictly against authored `@storyline("<name>")` exports
        // (`storyline_<name>`), matching JS/Boa subroutine dispatch 1:1 so a
        // generated export name like `storyline_help()` never aliases
        // `@storyline("help")` unless `@storyline("storyline_help")` exists.
        let prefixed = format!("storyline_{name}");
        let Some(body) = scene.functions.get(&prefixed) else {
            return Ok(None);
        };
        let stmts = body
            .statements(files.as_ref())
            .map_err(|e| format!("subroutine {name}: {e}"))?;
        Ok(Some(std::borrow::Cow::Borrowed(stmts)))
    }

    fn call(&mut self, name: &str, args: &[Value]) -> Result<HostCall, String> {
        if let Some(command) = dispatch_core_async(name, args)? {
            return Ok(HostCall::Command(command));
        }
        let first = || args.first().map(Value::to_text).unwrap_or_default();
        let value = match name {
            "showRandomText" => {
                let options = match args {
                    [Value::Array(values)] => values.as_slice(),
                    _ => args,
                };
                let text = self
                    .rng
                    .choose_index(options.len())
                    .map(|i| options[i].to_text())
                    .unwrap_or_default();
                return Ok(HostCall::Command(ScriptCommand::ShowText { text }));
            }
            "lang" => Value::Text(self.lang.clone()),
            "t" => args
                .get(usize::from(self.lang == "zh"))
                .map(|v| Value::Text(v.to_text()))
                .unwrap_or_else(|| Value::Text("undefined".into())),
            "getPlayerX" => Value::Number(f64::from(self.position.0)),
            "getPlayerY" => Value::Number(f64::from(self.position.1)),
            "getFlag" | "setFlag" | "resetFlag" => {
                let flag = args.first().unwrap_or(&Value::Undefined).to_text();
                if name == "getFlag" {
                    Value::Bool(self.flags.get(&flag))
                } else {
                    self.flags.set(flag, name == "setFlag");
                    Value::Undefined
                }
            }
            "hasItem" => {
                let id = first();
                let need = args
                    .get(1)
                    .map_or(1u32, |v| v.to_number().max(0.0) as u32)
                    .max(1);
                Value::Bool(self.query.inventory.get(&id).copied().unwrap_or(0) >= need)
            }
            "itemCount" => {
                let id = first();
                Value::Number(f64::from(
                    self.query.inventory.get(&id).copied().unwrap_or(0),
                ))
            }
            "getMoney" => Value::Number(f64::from(self.query.money)),
            "inParty" => {
                let id = first();
                Value::Bool(self.query.party_ids.iter().any(|m| m == &id))
            }
            "partySize" => Value::Number(self.query.party_ids.len() as f64),
            "getVar" => {
                let key = first();
                match self.query.vars.get(&key) {
                    Some(SaveVar::Number(n)) => Value::Number(*n),
                    Some(SaveVar::Text(s)) => Value::Text(s.clone()),
                    None => args.get(1).cloned().unwrap_or(Value::Undefined),
                }
            }
            "getNumVar" => {
                let key = first();
                let default = args.get(1).map_or(0.0, Value::to_number);
                let val = self
                    .query
                    .vars
                    .get(&key)
                    .and_then(SaveVar::as_number)
                    .unwrap_or(default);
                Value::Number(val)
            }
            "getStrVar" => {
                let key = first();
                let default = args.get(1).map(Value::to_text).unwrap_or_default();
                let val = self
                    .query
                    .vars
                    .get(&key)
                    .and_then(SaveVar::as_text)
                    .map(str::to_owned)
                    .unwrap_or(default);
                Value::Text(val)
            }
            "isLinkConnected" => Value::Bool(self.query.link_connected),
            _ => {
                let cmd = match name {
                    "startBattle" => ScriptCommand::StartBattle {
                        trainer_id: first(),
                    },
                    "startWildBattle" => ScriptCommand::StartWildBattle {
                        species: first(),
                        level: args
                            .get(1)
                            .map_or(0, |v| v.to_number().clamp(0.0, 255.0) as u8),
                    },
                    "setWeather" => ScriptCommand::SetWeather {
                        weather: Some(first()),
                    },
                    "clearWeather" => ScriptCommand::SetWeather { weather: None },
                    "giveItem" => ScriptCommand::GiveItem {
                        item_id: first(),
                        quantity: args
                            .get(1)
                            .map_or(1, |v| v.to_number().clamp(0.0, 255.0) as u8),
                    },
                    "takeItem" => ScriptCommand::TakeItem {
                        item_id: first(),
                        quantity: args
                            .get(1)
                            .map_or(1, |v| v.to_number().clamp(0.0, 255.0) as u8),
                    },
                    "giveMoney" => ScriptCommand::GiveMoney {
                        amount: args
                            .first()
                            .map_or(0, |v| v.to_number().clamp(0.0, u32::MAX as f64) as u32),
                    },
                    "takeMoney" => ScriptCommand::TakeMoney {
                        amount: args
                            .first()
                            .map_or(0, |v| v.to_number().clamp(0.0, u32::MAX as f64) as u32),
                    },
                    "giveMonster" | "joinParty" => ScriptCommand::GiveMonster {
                        species: first(),
                        level: args
                            .get(1)
                            .map_or(0, |v| v.to_number().clamp(0.0, 255.0) as u8),
                    },
                    "device" => ScriptCommand::Custom {
                        name: "device".into(),
                        args: vec![serde_json::Value::String(first())],
                    },
                    "leaveParty" => ScriptCommand::Custom {
                        name: "leaveParty".to_string(),
                        args: vec![serde_json::Value::String(first())],
                    },
                    "setVar" => {
                        let key = first();
                        let val = match args.get(1) {
                            Some(Value::Number(n)) => serde_json::json!(*n),
                            Some(Value::Bool(b)) => serde_json::json!(if *b { 1.0 } else { 0.0 }),
                            Some(other) => serde_json::Value::String(other.to_text()),
                            None => serde_json::Value::String(String::new()),
                        };
                        ScriptCommand::Custom {
                            name: "setVar".to_string(),
                            args: vec![serde_json::Value::String(key), val],
                        }
                    }
                    "addVar" => {
                        let key = first();
                        let delta = args.get(1).map_or(1.0, Value::to_number);
                        ScriptCommand::Custom {
                            name: "addVar".to_string(),
                            args: vec![serde_json::Value::String(key), serde_json::json!(delta)],
                        }
                    }
                    "delVar" => ScriptCommand::Custom {
                        name: "delVar".to_string(),
                        args: vec![serde_json::Value::String(first())],
                    },
                    "equipItem" => ScriptCommand::Custom {
                        name: "equipItem".to_string(),
                        args: vec![
                            serde_json::Value::String(first()),
                            serde_json::Value::String(
                                args.get(1).map(Value::to_text).unwrap_or_default(),
                            ),
                        ],
                    },
                    "unequipSlot" => ScriptCommand::Custom {
                        name: "unequipSlot".to_string(),
                        args: vec![
                            serde_json::Value::String(first()),
                            serde_json::Value::String(
                                args.get(1).map(Value::to_text).unwrap_or_default(),
                            ),
                        ],
                    },
                    "openLinkRoom" => ScriptCommand::Custom {
                        name: "openLinkRoom".to_string(),
                        args: vec![serde_json::Value::String(first())],
                    },
                    "closeLinkRoom" => ScriptCommand::Custom {
                        name: "closeLinkRoom".to_string(),
                        args: Vec::new(),
                    },
                    "setPortrait" => ScriptCommand::Custom {
                        name: "setPortrait".to_string(),
                        args: vec![serde_json::Value::String(first())],
                    },
                    "clearPortrait" => ScriptCommand::Custom {
                        name: "setPortrait".to_string(),
                        args: vec![serde_json::Value::String(String::new())],
                    },
                    "setMusicVolume" => ScriptCommand::Custom {
                        name: "setMusicVolume".to_string(),
                        args: vec![serde_json::json!(args
                            .first()
                            .map_or(1.0, Value::to_number))],
                    },
                    "setSfxVolume" => ScriptCommand::Custom {
                        name: "setSfxVolume".to_string(),
                        args: vec![serde_json::json!(args
                            .first()
                            .map_or(1.0, Value::to_number))],
                    },
                    "setAmbientTint" => ScriptCommand::Custom {
                        name: "setAmbientTint".to_string(),
                        args: args
                            .iter()
                            .map(|v| match v {
                                Value::Number(n) => serde_json::json!(*n),
                                other => serde_json::Value::String(other.to_text()),
                            })
                            .collect(),
                    },
                    "clearAmbientTint" => ScriptCommand::Custom {
                        name: "clearAmbientTint".to_string(),
                        args: Vec::new(),
                    },
                    _ => return Err(format!("unknown runner call {name}")),
                };
                return Ok(HostCall::Command(cmd));
            }
        };
        Ok(HostCall::Value(value))
    }
}

pub(crate) enum SceneVm {
    Native(Box<Interpreter<RunnerHost>>),
    #[cfg(feature = "script-boa")]
    Boa(Box<ScriptEngine>),
}

impl SceneVm {
    #[allow(dead_code)]
    pub(crate) fn start(
        project: &LoadedProject,
        scene: &str,
        function: &str,
        flags: &Rc<HashMap<String, bool>>,
        lang: &str,
        position: (u8, u8),
    ) -> Result<(Self, Option<ScriptCommand>), String> {
        Self::start_with_state(
            project,
            scene,
            function,
            flags,
            lang,
            position,
            SceneQueryState::default(),
        )
    }

    pub(crate) fn start_with_state(
        project: &LoadedProject,
        scene: &str,
        function: &str,
        flags: &Rc<HashMap<String, bool>>,
        lang: &str,
        position: (u8, u8),
        query: SceneQueryState,
    ) -> Result<(Self, Option<ScriptCommand>), String> {
        Self::start_with_state_inner(
            project, scene, function, false, flags, lang, position, query,
        )
    }

    pub(crate) fn start_exact_with_state(
        project: &LoadedProject,
        scene: &str,
        function: &str,
        flags: &Rc<HashMap<String, bool>>,
        lang: &str,
        position: (u8, u8),
        query: SceneQueryState,
    ) -> Result<(Self, Option<ScriptCommand>), String> {
        Self::start_with_state_inner(project, scene, function, true, flags, lang, position, query)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_with_state_inner(
        project: &LoadedProject,
        scene: &str,
        function: &str,
        exact_export: bool,
        flags: &Rc<HashMap<String, bool>>,
        lang: &str,
        position: (u8, u8),
        query: SceneQueryState,
    ) -> Result<(Self, Option<ScriptCommand>), String> {
        if let Some(native) = project.native_scenes.get(scene) {
            let body = if exact_export {
                native.exact_function(function)
            } else {
                native.function(function)
            }
            .ok_or_else(|| format!("missing function {function}"))?;
            let body = body
                .statements(project.files().as_ref())
                .map_err(|e| format!("{scene}::{function}: {e}"))?;
            let host = RunnerHost {
                flags: SceneFlags::from_snapshot(Rc::clone(flags)),
                lang: lang.to_owned(),
                position,
                rng: Default::default(),
                query,
                pending_portrait: None,
                native_scene: Some((Rc::clone(native), std::sync::Arc::clone(project.files()))),
            };
            let mut vm = Interpreter::new(host);
            vm.load_scene_function(body, &native.variables)?;
            let cmd = vm.tick()?;
            return Ok((Self::Native(Box::new(vm)), cmd));
        }
        #[cfg(not(feature = "script-boa"))]
        {
            Err(format!("missing scene {scene}"))
        }
        #[cfg(feature = "script-boa")]
        {
            let js = project
                .scene_js(scene)
                .ok_or_else(|| format!("missing scene {scene}"))?;
            let mut vm = boa_engine();
            vm.set_flag_snapshot(Rc::clone(flags));
            vm.set_lang(lang);
            vm.set_player_position(position.0, position.1);
            vm.seed_number("__money", f64::from(query.money));
            vm.seed_number("__party_size", query.party_ids.len() as f64);
            vm.seed_number(
                "__link_connected",
                if query.link_connected { 1.0 } else { 0.0 },
            );
            vm.seed_set("__party", &query.party_ids);
            for (id, count) in query.inventory.as_ref() {
                vm.seed_number(&format!("__item:{id}"), f64::from(*count));
            }
            for (k, v) in query.vars.as_ref() {
                match v {
                    SaveVar::Number(n) => {
                        vm.seed_text(&format!("__var_k:{k}"), "n");
                        vm.seed_number(&format!("__var_n:{k}"), *n);
                    }
                    SaveVar::Text(s) => {
                        vm.seed_text(&format!("__var_k:{k}"), "s");
                        vm.seed_text(&format!("__var_s:{k}"), s);
                    }
                }
            }
            vm.load_script(js).map_err(|e| e.to_string())?;
            if !vm.has_function(function) {
                return Err(format!("missing function {function}"));
            }
            let cmd = vm
                .call_function_no_args(function)
                .map_err(|e| e.to_string())?;
            Ok((Self::Boa(Box::new(vm)), cmd))
        }
    }

    pub(crate) fn signal_done(
        &mut self,
        result: CommandResult,
    ) -> Result<Option<ScriptCommand>, String> {
        match self {
            Self::Native(vm) => vm.signal_done(result),
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.signal_done(result).map_err(|e| e.to_string()),
        }
    }

    pub(crate) fn had_error(&self) -> bool {
        match self {
            Self::Native(_) => false,
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.last_call_rejected(),
        }
    }

    pub(crate) fn get_flag(&self, flag: &str) -> bool {
        match self {
            Self::Native(vm) => vm.host().flags.get(flag),
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.get_flag(flag),
        }
    }

    pub(crate) fn set_flag(&mut self, flag: &str, value: bool) {
        match self {
            Self::Native(vm) => {
                vm.host_mut().flags.set(flag.to_owned(), value);
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.set_flag(flag, value),
        }
    }

    pub(crate) fn set_item_count(&mut self, id: &str, count: u32) {
        match self {
            Self::Native(vm) => {
                let inv = Rc::make_mut(&mut vm.host_mut().query.inventory);
                if count == 0 {
                    inv.remove(id);
                } else {
                    inv.insert(id.to_owned(), count);
                }
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.seed_number(&format!("__item:{id}"), f64::from(count)),
        }
    }

    pub(crate) fn set_money(&mut self, money: u32) {
        match self {
            Self::Native(vm) => vm.host_mut().query.money = money,
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.seed_number("__money", f64::from(money)),
        }
    }

    pub(crate) fn set_party(&mut self, party_ids: &[String]) {
        match self {
            Self::Native(vm) => vm.host_mut().query.party_ids = Rc::new(party_ids.to_vec()),
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => {
                vm.seed_number("__party_size", party_ids.len() as f64);
                vm.seed_set("__party", party_ids);
            }
        }
    }

    pub(crate) fn set_var(&mut self, key: &str, value: &SaveVar) {
        match self {
            Self::Native(vm) => {
                Rc::make_mut(&mut vm.host_mut().query.vars).insert(key.to_owned(), value.clone());
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => match value {
                SaveVar::Number(n) => {
                    vm.seed_text(&format!("__var_k:{key}"), "n");
                    vm.seed_number(&format!("__var_n:{key}"), *n);
                }
                SaveVar::Text(s) => {
                    vm.seed_text(&format!("__var_k:{key}"), "s");
                    vm.seed_text(&format!("__var_s:{key}"), s);
                }
            },
        }
    }

    pub(crate) fn del_var(&mut self, key: &str) {
        match self {
            Self::Native(vm) => {
                Rc::make_mut(&mut vm.host_mut().query.vars).remove(key);
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => {
                vm.seed_text(&format!("__var_k:{key}"), "");
            }
        }
    }

    pub(crate) fn set_lang(&mut self, lang: &str) {
        match self {
            Self::Native(vm) => vm.host_mut().lang = lang.to_owned(),
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.set_lang(lang),
        }
    }

    pub(crate) fn set_link_connected(&mut self, connected: bool) {
        match self {
            Self::Native(vm) => vm.host_mut().query.link_connected = connected,
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => vm.seed_number("__link_connected", if connected { 1.0 } else { 0.0 }),
        }
    }

    pub(crate) fn take_portrait(&mut self) -> Option<String> {
        match self {
            Self::Native(vm) => vm.host_mut().pending_portrait.take(),
            #[cfg(feature = "script-boa")]
            Self::Boa(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn into_flag_changes(self) -> HashMap<String, bool> {
        self.into_completion_state().0
    }

    pub(crate) fn into_completion_state(self) -> (HashMap<String, bool>, Vec<String>) {
        match self {
            Self::Native(mut vm) => {
                let subs = vm.take_completed_subroutines();
                let flags = std::mem::take(&mut vm.host_mut().flags).into_changes();
                (flags, subs)
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(mut vm) => {
                let subs = vm.take_completed_storylines();
                let flags = vm.into_flag_changes();
                (flags, subs)
            }
        }
    }

    pub(crate) fn overlay_live_flags(&self, out: &mut HashMap<String, bool>) {
        match self {
            Self::Native(vm) => {
                for (k, v) in vm.host().flags.changes() {
                    out.insert(k.clone(), *v);
                }
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => {
                out.extend(vm.get_all_flags());
            }
        }
    }

    pub(crate) fn overlay_live_completed_storylines(
        &self,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        match self {
            Self::Native(vm) => {
                for name in vm.completed_subroutines() {
                    out.insert(name.clone());
                }
            }
            #[cfg(feature = "script-boa")]
            Self::Boa(vm) => {
                for name in vm.completed_storylines() {
                    out.insert(name);
                }
            }
        }
    }
}

#[cfg(feature = "script-boa")]
fn boa_engine() -> ScriptEngine {
    let mut engine = ScriptEngine::new();
    engine.register_async_fn("startBattle", |args, ctx| {
        let trainer_id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::StartBattle { trainer_id })
    });
    engine.register_async_fn("startWildBattle", |args, ctx| {
        let species = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let level = match args.get(1) {
            Some(v) => v.to_number(ctx)?.clamp(0.0, 255.0) as u8,
            None => 0,
        };
        Ok(ScriptCommand::StartWildBattle { species, level })
    });
    // Weather is runner-local too (the wuxia pattern): `setWeather(id)`
    // arms a `kind: Weather` rules.ron record for the NEXT battle,
    // `clearWeather()` cancels a previously armed one.
    engine.register_async_fn("setWeather", |args, ctx| {
        let weather = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::SetWeather {
            weather: Some(weather),
        })
    });
    engine.register_async_fn("clearWeather", |_args, _ctx| {
        Ok(ScriptCommand::SetWeather { weather: None })
    });
    engine.register_async_fn("giveItem", |args, ctx| {
        let item_id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let quantity = match args.get(1) {
            Some(v) => v.to_number(ctx)?.clamp(0.0, 255.0) as u8,
            None => 1,
        };
        Ok(ScriptCommand::GiveItem { item_id, quantity })
    });
    engine.register_async_fn("takeItem", |args, ctx| {
        let item_id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let quantity = match args.get(1) {
            Some(v) => v.to_number(ctx)?.clamp(0.0, 255.0) as u8,
            None => 1,
        };
        Ok(ScriptCommand::TakeItem { item_id, quantity })
    });
    engine.register_async_fn("giveMoney", |args, ctx| {
        let amount = match args.first() {
            Some(v) => v.to_number(ctx)?.clamp(0.0, u32::MAX as f64) as u32,
            None => 0,
        };
        Ok(ScriptCommand::GiveMoney { amount })
    });
    engine.register_async_fn("takeMoney", |args, ctx| {
        let amount = match args.first() {
            Some(v) => v.to_number(ctx)?.clamp(0.0, u32::MAX as f64) as u32,
            None => 0,
        };
        Ok(ScriptCommand::TakeMoney { amount })
    });
    for verb in ["giveMonster", "joinParty"] {
        engine.register_async_fn(verb, |args, ctx| {
            let species = match args.first() {
                Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
                None => String::new(),
            };
            let level = match args.get(1) {
                Some(v) => v.to_number(ctx)?.clamp(0.0, 255.0) as u8,
                None => 0,
            };
            Ok(ScriptCommand::GiveMonster { species, level })
        });
    }
    engine.register_async_fn("leaveParty", |args, ctx| {
        let id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "leaveParty".to_string(),
            args: vec![serde_json::Value::String(id)],
        })
    });
    engine.register_sync_fn("hasItem", |args, ctx, view| {
        let id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let need = match args.get(1) {
            Some(v) => (v.to_number(ctx)?.max(0.0) as u32).max(1),
            None => 1,
        };
        let have = view.number(&format!("__item:{id}")) as u32;
        Ok((have >= need).into())
    });
    engine.register_sync_fn("itemCount", |args, ctx, view| {
        let id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(view.number(&format!("__item:{id}")).into())
    });
    engine.register_sync_fn("getMoney", |_args, _ctx, view| {
        Ok(view.number("__money").into())
    });
    engine.register_sync_fn("inParty", |args, ctx, view| {
        let id = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(view.set_contains("__party", &id).into())
    });
    engine.register_sync_fn("partySize", |_args, _ctx, view| {
        Ok(view.number("__party_size").into())
    });
    engine.register_async_fn("setVar", |args, ctx| {
        let key = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let val = match args.get(1) {
            Some(v) if v.is_number() => serde_json::json!(v.to_number(ctx)?),
            Some(v) if v.is_boolean() => {
                serde_json::json!(if v.to_boolean() { 1.0 } else { 0.0 })
            }
            Some(v) => serde_json::Value::String(v.to_string(ctx)?.to_std_string_lossy()),
            None => serde_json::Value::String(String::new()),
        };
        Ok(ScriptCommand::Custom {
            name: "setVar".to_string(),
            args: vec![serde_json::Value::String(key), val],
        })
    });
    engine.register_async_fn("addVar", |args, ctx| {
        let key = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let delta = match args.get(1) {
            Some(v) => v.to_number(ctx)?,
            None => 1.0,
        };
        Ok(ScriptCommand::Custom {
            name: "addVar".to_string(),
            args: vec![serde_json::Value::String(key), serde_json::json!(delta)],
        })
    });
    engine.register_async_fn("delVar", |args, ctx| {
        let key = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "delVar".to_string(),
            args: vec![serde_json::Value::String(key)],
        })
    });
    engine.register_async_fn("equipItem", |args, ctx| {
        let member = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let item = match args.get(1) {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "equipItem".to_string(),
            args: vec![
                serde_json::Value::String(member),
                serde_json::Value::String(item),
            ],
        })
    });
    engine.register_async_fn("unequipSlot", |args, ctx| {
        let member = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let slot = match args.get(1) {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "unequipSlot".to_string(),
            args: vec![
                serde_json::Value::String(member),
                serde_json::Value::String(slot),
            ],
        })
    });
    engine.register_async_fn("device", |args, ctx| {
        let action = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "device".into(),
            args: vec![serde_json::Value::String(action)],
        })
    });
    engine.register_async_fn("openLinkRoom", |args, ctx| {
        let room = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "openLinkRoom".to_string(),
            args: vec![serde_json::Value::String(room)],
        })
    });
    engine.register_async_fn("closeLinkRoom", |_args, _ctx| {
        Ok(ScriptCommand::Custom {
            name: "closeLinkRoom".to_string(),
            args: Vec::new(),
        })
    });
    engine.register_async_fn("setPortrait", |args, ctx| {
        let p = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        Ok(ScriptCommand::Custom {
            name: "setPortrait".to_string(),
            args: vec![serde_json::Value::String(p)],
        })
    });
    engine.register_async_fn("clearPortrait", |_args, _ctx| {
        Ok(ScriptCommand::Custom {
            name: "setPortrait".to_string(),
            args: vec![serde_json::Value::String(String::new())],
        })
    });
    engine.register_async_fn("setMusicVolume", |args, ctx| {
        let vol = match args.first() {
            Some(v) => v.to_number(ctx)?,
            None => 1.0,
        };
        Ok(ScriptCommand::Custom {
            name: "setMusicVolume".to_string(),
            args: vec![serde_json::json!(vol)],
        })
    });
    engine.register_async_fn("setSfxVolume", |args, ctx| {
        let vol = match args.first() {
            Some(v) => v.to_number(ctx)?,
            None => 1.0,
        };
        Ok(ScriptCommand::Custom {
            name: "setSfxVolume".to_string(),
            args: vec![serde_json::json!(vol)],
        })
    });
    engine.register_async_fn("setAmbientTint", |args, ctx| {
        let mut json_args = Vec::with_capacity(args.len());
        for v in args {
            if v.is_number() {
                json_args.push(serde_json::json!(v.to_number(ctx)?));
            } else {
                json_args.push(serde_json::Value::String(
                    v.to_string(ctx)?.to_std_string_lossy(),
                ));
            }
        }
        Ok(ScriptCommand::Custom {
            name: "setAmbientTint".to_string(),
            args: json_args,
        })
    });
    engine.register_async_fn("clearAmbientTint", |_args, _ctx| {
        Ok(ScriptCommand::Custom {
            name: "clearAmbientTint".to_string(),
            args: Vec::new(),
        })
    });
    engine.register_sync_fn("isLinkConnected", |_args, _ctx, view| {
        Ok((view.number("__link_connected") > 0.5).into())
    });
    engine.register_sync_fn("getVar", |args, ctx, view| {
        let key = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        match view.text(&format!("__var_k:{key}")).as_str() {
            "n" => Ok(view.number(&format!("__var_n:{key}")).into()),
            "s" => Ok(dotzuki_engine_script::JsValue::from(
                dotzuki_engine_script::JsString::from(
                    view.text(&format!("__var_s:{key}")).as_str(),
                ),
            )),
            _ => Ok(args
                .get(1)
                .cloned()
                .unwrap_or(dotzuki_engine_script::JsValue::undefined())),
        }
    });
    engine.register_sync_fn("getNumVar", |args, ctx, view| {
        let key = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        let default = match args.get(1) {
            Some(v) => v.to_number(ctx)?,
            None => 0.0,
        };
        if view.text(&format!("__var_k:{key}")) == "n" {
            Ok(view.number(&format!("__var_n:{key}")).into())
        } else {
            Ok(default.into())
        }
    });
    engine.register_sync_fn("getStrVar", |args, ctx, view| {
        let key = match args.first() {
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
            None => String::new(),
        };
        if view.text(&format!("__var_k:{key}")) == "s" {
            Ok(dotzuki_engine_script::JsValue::from(
                dotzuki_engine_script::JsString::from(
                    view.text(&format!("__var_s:{key}")).as_str(),
                ),
            ))
        } else {
            let default = match args.get(1) {
                Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
                None => String::new(),
            };
            Ok(dotzuki_engine_script::JsValue::from(
                dotzuki_engine_script::JsString::from(default.as_str()),
            ))
        }
    });
    engine
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryFiles;
    use std::sync::Arc;

    fn project(source: &str) -> LoadedProject {
        let files = MemoryFiles::new(HashMap::from([
            (
                ".dotzuki-editor.json".into(),
                br#"{"name":"Scene test","dataRoot":"data","activities":[]}"#.to_vec(),
            ),
            (
                "assets/scenes/test.scene".into(),
                source.as_bytes().to_vec(),
            ),
        ]));
        LoadedProject::load_with_files(Arc::new(files)).unwrap()
    }

    const STORY: &str = r#"game_scene Test {
    @variables { guide = "Ada" }
    @storylines {
        @speaker(guide) { @t("Ready?", "准备好了吗？") }
        @choice {
            @option(@t("Fight","战斗")) {
                @if (getFlag("joined") && getPlayerX() == 7) {
                    result = startBattle("boss")
                }
            }
            @option("Exit") { return }
        }
        @if (result == "win") {
            @command("setFlag","won")
            @command("setWeather","rain")
            @command("startWildBattle","fish",3)
            @command("clearWeather")
            @speaker("") { @t("Victory","胜利") }
        }
    }
}"#;

    #[test]
    fn enabled_backends_resume_the_same_dialogue_choice_and_battle() {
        #[cfg(feature = "script-boa")]
        let raw = STORY.replace(
            "return",
            r#"@if (true) { @run { game.setFlag("raw"); } } return"#,
        );
        let flags = Rc::new(HashMap::from([("joined".into(), true)]));
        for (source, is_native) in [
            (STORY, true),
            #[cfg(feature = "script-boa")]
            (raw.as_str(), false),
        ] {
            let project = project(source);
            let (mut vm, command) =
                SceneVm::start(&project, "Test", "main", &flags, "zh", (7, 8)).unwrap();
            assert_eq!(matches!(vm, SceneVm::Native(_)), is_native);
            assert_eq!(
                command,
                Some(ScriptCommand::ShowText {
                    text: "Ada: 准备好了吗？".into()
                })
            );
            assert_eq!(
                vm.signal_done(CommandResult::Void).unwrap(),
                Some(ScriptCommand::ShowChoice {
                    options: vec!["战斗".into(), "Exit".into()]
                })
            );
            assert_eq!(
                vm.signal_done(CommandResult::Number(0.0)).unwrap(),
                Some(ScriptCommand::StartBattle {
                    trainer_id: "boss".into()
                })
            );
            assert_eq!(
                vm.signal_done(CommandResult::Text("win".into())).unwrap(),
                Some(ScriptCommand::SetWeather {
                    weather: Some("rain".into())
                })
            );
            assert_eq!(
                vm.signal_done(CommandResult::Void).unwrap(),
                Some(ScriptCommand::StartWildBattle {
                    species: "fish".into(),
                    level: 3
                })
            );
            assert_eq!(
                vm.signal_done(CommandResult::Text("run".into())).unwrap(),
                Some(ScriptCommand::SetWeather { weather: None })
            );
            assert_eq!(
                vm.signal_done(CommandResult::Void).unwrap(),
                Some(ScriptCommand::ShowText {
                    text: "胜利".into()
                })
            );
            assert_eq!(vm.signal_done(CommandResult::Void).unwrap(), None);
            assert_eq!(
                vm.into_flag_changes(),
                HashMap::from([("won".into(), true)])
            );
            // Execute the other nested choice in the JavaScript scene as well.
            if !is_native {
                let (mut vm, _) =
                    SceneVm::start(&project, "Test", "storyline_main", &flags, "en", (0, 0))
                        .unwrap();
                vm.signal_done(CommandResult::Void).unwrap();
                assert_eq!(vm.signal_done(CommandResult::Number(1.0)).unwrap(), None);
                assert_eq!(vm.into_flag_changes().get("raw"), Some(&true));
            }
        }
    }

    #[test]
    fn scene_load_export_takes_precedence_over_a_storyline_with_the_same_name() {
        let story = r#"game_scene Test {
    @load { @speaker("") { "Loading." } }
    @storyline("TestOnLoad") { @speaker("") { "Talking." } }
}"#;
        for (name, expected) in [
            ("TestOnLoad", "Loading."),
            ("storyline_TestOnLoad", "Talking."),
        ] {
            let project = project(story);
            let (vm, cmd) =
                SceneVm::start(&project, "Test", name, &Rc::default(), "en", (0, 0)).unwrap();
            assert!(matches!(vm, SceneVm::Native(_)));
            assert_eq!(
                cmd,
                Some(ScriptCommand::ShowText {
                    text: expected.into()
                })
            );
        }
    }

    #[cfg(feature = "script-boa")]
    #[test]
    fn random_text_draws_the_same_stream_for_arrays_and_variadic_arguments() {
        let story = r#"game_scene Test {
    @storylines {
        @command("showRandomText")
        @command("showRandomText",["x","y","z"])
        @command("showRandomText","x","y","z")
        @command("showRandomText",[["nested",3]])
    }
}"#;
        let boa = story.replace("@storylines {", "@storylines { @run { }");
        let run = |source: &str, is_native: bool| {
            let project = project(source);
            let (mut vm, first) =
                SceneVm::start(&project, "Test", "main", &Rc::default(), "en", (0, 0)).unwrap();
            assert_eq!(matches!(vm, SceneVm::Native(_)), is_native);
            let mut commands = vec![first.unwrap()];
            while let Some(cmd) = vm.signal_done(CommandResult::Void).unwrap() {
                commands.push(cmd);
            }
            commands
        };
        let commands = run(story, true);
        assert_eq!(commands.len(), 4);
        assert_eq!(
            commands[3],
            ScriptCommand::ShowText {
                text: "nested,3".into()
            }
        );
        assert_eq!(commands, run(&boa, false));
    }

    #[cfg(feature = "script-boa")]
    #[test]
    fn inputs_that_require_javascript_coercion_keep_their_behavior() {
        let project = project(r#"game_scene Test { @storylines { @command("delay","2") } }"#);
        let (vm, cmd) =
            SceneVm::start(&project, "Test", "main", &Rc::default(), "en", (0, 0)).unwrap();
        assert!(matches!(vm, SceneVm::Boa(_)));
        assert_eq!(cmd, Some(ScriptCommand::Delay { frames: 2 }));
    }

    #[test]
    fn enabled_backends_drop_the_snapshot_and_return_only_final_changes() {
        let story = r#"game_scene Test { @storylines { @speaker("") { "Wait" } } }"#;
        for source in [
            story.to_string(),
            #[cfg(feature = "script-boa")]
            story.replace("@speaker", "@run { } @speaker"),
        ] {
            let project = project(&source);
            let flags = Rc::new(HashMap::from([
                ("initial".into(), true),
                ("old".into(), true),
            ]));
            let (mut vm, _) =
                SceneVm::start(&project, "Test", "main", &flags, "en", (0, 0)).unwrap();
            vm.set_flag("initial", false);
            vm.set_flag("initial", true);
            vm.set_flag("old", false);
            vm.set_flag("explicit_false", false);
            assert_eq!(vm.signal_done(CommandResult::Void).unwrap(), None);
            let delta = vm.into_flag_changes();
            assert_eq!(
                delta,
                HashMap::from([("old".into(), false), ("explicit_false".into(), false)])
            );
            assert_eq!(Rc::strong_count(&flags), 1);
        }
    }

    #[cfg(feature = "script-boa")]
    #[test]
    fn boa_flag_snapshot_is_released_when_a_scene_is_abandoned() {
        let mut vm = ScriptEngine::new();
        let flags = Rc::new(HashMap::from([("known".into(), true)]));
        vm.set_flag_snapshot(Rc::clone(&flags));
        vm.seed_flags(&HashMap::from([("more".into(), true)]));
        vm.set_flag("known", false);
        assert!(vm.get_flag("more"));
        assert_eq!(
            vm.get_all_flags(),
            HashMap::from([("known".into(), false), ("more".into(), true)])
        );
        drop(vm);
        assert_eq!(Rc::strong_count(&flags), 1);
    }

    #[test]
    fn native_subroutine_lookup_rejects_generated_export_aliases_matching_boa() {
        let proj = project(
            r#"game_scene Test {
  @load {
    setFlag("ONLOAD_RAN")
  }
  @storyline("help") {
    setFlag("HELP_RAN")
  }
}"#,
        );
        let native = Rc::clone(proj.native_scenes.get("Test").expect("native Test scene"));
        for bad_callee in ["storyline_help", "TestOnLoad"] {
            let host = RunnerHost {
                flags: SceneFlags::from_snapshot(Rc::new(HashMap::new())),
                lang: "en".into(),
                position: (0, 0),
                rng: Default::default(),
                query: SceneQueryState::default(),
                pending_portrait: None,
                native_scene: Some((Rc::clone(&native), std::sync::Arc::clone(proj.files()))),
            };
            let mut interp = Interpreter::new(host);
            let stmts = vec![StoryStmt::Command {
                name: bad_callee.into(),
                args: vec![],
                span: dotzuki_engine_dsl::ast::SourceSpan {
                    file: "Test.scene".into(),
                    line_start: 1,
                    col_start: 1,
                    line_end: 1,
                    col_end: 1,
                    byte_start: 0,
                    byte_end: 0,
                },
            }];
            interp.load_scene_function(&stmts, &[]).unwrap();
            let err = interp
                .tick()
                .expect_err("generated export names must not resolve as native subroutines");
            assert!(
                err.contains(bad_callee),
                "expected unknown function error for {bad_callee}, got: {err}"
            );
            assert!(interp.completed_subroutines().is_empty());
        }
    }

    #[cfg(feature = "script-boa")]
    #[test]
    #[ignore = "reports activation timing on the local machine"]
    fn measure_short_scene_activations() {
        let source = r#"game_scene Test { @storylines { @speaker("Guide") { "Welcome." } } }"#;
        let raw = source.replace("@speaker", "@run { } @speaker");
        for (label, project) in [("native", project(source)), ("Boa", project(&raw))] {
            for size in [0, 2048] {
                let flags = Rc::new((0..size).map(|n| (format!("flag{n}"), true)).collect());
                let activate = || {
                    let (mut vm, command) =
                        SceneVm::start(&project, "Test", "main", &flags, "en", (0, 0)).unwrap();
                    assert!(matches!(command, Some(ScriptCommand::ShowText { .. })));
                    assert_eq!(vm.signal_done(CommandResult::Void).unwrap(), None);
                    std::hint::black_box(vm.into_flag_changes());
                };
                activate();
                let mut times = Vec::new();
                for _ in 0..7 {
                    let start = std::time::Instant::now();
                    for _ in 0..200 {
                        activate();
                    }
                    times.push(start.elapsed());
                }
                times.sort();
                eprintln!(
                    "{label}, {size} flags, 200 complete conversations: {:?}",
                    times[3]
                );
            }
        }
    }
}
