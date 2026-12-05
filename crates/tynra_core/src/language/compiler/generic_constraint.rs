use crate::language::syntax::token::{Token, TokenKind};

const MAX_PREDICATE_DEPTH: usize = 128;
const MAX_PREDICATE_NODES: usize = 1_024;
const MAX_QUALIFIED_NAME_SEGMENTS: usize = 64;
const MAX_CONSTRAINT_BYTES: usize = 16_384;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Predicate {
    Type(String),
    Not(Box<Self>),
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ConstraintParseError;

impl Predicate {
    pub(crate) fn map_types(
        &self,
        map: &mut impl FnMut(&str) -> Result<String, ConstraintParseError>,
    ) -> Result<Self, ConstraintParseError> {
        Ok(match self {
            Self::Type(name) => Self::Type(map(name)?),
            Self::Not(inner) => Self::Not(Box::new(inner.map_types(map)?)),
            Self::And(left, right) => Self::And(Box::new(left.map_types(map)?), Box::new(right.map_types(map)?)),
            Self::Or(left, right) => Self::Or(Box::new(left.map_types(map)?), Box::new(right.map_types(map)?)),
        })
    }

    pub(crate) fn accepts(&self, candidate: &str) -> bool {
        match self {
            Self::Type(identity) => identity == candidate,
            Self::Not(inner) => !inner.accepts(candidate),
            Self::And(left, right) => left.accepts(candidate) && right.accepts(candidate),
            Self::Or(left, right) => left.accepts(candidate) || right.accepts(candidate),
        }
    }

    pub(crate) fn parse_canonical(source: &str) -> Result<Self, ConstraintParseError> {
        parse_canonical(source)
    }

    pub(crate) fn canonical(&self) -> String {
        let mut output = String::new();
        self.write_canonical(&mut output, 0);
        output
    }

    pub(crate) fn for_each_type(&self, visit: &mut impl FnMut(&str)) {
        match self {
            Self::Type(name) => visit(name),
            Self::Not(inner) => inner.for_each_type(visit),
            Self::And(left, right) | Self::Or(left, right) => {
                left.for_each_type(visit);
                right.for_each_type(visit);
            }
        }
    }

    fn write_canonical(&self, output: &mut String, parent_precedence: u8) {
        let precedence = match self {
            Self::Type(_) => 4,
            Self::Not(_) => 3,
            Self::And(_, _) => 2,
            Self::Or(_, _) => 1,
        };
        let needs_parentheses = precedence < parent_precedence;
        if needs_parentheses {
            output.push('(');
        }
        match self {
            Self::Type(identity) => output.push_str(identity),
            Self::Not(inner) => {
                output.push('!');
                inner.write_canonical(output, precedence);
            }
            Self::And(left, right) => {
                left.write_canonical(output, precedence);
                output.push('&');
                right.write_canonical(output, precedence + 1);
            }
            Self::Or(left, right) => {
                left.write_canonical(output, precedence);
                output.push('|');
                right.write_canonical(output, precedence + 1);
            }
        }
        if needs_parentheses {
            output.push(')');
        }
    }
}

pub(crate) fn parse_tokens(tokens: &[Token]) -> Result<(Predicate, usize), ConstraintParseError> {
    let mut parser = TokenParser {
        tokens,
        offset: 0,
        nodes: 0,
        depth: 0,
        internal_names: false,
    };
    let predicate = parser.parse_or()?;
    if predicate.canonical().len() > MAX_CONSTRAINT_BYTES {
        return Err(ConstraintParseError);
    }
    Ok((predicate, parser.offset))
}

pub(crate) fn parse_canonical(source: &str) -> Result<Predicate, ConstraintParseError> {
    if source.len() > MAX_CONSTRAINT_BYTES || source.is_empty() {
        return Err(ConstraintParseError);
    }
    let mut tokens = Vec::new();
    let bytes = source.as_bytes();
    let mut offset = 0;
    while offset < bytes.len() {
        if bytes[offset].is_ascii_whitespace() {
            offset += 1;
            continue;
        }
        let kind = match bytes[offset] {
            b'!' => Some(TokenKind::Bang),
            b'&' => Some(TokenKind::Amp),
            b'|' => Some(TokenKind::Pipe),
            b'(' => Some(TokenKind::LParen),
            b')' => Some(TokenKind::RParen),
            b'@' => Some(TokenKind::At),
            b':' if bytes.get(offset + 1) == Some(&b':') => Some(TokenKind::ColonColon),
            byte if byte == b'_' || byte.is_ascii_alphabetic() => None,
            _ => return Err(ConstraintParseError),
        };
        if let Some(kind) = kind {
            let length = if kind == TokenKind::ColonColon { 2 } else { 1 };
            tokens.push(Token {
                kind,
                text: source[offset..offset + length].to_owned(),
                pos: offset,
                end: offset + length,
            });
            offset += length;
            continue;
        }
        let start = offset;
        while offset < bytes.len() && (bytes[offset] == b'_' || bytes[offset].is_ascii_alphanumeric()) {
            offset += 1;
        }
        tokens.push(Token {
            kind: TokenKind::Ident,
            text: source[start..offset].to_owned(),
            pos:  start,
            end:  offset,
        });
    }
    let mut parser = TokenParser {
        tokens:         &tokens,
        offset:         0,
        nodes:          0,
        depth:          0,
        internal_names: true,
    };
    let predicate = parser.parse_or()?;
    if parser.offset != tokens.len() {
        return Err(ConstraintParseError);
    }
    let canonical = predicate.canonical();
    if canonical.len() > MAX_CONSTRAINT_BYTES || canonical != source {
        return Err(ConstraintParseError);
    }
    Ok(predicate)
}

struct TokenParser<'a> {
    tokens:         &'a [Token],
    offset:         usize,
    nodes:          usize,
    depth:          usize,
    internal_names: bool,
}

