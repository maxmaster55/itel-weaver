//! Tokens to a tree, then name resolution.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use super::builtins::{HOST_FNS, PURE_FNS};
use super::lex::{Tok, Token};
use super::Error;

/// Deepest nesting of expressions/blocks the parser accepts (keeps the
/// interpreter's recursion on the phone's stack bounded).
const MAX_NEST: u32 = 40;

#[derive(Clone, Debug)]
pub enum Name {
    Unresolved(Rc<str>),
    Local(u16),
    Global(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    Unresolved,
    User(u16),
    Pure(u16),
    Host(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Nil,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Var(Name),
    List(Vec<Expr>),
    Map(Vec<(Rc<str>, Expr)>),
    Index(Box<Expr>, Box<Expr>),
    /// `a.b` on a map (or `.length`).
    Field(Box<Expr>, Rc<str>),
    Call { name: Rc<str>, callee: Callee, args: Vec<Expr> },
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Expr(Expr),
    /// `let x = e` (the value is nil without `= e`).
    Let(Name, Option<Expr>),
    /// Target, optional compound operator, value.
    Assign(Expr, Option<BinOp>, Expr),
    If(Vec<(Expr, Block)>, Option<Block>),
    While(Expr, Block),
    ForIn(Name, Expr, Block),
    /// C-style `for (init; cond; step) { }`.
    For(Option<Box<Line>>, Option<Expr>, Option<Box<Line>>, Block),
    Return(Option<Expr>),
    Break,
    Continue,
}

/// A statement and the line it starts on.
#[derive(Clone, Debug)]
pub struct Line {
    pub line: u32,
    pub stmt: Stmt,
}

pub type Block = Vec<Line>;

#[derive(Debug)]
pub struct Func {
    pub name: Rc<str>,
    pub params: Vec<Rc<str>>,
    pub body: Block,
    pub n_locals: usize,
    pub line: u32,
}

#[derive(Debug, Default)]
pub struct Program {
    pub funcs: Vec<Func>,
    pub top: Block,
    pub globals: Vec<Rc<str>>,
}

impl Program {
    pub fn func(&self, name: &str) -> Option<usize> {
        self.funcs.iter().position(|f| &*f.name == name)
    }
}

type Arms = Vec<(Expr, Block)>;

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    nest: u32,
}

const KEYWORDS: [&str; 16] = [
    "let", "var", "const", "fn", "function", "if", "else", "while", "for", "in", "return", "break", "continue", "true",
    "false", "nil",
];

pub fn parse(toks: Vec<Token>) -> Result<Program, Error> {
    let mut p = Parser { toks, pos: 0, nest: 0 };
    let mut prog = Program::default();
    while !p.at_eof() {
        if p.is_ident("fn") || p.is_ident("function") {
            let f = p.func()?;
            if prog.funcs.iter().any(|g| g.name == f.name) {
                return Err(Error::new(f.line, format!("function {} is defined twice", f.name)));
            }
            prog.funcs.push(f);
        } else {
            prog.top.push(p.stmt()?);
        }
    }
    Ok(prog)
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].tok
    }
    fn line(&self) -> u32 {
        self.toks[self.pos].line
    }
    fn at_eof(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].tok.clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn is_p(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::P(q) if *q == p)
    }
    fn is_ident(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Ident(q) if q == s)
    }
    fn eat_p(&mut self, p: &str) -> bool {
        if self.is_p(p) {
            self.next();
            true
        } else {
            false
        }
    }
    fn eat_ident(&mut self, s: &str) -> bool {
        if self.is_ident(s) {
            self.next();
            true
        } else {
            false
        }
    }
    fn expect_p(&mut self, p: &str) -> Result<(), Error> {
        if self.eat_p(p) {
            Ok(())
        } else {
            Err(Error::new(self.line(), format!("expected '{}' but found {}", p, describe(self.peek()))))
        }
    }
    fn ident(&mut self) -> Result<Rc<str>, Error> {
        match self.peek().clone() {
            Tok::Ident(s) if !KEYWORDS.contains(&s.as_str()) => {
                self.next();
                Ok(Rc::from(s.as_str()))
            }
            t => Err(Error::new(self.line(), format!("expected a name but found {}", describe(&t)))),
        }
    }
    fn enter(&mut self) -> Result<(), Error> {
        self.nest += 1;
        if self.nest > MAX_NEST {
            return Err(Error::new(self.line(), "nested too deeply"));
        }
        Ok(())
    }

    fn func(&mut self) -> Result<Func, Error> {
        let line = self.line();
        self.next(); // fn
        let name = self.ident()?;
        self.expect_p("(")?;
        let mut params = Vec::new();
        while !self.is_p(")") {
            let p = self.ident()?;
            if params.contains(&p) {
                return Err(Error::new(self.line(), format!("parameter {p} appears twice")));
            }
            params.push(p);
            if !self.eat_p(",") {
                break;
            }
        }
        self.expect_p(")")?;
        let body = self.block()?;
        Ok(Func { name, params, body, n_locals: 0, line })
    }

    fn block(&mut self) -> Result<Block, Error> {
        self.enter()?;
        self.expect_p("{")?;
        let mut out = Vec::new();
        while !self.is_p("}") {
            if self.at_eof() {
                return Err(Error::new(self.line(), "a block is not closed (missing '}')"));
            }
            if self.is_ident("fn") || self.is_ident("function") {
                return Err(Error::new(self.line(), "functions can only be defined at the top level"));
            }
            out.push(self.stmt()?);
        }
        self.next();
        self.nest -= 1;
        Ok(out)
    }

    fn end_simple(&mut self) -> Result<(), Error> {
        // Semicolons are optional, but two statements may not share a line
        // without one.
        if self.eat_p(";") || self.is_p("}") || self.at_eof() {
            return Ok(());
        }
        if self.toks[self.pos].line > self.toks[self.pos.saturating_sub(1)].line {
            return Ok(());
        }
        Err(Error::new(self.line(), format!("expected ';' or a new line but found {}", describe(self.peek()))))
    }

    fn stmt(&mut self) -> Result<Line, Error> {
        let line = self.line();
        let stmt = self.stmt_inner()?;
        Ok(Line { line, stmt })
    }

    fn stmt_inner(&mut self) -> Result<Stmt, Error> {
        if self.eat_p(";") {
            return Ok(Stmt::Expr(Expr::Nil));
        }
        if self.is_ident("let") || self.is_ident("var") || self.is_ident("const") {
            let s = self.let_stmt()?;
            self.end_simple()?;
            return Ok(s);
        }
        if self.eat_ident("if") {
            return self.if_stmt();
        }
        if self.eat_ident("while") {
            let c = self.expr()?;
            let b = self.block()?;
            return Ok(Stmt::While(c, b));
        }
        if self.eat_ident("for") {
            return self.for_stmt();
        }
        if self.eat_ident("return") {
            let v = if self.is_p(";") || self.is_p("}") || self.at_eof() || self.next_on_new_line() {
                None
            } else {
                Some(self.expr()?)
            };
            self.end_simple()?;
            return Ok(Stmt::Return(v));
        }
        if self.eat_ident("break") {
            self.end_simple()?;
            return Ok(Stmt::Break);
        }
        if self.eat_ident("continue") {
            self.end_simple()?;
            return Ok(Stmt::Continue);
        }
        let s = self.simple()?;
        self.end_simple()?;
        Ok(s)
    }

    fn next_on_new_line(&self) -> bool {
        self.pos > 0 && self.toks[self.pos].line > self.toks[self.pos - 1].line
    }

    fn let_stmt(&mut self) -> Result<Stmt, Error> {
        self.next();
        let name = self.ident()?;
        let v = if self.eat_p("=") { Some(self.expr()?) } else { None };
        Ok(Stmt::Let(Name::Unresolved(name), v))
    }

    /// An assignment, `x++`, or an expression.
    fn simple(&mut self) -> Result<Stmt, Error> {
        let line = self.line();
        let e = self.expr()?;
        let op = match self.peek() {
            Tok::P("=") => Some(None),
            Tok::P("+=") => Some(Some(BinOp::Add)),
            Tok::P("-=") => Some(Some(BinOp::Sub)),
            Tok::P("*=") => Some(Some(BinOp::Mul)),
            Tok::P("/=") => Some(Some(BinOp::Div)),
            Tok::P("%=") => Some(Some(BinOp::Mod)),
            Tok::P("++") | Tok::P("--") => {
                let op = if self.is_p("++") { BinOp::Add } else { BinOp::Sub };
                self.next();
                check_target(&e, line)?;
                return Ok(Stmt::Assign(e, Some(op), Expr::Num(1.0)));
            }
            _ => None,
        };
        if let Some(op) = op {
            self.next();
            check_target(&e, line)?;
            let v = self.expr()?;
            return Ok(Stmt::Assign(e, op, v));
        }
        Ok(Stmt::Expr(e))
    }

    fn if_stmt(&mut self) -> Result<Stmt, Error> {
        let mut arms: Arms = Vec::new();
        let c = self.expr()?;
        let b = self.block()?;
        arms.push((c, b));
        let mut other = None;
        loop {
            if self.is_ident("else") && matches!(self.peek_at(1), Tok::Ident(s) if s == "if") || self.is_ident("elif")
            {
                if self.eat_ident("elif") {
                } else {
                    self.next();
                    self.next();
                }
                let c = self.expr()?;
                let b = self.block()?;
                arms.push((c, b));
            } else if self.eat_ident("else") {
                other = Some(self.block()?);
                break;
            } else {
                break;
            }
        }
        Ok(Stmt::If(arms, other))
    }

    fn for_stmt(&mut self) -> Result<Stmt, Error> {
        let paren = self.eat_p("(");
        // for (x in list) / for x in list
        let is_in = matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::Ident(s) if s == "in")
            || (self.is_ident("let") || self.is_ident("var") || self.is_ident("const"))
                && matches!(self.peek_at(2), Tok::Ident(s) if s == "in" || s == "of")
            || matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::Ident(s) if s == "of");
        if is_in {
            if self.is_ident("let") || self.is_ident("var") || self.is_ident("const") {
                self.next();
            }
            let name = self.ident()?;
            if !self.eat_ident("in") && !self.eat_ident("of") {
                return Err(Error::new(self.line(), "expected 'in'"));
            }
            let e = self.expr()?;
            if paren {
                self.expect_p(")")?;
            }
            let b = self.block()?;
            return Ok(Stmt::ForIn(Name::Unresolved(name), e, b));
        }
        if !paren {
            return Err(Error::new(self.line(), "write for (x in list) or for (init; test; step)"));
        }
        let line = self.line();
        let init = if self.is_p(";") {
            None
        } else if self.is_ident("let") || self.is_ident("var") || self.is_ident("const") {
            Some(Box::new(Line { line, stmt: self.let_stmt()? }))
        } else {
            Some(Box::new(Line { line, stmt: self.simple()? }))
        };
        self.expect_p(";")?;
        let cond = if self.is_p(";") { None } else { Some(self.expr()?) };
        self.expect_p(";")?;
        let line = self.line();
        let step = if self.is_p(")") { None } else { Some(Box::new(Line { line, stmt: self.simple()? })) };
        self.expect_p(")")?;
        let b = self.block()?;
        Ok(Stmt::For(init, cond, step, b))
    }

    pub fn expr(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let e = self.ternary()?;
        self.nest -= 1;
        Ok(e)
    }

    fn ternary(&mut self) -> Result<Expr, Error> {
        let c = self.or()?;
        if self.eat_p("?") {
            let a = self.expr()?;
            self.expect_p(":")?;
            let b = self.expr()?;
            return Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn or(&mut self) -> Result<Expr, Error> {
        let mut l = self.and()?;
        let n0 = self.nest;
        while self.eat_p("||") || self.eat_ident("or") {
            self.enter()?;
            let r = self.and()?;
            l = Expr::Or(Box::new(l), Box::new(r));
        }
        self.nest = n0;
        Ok(l)
    }

    fn and(&mut self) -> Result<Expr, Error> {
        let mut l = self.equality()?;
        let n0 = self.nest;
        while self.eat_p("&&") || self.eat_ident("and") {
            self.enter()?;
            let r = self.equality()?;
            l = Expr::And(Box::new(l), Box::new(r));
        }
        self.nest = n0;
        Ok(l)
    }

    fn equality(&mut self) -> Result<Expr, Error> {
        let mut l = self.compare()?;
        let n0 = self.nest;
        loop {
            let op = if self.eat_p("==") {
                // Accept JavaScript's === too.
                self.eat_p("=");
                BinOp::Eq
            } else if self.eat_p("!=") {
                self.eat_p("=");
                BinOp::Ne
            } else {
                break;
            };
            self.enter()?;
            let r = self.compare()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
        self.nest = n0;
        Ok(l)
    }

    fn compare(&mut self) -> Result<Expr, Error> {
        let mut l = self.sum()?;
        let n0 = self.nest;
        loop {
            let op = match self.peek() {
                Tok::P("<") => BinOp::Lt,
                Tok::P("<=") => BinOp::Le,
                Tok::P(">") => BinOp::Gt,
                Tok::P(">=") => BinOp::Ge,
                _ => break,
            };
            self.next();
            self.enter()?;
            let r = self.sum()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
        self.nest = n0;
        Ok(l)
    }

    fn sum(&mut self) -> Result<Expr, Error> {
        let mut l = self.product()?;
        let n0 = self.nest;
        loop {
            let op = match self.peek() {
                Tok::P("+") => BinOp::Add,
                Tok::P("-") => BinOp::Sub,
                _ => break,
            };
            self.next();
            self.enter()?;
            let r = self.product()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
        self.nest = n0;
        Ok(l)
    }

    fn product(&mut self) -> Result<Expr, Error> {
        let mut l = self.unary()?;
        let n0 = self.nest;
        loop {
            let op = match self.peek() {
                Tok::P("*") => BinOp::Mul,
                Tok::P("/") => BinOp::Div,
                Tok::P("%") => BinOp::Mod,
                _ => break,
            };
            self.next();
            self.enter()?;
            let r = self.unary()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r));
        }
        self.nest = n0;
        Ok(l)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        if self.eat_p("-") {
            self.enter()?;
            let e = self.unary()?;
            self.nest -= 1;
            return Ok(match e {
                Expr::Num(n) => Expr::Num(-n),
                e => Expr::Neg(Box::new(e)),
            });
        }
        if self.eat_p("+") {
            self.enter()?;
            let e = self.unary()?;
            self.nest -= 1;
            return Ok(e);
        }
        if self.eat_p("!") || self.eat_ident("not") {
            self.enter()?;
            let e = self.unary()?;
            self.nest -= 1;
            return Ok(Expr::Not(Box::new(e)));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut e = self.primary()?;
        let n0 = self.nest;
        loop {
            if self.is_p("[") || self.is_p(".") {
                self.enter()?;
            }
            if self.eat_p("[") {
                let i = self.expr()?;
                self.expect_p("]")?;
                e = Expr::Index(Box::new(e), Box::new(i));
            } else if self.eat_p(".") {
                let name = match self.next() {
                    Tok::Ident(s) => Rc::<str>::from(s.as_str()),
                    t => return Err(Error::new(self.line(), format!("expected a name after '.' but found {}", describe(&t)))),
                };
                if self.eat_p("(") {
                    // Method style: a.push(x) is push(a, x).
                    let mut args = alloc::vec![e];
                    self.args(&mut args)?;
                    e = Expr::Call { name, callee: Callee::Unresolved, args };
                } else {
                    e = Expr::Field(Box::new(e), name);
                }
            } else {
                break;
            }
        }
        self.nest = n0;
        Ok(e)
    }

    fn args(&mut self, out: &mut Vec<Expr>) -> Result<(), Error> {
        while !self.is_p(")") {
            out.push(self.expr()?);
            if !self.eat_p(",") {
                break;
            }
        }
        self.expect_p(")")
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let line = self.line();
        match self.next() {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(Rc::from(s.as_str()))),
            Tok::P("(") => {
                let e = self.expr()?;
                self.expect_p(")")?;
                Ok(e)
            }
            Tok::P("[") => {
                let mut items = Vec::new();
                while !self.is_p("]") {
                    items.push(self.expr()?);
                    if !self.eat_p(",") {
                        break;
                    }
                }
                self.expect_p("]")?;
                Ok(Expr::List(items))
            }
            Tok::P("{") => {
                let mut items: Vec<(Rc<str>, Expr)> = Vec::new();
                while !self.is_p("}") {
                    let key: Rc<str> = match self.next() {
                        Tok::Ident(s) => Rc::from(s.as_str()),
                        Tok::Str(s) => Rc::from(s.as_str()),
                        Tok::Num(n) => Rc::from(super::value::fmt_num(n).as_str()),
                        t => return Err(Error::new(self.line(), format!("expected a map key but found {}", describe(&t)))),
                    };
                    self.expect_p(":")?;
                    let v = self.expr()?;
                    if let Some(slot) = items.iter_mut().find(|(k, _)| *k == key) {
                        slot.1 = v;
                    } else {
                        if items.len() >= 1000 {
                            return Err(Error::new(line, "a map written out in the code can have 1000 keys at most"));
                        }
                        items.push((key, v));
                    }
                    if !self.eat_p(",") {
                        break;
                    }
                }
                self.expect_p("}")?;
                Ok(Expr::Map(items))
            }
            Tok::Ident(s) => match s.as_str() {
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                "nil" | "null" => Ok(Expr::Nil),
                _ if KEYWORDS.contains(&s.as_str()) => {
                    Err(Error::new(line, format!("'{s}' cannot be used here")))
                }
                _ => {
                    let name: Rc<str> = Rc::from(s.as_str());
                    if self.eat_p("(") {
                        let mut args = Vec::new();
                        self.args(&mut args)?;
                        Ok(Expr::Call { name, callee: Callee::Unresolved, args })
                    } else {
                        Ok(Expr::Var(Name::Unresolved(name)))
                    }
                }
            },
            t => Err(Error::new(line, format!("unexpected {}", describe(&t)))),
        }
    }
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Num(_) => String::from("a number"),
        Tok::Str(_) => String::from("text"),
        Tok::Ident(s) => format!("'{s}'"),
        Tok::P(p) => format!("'{p}'"),
        Tok::Eof => String::from("the end of the file"),
    }
}

fn check_target(e: &Expr, line: u32) -> Result<(), Error> {
    match e {
        Expr::Var(_) | Expr::Index(..) | Expr::Field(..) => Ok(()),
        _ => Err(Error::new(line, "can only assign to a variable, list[i] or map.key")),
    }
}

// ---------------------------------------------------------------- resolve

struct Scope<'a> {
    locals: Option<BTreeMap<Rc<str>, u16>>,
    globals: &'a BTreeMap<Rc<str>, u16>,
    funcs: &'a BTreeMap<Rc<str>, (u16, usize)>,
}

