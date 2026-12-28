pub struct SemanticValidator {
    pub errors: Vec<SemanticError>,
}

impl SemanticValidator {
    pub fn new() -> Self {
        Self { errors: Vec::new() }
    }

    pub fn validate_scene(&mut self, scene: &GameScene) {
        let mut declared_vars: Vec<String> = scene
            .variables
            .as_ref()
            .map(|v| v.decls.iter().map(|d| d.name.clone()).collect())
            .unwrap_or_default();

        for storyline in &scene.storylines {
            self.collect_assigns(&storyline.statements, &mut declared_vars);
        }

        for storyline in &scene.storylines {
            for stmt in &storyline.statements {
                self.check_stmt_vars(stmt, &declared_vars);
            }
        }

        if let Some(vb) = &scene.variables {
            for decl in &vb.decls {
                for v in extract_variables(&decl.value) {
                    if !declared_vars.contains(&v) && v != decl.name {
                        self.errors.push(SemanticError::UndefinedVariable {
                            name: v,
                            defined_vars: declared_vars.clone(),
                            span: value_span(&decl.value),
                        });
                    }
                }
            }
        }

        for storyline in &scene.storylines {
            self.check_choice_has_options(&storyline.statements);
        }
        self.check_style_cycles(&scene.styles);
        self.check_uniqueness(&scene.themes, &scene.styles);
    }

