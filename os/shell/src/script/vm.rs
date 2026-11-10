//! The tree-walking interpreter.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use super::builtins::{call_pure, compare, norm_index, MAX_LIST, MAX_TEXT};
use super::parse::{BinOp, Block, Callee, Expr, Name, Program, Stmt};
use super::value::{map_get, map_set, size, Value};
use super::Error;

/// Deepest chain of app function calls (recursion). Small on purpose: the
/// hosted build runs the shell on a stock task with a modest stack.
pub const MAX_DEPTH: u32 = 24;

/// How much heap the whole OS is using, if the platform can tell
/// (`set_mem_probe`). Apps are stopped when they grow it too far.
static mut MEM_PROBE: Option<fn() -> usize> = None;

/// Let the interpreter watch memory. The phone calls this at start.
pub fn set_mem_probe(f: fn() -> usize) {
    // Single-threaded: set once at start-up, read during app calls.
    unsafe { MEM_PROBE = Some(f) }
}

fn mem_used() -> Option<usize> {
    unsafe { MEM_PROBE.map(|f| f()) }
}

/// How far an app may grow the heap beyond what was in use when it opened.
pub const MEM_ALLOWANCE: usize = 12 * 1024 * 1024;

/// What the app may ask of the phone (drawing, sound, storage...).
pub trait Host {
    /// Run `HOST_FNS[id]` with these arguments (already count-checked).
    fn call(&mut self, id: usize, args: &[Value]) -> Result<Value, String>;
}

enum Flow {
    Next,
    Break,
    Continue,
    Return(Value),
}

pub struct Vm {
    prog: Rc<Program>,
    globals: Vec<Value>,
    steps: u32,
    depth: u32,
    line: u32,
    pub rng: u32,
    /// Heap use above which the app is stopped (see `set_mem_probe`).
    mem_limit: Option<usize>,
    since_mem: u32,
}