pub fn resolve(prog: &mut Program) -> Result<(), Error> {
    // Globals: every name declared with let (or a for loop) at the top level.
    let mut globals: BTreeMap<Rc<str>, u16> = BTreeMap::new();
    let mut names: Vec<Rc<str>> = Vec::new();
    for l in &prog.top {
        collect_decls(&l.stmt, &mut |n| {
            if !globals.contains_key(n) {
                globals.insert(n.clone(), names.len() as u16);
                names.push(n.clone());
            }
        });
    }
    if names.len() > 4000 {
        return Err(Error::new(0, "too many variables"));
    }
    let mut funcs: BTreeMap<Rc<str>, (u16, usize)> = BTreeMap::new();
    for (i, f) in prog.funcs.iter().enumerate() {
        funcs.insert(f.name.clone(), (i as u16, f.params.len()));
    }
    let mut top = core::mem::take(&mut prog.top);
    {
        let sc = Scope { locals: None, globals: &globals, funcs: &funcs };
        for l in top.iter_mut() {
            res_line(&sc, l)?;
        }
    }
    prog.top = top;
    for i in 0..prog.funcs.len() {
        let mut body = core::mem::take(&mut prog.funcs[i].body);
        let mut locals: BTreeMap<Rc<str>, u16> = BTreeMap::new();
        for p in &prog.funcs[i].params {
            let n = locals.len() as u16;
            locals.insert(p.clone(), n);
        }
        for l in &body {
            collect_decls(&l.stmt, &mut |n| {
                if !locals.contains_key(n) {
                    let k = locals.len() as u16;
                    locals.insert(n.clone(), k);
                }
            });
        }
        if locals.len() > 4000 {
            return Err(Error::new(prog.funcs[i].line, "too many variables"));
        }
        let n_locals = locals.len();
        let sc = Scope { locals: Some(locals), globals: &globals, funcs: &funcs };
        for l in body.iter_mut() {
            res_line(&sc, l)?;
        }
        prog.funcs[i].body = body;
        prog.funcs[i].n_locals = n_locals;
    }
    prog.globals = names;
    Ok(())
}

