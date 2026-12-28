impl Parser {
    pub fn new(tokens: Vec<SpannedToken>, source: &str) -> Self {
        Self {
            tokens,
            pos: 0,
            errors: Vec::new(),
            current_scope: Vec::new(),
            _source: source.to_string(),
            component_decls: HashMap::default(),
        }
    }

    /// Pre-register component declarations (a shared prelude) so screens in
    /// this file may use them without declaring them locally.
    pub fn with_components(mut self, decls: &[ComponentDecl]) -> Self {
        for d in decls {
            self.component_decls.insert(d.name.clone(), d.clone());
        }
        self
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|st| &st.token)
    }
    fn peek_st(&self) -> Option<&SpannedToken> {
        self.tokens.get(self.pos)
    }
    fn peek_n(&self, n: usize) -> Option<&Token> {
        self.tokens.get(self.pos + n).map(|st| &st.token)
    }

    fn current_span(&self) -> SourceSpan {
        self.peek_st()
            .map(|st| st.span.clone())
            .unwrap_or_else(|| SourceSpan::point("", 0, 0))
    }

    fn advance(&mut self) -> Option<SpannedToken> {
        if self.pos < self.tokens.len() {
            let t = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(t)
        } else {
            None
        }
    }

    fn expect_peek(&mut self, expected: &Token) -> Result<(), ParseError> {
        match self.peek() {
            Some(t) if t == expected => {
                self.advance();
                Ok(())
            }
            Some(found) => Err(ParseError::UnexpectedToken {
                expected: vec![format!("{:?}", expected)],
                found: found.clone(),
                span: self.current_span(),
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec![format!("{:?}", expected)],
                span: self.current_span(),
            }),
        }
    }

    fn expect_ident(&mut self) -> Result<String, ParseError> {
        match self.advance() {
            Some(SpannedToken {
                token: Token::Identifier(name),
                ..
            }) => Ok(name),
            Some(st) => Err(ParseError::UnexpectedToken {
                expected: vec!["identifier".into()],
                found: st.token,
                span: st.span,
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec!["identifier".into()],
                span: self.current_span(),
            }),
        }
    }

    fn expect_string(&mut self) -> Result<String, ParseError> {
        match self.advance() {
            Some(SpannedToken {
                token: Token::StringLit(s),
                ..
            }) => Ok(s),
            Some(st) => Err(ParseError::UnexpectedToken {
                expected: vec!["string".into()],
                found: st.token,
                span: st.span,
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec!["string".into()],
                span: self.current_span(),
            }),
        }
    }

    fn skip_noise(&mut self) {
        while let Some(tok) = self.peek() {
            match tok {
                Token::Newline | Token::Comment(_) | Token::Indent(_) | Token::Dedent(_) => {
                    self.advance();
                }
                _ => break,
            }
        }
    }

    fn skip_to_safe_point(&mut self) {
        let mut brace_depth = 0;
        loop {
            match self.peek() {
                Some(Token::LBrace) => {
                    brace_depth += 1;
                    self.advance();
                }
                Some(Token::RBrace) => {
                    if brace_depth == 0 {
                        self.advance();
                        return;
                    }
                    brace_depth -= 1;
                    self.advance();
                }
                Some(Token::Eof) | None => return,
                _ => {
                    self.advance();
                }
            }
        }
    }

    fn record_error(&mut self, err: ParseError) {
        self.errors.push(err);
    }

    // ── expression parser ──

    fn parse_expression(&mut self) -> Result<Expression, ParseError> {
        self.parse_ternary()
    }

    fn parse_ternary(&mut self) -> Result<Expression, ParseError> {
        let cond = self.parse_or()?;
        if self.peek() == Some(&Token::Question) {
            self.advance();
            let then_expr = self.parse_ternary()?;
            self.expect_peek(&Token::Colon)?;
            let else_expr = self.parse_ternary()?;
            return Ok(Expression::TernaryOp {
                condition: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            });
        }
        Ok(cond)
    }

    fn parse_or(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_bitor()?;
        while self.peek() == Some(&Token::OrOr) {
            self.advance();
            let right = self.parse_bitor()?;
            left = Expression::BinaryOp {
                op: BinOp::Or,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_bitor(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_and()?;
        while self.peek() == Some(&Token::BitOr) {
            self.advance();
            let right = self.parse_and()?;
            left = Expression::BinaryOp {
                op: BinOp::BitOr,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_bitand()?;
        while self.peek() == Some(&Token::AndAnd) {
            self.advance();
            let right = self.parse_bitand()?;
            left = Expression::BinaryOp {
                op: BinOp::And,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_bitand(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_equality()?;
        while self.peek() == Some(&Token::BitAnd) {
            self.advance();
            let right = self.parse_equality()?;
            left = Expression::BinaryOp {
                op: BinOp::BitAnd,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_comparison()?;
        loop {
            match self.peek() {
                Some(&Token::EqEq) => {
                    self.advance();
                    let right = self.parse_comparison()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Eq,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                Some(&Token::NotEq) => {
                    self.advance();
                    let right = self.parse_comparison()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Neq,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_term()?;
        loop {
            match self.peek() {
                Some(&Token::Gt) => {
                    self.advance();
                    let right = self.parse_term()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Gt,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                Some(&Token::Lt) => {
                    self.advance();
                    let right = self.parse_term()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Lt,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                Some(&Token::GtEq) => {
                    self.advance();
                    let right = self.parse_term()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Gte,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                Some(&Token::LtEq) => {
                    self.advance();
                    let right = self.parse_term()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Lte,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_factor()?;
        loop {
            match self.peek() {
                Some(&Token::Plus) => {
                    self.advance();
                    let right = self.parse_factor()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Add,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                Some(&Token::Minus) => {
                    self.advance();
                    let right = self.parse_factor()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Sub,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_factor(&mut self) -> Result<Expression, ParseError> {
        let mut left = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(&Token::Star) => {
                    self.advance();
                    let right = self.parse_unary()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Mul,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                Some(&Token::Slash) => {
                    self.advance();
                    let right = self.parse_unary()?;
                    left = Expression::BinaryOp {
                        op: BinOp::Div,
                        left: Box::new(left),
                        right: Box::new(right),
                    };
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expression, ParseError> {
        if self.peek() == Some(&Token::Plus) {
            self.advance();
            return self.parse_unary();
        }
        self.parse_unary_inner()
    }

    fn parse_unary_inner(&mut self) -> Result<Expression, ParseError> {
        if self.peek() == Some(&Token::Not) {
            self.advance();
            let operand = self.parse_unary()?;
            return Ok(Expression::UnaryOp {
                op: UnaryOp::Not,
                operand: Box::new(operand),
            });
        }
        if self.peek() == Some(&Token::Minus) {
            self.advance();
            let operand = self.parse_unary()?;
            return Ok(Expression::UnaryOp {
                op: UnaryOp::Neg,
                operand: Box::new(operand),
            });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expression, ParseError> {
        match self.advance() {
            Some(SpannedToken {
                token: Token::NumberLit(n),
                ..
            }) => Ok(Expression::NumberLit(n)),
            Some(SpannedToken {
                token: Token::StringLit(s),
                ..
            }) => Ok(Expression::StringLit(s)),
            Some(SpannedToken {
                token: Token::DirectiveT,
                ..
            }) => Ok(Expression::Localized(self.parse_t_pairs()?)),
            Some(SpannedToken {
                token: Token::BoolLit(b),
                ..
            }) => Ok(Expression::BoolLit(b)),
            Some(SpannedToken {
                token: Token::Identifier(name),
                ..
            }) => {
                if self.peek() == Some(&Token::LParen) {
                    self.advance();
                    let args = self.parse_call_args()?;
                    Ok(Expression::Call { callee: name, args })
                } else {
                    Ok(Expression::Variable(name))
                }
            }
            Some(SpannedToken {
                token: Token::LParen,
                ..
            }) => {
                let expr = self.parse_expression()?;
                self.expect_peek(&Token::RParen)?;
                Ok(expr)
            }
            Some(SpannedToken {
                token: Token::LBracket,
                ..
            }) => {
                let mut elements = Vec::new();
                self.skip_noise();
                if self.peek() != Some(&Token::RBracket) {
                    loop {
                        elements.push(self.parse_expression()?);
                        self.skip_noise();
                        match self.peek() {
                            Some(Token::Comma) => {
                                self.advance();
                                self.skip_noise();
                            }
                            Some(Token::RBracket) => break,
                            Some(t) => {
                                return Err(ParseError::UnexpectedToken {
                                    expected: vec![", or ]".into()],
                                    found: t.clone(),
                                    span: self.current_span(),
                                })
                            }
                            None => {
                                return Err(ParseError::UnexpectedEof {
                                    expected: vec![", or ]".into()],
                                    span: self.current_span(),
                                })
                            }
                        }
                    }
                }
                self.expect_peek(&Token::RBracket)?;
                Ok(Expression::ArrayLit(elements))
            }
            Some(SpannedToken {
                token: Token::LBrace,
                ..
            }) => {
                let mut fields = Vec::new();
                self.skip_noise();
                if self.peek() != Some(&Token::RBrace) {
                    loop {
                        let key = self.expect_ident()?;
                        self.expect_peek(&Token::Colon)?;
                        let value = self.parse_expression()?;
                        fields.push((key, value));
                        self.skip_noise();
                        match self.peek() {
                            Some(Token::Comma) => {
                                self.advance();
                                self.skip_noise();
                            }
                            Some(Token::RBrace) => break,
                            Some(t) => {
                                return Err(ParseError::UnexpectedToken {
                                    expected: vec![", or }".into()],
                                    found: t.clone(),
                                    span: self.current_span(),
                                })
                            }
                            None => {
                                return Err(ParseError::UnexpectedEof {
                                    expected: vec![", or }".into()],
                                    span: self.current_span(),
                                })
                            }
                        }
                    }
                }
                self.expect_peek(&Token::RBrace)?;
                Ok(Expression::ObjectLit(fields))
            }
            Some(st) => Err(ParseError::UnexpectedToken {
                expected: vec!["number, string, bool, or identifier".into()],
                found: st.token,
                span: st.span,
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec!["expression".into()],
                span: self.current_span(),
            }),
        }
    }

    fn parse_call_args(&mut self) -> Result<Vec<Expression>, ParseError> {
        let mut args = Vec::new();
        self.skip_noise();
        if self.peek() == Some(&Token::RParen) {
            self.advance();
            return Ok(args);
        }
        loop {
            args.push(self.parse_expression()?);
            self.skip_noise();
            match self.peek() {
                Some(Token::Comma) => {
                    self.advance();
                    self.skip_noise();
                }
                Some(Token::RParen) => {
                    self.advance();
                    return Ok(args);
                }
                Some(t) => {
                    return Err(ParseError::UnexpectedToken {
                        expected: vec![", or )".into()],
                        found: t.clone(),
                        span: self.current_span(),
                    })
                }
                None => {
                    return Err(ParseError::UnexpectedEof {
                        expected: vec![", or )".into()],
                        span: self.current_span(),
                    })
                }
            }
        }
    }

    // ── i18n: `@t("en", "中文")` localized string literals ──

    /// Locale codes assigned positionally to `@t(...)` arguments.
    /// First argument → `en`, second → `zh`. Extra arguments get an
    /// `und` (undetermined) tag and are ignored by codegen.
    const LOCALE_ORDER: [&'static str; 2] = ["en", "zh"];

    /// Parse the `(...)` arguments of an `@t` localized literal, assuming the
    /// `@t` directive token has already been consumed. Each argument is a
    /// string literal; locale codes are assigned positionally via
    /// [`Self::LOCALE_ORDER`]. Returns ordered `(locale, text)` pairs.
    fn parse_t_pairs(&mut self) -> Result<Vec<(String, String)>, ParseError> {
        self.expect_peek(&Token::LParen)?;
        let mut texts: Vec<String> = Vec::new();
        self.skip_noise();
        if self.peek() != Some(&Token::RParen) {
            loop {
                self.skip_noise();
                texts.push(self.expect_string()?);
                self.skip_noise();
                match self.peek() {
                    Some(Token::Comma) => {
                        self.advance();
                        self.skip_noise();
                    }
                    _ => break,
                }
            }
        }
        self.expect_peek(&Token::RParen)?;
        let pairs = texts
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let locale = Self::LOCALE_ORDER.get(i).copied().unwrap_or("und");
                (locale.to_string(), t)
            })
            .collect();
        Ok(pairs)
    }

    /// Parse a piece of author-facing text that is either a plain string
    /// literal (`"…"`) or a localized `@t("en", "中文")` literal.
    fn parse_localized_text(&mut self) -> Result<LocalizedText, ParseError> {
        self.skip_noise();
        match self.peek() {
            Some(Token::DirectiveT) => {
                self.advance(); // consume `@t`
                Ok(LocalizedText::Localized(self.parse_t_pairs()?))
            }
            _ => Ok(LocalizedText::Plain(self.expect_string()?)),
        }
    }

    // ── top-level ──

    pub fn parse(mut self) -> (Option<Document>, Vec<ParseError>) {
        self.skip_noise();

        // ── `component` declarations (before any screen block) ────────────
        let mut local_decls: Vec<ComponentDecl> = Vec::new();
        while matches!(self.peek(), Some(Token::Identifier(id)) if id == "component") {
            match self.parse_component_decl() {
                Ok(decl) => {
                    if self.component_decls.contains_key(&decl.name) {
                        self.record_error(ParseError::DuplicateComponentDecl {
                            name: decl.name.clone(),
                            span: decl.span.clone(),
                        });
                    }
                    self.component_decls.insert(decl.name.clone(), decl.clone());
                    local_decls.push(decl);
                }
                Err(e) => {
                    self.record_error(e);
                    break;
                }
            }
            self.skip_noise();
        }

        let doc = match self.peek() {
            Some(Token::KeywordGameScene) => match self.parse_game_scene() {
                Ok(scene) => Some(Document::Scene(scene)),
                Err(e) => {
                    self.record_error(e);
                    None
                }
            },
            Some(Token::KeywordScreen) => match self.parse_screen() {
                Ok(screen) => Some(Document::Screen(screen)),
                Err(e) => {
                    self.record_error(e);
                    None
                }
            },
            // Declarations-only file (a `components.gui` prelude).
            Some(Token::Eof) | None if !local_decls.is_empty() => {
                Some(Document::Components(local_decls))
            }
            Some(tok) => {
                self.record_error(ParseError::UnexpectedToken {
                    expected: vec!["game_scene, screen or component".into()],
                    found: tok.clone(),
                    span: self.current_span(),
                });
                None
            }
            None => {
                self.record_error(ParseError::UnexpectedEof {
                    expected: vec!["game_scene, screen or component".into()],
                    span: self.current_span(),
                });
                None
            }
        };
        (doc, self.errors)
    }

    /// Parse one `component <name> { prop: kind [required] ... }` declaration.
    fn parse_component_decl(&mut self) -> Result<ComponentDecl, ParseError> {
        let start_span = self.current_span();
        self.advance(); // consume `component`
        let name = self.expect_ident()?;
        self.expect_peek(&Token::LBrace)?;

        let mut props = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => {
                    let prop_span = self.current_span();
                    let prop_name = self.expect_ident()?;
                    self.expect_peek(&Token::Colon)?;
                    let kind_name = self.expect_ident()?;
                    let kind = match kind_name.as_str() {
                        "int" => PropKind::Int,
                        "string" => PropKind::String,
                        "bool" => PropKind::Bool,
                        "color" => PropKind::Color,
                        "expr" => PropKind::Expr,
                        other => {
                            return Err(ParseError::UnexpectedToken {
                                expected: vec![
                                    "int".into(),
                                    "string".into(),
                                    "bool".into(),
                                    "color".into(),
                                    "expr".into(),
                                ],
                                found: Token::Identifier(other.to_string()),
                                span: self.current_span(),
                            });
                        }
                    };
                    let required = if matches!(self.peek(), Some(Token::Identifier(id)) if id == "required")
                    {
                        self.advance();
                        true
                    } else {
                        false
                    };
                    props.push(PropDecl {
                        name: prop_name,
                        kind,
                        required,
                        span: prop_span,
                    });
                }
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(ComponentDecl {
            name,
            props,
            span: merge_span(&start_span, &self.current_span()),
        })
    }

    fn expect_keyword(&mut self, kw: Token) -> Result<(), ParseError> {
        match self.peek() {
            Some(t) if t == &kw => {
                self.advance();
                Ok(())
            }
            Some(found) => Err(ParseError::UnexpectedToken {
                expected: vec![format!("{:?}", kw)],
                found: found.clone(),
                span: self.current_span(),
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec![format!("{:?}", kw)],
                span: self.current_span(),
            }),
        }
    }

    fn parse_game_scene(&mut self) -> Result<GameScene, ParseError> {
        let start_span = self.current_span();
        self.expect_keyword(Token::KeywordGameScene)?;
        let name = self.expect_ident()?;
        self.expect_peek(&Token::LBrace)?;

        let mut variables = None;
        let mut storylines: Vec<Storyline> = Vec::new();
        let mut on_load: Option<StorylineBlock> = None;
        let mut ui = None;
        let mut themes = Vec::new();
        let mut styles = Vec::new();
        let mut atlases = Vec::new();

        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                Some(Token::DirectiveVariables) => variables = Some(self.parse_variables_block()?),
                Some(Token::DirectiveStorylines) => {
                    let block = self.parse_storylines_block()?;
                    storylines.push(Storyline {
                        name: "main".into(),
                        triggers: Vec::new(),
                        statements: block.statements,
                        span: block.span,
                    });
                }
                Some(Token::DirectiveStoryline) => {
                    let storyline = self.parse_named_storyline()?;
                    storylines.push(storyline);
                }
                Some(Token::DirectiveOnLoad) => {
                    if on_load.is_some() {
                        self.record_error(ParseError::UnexpectedToken {
                            expected: vec!["a single @load per scene".into()],
                            found: Token::DirectiveOnLoad,
                            span: self.current_span(),
                        });
                    } else {
                        on_load = Some(self.parse_onload_block()?);
                    }
                }
                Some(Token::DirectiveTheme) => themes.push(self.parse_theme()?),
                Some(Token::DirectiveStyle) => styles.push(self.parse_style()?),
                Some(Token::DirectiveAtlas) => atlases.push(self.parse_atlas()?),
                Some(Token::KeywordUi) => ui = Some(self.parse_ui_block()?),
                Some(tok) => {
                    self.record_error(ParseError::UnexpectedToken {
                        expected: vec!["a directive or ui block".into()],
                        found: tok.clone(),
                        span: self.current_span(),
                    });
                    self.skip_to_safe_point();
                }
            }
        }

        self.expect_peek(&Token::RBrace).ok();
        Ok(GameScene {
            name,
            variables,
            storylines,
            on_load,
            ui,
            themes,
            styles,
            atlases,
            span: SourceSpan::new(
                &start_span.file,
                start_span.line_start,
                start_span.col_start,
                self.current_span().line_end,
                self.current_span().col_end,
                0,
                0,
            ),
        })
    }

}