impl Vm {
    pub fn new(prog: Program, seed: u32) -> Self {
        let n = prog.globals.len();
        let mem_limit = mem_used().map(|u| u + MEM_ALLOWANCE);
        Vm {
            prog: Rc::new(prog),
            globals: alloc::vec![Value::Nil; n],
            steps: 0,
            depth: 0,
            line: 0,
            rng: seed | 1,
            mem_limit,
            since_mem: 0,
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.prog.func(name).is_some()
    }

    /// How many parameters the app's function takes (None if undefined).
    pub fn arity(&self, name: &str) -> Option<usize> {
        self.prog.func(name).map(|i| self.prog.funcs[i].params.len())
    }

    /// Run the top-level statements once (the app's setup).
    pub fn run_top(&mut self, host: &mut dyn Host, budget: u32) -> Result<(), Error> {
        let prog = self.prog.clone();
        self.steps = budget;
        self.depth = 0;
        match self.block(&prog, host, &mut [], &prog.top)? {
            Flow::Next => Ok(()),
            Flow::Return(_) => Ok(()),
            Flow::Break | Flow::Continue => Err(Error::new(self.line, "break or continue outside a loop")),
        }
    }

    /// Call the app's function `name` if it exists (nil otherwise). Extra
    /// arguments beyond what the function takes are dropped.
    pub fn call(&mut self, host: &mut dyn Host, name: &str, args: &[Value], budget: u32) -> Result<Value, Error> {
        let prog = self.prog.clone();
        let Some(i) = prog.func(name) else { return Ok(Value::Nil) };
        self.steps = budget;
        self.depth = 0;
        let n = prog.funcs[i].params.len().min(args.len());
        self.call_user(&prog, host, i, args[..n].to_vec())
    }

    fn tick(&mut self) -> Result<(), Error> {
        self.charge(1)
    }

    /// Use `n` steps of the budget. Work that grows with the size of a
    /// value (copying a list, searching text) costs extra steps, so the
    /// budget bounds time, not just statements.
    fn charge(&mut self, n: u32) -> Result<(), Error> {
        if self.steps < n {
            self.steps = 0;
            return Err(Error::new(self.line, "the app took too long (is a loop endless?)"));
        }
        self.steps -= n;
        self.since_mem += n;
        if self.since_mem >= 1024 {
            self.since_mem = 0;
            if let (Some(limit), Some(used)) = (self.mem_limit, mem_used()) {
                if used > limit {
                    return Err(Error::new(self.line, "the app uses too much memory"));
                }
            }
        }
        Ok(())
    }

    fn call_user(&mut self, prog: &Program, host: &mut dyn Host, i: usize, mut args: Vec<Value>) -> Result<Value, Error> {
        let f = &prog.funcs[i];
        if self.depth >= MAX_DEPTH {
            return Err(Error::new(self.line, format!("too many calls inside each other (in {})", f.name)));
        }
        self.tick()?;
        args.resize(f.n_locals.max(args.len()), Value::Nil);
        self.depth += 1;
        let saved = self.line;
        let r = self.block(prog, host, &mut args, &f.body);
        self.depth -= 1;
        self.line = saved;
        match r? {
            Flow::Return(v) => Ok(v),
            Flow::Next => Ok(Value::Nil),
            Flow::Break | Flow::Continue => Err(Error::new(self.line, "break or continue outside a loop")),
        }
    }

    fn block(&mut self, prog: &Program, host: &mut dyn Host, loc: &mut [Value], b: &Block) -> Result<Flow, Error> {
        for l in b {
            self.line = l.line;
            self.tick()?;
            match self.stmt(prog, host, loc, &l.stmt)? {
                Flow::Next => {}
                f => return Ok(f),
            }
        }
        Ok(Flow::Next)
    }

    fn set_name(&mut self, loc: &mut [Value], n: &Name, v: Value) {
        match n {
            Name::Local(i) => loc[*i as usize] = v,
            Name::Global(i) => self.globals[*i as usize] = v,
            Name::Unresolved(_) => {}
        }
    }

    fn get_name(&self, loc: &[Value], n: &Name) -> Value {
        match n {
            Name::Local(i) => loc[*i as usize].clone(),
            Name::Global(i) => self.globals[*i as usize].clone(),
            Name::Unresolved(_) => Value::Nil,
        }
    }

    fn stmt(&mut self, prog: &Program, host: &mut dyn Host, loc: &mut [Value], s: &Stmt) -> Result<Flow, Error> {
        match s {
            Stmt::Expr(e) => {
                self.eval(prog, host, loc, e)?;
            }
            Stmt::Let(n, e) => {
                let v = match e {
                    Some(e) => self.eval(prog, host, loc, e)?,
                    None => Value::Nil,
                };
                self.set_name(loc, n, v);
            }
            Stmt::Assign(t, op, e) => {
                let mut v = self.eval(prog, host, loc, e)?;
                if let Some(op) = op {
                    let old = self.eval(prog, host, loc, t)?;
                    v = binop(*op, &old, &v).map_err(|m| Error::new(self.line, m))?;
                }
                self.assign(prog, host, loc, t, v)?;
            }
            Stmt::If(arms, other) => {
                for (c, b) in arms {
                    if self.eval(prog, host, loc, c)?.truthy() {
                        return self.block(prog, host, loc, b);
                    }
                }
                if let Some(b) = other {
                    return self.block(prog, host, loc, b);
                }
            }
            Stmt::While(c, b) => {
                let line = self.line;
                loop {
                    self.line = line;
                    self.tick()?;
                    if !self.eval(prog, host, loc, c)?.truthy() {
                        break;
                    }
                    match self.block(prog, host, loc, b)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
            }
            Stmt::ForIn(n, e, b) => {
                let items: Vec<Value> = match &self.eval(prog, host, loc, e)? {
                    Value::List(l) => l.borrow().clone(),
                    Value::Map(m) => m.borrow().iter().map(|(k, _)| Value::Str(k.clone())).collect(),
                    Value::Str(s) => s.chars().map(|c| Value::string(String::from(c))).collect(),
                    v => return Err(Error::new(self.line, format!("cannot loop over {}", v.type_name()))),
                };
                for v in items {
                    self.tick()?;
                    self.set_name(loc, n, v);
                    match self.block(prog, host, loc, b)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
            }
            Stmt::For(init, cond, step, b) => {
                if let Some(l) = init {
                    self.line = l.line;
                    self.stmt(prog, host, loc, &l.stmt)?;
                }
                let line = self.line;
                loop {
                    self.line = line;
                    self.tick()?;
                    if let Some(c) = cond {
                        if !self.eval(prog, host, loc, c)?.truthy() {
                            break;
                        }
                    }
                    match self.block(prog, host, loc, b)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                    if let Some(l) = step {
                        self.line = l.line;
                        self.stmt(prog, host, loc, &l.stmt)?;
                    }
                }
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(prog, host, loc, e)?,
                    None => Value::Nil,
                };
                return Ok(Flow::Return(v));
            }
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
        }
        Ok(Flow::Next)
    }

    fn assign(&mut self, prog: &Program, host: &mut dyn Host, loc: &mut [Value], t: &Expr, v: Value) -> Result<(), Error> {
        let line = self.line;
        match t {
            Expr::Var(n) => self.set_name(loc, n, v),
            Expr::Index(obj, idx) => {
                let o = self.eval(prog, host, loc, obj)?;
                let i = self.eval(prog, host, loc, idx)?;
                match &o {
                    Value::List(l) => {
                        let n = index_num(&i).map_err(|m| Error::new(line, m))?;
                        let len = l.borrow().len();
                        if n == len as i64 {
                            if len >= MAX_LIST {
                                return Err(Error::new(line, "list too long"));
                            }
                            l.borrow_mut().push(v);
                        } else {
                            match norm_index(n, len) {
                                Some(k) => l.borrow_mut()[k] = v,
                                None => {
                                    return Err(Error::new(
                                        line,
                                        format!("index {n} is outside the list (length {len})"),
                                    ))
                                }
                            }
                        }
                    }
                    Value::Map(m) => {
                        if m.borrow().len() >= MAX_LIST {
                            return Err(Error::new(line, "map too big"));
                        }
                        map_set(m, &key_text(&i), v)
                    }
                    other => {
                        return Err(Error::new(line, format!("cannot set an item of {}", other.type_name())))
                    }
                }
            }
            Expr::Field(obj, name) => match &self.eval(prog, host, loc, obj)? {
                Value::Map(m) => map_set(m, name, v),
                other => return Err(Error::new(line, format!("cannot set .{name} on {}", other.type_name()))),
            },
            _ => return Err(Error::new(line, "cannot assign to that")),
        }
        Ok(())
    }

    fn eval(&mut self, prog: &Program, host: &mut dyn Host, loc: &mut [Value], e: &Expr) -> Result<Value, Error> {
        let line = self.line;
        self.tick()?;
        Ok(match e {
            Expr::Nil => Value::Nil,
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Num(n) => Value::Num(*n),
            Expr::Str(s) => Value::Str(s.clone()),
            Expr::Var(n) => self.get_name(loc, n),
            Expr::List(items) => {
                let mut v = Vec::with_capacity(items.len());
                for x in items {
                    v.push(self.eval(prog, host, loc, x)?);
                }
                Value::list(v)
            }
            Expr::Map(items) => {
                let mut v = Vec::with_capacity(items.len());
                for (k, x) in items {
                    v.push((k.clone(), self.eval(prog, host, loc, x)?));
                }
                Value::map(v)
            }
            Expr::Index(obj, idx) => {
                let o = self.eval(prog, host, loc, obj)?;
                let i = self.eval(prog, host, loc, idx)?;
                // Text is indexed by character (a scan); maps by a scan.
                self.charge(match &o {
                    Value::Str(_) => size(&o),
                    _ => size(&o) / 8,
                })?;
                index(&o, &i).map_err(|m| Error::new(line, m))?
            }
            Expr::Field(obj, name) => {
                let o = self.eval(prog, host, loc, obj)?;
                field(&o, name).map_err(|m| Error::new(line, m))?
            }
            Expr::Call { name, callee, args } => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(prog, host, loc, a)?);
                }
                let arg_size: u32 = vals.iter().map(size).fold(0, u32::saturating_add);
                match *callee {
                    Callee::User(i) => {
                        let r = self.call_user(prog, host, i as usize, vals);
                        self.line = line;
                        r?
                    }
                    Callee::Pure(i) => {
                        self.charge(arg_size / 8)?;
                        let v = call_pure(i as usize, &vals, &mut self.rng).map_err(|m| Error::new(line, m))?;
                        self.charge(size(&v) / 8)?;
                        v
                    }
                    Callee::Host(i) => {
                        self.charge(arg_size / 8)?;
                        host.call(i as usize, &vals).map_err(|m| Error::new(line, m))?
                    }
                    Callee::Unresolved => return Err(Error::new(line, format!("unknown function {name}"))),
                }
            }
            Expr::Neg(a) => match self.eval(prog, host, loc, a)? {
                Value::Num(n) => Value::Num(-n),
                v => return Err(Error::new(line, format!("cannot negate {}", v.type_name()))),
            },
            Expr::Not(a) => Value::Bool(!self.eval(prog, host, loc, a)?.truthy()),
            Expr::Bin(op, a, b) => {
                let x = self.eval(prog, host, loc, a)?;
                let y = self.eval(prog, host, loc, b)?;
                let v = binop(*op, &x, &y).map_err(|m| Error::new(line, m))?;
                self.charge(size(&v) / 8)?;
                v
            }
            Expr::And(a, b) => {
                let x = self.eval(prog, host, loc, a)?;
                if !x.truthy() {
                    x
                } else {
                    self.eval(prog, host, loc, b)?
                }
            }
            Expr::Or(a, b) => {
                let x = self.eval(prog, host, loc, a)?;
                if x.truthy() {
                    x
                } else {
                    self.eval(prog, host, loc, b)?
                }
            }
            Expr::Cond(c, a, b) => {
                if self.eval(prog, host, loc, c)?.truthy() {
                    self.eval(prog, host, loc, a)?
                } else {
                    self.eval(prog, host, loc, b)?
                }
            }
        })
    }
}