fn collect_decls(s: &Stmt, f: &mut dyn FnMut(&Rc<str>)) {
    match s {
        Stmt::Let(Name::Unresolved(n), _) => f(n),
        Stmt::ForIn(Name::Unresolved(n), _, b) => {
            f(n);
            b.iter().for_each(|l| collect_decls(&l.stmt, f));
        }
        Stmt::If(arms, other) => {
            for (_, b) in arms {
                b.iter().for_each(|l| collect_decls(&l.stmt, f));
            }
            if let Some(b) = other {
                b.iter().for_each(|l| collect_decls(&l.stmt, f));
            }
        }
        Stmt::While(_, b) => b.iter().for_each(|l| collect_decls(&l.stmt, f)),
        Stmt::For(init, _, step, b) => {
            if let Some(l) = init {
                collect_decls(&l.stmt, f);
            }
            if let Some(l) = step {
                collect_decls(&l.stmt, f);
            }
            b.iter().for_each(|l| collect_decls(&l.stmt, f));
        }
        _ => {}
    }
}

fn res_line(sc: &Scope, l: &mut Line) -> Result<(), Error> {
    res_stmt(sc, &mut l.stmt, l.line)
}

fn res_name(sc: &Scope, n: &mut Name, line: u32) -> Result<(), Error> {
    if let Name::Unresolved(s) = n {
        if let Some(i) = sc.locals.as_ref().and_then(|m| m.get(s)) {
            *n = Name::Local(*i);
        } else if let Some(i) = sc.globals.get(s) {
            *n = Name::Global(*i);
        } else {
            let hint = if sc.funcs.contains_key(s) { " (it is a function: call it with ())" } else { " (declare it with let)" };
            return Err(Error::new(line, format!("unknown variable {s}{hint}")));
        }
    }
    Ok(())
}

