impl Parser {
    fn parse_theme(&mut self) -> Result<Theme, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveTheme)?;
        let name = self.expect_ident()?;
        self.expect_peek(&Token::LBrace)?;
        let mut tokens = HashMap::default();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::Identifier(_)) => {
                    let key = self.expect_ident()?;
                    self.expect_peek(&Token::Equals)?;
                    let val = self.expect_string()?;
                    tokens.insert(key, val);
                }
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => break,
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(Theme {
            name,
            tokens,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_style(&mut self) -> Result<Style, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveStyle)?;
        let name = self.expect_ident()?;
        let extends = if self.peek() == Some(&Token::Colon) {
            self.advance();
            Some(self.expect_ident()?)
        } else {
            None
        };
        self.expect_peek(&Token::LBrace)?;
        let mut properties = HashMap::default();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::Identifier(_)) => {
                    let key = self.expect_ident()?;
                    self.expect_peek(&Token::Equals)?;
                    let val = self.parse_expression()?;
                    properties.insert(key, val);
                }
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => break,
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(Style {
            name,
            extends,
            properties,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_atlas(&mut self) -> Result<Atlas, ParseError> {
        let span = self.current_span();
        self.expect_keyword(Token::DirectiveAtlas)?;
        let name = self.expect_string()?;
        self.expect_peek(&Token::LBrace)?;
        let mut source = String::new();
        let mut regions = Vec::new();
        loop {
            self.skip_noise();
            match self.peek() {
                Some(Token::Identifier(key)) if key == "source" => {
                    self.advance();
                    self.expect_peek(&Token::Equals)?;
                    source = self.expect_string()?;
                }
                Some(Token::Identifier(key)) if key == "regions" => {
                    self.advance();
                    self.expect_peek(&Token::Equals)?;
                    self.expect_peek(&Token::LBrace)?;
                    loop {
                        self.skip_noise();
                        match self.peek() {
                            Some(Token::Identifier(_)) => {
                                let rname = self.expect_ident()?;
                                self.expect_peek(&Token::Equals)?;
                                regions.push(self.parse_atlas_region(rname)?);
                            }
                            Some(Token::RBrace) | Some(Token::Eof) | None => break,
                            _ => break,
                        }
                    }
                    self.expect_peek(&Token::RBrace).ok();
                }
                Some(Token::RBrace) | Some(Token::Eof) | None => break,
                _ => break,
            }
        }
        self.expect_peek(&Token::RBrace).ok();
        Ok(Atlas {
            name,
            source,
            regions,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_atlas_region(&mut self, name: String) -> Result<AtlasRegion, ParseError> {
        let span = self.current_span();
        self.expect_peek(&Token::LBracket)?;
        let x = self.parse_number()?;
        self.expect_peek(&Token::Comma)?;
        let y = self.parse_number()?;
        self.expect_peek(&Token::Comma)?;
        let w = self.parse_number()?;
        self.expect_peek(&Token::Comma)?;
        let h = self.parse_number()?;
        let mut nine_slice = None;
        self.skip_noise();
        if self.peek() == Some(&Token::Comma) {
            self.advance();
            self.skip_noise();
            if let Some(Token::Identifier(s)) = self.peek() {
                if s == "slice" {
                    self.advance();
                    self.expect_peek(&Token::Equals)?;
                    nine_slice = Some(self.parse_slice_value()?);
                }
            }
        }
        self.expect_peek(&Token::RBracket).ok();
        Ok(AtlasRegion {
            name,
            x,
            y,
            w,
            h,
            nine_slice,
            span: merge_span(&span, &self.current_span()),
        })
    }

    fn parse_number(&mut self) -> Result<u32, ParseError> {
        match self.advance() {
            Some(SpannedToken {
                token: Token::NumberLit(n),
                ..
            }) => Ok(n as u32),
            Some(st) => Err(ParseError::UnexpectedToken {
                expected: vec!["number".into()],
                found: st.token,
                span: st.span,
            }),
            None => Err(ParseError::UnexpectedEof {
                expected: vec!["number".into()],
                span: self.current_span(),
            }),
        }
    }

    fn parse_slice_value(&mut self) -> Result<[u32; 4], ParseError> {
        if self.peek() == Some(&Token::LBracket) {
            self.advance();
            let t = self.parse_number()?;
            self.skip_noise();
            self.expect_peek(&Token::Comma)?;
            let r = self.parse_number()?;
            self.skip_noise();
            self.expect_peek(&Token::Comma)?;
            let b = self.parse_number()?;
            self.skip_noise();
            self.expect_peek(&Token::Comma)?;
            let l = self.parse_number()?;
            self.expect_peek(&Token::RBracket)?;
            Ok([t, r, b, l])
        } else {
            let v = self.parse_number()?;
            Ok([v, v, v, v])
        }
    }
}