    fn collect_assigns(&mut self, stmts: &[StoryStmt], declared: &mut Vec<String>) {
        for stmt in stmts {
            match stmt {
                StoryStmt::Assign { name, .. } => {
                    if !declared.contains(name) {
                        declared.push(name.clone());
                    }
                }
                StoryStmt::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    self.collect_assigns(then_branch, declared);
                    self.collect_assigns(else_branch, declared);
                }
                StoryStmt::Each { body, .. } => self.collect_assigns(body, declared),
                StoryStmt::Choice { options, .. } => {
                    for opt in options {
                        self.collect_assigns(&opt.body, declared);
                    }
                }
                StoryStmt::Run { .. } => {}
                _ => {}
            }
        }
    }

    fn check_stmt_vars(&mut self, stmt: &StoryStmt, declared: &[String]) {
        match stmt {
            StoryStmt::Assign { value, .. } => {
                for v in extract_variables(value) {
                    if !declared.contains(&v) {
                        self.errors.push(SemanticError::UndefinedVariable {
                            name: v,
                            defined_vars: declared.to_vec(),
                            span: value_span(value),
                        });
                    }
                }
            }
            StoryStmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                for v in extract_variables(condition) {
                    if !declared.contains(&v) {
                        self.errors.push(SemanticError::UndefinedVariable {
                            name: v,
                            defined_vars: declared.to_vec(),
                            span: value_span(condition),
                        });
                    }
                }
                for s in then_branch {
                    self.check_stmt_vars(s, declared);
                }
                for s in else_branch {
                    self.check_stmt_vars(s, declared);
                }
            }
            StoryStmt::Each { source, body, .. } => {
                for v in extract_variables(source) {
                    if !declared.contains(&v) {
                        self.errors.push(SemanticError::UndefinedVariable {
                            name: v,
                            defined_vars: declared.to_vec(),
                            span: value_span(source),
                        });
                    }
                }
                for s in body {
                    self.check_stmt_vars(s, declared);
                }
            }
            StoryStmt::Choice { options, .. } => {
                for opt in options {
                    for s in &opt.body {
                        self.check_stmt_vars(s, declared);
                    }
                }
            }
            StoryStmt::Speaker { name, portrait, .. } | StoryStmt::Say { name, portrait, .. } => {
                for v in extract_variables(name) {
                    if !declared.contains(&v) {
                        self.errors.push(SemanticError::UndefinedVariable {
                            name: v,
                            defined_vars: declared.to_vec(),
                            span: value_span(name),
                        });
                    }
                }
                if let Some(p) = portrait {
                    for v in extract_variables(p) {
                        if !declared.contains(&v) {
                            self.errors.push(SemanticError::UndefinedVariable {
                                name: v,
                                defined_vars: declared.to_vec(),
                                span: value_span(p),
                            });
                        }
                    }
                }
            }
            StoryStmt::Run { .. } => {}
            _ => {}
        }
    }

    fn check_choice_has_options(&mut self, stmts: &[StoryStmt]) {
        for stmt in stmts {
            match stmt {
                StoryStmt::Choice { options, span } => {
                    if options.is_empty() {
                        self.errors
                            .push(SemanticError::EmptyChoice { span: span.clone() });
                    }
                    for opt in options {
                        self.check_choice_has_options(&opt.body);
                    }
                }
                StoryStmt::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    self.check_choice_has_options(then_branch);
                    self.check_choice_has_options(else_branch);
                }
                StoryStmt::Each { body, .. } => self.check_choice_has_options(body),
                StoryStmt::Run { .. } => {}
                _ => {}
            }
        }
    }

    fn check_style_cycles(&mut self, styles: &[Style]) {
        let style_names: HashSet<&str> = styles.iter().map(|s| s.name.as_str()).collect();
        for style in styles {
            if let Some(ref parent) = style.extends {
                if !style_names.contains(parent.as_str()) {
                    self.errors.push(SemanticError::MissingStyleParent {
                        parent: parent.clone(),
                        span: style.span.clone(),
                    });
                }
            }
        }
        for style in styles {
            let mut visited = Vec::new();
            if self.detect_cycle(style, styles, &mut visited) {
                self.errors.push(SemanticError::CircularStyleInheritance {
                    chain: visited,
                    span: style.span.clone(),
                });
            }
        }
    }

    fn detect_cycle(&self, style: &Style, all: &[Style], visited: &mut Vec<String>) -> bool {
        visited.push(style.name.clone());
        if let Some(ref parent) = style.extends {
            if visited.contains(parent) {
                visited.push(parent.clone());
                return true;
            }
            if let Some(parent_style) = all.iter().find(|s| &s.name == parent) {
                if self.detect_cycle(parent_style, all, visited) {
                    return true;
                }
            }
        }
        visited.pop();
        false
    }

    fn check_uniqueness(&mut self, themes: &[Theme], styles: &[Style]) {
        let mut seen = HashSet::default();
        for t in themes {
            if !seen.insert(&t.name) {
                self.errors.push(SemanticError::DuplicateName {
                    name: t.name.clone(),
                    kind: "@theme".into(),
                    span: t.span.clone(),
                });
            }
        }
        seen.clear();
        for s in styles {
            if !seen.insert(&s.name) {
                self.errors.push(SemanticError::DuplicateName {
                    name: s.name.clone(),
                    kind: "@style".into(),
                    span: s.span.clone(),
                });
            }
        }
    }
}

fn value_span(expr: &Expression) -> SourceSpan {
    match expr {
        Expression::BinaryOp { left, .. } => value_span(left),
        Expression::TernaryOp { condition, .. } => value_span(condition),
        _ => SourceSpan::point("", 0, 0),
    }
}

fn merge_span(start: &SourceSpan, end: &SourceSpan) -> SourceSpan {
    SourceSpan::new(
        &start.file,
        start.line_start,
        start.col_start,
        end.line_end,
        end.col_end,
        start.byte_start,
        end.byte_end,
    )
}

/// Convert a parsed `text()`/`button()` positional argument into a
/// [`LocalizedText`]. A plain `"…"` string becomes `Plain`; an `@t("en",
/// "中文")` literal becomes `Localized`; anything else (or absent) yields an
/// empty `Plain` (matching the previous narrow-to-string behavior).
fn localized_from_expr(expr: Option<Expression>) -> LocalizedText {
    match expr {
        Some(Expression::StringLit(s)) => LocalizedText::Plain(s),
        Some(Expression::Localized(pairs)) => LocalizedText::Localized(pairs),
        _ => LocalizedText::Plain(String::new()),
    }
}