fn res_stmt(sc: &Scope, s: &mut Stmt, line: u32) -> Result<(), Error> {
    match s {
        Stmt::Expr(e) => res_expr(sc, e, line),
        Stmt::Let(n, v) => {
            if let Some(v) = v {
                res_expr(sc, v, line)?;
            }
            res_name(sc, n, line)
        }
        Stmt::Assign(t, _, v) => {
            res_expr(sc, t, line)?;
            res_expr(sc, v, line)
        }
        Stmt::If(arms, other) => {
            for (c, b) in arms.iter_mut() {
                res_expr(sc, c, line)?;
                for l in b.iter_mut() {
                    res_line(sc, l)?;
                }
            }
            if let Some(b) = other {
                for l in b.iter_mut() {
                    res_line(sc, l)?;
                }
            }
            Ok(())
        }
        Stmt::While(c, b) => {
            res_expr(sc, c, line)?;
            for l in b.iter_mut() {
                res_line(sc, l)?;
            }
            Ok(())
        }
        Stmt::ForIn(n, e, b) => {
            res_name(sc, n, line)?;
            res_expr(sc, e, line)?;
            for l in b.iter_mut() {
                res_line(sc, l)?;
            }
            Ok(())
        }
        Stmt::For(init, cond, step, b) => {
            if let Some(l) = init {
                res_line(sc, l)?;
            }
            if let Some(c) = cond {
                res_expr(sc, c, line)?;
            }
            if let Some(l) = step {
                res_line(sc, l)?;
            }
            for l in b.iter_mut() {
                res_line(sc, l)?;
            }
            Ok(())
        }
        Stmt::Return(Some(e)) => {
            if sc.locals.is_none() {
                return Err(Error::new(line, "return is only allowed inside a function"));
            }
            res_expr(sc, e, line)
        }
        Stmt::Return(None) => {
            if sc.locals.is_none() {
                return Err(Error::new(line, "return is only allowed inside a function"));
            }
            Ok(())
        }
        Stmt::Break | Stmt::Continue => Ok(()),
    }
}

