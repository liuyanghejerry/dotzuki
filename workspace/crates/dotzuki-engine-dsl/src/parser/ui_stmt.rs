impl Parser {
    fn parse_screen(&mut self) -> Result<ScreenLayout, ParseError> {
        let start_span = self.current_span();
        self.expect_keyword(Token::KeywordScreen)?;
        let name = self.expect_ident()?;
        let theme = if self.peek() == Some(&Token::Colon) {
            self.advance();
            Some(self.expect_ident()?)
        } else {
            None
        };
        self.expect_peek(&Token::LBrace)?;
        let mut components = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => components.push(self.parse_component()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(ScreenLayout {
            name,
            theme,
            components,
            schema_version: None,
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

    fn parse_variables_block(&mut self) -> Result<VariablesBlock, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveVariables)?;
        self.expect_peek(&Token::LBrace)?;
        let mut decls = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => {
                    let name = self.expect_ident()?;
                    self.expect_peek(&Token::Equals)?;
                    let value = self.parse_expression()?;
                    let span = value_span(&value);
                    decls.push(VariableDecl {
                        name: name.clone(),
                        value,
                        span,
                    });
                    self.current_scope.push(name);
                }
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(VariablesBlock {
            decls,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_storylines_block(&mut self) -> Result<StorylineBlock, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveStorylines)?;
        self.expect_peek(&Token::LBrace)?;
        self.parse_stmt_block_body(span)
    }

    fn parse_onload_block(&mut self) -> Result<StorylineBlock, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveOnLoad)?;
        self.expect_peek(&Token::LBrace)?;
        self.parse_stmt_block_body(span)
    }

    fn parse_stmt_block_body(&mut self, span: SourceSpan) -> Result<StorylineBlock, ParseError> {
        let mut statements = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => statements.push(self.parse_story_stmt()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(StorylineBlock {
            statements,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_named_storyline(&mut self) -> Result<Storyline, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveStoryline)?;
        self.expect_peek(&Token::LParen)?;
        let name = self.expect_string()?;
        self.expect_peek(&Token::RParen)?;
        self.expect_peek(&Token::LBrace)?;

        let mut triggers = Vec::new();
        loop {
            self.skip_noise();
            if self.peek() == Some(&Token::DirectiveTrigger) {
                triggers.push(self.parse_trigger_condition()?);
            } else {
                break;
            }
        }

        let mut statements = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => statements.push(self.parse_story_stmt()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(Storyline {
            name,
            triggers,
            statements,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_trigger_condition(&mut self) -> Result<TriggerCondition, ParseError> {
        let span = self.current_span();
        self.advance();
        self.expect_peek(&Token::LParen)?;

        fn coord_from_expr(e: &Expression) -> Option<(u16, u16)> {
            match e {
                Expression::ArrayLit(items) if items.len() == 2 => {
                    if let (Expression::NumberLit(x), Expression::NumberLit(y)) =
                        (&items[0], &items[1])
                    {
                        return Some((*x as u16, *y as u16));
                    }
                    None
                }
                Expression::StringLit(s) => {
                    let (xs, ys) = s.split_once(',')?;
                    let x = xs.trim().parse::<u16>().ok()?;
                    let y = ys.trim().parse::<u16>().ok()?;
                    Some((x, y))
                }
                _ => None,
            }
        }

        let mut map = String::new();
        let mut npc = None;
        let mut on_enter = false;
        let mut after = None;
        let mut priority = None;
        let mut npc_id = None;
        let mut sign_id = None;
        let mut coords: Vec<(u16, u16)> = Vec::new();
        let mut toggle_id = None;
        let mut script_id = None;
        let mut default_hidden = false;
        let mut no_talk = false;
        let mut name = String::new();

        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RParen) | None | Some(Token::Eof) => break,
                _ => {
                    let key = self.expect_ident()?;
                    self.expect_peek(&Token::Equals)?;
                    let value = self.parse_expression()?;
                    match key.as_str() {
                        "map" => {
                            if let Expression::StringLit(s) = &value {
                                map = s.clone();
                            }
                        }
                        "name" => {
                            if let Expression::StringLit(s) = &value {
                                name = s.clone();
                            }
                        }
                        "npc" => match &value {
                            Expression::NumberLit(n) => npc_id = Some(*n as u8),
                            Expression::StringLit(s) => match s.parse::<u8>() {
                                Ok(n) => npc_id = Some(n),
                                Err(_) => npc = Some(s.clone()),
                            },
                            _ => {}
                        },
                        "sign" => match &value {
                            Expression::NumberLit(n) => sign_id = Some(*n as u8),
                            Expression::StringLit(s) => {
                                if let Ok(n) = s.parse::<u8>() {
                                    sign_id = Some(n);
                                }
                            }
                            _ => {}
                        },
                        "coord" | "coords" | "tile" | "tiles" => {
                            if let Some(c) = coord_from_expr(&value) {
                                coords.push(c);
                            } else if let Expression::ArrayLit(items) = &value {
                                for it in items {
                                    if let Some(c) = coord_from_expr(it) {
                                        coords.push(c);
                                    }
                                }
                            }
                        }
                        "toggle" | "toggleId" => {
                            if let Expression::StringLit(s) = &value {
                                toggle_id = Some(s.clone());
                            }
                        }
                        "script" | "scriptId" => {
                            if let Expression::StringLit(s) = &value {
                                script_id = Some(s.clone());
                            }
                        }
                        "hidden" | "defaultHidden" => {
                            if let Expression::BoolLit(b) = &value {
                                default_hidden = *b;
                            }
                        }
                        "no_talk" | "noTalk" => {
                            if let Expression::BoolLit(b) = &value {
                                no_talk = *b;
                            }
                        }
                        "on_enter" | "onEnter" => {
                            if let Expression::BoolLit(b) = &value {
                                on_enter = *b;
                            }
                        }
                        "after" => {
                            if let Expression::StringLit(s) = &value {
                                after = Some(s.clone());
                            }
                        }
                        "priority" => {
                            if let Expression::NumberLit(n) = &value {
                                priority = Some(*n as i32);
                            }
                        }
                        _ => {}
                    }
                    self.skip_noise();
                    if self.peek() == Some(&Token::Comma) {
                        self.advance();
                    }
                }
            }
        }
        self.expect_peek(&Token::RParen).ok();

        Ok(TriggerCondition {
            map,
            npc,
            on_enter,
            after,
            priority,
            npc_id,
            sign_id,
            coords,
            name,
            toggle_id,
            script_id,
            default_hidden,
            no_talk,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_run_block(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveRun)?;
        self.skip_noise();

        match self.peek() {
            Some(Token::RawBlock(js)) => {
                let js = js.clone();
                self.advance();
                let end_span = self.current_span();
                Ok(StoryStmt::Run {
                    js,
                    span: merge_span(&span, &end_span),
                })
            }
            _ => Err(ParseError::UnexpectedToken {
                expected: vec!["@run { ... }".into()],
                found: self.peek().cloned().unwrap_or(Token::Eof),
                span: self.current_span(),
            }),
        }
    }

    fn parse_story_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        match self.peek() {
            Some(Token::DirectiveRun) => self.parse_run_block(),
            Some(Token::DirectiveSpeaker) => self.parse_speaker_stmt(),
            Some(Token::DirectiveSay) => self.parse_say_stmt(),
            Some(Token::DirectiveChoice) => self.parse_choice_stmt(),
            Some(Token::DirectiveIf) => self.parse_if_stmt(),
            Some(Token::DirectiveEach) => self.parse_each_stmt(),
            Some(Token::DirectiveCommand) => self.parse_directive_command_stmt(),
            Some(Token::Identifier(name)) if name == "return" => {
                let span = self.current_span();
                self.advance();
                Ok(StoryStmt::Return { span })
            }
            Some(Token::Identifier(_)) => {
                if self.peek_n(1) == Some(&Token::Equals) {
                    self.parse_assign_stmt()
                } else {
                    self.parse_command_stmt()
                }
            }
            Some(tok) => Err(ParseError::UnexpectedToken {
                expected: vec!["@speaker, @say, @choice, @if, @each, or assignment".into()],
                found: tok.clone(),
                span: self.current_span(),
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec!["story statement".into()],
                span: self.current_span(),
            }),
        }
    }

    fn parse_speaker_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveSpeaker)?;
        let (name, portrait, texts, end_span) = self.parse_speech_body(span.clone())?;
        Ok(StoryStmt::Speaker {
            name,
            portrait,
            texts,
            span: end_span,
        })
    }

    fn parse_say_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveSay)?;
        let (name, portrait, texts, end_span) = self.parse_speech_body(span.clone())?;
        Ok(StoryStmt::Say {
            name,
            portrait,
            texts,
            span: end_span,
        })
    }

    /// Parse the `(name[, portrait = "id"]) { "text" ... }` body shared by `@speaker` and `@say`.
    fn parse_speech_body(
        &mut self,
        span: SourceSpan,
    ) -> Result<
        (
            Expression,
            Option<Expression>,
            Vec<LocalizedText>,
            SourceSpan,
        ),
        ParseError,
    > {
        self.expect_peek(&Token::LParen)?;
        let name = self.parse_expression()?;
        let mut portrait = None;
        self.skip_noise();
        while self.peek() == Some(&Token::Comma) {
            self.advance();
            self.skip_noise();
            if matches!(self.peek(), Some(Token::RParen) | Some(Token::Eof) | None) {
                break;
            }
            if matches!(self.peek(), Some(Token::Identifier(k)) if k == "portrait")
                && self.peek_n(1) == Some(&Token::Equals)
            {
                let _key = self.expect_ident()?;
                self.expect_peek(&Token::Equals)?;
                portrait = Some(self.parse_expression()?);
            } else {
                let found = self.peek().cloned().unwrap_or(Token::Eof);
                return Err(ParseError::UnexpectedToken {
                    expected: vec!["portrait = <expr>".into()],
                    found,
                    span: self.current_span(),
                });
            }
            self.skip_noise();
        }
        self.expect_peek(&Token::RParen)?;
        self.expect_peek(&Token::LBrace)?;
        let mut texts: Vec<LocalizedText> = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::StringLit(_)) => {
                    texts.push(LocalizedText::Plain(self.expect_string()?));
                }
                Some(Token::DirectiveT) => {
                    self.advance(); // consume `@t`
                    texts.push(LocalizedText::Localized(self.parse_t_pairs()?));
                }
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => break,
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        let end_span = merge_span(&span, &self.current_span());
        Ok((name, portrait, texts, end_span))
    }

    fn parse_choice_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveChoice)?;
        self.expect_peek(&Token::LBrace)?;
        let mut options = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::DirectiveOption) => options.push(self.parse_option()?),
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => break,
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(StoryStmt::Choice {
            options,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_option(&mut self) -> Result<ChoiceOption, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveOption)?;
        self.expect_peek(&Token::LParen)?;
        let label = self.parse_localized_text()?;
        self.expect_peek(&Token::RParen)?;
        self.expect_peek(&Token::LBrace)?;
        let mut body = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => body.push(self.parse_story_stmt()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(ChoiceOption {
            label,
            body,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_if_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveIf)?;
        self.expect_peek(&Token::LParen)?;
        let condition = self.parse_expression()?;
        self.expect_peek(&Token::RParen)?;
        self.expect_peek(&Token::LBrace)?;
        let mut then_branch = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => then_branch.push(self.parse_story_stmt()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();

        let mut else_branch = Vec::new();
        self.skip_noise();
        if self.peek() == Some(&Token::DirectiveElse) {
            self.advance();
            self.skip_noise();
            if self.peek() == Some(&Token::DirectiveIf) {
                self.expect_keyword(Token::DirectiveIf)?;
                self.expect_peek(&Token::LParen)?;
                let elif_cond = self.parse_expression()?;
                self.expect_peek(&Token::RParen)?;
                self.expect_peek(&Token::LBrace)?;
                let mut elif_then = Vec::new();
                loop {
                    self.skip_noise();
                    match self.peek() {
                        Some(Token::RBrace) | Some(Token::Eof) | None => break,
                        _ => elif_then.push(self.parse_story_stmt()?),
                    }
                }
                self.expect_peek(&Token::RBrace).ok();
                let mut elif_else = Vec::new();
                self.skip_noise();
                if self.peek() == Some(&Token::DirectiveElse) {
                    self.advance();
                    self.skip_noise();
                    if self.peek() == Some(&Token::LBrace) {
                        self.expect_peek(&Token::LBrace)?;
                        loop {
                            self.skip_noise();
                            match self.peek() {
                                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                                _ => elif_else.push(self.parse_story_stmt()?),
                            }
                        }
                        self.expect_peek(&Token::RBrace).ok();
                    }
                }
                else_branch = vec![StoryStmt::If {
                    condition: elif_cond,
                    then_branch: elif_then,
                    else_branch: elif_else,
                    span: self.current_span(),
                }];
            } else {
                self.expect_peek(&Token::LBrace)?;
                loop {
                    self.skip_noise();
                    match self.peek() {
                        Some(Token::RBrace) | Some(Token::Eof) | None => break,
                        _ => else_branch.push(self.parse_story_stmt()?),
                    }
                }
                self.expect_peek(&Token::RBrace).ok();
            }
        }

        Ok(StoryStmt::If {
            condition,
            then_branch,
            else_branch,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_each_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveEach)?;
        let item_var = self.expect_ident()?;
        if let Some(Token::Identifier(s)) = self.peek() {
            if s == "in" {
                self.advance();
            }
        }
        let source = self.parse_expression()?;
        self.expect_peek(&Token::LBrace)?;
        let mut body = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => body.push(self.parse_story_stmt()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(StoryStmt::Each {
            item_var,
            source,
            body,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_assign_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        let name = self.expect_ident()?;
        self.expect_peek(&Token::Equals)?;
        let value = self.parse_expression()?;
        Ok(StoryStmt::Assign {
            name,
            value,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_command_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        let name = match self.advance() {
            Some(SpannedToken {
                token: Token::Identifier(s),
                ..
            }) => s,
            Some(st) => format!("{:?}", st.token),
            None => {
                return Err(ParseError::UnexpectedEof {
                    expected: vec!["command name".into()],
                    span: self.current_span(),
                })
            }
        };
        let mut args = Vec::new();
        self.skip_noise();
        if self.peek() == Some(&Token::LParen) {
            self.advance();
            loop {
                self.skip_noise();
                match self.peek() {
                    Some(Token::RParen) | None | Some(Token::Eof) => break,
                    _ => {
                        args.push(self.parse_expression()?);
                        if self.peek() == Some(&Token::Comma) {
                            self.advance();
                        }
                    }
                }
            }
            self.expect_peek(&Token::RParen).ok();
        }
        Ok(StoryStmt::Command {
            name,
            args,
            span: merge_span(&span, &self.current_span()),
        })
    }

    /// Parse `@Command("api_func", arg1, arg2, ...)` — directive escape hatch
    /// for calling arbitrary game.* API functions.
    ///
    /// The first string argument becomes the command name, and the remaining
    /// arguments are passed as-is.
    fn parse_directive_command_stmt(&mut self) -> Result<StoryStmt, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveCommand)?;

        if self.peek() != Some(&Token::LParen) {
            return Err(ParseError::UnexpectedToken {
                expected: vec!["\"(\" after @command".into()],
                found: self.peek().cloned().unwrap_or(Token::Eof),
                span: self.current_span(),
            });
        }
        self.advance();

        let mut args = Vec::new();
        self.skip_noise();
        loop {
            match self.peek() {
                Some(Token::RParen) | None | Some(Token::Eof) => break,
                _ => {
                    args.push(self.parse_expression()?);
                    self.skip_noise();
                    if self.peek() == Some(&Token::Comma) {
                        self.advance();
                        self.skip_noise();
                    }
                }
            }
        }
        self.expect_peek(&Token::RParen).ok();

        // The first argument (must be a string) is the command name.
        // Remaining args are the command arguments.
        if args.is_empty() {
            return Err(ParseError::UnexpectedToken {
                expected: vec!["command name (string) as first argument".into()],
                found: Token::RParen,
                span: self.current_span(),
            });
        }
        let name = match &args[0] {
            Expression::StringLit(s) => s.clone(),
            _ => {
                return Err(ParseError::UnexpectedToken {
                    expected: vec!["string literal as @command name".into()],
                    found: Token::Identifier(format!("{:?}", args[0])),
                    span: span,
                });
            }
        };
        let cmd_args = args.into_iter().skip(1).collect();

        Ok(StoryStmt::Command {
            name,
            args: cmd_args,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_ui_block(&mut self) -> Result<UiBlock, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::KeywordUi)?;
        self.expect_peek(&Token::LBrace)?;
        let mut components = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => components.push(self.parse_component()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(UiBlock {
            components,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_component(&mut self) -> Result<UiComponent, ParseError> {
        let span = self.current_span();
        let id: Option<String> = if matches!(self.peek(), Some(Token::Identifier(_)))
            && self.peek_n(1) == Some(&Token::Equals)
        {
            let name = self.expect_ident()?;
            self.advance();
            Some(name)
        } else {
            None
        };

        let comp_type = self.expect_ident()?;
        let custom_decl = self.component_decls.get(&comp_type).cloned();
        if !VALID_COMPONENT_TYPES.contains(&comp_type.as_str()) && custom_decl.is_none() {
            let mut valid: Vec<String> = VALID_COMPONENT_TYPES
                .iter()
                .map(|s| s.to_string())
                .collect();
            valid.extend(self.component_decls.keys().cloned());
            return Err(ParseError::InvalidComponentType {
                found: comp_type.clone(),
                valid,
                span: self.current_span(),
            });
        }

        let expr_arg: Option<Expression> = if self.peek() == Some(&Token::LParen) {
            self.advance();
            let expr = self.parse_expression()?;
            self.expect_peek(&Token::RParen)?;
            Some(expr)
        } else {
            None
        };

        self.expect_peek(&Token::LBrace)?;
        let mut props = self.parse_component_props()?;
        if let Some(ref id_str) = id {
            props.id = Some(id_str.clone());
        }

        let mut children = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => children.push(self.parse_component()?),
            }
        }
        self.expect_peek(&Token::RBrace).ok();

        let end_span = merge_span(&span, &self.current_span());
        match comp_type.as_str() {
            "panel" => Ok(UiComponent::Panel {
                props,
                children,
                span: end_span,
            }),
            "container" => Ok(UiComponent::Container {
                props,
                children,
                span: end_span,
            }),
            "text" => {
                let content = localized_from_expr(expr_arg);
                Ok(UiComponent::Text {
                    content,
                    props,
                    span: end_span,
                })
            }
            "button" => {
                let label = localized_from_expr(expr_arg);
                Ok(UiComponent::Button {
                    label,
                    props,
                    span: end_span,
                })
            }
            "list" => {
                // Accept positional `list("{rows}")` / `list("rows")` / `list(rows)`
                // as well as `source = …` inside `{ … }`; lift `source` / `format`
                // out of `props.custom` so they do not leak as unknown fields.
                let prop_source = props.custom.remove("source");
                let format = match props.custom.remove("format") {
                    Some(Expression::StringLit(s)) => Some(s),
                    _ => None,
                };
                let source = match expr_arg.or(prop_source) {
                    Some(Expression::StringLit(s)) if !s.is_empty() && !s.starts_with('{') => {
                        Expression::Variable(s)
                    }
                    Some(expr) => expr,
                    None => Expression::Variable("items".into()),
                };
                Ok(UiComponent::List {
                    source,
                    format,
                    props,
                    span: end_span,
                })
            }
            "image" => {
                let src = match expr_arg {
                    Some(Expression::StringLit(s)) => s,
                    _ => String::new(),
                };
                Ok(UiComponent::Image {
                    src,
                    props,
                    span: end_span,
                })
            }
            "input" => Ok(UiComponent::Input {
                props,
                span: end_span,
            }),
            "dropdown" => Ok(UiComponent::Dropdown {
                props,
                span: end_span,
            }),
            "tile" => {
                let tile_id = expr_arg.unwrap_or(Expression::NumberLit(0.0));
                Ok(UiComponent::Tile {
                    tile_id,
                    props,
                    span: end_span,
                })
            }
            "divider" => {
                let tiles = props.tiles.clone().unwrap_or_default();
                Ok(UiComponent::Divider {
                    tiles,
                    props,
                    span: end_span,
                })
            }
            "flex_list" => {
                let prop_source = props.custom.remove("source");
                let format = match props.custom.remove("format") {
                    Some(Expression::StringLit(s)) => Some(s),
                    _ => None,
                };
                let source = match expr_arg.or(prop_source) {
                    Some(Expression::StringLit(s)) if !s.is_empty() && !s.starts_with('{') => {
                        Expression::Variable(s)
                    }
                    Some(expr) => expr,
                    None => Expression::Variable("items".into()),
                };
                Ok(UiComponent::FlexList {
                    source,
                    format,
                    props,
                    span: end_span,
                })
            }
            "cursor" => Ok(UiComponent::Cursor {
                props,
                span: end_span,
            }),
            "bracket" => Ok(UiComponent::Bracket {
                props,
                span: end_span,
            }),
            "pixel_rect" => Ok(UiComponent::PixelRect {
                props,
                span: end_span,
            }),
            _ => {
                // Checked against `component_decls` at the top of this fn.
                let decl = custom_decl.expect("custom component decl looked up above");
                validate_custom_props(&decl, &props, &end_span)?;
                Ok(UiComponent::Custom {
                    name: comp_type,
                    props,
                    span: end_span,
                })
            }
        }
    }

    fn parse_component_props(&mut self) -> Result<ComponentProps, ParseError> {
        let mut props = ComponentProps {
            id: None,
            width: None,
            height: None,
            padding: None,
            margin: None,
            align: None,
            on_click: None,
            flex_grow: None,
            visible: None,
            custom: HashMap::default(),
            span: self.current_span(),
            rect: None,
            style: None,
            value: None,
            color: None,
            font: None,
            wrap: None,
            line_spacing: None,
            scale: None,
            tile_id: None,
            tiles: None,
            repeat: None,
            orientation: None,
            cursor: None,
            selected: None,
            max_visible: None,
            footer: None,
            item_template: None,
            item_layout: None,
            gap: None,
            clip: None,
            flip_x: None,
            flip_y: None,
            palette: None,
        };
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::Identifier(_)) => {
                    if self.peek_n(1) == Some(&Token::Equals) {
                        if let Some(Token::Identifier(_)) = self.peek_n(2) {
                            if matches!(self.peek_n(3), Some(Token::LParen) | Some(Token::LBrace)) {
                                break; // child component, not a property
                            }
                        }
                    } else if matches!(self.peek_n(1), Some(Token::LParen) | Some(Token::LBrace)) {
                        break; // bare component, not a property (`text("...")` or `panel {`)
                    }

                    let key = self.expect_ident()?;
                    if self.peek() != Some(&Token::Equals) {
                        break;
                    }
                    // Special case: rect = { tx: N, ty: N, tw: N, th: N }
                    if key == "rect" && self.peek_n(1) == Some(&Token::LBrace) {
                        self.advance(); // consume '='
                        props.rect = Some(self.parse_rect_def()?);
                        continue;
                    }
                    self.advance();
                    let val = self.parse_expression()?;
                    match key.as_str() {
                        "width" => props.width = Some(val),
                        "height" => props.height = Some(val),
                        "padding" => {
                            props.padding = Some(match &val {
                                Expression::NumberLit(n) => vec![Expression::NumberLit(*n); 4],
                                other => vec![other.clone()],
                            })
                        }
                        "margin" => {
                            props.margin = Some(match &val {
                                Expression::NumberLit(n) => vec![Expression::NumberLit(*n); 4],
                                other => vec![other.clone()],
                            })
                        }
                        "align" => {
                            if let Expression::StringLit(s) = &val {
                                props.align = Some(s.clone());
                            }
                        }
                        "on_click" => match &val {
                            Expression::StringLit(s) => props.on_click = Some(s.clone()),
                            Expression::Variable(v) => props.on_click = Some(v.clone()),
                            _ => {}
                        },
                        "flex_grow" => {
                            if let Expression::NumberLit(n) = val {
                                props.flex_grow = Some(n as u32);
                            }
                        }
                        // Non-bool `visible` (e.g. the `"{binding}"` template form) must
                        // survive into the JSON output, where the runtime's `Visibility`
                        // deserializer accepts a bool or a template string.
                        "visible" => {
                            if let Expression::BoolLit(b) = &val {
                                props.visible = Some(*b);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        // ─── pokered-specific props ───
                        "style" => {
                            if let Expression::StringLit(s) = &val {
                                props.style = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "value" => {
                            if let Expression::StringLit(s) = &val {
                                props.value = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "color" => {
                            if let Expression::StringLit(s) = &val {
                                props.color = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "font" => {
                            if let Expression::StringLit(s) = &val {
                                props.font = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "wrap" => {
                            if let Expression::StringLit(s) = &val {
                                props.wrap = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "line_spacing" => {
                            if let Expression::NumberLit(n) = &val {
                                props.line_spacing = Some(*n as u32);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "scale" => {
                            if let Expression::NumberLit(n) = &val {
                                props.scale = Some(*n as u32);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "tile_id" => props.tile_id = Some(val),
                        "tiles" => {
                            if let Expression::ArrayLit(items) = val {
                                props.tiles = Some(items);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "repeat" => {
                            if let Expression::NumberLit(n) = &val {
                                props.repeat = Some(*n as u32);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "orientation" => {
                            if let Expression::StringLit(s) = &val {
                                props.orientation = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "cursor" => props.cursor = Some(val),
                        "selected" => props.selected = Some(val),
                        "max_visible" => {
                            if let Expression::NumberLit(n) = &val {
                                props.max_visible = Some(*n as u32);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "footer" => {
                            if let Expression::StringLit(s) = &val {
                                props.footer = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "item_template" => props.item_template = Some(val),
                        "item_layout" => {
                            if let Expression::ArrayLit(items) = val {
                                props.item_layout = Some(items);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "gap" => {
                            if let Expression::NumberLit(n) = &val {
                                props.gap = Some(*n as u32);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "clip" => {
                            if let Expression::BoolLit(b) = &val {
                                props.clip = Some(*b);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "flip_x" => {
                            if let Expression::BoolLit(b) = &val {
                                props.flip_x = Some(*b);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "flip_y" => {
                            if let Expression::BoolLit(b) = &val {
                                props.flip_y = Some(*b);
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        "palette" => {
                            if let Expression::StringLit(s) = &val {
                                props.palette = Some(s.clone());
                            } else {
                                props.custom.insert(key, val);
                            }
                        }
                        _ => {
                            props.custom.insert(key, val);
                        }
                    }
                }
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => break,
            }
        }
        Ok(props)
    }

    fn parse_rect_def(&mut self) -> Result<RectDef, ParseError> {
        let span = self.current_span();
        self.expect_peek(&Token::LBrace)?;
        let mut tx = None;
        let mut ty = None;
        let mut tw = None;
        let mut th = None;
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::Identifier(_)) => {
                    let key = self.expect_ident()?;
                    self.expect_peek(&Token::Colon)?;
                    let val = self.parse_expression()?;
                    match key.as_str() {
                        "tx" => tx = Some(val),
                        "ty" => ty = Some(val),
                        "tw" => tw = Some(val),
                        "th" => th = Some(val),
                        _ => {}
                    }
                    self.skip_noise();
                    if self.peek() == Some(&Token::Comma) {
                        self.advance();
                    }
                }
                Some(Token::RBrace) => break,
                _ => break,
            }
        }
        self.expect_peek(&Token::RBrace)?;
        let end_span = self.current_span();
        Ok(RectDef {
            tx: tx.unwrap_or(Expression::NumberLit(0.0)),
            ty: ty.unwrap_or(Expression::NumberLit(0.0)),
            tw: tw.unwrap_or(Expression::NumberLit(0.0)),
            th: th.unwrap_or(Expression::NumberLit(0.0)),
            span: merge_span(&span, &end_span),
        })
    }

}