fn extract_variables(expr: &Expression) -> Vec<String> {
    let mut vars = Vec::new();
    match expr {
        Expression::Variable(name) => vars.push(name.clone()),
        Expression::BinaryOp { left, right, .. } => {
            vars.extend(extract_variables(left));
            vars.extend(extract_variables(right));
        }
        Expression::TernaryOp {
            condition,
            then_expr,
            else_expr,
        } => {
            vars.extend(extract_variables(condition));
            vars.extend(extract_variables(then_expr));
            vars.extend(extract_variables(else_expr));
        }
        Expression::ObjectLit(fields) => {
            for (_, v) in fields {
                vars.extend(extract_variables(v));
            }
        }
        Expression::Call { args, .. } => {
            for a in args {
                vars.extend(extract_variables(a));
            }
        }
        Expression::ArrayLit(elements) => {
            for e in elements {
                vars.extend(extract_variables(e));
            }
        }
        Expression::UnaryOp { operand, .. } => {
            vars.extend(extract_variables(operand));
        }
        _ => {}
    }
    vars
}

/// Validate a custom-component use site against its `component` declaration:
/// no undeclared props, all `required` props present, value kinds matching.
fn validate_custom_props(
    decl: &ComponentDecl,
    props: &ComponentProps,
    use_span: &SourceSpan,
) -> Result<(), ParseError> {
    let declared: HashSet<&str> = decl.props.iter().map(|p| p.name.as_str()).collect();
    for key in props.custom.keys() {
        if !declared.contains(key.as_str()) {
            return Err(ParseError::UnknownProp {
                component: decl.name.clone(),
                prop: key.clone(),
                valid: decl.props.iter().map(|p| p.name.clone()).collect(),
                span: use_span.clone(),
            });
        }
    }
    for pd in &decl.props {
        match props.custom.get(&pd.name) {
            Some(expr) => {
                if !expr_matches_kind(expr, pd.kind) {
                    return Err(ParseError::PropTypeMismatch {
                        component: decl.name.clone(),
                        prop: pd.name.clone(),
                        expected: pd.kind.name().to_string(),
                        span: use_span.clone(),
                    });
                }
            }
            None => {
                if pd.required && !routed_prop_present(props, &pd.name) {
                    return Err(ParseError::MissingRequiredProp {
                        component: decl.name.clone(),
                        prop: pd.name.clone(),
                        span: use_span.clone(),
                    });
                }
            }
        }
    }
    Ok(())
}

/// Whether `expr` is acceptable for a prop declared with `kind`.
///
/// `Expr` admits what a data binding can carry: a number literal or a
/// (possibly templated, `"{var}"`) string, or a bare variable reference.
fn expr_matches_kind(expr: &Expression, kind: PropKind) -> bool {
    match kind {
        PropKind::Int => matches!(expr, Expression::NumberLit(_)),
        PropKind::String => matches!(expr, Expression::StringLit(_) | Expression::Localized(_)),
        PropKind::Bool => matches!(expr, Expression::BoolLit(_)),
        PropKind::Color => matches!(expr, Expression::StringLit(_)),
        PropKind::Expr => matches!(
            expr,
            Expression::NumberLit(_) | Expression::StringLit(_) | Expression::Variable(_)
        ),
    }
}

/// Whether a prop with this name was routed into one of `ComponentProps`'
/// named fields by `parse_component_props` (rather than the `custom` map) —
/// needed when a declared prop shares a name with a standard layout prop
/// (e.g. `color`).
fn routed_prop_present(props: &ComponentProps, name: &str) -> bool {
    match name {
        "width" => props.width.is_some(),
        "height" => props.height.is_some(),
        "color" => props.color.is_some(),
        "value" => props.value.is_some(),
        "style" => props.style.is_some(),
        "font" => props.font.is_some(),
        "wrap" => props.wrap.is_some(),
        "orientation" => props.orientation.is_some(),
        "footer" => props.footer.is_some(),
        "palette" => props.palette.is_some(),
        "line_spacing" => props.line_spacing.is_some(),
        "scale" => props.scale.is_some(),
        "repeat" => props.repeat.is_some(),
        "max_visible" => props.max_visible.is_some(),
        "gap" => props.gap.is_some(),
        "clip" => props.clip.is_some(),
        "flip_x" => props.flip_x.is_some(),
        "flip_y" => props.flip_y.is_some(),
        "cursor" => props.cursor.is_some(),
        "selected" => props.selected.is_some(),
        "tile_id" => props.tile_id.is_some(),
        "tiles" => props.tiles.is_some(),
        "item_template" => props.item_template.is_some(),
        _ => false,
    }
}