/// Built-in constants: the drawing area and pi.
pub fn constant(name: &str) -> Option<f64> {
    match name {
        "WIDTH" => Some(240.0),
        "HEIGHT" => Some(286.0),
        "PI" => Some(core::f64::consts::PI),
        _ => None,
    }
}

fn res_expr(sc: &Scope, e: &mut Expr, line: u32) -> Result<(), Error> {
    match e {
        Expr::Var(n) => {
            if let Name::Unresolved(s) = n {
                let declared = sc.locals.as_ref().is_some_and(|m| m.contains_key(s)) || sc.globals.contains_key(s);
                if !declared {
                    if let Some(v) = constant(s) {
                        *e = Expr::Num(v);
                        return Ok(());
                    }
                }
            }
            res_name(sc, n, line)
        }
        Expr::List(items) => items.iter_mut().try_for_each(|x| res_expr(sc, x, line)),
        Expr::Map(items) => items.iter_mut().try_for_each(|(_, x)| res_expr(sc, x, line)),
        Expr::Index(a, b) | Expr::Bin(_, a, b) | Expr::And(a, b) | Expr::Or(a, b) => {
            res_expr(sc, a, line)?;
            res_expr(sc, b, line)
        }
        Expr::Field(a, _) | Expr::Neg(a) | Expr::Not(a) => res_expr(sc, a, line),
        Expr::Cond(a, b, c) => {
            res_expr(sc, a, line)?;
            res_expr(sc, b, line)?;
            res_expr(sc, c, line)
        }
        Expr::Call { name, callee, args } => {
            for a in args.iter_mut() {
                res_expr(sc, a, line)?;
            }
            if let Some((i, n)) = sc.funcs.get(name) {
                if args.len() > *n {
                    return Err(Error::new(
                        line,
                        format!("{name} takes {n} argument{} but got {}", if *n == 1 { "" } else { "s" }, args.len()),
                    ));
                }
                *callee = Callee::User(*i);
            } else if let Some(i) = PURE_FNS.iter().position(|f| f.0 == &**name) {
                *callee = Callee::Pure(i as u16);
            } else if let Some(i) = HOST_FNS.iter().position(|f| f.0 == &**name) {
                *callee = Callee::Host(i as u16);
            } else {
                return Err(Error::new(line, format!("unknown function {name}")));
            }
            let (lo, hi) = match *callee {
                Callee::Pure(i) => (PURE_FNS[i as usize].1, PURE_FNS[i as usize].2),
                Callee::Host(i) => (HOST_FNS[i as usize].1, HOST_FNS[i as usize].2),
                _ => (0, 255),
            };
            if args.len() < lo as usize || args.len() > hi as usize {
                let want = if lo == hi { format!("{lo}") } else { format!("{lo} to {hi}") };
                return Err(Error::new(line, format!("{name} takes {want} arguments but got {}", args.len())));
            }
            Ok(())
        }
        Expr::Nil | Expr::Bool(_) | Expr::Num(_) | Expr::Str(_) => Ok(()),
    }
}