fn index_num(i: &Value) -> Result<i64, String> {
    match i {
        Value::Num(n) if *n == libm::trunc(*n) && n.is_finite() => Ok(*n as i64),
        Value::Num(n) => Err(format!("index must be a whole number, not {}", super::value::fmt_num(*n))),
        v => Err(format!("index must be a number, not {}", v.type_name())),
    }
}

fn key_text(v: &Value) -> String {
    v.to_text()
}

fn index(o: &Value, i: &Value) -> Result<Value, String> {
    match o {
        Value::List(l) => {
            let l = l.borrow();
            Ok(norm_index(index_num(i)?, l.len()).map(|k| l[k].clone()).unwrap_or(Value::Nil))
        }
        Value::Str(s) => {
            let n = index_num(i)?;
            let len = s.chars().count();
            Ok(norm_index(n, len)
                .and_then(|k| s.chars().nth(k))
                .map(|c| Value::string(String::from(c)))
                .unwrap_or(Value::Nil))
        }
        Value::Map(m) => Ok(map_get(m, &key_text(i))),
        Value::Nil => Err(String::from("cannot index nil (is a variable not set yet?)")),
        v => Err(format!("cannot index {}", v.type_name())),
    }
}

fn field(o: &Value, name: &str) -> Result<Value, String> {
    match o {
        Value::Map(m) => {
            let v = map_get(m, name);
            if matches!(v, Value::Nil) && name == "length" && !m.borrow().iter().any(|(k, _)| &**k == "length") {
                return Ok(Value::Num(m.borrow().len() as f64));
            }
            Ok(v)
        }
        Value::List(l) if name == "length" => Ok(Value::Num(l.borrow().len() as f64)),
        Value::Str(s) if name == "length" => Ok(Value::Num(s.chars().count() as f64)),
        Value::Nil => Err(format!("cannot read .{name} of nil (is a variable not set yet?)")),
        v => Err(format!("{} has no .{name}", v.type_name())),
    }
}