pub fn parse(tokens: Vec<SpannedToken>) -> (Option<Document>, Vec<ParseError>) {
    Parser::new(tokens, "").parse()
}

/// Parse with a pre-registered set of component declarations (a shared
/// prelude such as `ui_layouts/components.gui`).
pub fn parse_with_components(
    tokens: Vec<SpannedToken>,
    decls: &[ComponentDecl],
) -> (Option<Document>, Vec<ParseError>) {
    Parser::new(tokens, "").with_components(decls).parse()
}

pub fn parse_unvalidated(
    tokens: Vec<SpannedToken>,
    source: &str,
) -> (Option<Document>, Vec<ParseError>) {
    Parser::new(tokens, source).parse()
}

pub fn parse_unvalidated_with_components(
    tokens: Vec<SpannedToken>,
    source: &str,
    decls: &[ComponentDecl],
) -> (Option<Document>, Vec<ParseError>) {
    Parser::new(tokens, source).with_components(decls).parse()
}

pub fn validate_scene_semantics(scene: &GameScene) -> Vec<SemanticError> {
    let mut validator = SemanticValidator::new();
    validator.validate_scene(scene);
    validator.errors
}

pub fn parse_and_validate(
    tokens: Vec<SpannedToken>,
    source: &str,
) -> (Option<Document>, Vec<ParseError>, Vec<SemanticError>) {
    let (doc, parse_errors) = parse_unvalidated(tokens, source);
    let mut semantic_errors = Vec::new();
    if let Some(Document::Scene(ref scene)) = doc {
        semantic_errors = validate_scene_semantics(scene);
    }
    (doc, parse_errors, semantic_errors)
}

/// `parse_and_validate` with a pre-registered component prelude (e.g. the
/// shared `components.gui` declarations), so screens may reference custom
/// component types without declaring them locally.
pub fn parse_and_validate_with_components(
    tokens: Vec<SpannedToken>,
    source: &str,
    decls: &[ComponentDecl],
) -> (Option<Document>, Vec<ParseError>, Vec<SemanticError>) {
    let (doc, parse_errors) = Parser::new(tokens, source).with_components(decls).parse();
    let mut semantic_errors = Vec::new();
    if let Some(Document::Scene(ref scene)) = doc {
        let mut validator = SemanticValidator::new();
        validator.validate_scene(scene);
        semantic_errors = validator.errors;
    }
    (doc, parse_errors, semantic_errors)
}

#[cfg(test)]
#[path = "../parser_tests.rs"]
mod tests;

impl ParseError {
    /// The source range reported by this diagnostic.
    pub fn span(&self) -> &SourceSpan {
        match self {
            Self::UnexpectedToken { span, .. }
            | Self::MissingBlock { span, .. }
            | Self::InvalidComponentType { span, .. }
            | Self::UnclosedBlock { span, .. }
            | Self::IndentationError { span, .. }
            | Self::UnterminatedString { span, .. }
            | Self::UnexpectedEof { span, .. }
            | Self::MissingRequiredProp { span, .. }
            | Self::PropTypeMismatch { span, .. }
            | Self::UnknownProp { span, .. }
            | Self::DuplicateComponentDecl { span, .. } => span,
        }
    }
}

impl SemanticError {
    /// The source range reported by this diagnostic.
    pub fn span(&self) -> &SourceSpan {
        match self {
            Self::UndefinedVariable { span, .. }
            | Self::CircularStyleInheritance { span, .. }
            | Self::MissingStyleParent { span, .. }
            | Self::EmptyChoice { span, .. }
            | Self::DuplicateName { span, .. } => span,
        }
    }
}