impl TokenParser<'_> {
    fn parse_or(&mut self) -> Result<Predicate, ConstraintParseError> {
        let mut predicate = self.parse_and()?;
        while self.current() == Some(TokenKind::Pipe) {
            self.offset += 1;
            let right = self.parse_and()?;
            predicate = self.node(Predicate::Or(Box::new(predicate), Box::new(right)))?;
        }
        Ok(predicate)
    }

    fn parse_and(&mut self) -> Result<Predicate, ConstraintParseError> {
        let mut predicate = self.parse_unary()?;
        while self.current() == Some(TokenKind::Amp) {
            self.offset += 1;
            let right = self.parse_unary()?;
            predicate = self.node(Predicate::And(Box::new(predicate), Box::new(right)))?;
        }
        Ok(predicate)
    }

    fn parse_unary(&mut self) -> Result<Predicate, ConstraintParseError> {
        match self.current() {
            Some(TokenKind::Bang) => {
                self.offset += 1;
                self.enter()?;
                let inner = self.parse_unary();
                self.depth -= 1;
                self.node(Predicate::Not(Box::new(inner?)))
            }
            Some(TokenKind::LParen) => {
                self.offset += 1;
                self.enter()?;
                let predicate = self.parse_or();
                self.depth -= 1;
                let predicate = predicate?;
                if self.current() != Some(TokenKind::RParen) {
                    return Err(ConstraintParseError);
                }
                self.offset += 1;
                Ok(predicate)
            }
            Some(TokenKind::Ident) => self.parse_type_name(),
            Some(TokenKind::At) if self.internal_names => self.parse_internal_type_name(),
            _ => Err(ConstraintParseError),
        }
    }

    fn parse_type_name(&mut self) -> Result<Predicate, ConstraintParseError> {
        let mut name = self.tokens.get(self.offset).ok_or(ConstraintParseError)?.text.clone();
        self.offset += 1;
        let mut segments = 1;
        while self.current() == Some(TokenKind::ColonColon) {
            self.offset += 1;
            let segment = self.tokens.get(self.offset).ok_or(ConstraintParseError)?;
            if segment.kind != TokenKind::Ident {
                return Err(ConstraintParseError);
            }
            name.push_str("::");
            name.push_str(&segment.text);
            self.offset += 1;
            segments += 1;
            if segments > MAX_QUALIFIED_NAME_SEGMENTS {
                return Err(ConstraintParseError);
            }
        }
        self.node(Predicate::Type(name))
    }

    fn parse_internal_type_name(&mut self) -> Result<Predicate, ConstraintParseError> {
        self.offset += 1;
        let mut name = String::from("@");
        let first = self.tokens.get(self.offset).ok_or(ConstraintParseError)?;
        if first.kind != TokenKind::Ident {
            return Err(ConstraintParseError);
        }
        name.push_str(&first.text);
        self.offset += 1;
        let mut segments = 1;
        while self.current() == Some(TokenKind::ColonColon) {
            self.offset += 1;
            let segment = self.tokens.get(self.offset).ok_or(ConstraintParseError)?;
            if segment.kind != TokenKind::Ident {
                return Err(ConstraintParseError);
            }
            name.push_str("::");
            name.push_str(&segment.text);
            self.offset += 1;
            segments += 1;
            if segments > MAX_QUALIFIED_NAME_SEGMENTS {
                return Err(ConstraintParseError);
            }
        }
        self.node(Predicate::Type(name))
    }

    fn current(&self) -> Option<TokenKind> {
        self.tokens.get(self.offset).map(|token| token.kind)
    }

    fn node(&mut self, predicate: Predicate) -> Result<Predicate, ConstraintParseError> {
        self.nodes += 1;
        if self.nodes > MAX_PREDICATE_NODES {
            return Err(ConstraintParseError);
        }
        Ok(predicate)
    }

    fn enter(&mut self) -> Result<(), ConstraintParseError> {
        self.depth += 1;
        if self.depth > MAX_PREDICATE_DEPTH {
            return Err(ConstraintParseError);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_precedence_and_evaluates_nominal_atoms() {
        let predicate = parse_canonical("i64|u8&!(String|Char)").expect("valid expression");
        assert_eq!(predicate.canonical(), "i64|u8&!(String|Char)");
        assert!(predicate.accepts("i64"));
        assert!(predicate.accepts("u8"));
        assert!(!predicate.accepts("String"));
    }

    #[test]
    fn rejects_malformed_and_over_limit_predicates() {
        for malformed in ["", "i64&", "|i64", "(i64", "i64)", "i64&&u8", "i64::", "123"] {
            assert!(parse_canonical(malformed).is_err(), "accepted {malformed:?}");
        }

        let over_depth = format!("{}i64", "!".repeat(MAX_PREDICATE_DEPTH + 1));
        assert!(parse_canonical(&over_depth).is_err());

        let over_nodes = std::iter::repeat_n("i64", (MAX_PREDICATE_NODES / 2) + 1)
            .collect::<Vec<_>>()
            .join("|");
        assert!(parse_canonical(&over_nodes).is_err());

        let over_segments = std::iter::repeat_n("Part", MAX_QUALIFIED_NAME_SEGMENTS + 1)
            .collect::<Vec<_>>()
            .join("::");
        assert!(parse_canonical(&over_segments).is_err());

        assert!(parse_canonical(&"i".repeat(MAX_CONSTRAINT_BYTES + 1)).is_err());
    }
}