pub fn binop(op: BinOp, a: &Value, b: &Value) -> Result<Value, String> {
    use BinOp::*;
    Ok(match op {
        Eq => Value::Bool(a.equals(b)),
        Ne => Value::Bool(!a.equals(b)),
        Lt => Value::Bool(compare(a, b)?.is_lt()),
        Le => Value::Bool(compare(a, b)?.is_le()),
        Gt => Value::Bool(compare(a, b)?.is_gt()),
        Ge => Value::Bool(compare(a, b)?.is_ge()),
        Add => match (a, b) {
            (Value::Num(x), Value::Num(y)) => Value::Num(x + y),
            (Value::Str(_), _) | (_, Value::Str(_)) => {
                let mut s = a.to_text();
                s.push_str(&b.to_text());
                if s.len() > MAX_TEXT {
                    return Err(String::from("text too long"));
                }
                Value::string(s)
            }
            (Value::List(x), Value::List(y)) => {
                let mut v = x.borrow().clone();
                v.extend(y.borrow().iter().cloned());
                if v.len() > MAX_LIST {
                    return Err(String::from("list too long"));
                }
                Value::list(v)
            }
            _ => return Err(format!("cannot add {} and {}", a.type_name(), b.type_name())),
        },
        Sub | Mul | Div | Mod => {
            let (Value::Num(x), Value::Num(y)) = (a, b) else {
                let sym = match op {
                    Sub => "-",
                    Mul => "*",
                    Div => "/",
                    _ => "%",
                };
                return Err(format!("cannot use {sym} on {} and {}", a.type_name(), b.type_name()));
            };
            let (x, y) = (*x, *y);
            Value::Num(match op {
                Sub => x - y,
                Mul => x * y,
                Div => {
                    if y == 0.0 {
                        return Err(String::from("division by zero"));
                    }
                    x / y
                }
                _ => {
                    if y == 0.0 {
                        return Err(String::from("division by zero (in %)"));
                    }
                    // Floored, like Python: (-1) % 5 == 4.
                    x - y * libm::floor(x / y)
                }
            })
        }
    })
}
