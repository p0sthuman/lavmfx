//! Formulas for the signal bus: a small expression language compiled once
//! to a stack program, then evaluated every frame without allocating.
//!
//! - Numbers (`0.5`, `2e3`), `pi`, `true` / `false` (1 / 0).
//! - Other signals by name: spaces in a name are written as `_` or left out
//!   (`Kick_Level`, `kicklevel`), case doesn't matter.
//! - Variables: `$VAL` (the incoming value on a parameter input), `$MIN` /
//!   `$MAX` (that parameter's range), `$BEATS`, `$TEMPO`, `$DT`.
//! - `+ - * / % ^`, `< <= > >= == !=`, `and or not` (also `&& || !`),
//!   `cond ? a : b`, parentheses.
//! - Functions: `min max avg` (any number of arguments), `clamp(x, lo, hi)`,
//!   `mix(a, b, t)`, `step(edge, x)`, `pow(a, b)`, `abs sqrt sin cos tan exp
//!   log floor ceil round fract sign`.
//!
//! A result that isn't a finite number reads as 0.

use crate::control::norm;

/// Deepest stack a formula may need.
pub const MAX_DEPTH: usize = 64;
/// Longest formula, in bytes.
pub const MAX_LEN: usize = 4096;

/// A formula that didn't compile: what and where (byte offset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExprError {
    pub msg: String,
    pub at: usize,
}

impl std::fmt::Display for ExprError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at {})", self.msg, self.at + 1)
    }
}

fn err<T>(msg: impl Into<String>, at: usize) -> Result<T, ExprError> {
    Err(ExprError { msg: msg.into(), at })
}

/// Variables a formula can read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Env {
    pub val: f64,
    pub min: f64,
    pub max: f64,
    pub beats: f64,
    pub tempo: f64,
    pub dt: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Var {
    Val,
    Min,
    Max,
    Beats,
    Tempo,
    Dt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    Min,
    Max,
    Avg,
    Clamp,
    Mix,
    Step,
    Pow,
    Abs,
    Sqrt,
    Sin,
    Cos,
    Tan,
    Exp,
    Log,
    Floor,
    Ceil,
    Round,
    Fract,
    Sign,
}

impl Func {
    fn by_name(s: &str) -> Option<Func> {
        Some(match s {
            "min" => Func::Min,
            "max" => Func::Max,
            "avg" => Func::Avg,
            "clamp" => Func::Clamp,
            "mix" => Func::Mix,
            "step" => Func::Step,
            "pow" => Func::Pow,
            "abs" => Func::Abs,
            "sqrt" => Func::Sqrt,
            "sin" => Func::Sin,
            "cos" => Func::Cos,
            "tan" => Func::Tan,
            "exp" => Func::Exp,
            "log" => Func::Log,
            "floor" => Func::Floor,
            "ceil" => Func::Ceil,
            "round" => Func::Round,
            "fract" => Func::Fract,
            "sign" => Func::Sign,
            _ => return None,
        })
    }

    /// Allowed argument counts (min, max).
    fn arity(self) -> (usize, usize) {
        match self {
            Func::Min | Func::Max | Func::Avg => (1, 32),
            Func::Clamp | Func::Mix => (3, 3),
            Func::Step | Func::Pow => (2, 2),
            _ => (1, 1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Const(f64),
    Var(Var),
    /// Index into [`Program::refs`].
    Sig(u16),
    Neg,
    Not,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
    /// cond, a, b → a if cond else b.
    Select,
    Call(Func, u8),
}

/// A compiled formula.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    ops: Vec<Op>,
    /// Signals it reads, as normalised names ([`norm`]), in first-use order.
    refs: Vec<String>,
}

impl Program {
    /// Compile `src`.
    pub fn compile(src: &str) -> Result<Program, ExprError> {
        if src.len() > MAX_LEN {
            return err(format!("longer than {MAX_LEN} characters"), MAX_LEN);
        }
        let toks = lex(src)?;
        let mut p = Parser {
            toks: &toks,
            pos: 0,
            ops: Vec::new(),
            refs: Vec::new(),
            end: src.len(),
        };
        if toks.is_empty() {
            return err("empty formula", 0);
        }
        p.ternary()?;
        if let Some(t) = toks.get(p.pos) {
            return err(format!("unexpected {}", t.kind.describe()), t.at);
        }
        let prog = Program {
            ops: p.ops,
            refs: p.refs,
        };
        if prog.depth() > MAX_DEPTH {
            return err("formula too deeply nested", 0);
        }
        Ok(prog)
    }

    /// Normalised names of the signals it reads ([`Program::eval`]'s `sig`
    /// gives their values in this order).
    pub fn refs(&self) -> &[String] {
        &self.refs
    }

    /// Stack depth the program needs.
    fn depth(&self) -> usize {
        let (mut d, mut most) = (0usize, 0usize);
        for op in &self.ops {
            let (pop, push) = match op {
                Op::Const(_) | Op::Var(_) | Op::Sig(_) => (0, 1),
                Op::Neg | Op::Not => (1, 1),
                Op::Select => (3, 1),
                Op::Call(_, n) => (*n as usize, 1),
                _ => (2, 1),
            };
            d = d - pop + push;
            most = most.max(d);
        }
        most
    }

    /// Value of the formula; `sig[i]` is the value of `refs()[i]`
    /// (missing ones read as 0). Never allocates.
    pub fn eval(&self, env: &Env, sig: &[f64]) -> f64 {
        let mut st = [0.0f64; MAX_DEPTH];
        let mut n = 0usize;
        let b = |x: bool| if x { 1.0 } else { 0.0 };
        for op in &self.ops {
            match *op {
                Op::Const(v) => {
                    st[n] = v;
                    n += 1;
                }
                Op::Var(v) => {
                    st[n] = match v {
                        Var::Val => env.val,
                        Var::Min => env.min,
                        Var::Max => env.max,
                        Var::Beats => env.beats,
                        Var::Tempo => env.tempo,
                        Var::Dt => env.dt,
                    };
                    n += 1;
                }
                Op::Sig(i) => {
                    st[n] = sig.get(i as usize).copied().unwrap_or(0.0);
                    n += 1;
                }
                Op::Neg => st[n - 1] = -st[n - 1],
                Op::Not => st[n - 1] = b(st[n - 1] == 0.0),
                Op::Select => {
                    n -= 2;
                    st[n - 1] = if st[n - 1] != 0.0 { st[n] } else { st[n + 1] };
                }
                Op::Call(f, argc) => {
                    let argc = argc as usize;
                    n -= argc;
                    let a = &st[n..n + argc];
                    st[n] = call(f, a);
                    n += 1;
                }
                bin => {
                    n -= 1;
                    let (x, y) = (st[n - 1], st[n]);
                    st[n - 1] = match bin {
                        Op::Add => x + y,
                        Op::Sub => x - y,
                        Op::Mul => x * y,
                        Op::Div => x / y,
                        Op::Rem => x % y,
                        Op::Pow => x.powf(y),
                        Op::Lt => b(x < y),
                        Op::Le => b(x <= y),
                        Op::Gt => b(x > y),
                        Op::Ge => b(x >= y),
                        Op::Eq => b(x == y),
                        Op::Ne => b(x != y),
                        Op::And => b(x != 0.0 && y != 0.0),
                        Op::Or => b(x != 0.0 || y != 0.0),
                        _ => unreachable!("not a binary op"),
                    };
                }
            }
        }
        let v = if n == 1 { st[0] } else { 0.0 };
        if v.is_finite() { v } else { 0.0 }
    }
}

fn call(f: Func, a: &[f64]) -> f64 {
    match f {
        Func::Min => a.iter().copied().fold(f64::INFINITY, f64::min),
        Func::Max => a.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        Func::Avg => a.iter().sum::<f64>() / a.len() as f64,
        Func::Clamp => {
            let (lo, hi) = if a[1] <= a[2] { (a[1], a[2]) } else { (a[2], a[1]) };
            a[0].clamp(lo, hi)
        }
        Func::Mix => a[0] + (a[1] - a[0]) * a[2],
        Func::Step => {
            if a[1] < a[0] {
                0.0
            } else {
                1.0
            }
        }
        Func::Pow => a[0].powf(a[1]),
        Func::Abs => a[0].abs(),
        Func::Sqrt => a[0].sqrt(),
        Func::Sin => a[0].sin(),
        Func::Cos => a[0].cos(),
        Func::Tan => a[0].tan(),
        Func::Exp => a[0].exp(),
        Func::Log => a[0].ln(),
        Func::Floor => a[0].floor(),
        Func::Ceil => a[0].ceil(),
        Func::Round => a[0].round(),
        Func::Fract => a[0] - a[0].floor(),
        Func::Sign => {
            if a[0] > 0.0 {
                1.0
            } else if a[0] < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
    }
}

/// `src` with the signals named in `renames` (old, new) called by their new
/// names; unchanged if it doesn't even lex.
pub fn rename_refs(src: &str, renames: &[(String, String)]) -> String {
    let Ok(toks) = lex(src) else { return src.to_owned() };
    let mut out = src.to_owned();
    // From the end, so earlier positions stay right.
    for (i, t) in toks.iter().enumerate().rev() {
        let Tok::Ident(word) = &t.kind else { continue };
        if toks.get(i + 1).is_some_and(|n| n.kind == Tok::Sym("(")) {
            continue; // a function
        }
        let n = crate::control::norm(word);
        if let Some((_, new)) = renames.iter().find(|(old, _)| crate::control::norm(old) == n) {
            out.replace_range(t.at..t.at + word.len(), &new.replace(' ', "_"));
        }
    }
    out
}

// ---------------------------------------------------------------- lexer

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Var(String),
    /// Operators and punctuation.
    Sym(&'static str),
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::Num(v) => format!("number {v}"),
            Tok::Ident(s) => format!("'{s}'"),
            Tok::Var(s) => format!("'${s}'"),
            Tok::Sym(s) => format!("'{s}'"),
        }
    }
}

#[derive(Debug, Clone)]
struct Token {
    kind: Tok,
    at: usize,
}

const SYMS: [&str; 22] = [
    "<=", ">=", "==", "!=", "&&", "||", "+", "-", "*", "/", "%", "^", "<", ">", "!", "?", ":", "(", ")", ",", "=", "&",
];

fn lex(src: &str) -> Result<Vec<Token>, ExprError> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let at = i;
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    i = j;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let v: f64 = src[at..i].parse().map_err(|_| ExprError {
                msg: format!("bad number '{}'", &src[at..i]),
                at,
            })?;
            out.push(Token { kind: Tok::Num(v), at });
            continue;
        }
        // Names are ASCII, as signal names are ([`super::valid_name`]).
        let ident_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let ch = src[i..].chars().next().unwrap_or(' ');
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start = if ch == '$' { i + 1 } else { i };
            let end = start
                + src[start..]
                    .char_indices()
                    .find(|(_, c)| !ident_char(*c))
                    .map_or(src.len() - start, |(k, _)| k);
            let word = src[start..end].to_owned();
            if ch == '$' {
                if word.is_empty() {
                    return err("'$' without a name", at);
                }
                out.push(Token {
                    kind: Tok::Var(word),
                    at,
                });
            } else {
                out.push(Token {
                    kind: Tok::Ident(word),
                    at,
                });
            }
            i = end;
            continue;
        }
        match SYMS.iter().find(|s| src[i..].starts_with(**s)) {
            Some(s) if *s == "=" || *s == "&" => {
                return err(format!("unknown operator '{s}' (did you mean '{s}{s}'?)"), at);
            }
            Some(s) => {
                out.push(Token { kind: Tok::Sym(s), at });
                i += s.len();
            }
            None => return err(format!("unexpected character '{ch}'"), at),
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- parser

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    ops: Vec<Op>,
    refs: Vec<String>,
    /// Source length (position for "unexpected end").
    end: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.kind)
    }

    fn at(&self) -> usize {
        self.toks.get(self.pos).map_or(self.end, |t| t.at)
    }

    /// Next token is the symbol `s` or the word `w` (case ignored).
    fn is(&self, s: &str, w: &str) -> bool {
        match self.peek() {
            Some(Tok::Sym(x)) => *x == s,
            Some(Tok::Ident(x)) => !w.is_empty() && x.eq_ignore_ascii_case(w),
            _ => false,
        }
    }

    fn eat(&mut self, s: &str, w: &str) -> bool {
        let yes = self.is(s, w);
        if yes {
            self.pos += 1;
        }
        yes
    }

    fn expect(&mut self, s: &str) -> Result<(), ExprError> {
        if self.eat(s, "") {
            Ok(())
        } else {
            let what = self.peek().map_or("the end".to_owned(), Tok::describe);
            err(format!("expected '{s}', found {what}"), self.at())
        }
    }

    fn ternary(&mut self) -> Result<(), ExprError> {
        self.or()?;
        if self.eat("?", "") {
            self.ternary()?;
            self.expect(":")?;
            self.ternary()?;
            self.ops.push(Op::Select);
        }
        Ok(())
    }

    fn or(&mut self) -> Result<(), ExprError> {
        self.and()?;
        while self.eat("||", "or") {
            self.and()?;
            self.ops.push(Op::Or);
        }
        Ok(())
    }

    fn and(&mut self) -> Result<(), ExprError> {
        self.not()?;
        while self.eat("&&", "and") {
            self.not()?;
            self.ops.push(Op::And);
        }
        Ok(())
    }

    fn not(&mut self) -> Result<(), ExprError> {
        if self.eat("!", "not") {
            self.not()?;
            self.ops.push(Op::Not);
            return Ok(());
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<(), ExprError> {
        self.add()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("<")) => Op::Lt,
                Some(Tok::Sym("<=")) => Op::Le,
                Some(Tok::Sym(">")) => Op::Gt,
                Some(Tok::Sym(">=")) => Op::Ge,
                Some(Tok::Sym("==")) => Op::Eq,
                Some(Tok::Sym("!=")) => Op::Ne,
                _ => return Ok(()),
            };
            self.pos += 1;
            self.add()?;
            self.ops.push(op);
        }
    }

    fn add(&mut self) -> Result<(), ExprError> {
        self.mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("+")) => Op::Add,
                Some(Tok::Sym("-")) => Op::Sub,
                _ => return Ok(()),
            };
            self.pos += 1;
            self.mul()?;
            self.ops.push(op);
        }
    }

    fn mul(&mut self) -> Result<(), ExprError> {
        self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Sym("*")) => Op::Mul,
                Some(Tok::Sym("/")) => Op::Div,
                Some(Tok::Sym("%")) => Op::Rem,
                _ => return Ok(()),
            };
            self.pos += 1;
            self.unary()?;
            self.ops.push(op);
        }
    }

    fn unary(&mut self) -> Result<(), ExprError> {
        if self.eat("-", "") {
            self.unary()?;
            self.ops.push(Op::Neg);
            return Ok(());
        }
        if self.eat("+", "") {
            return self.unary();
        }
        self.power()
    }

    /// `a ^ b`, right-associative, binding tighter than unary minus on its
    /// left (`-2^2` is −4) but taking one on its right (`2^-1`).
    fn power(&mut self) -> Result<(), ExprError> {
        self.primary()?;
        if self.eat("^", "") {
            self.unary()?;
            self.ops.push(Op::Pow);
        }
        Ok(())
    }

    fn primary(&mut self) -> Result<(), ExprError> {
        let at = self.at();
        let Some(tok) = self.peek().cloned() else {
            return err("unexpected end of formula", at);
        };
        self.pos += 1;
        match tok {
            Tok::Num(v) => self.ops.push(Op::Const(v)),
            Tok::Sym("(") => {
                self.ternary()?;
                self.expect(")")?;
            }
            Tok::Var(name) => {
                let v = match name.to_ascii_uppercase().as_str() {
                    "VAL" => Var::Val,
                    "MIN" => Var::Min,
                    "MAX" => Var::Max,
                    "BEATS" => Var::Beats,
                    "TEMPO" => Var::Tempo,
                    "DT" => Var::Dt,
                    _ => return err(format!("unknown variable '${name}'"), at),
                };
                self.ops.push(Op::Var(v));
            }
            Tok::Ident(word) => {
                let lower = word.to_ascii_lowercase();
                if self.is("(", "") {
                    let Some(f) = Func::by_name(&lower) else {
                        return err(format!("unknown function '{word}'"), at);
                    };
                    self.pos += 1;
                    let mut argc = 0usize;
                    if !self.eat(")", "") {
                        loop {
                            self.ternary()?;
                            argc += 1;
                            if self.eat(")", "") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    let (lo, hi) = f.arity();
                    if argc < lo || argc > hi {
                        let want = if lo == hi {
                            format!("{lo}")
                        } else {
                            format!("{lo} or more")
                        };
                        return err(format!("'{lower}' takes {want} argument(s), got {argc}"), at);
                    }
                    self.ops.push(Op::Call(f, argc as u8));
                    return Ok(());
                }
                match lower.as_str() {
                    "pi" => self.ops.push(Op::Const(std::f64::consts::PI)),
                    "true" => self.ops.push(Op::Const(1.0)),
                    "false" => self.ops.push(Op::Const(0.0)),
                    "and" | "or" | "not" => return err(format!("'{lower}' needs a value before it"), at),
                    _ => {
                        let key = norm(&word);
                        let i = match self.refs.iter().position(|r| *r == key) {
                            Some(i) => i,
                            None => {
                                if self.refs.len() >= u16::MAX as usize {
                                    return err("too many signals", at);
                                }
                                self.refs.push(key);
                                self.refs.len() - 1
                            }
                        };
                        self.ops.push(Op::Sig(i as u16));
                    }
                }
            }
            Tok::Sym(s) => return err(format!("unexpected '{s}'"), at),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(src: &str) -> f64 {
        Program::compile(src).unwrap().eval(&Env::default(), &[])
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(ev("1 + 2 * 3"), 7.0);
        assert_eq!(ev("(1 + 2) * 3"), 9.0);
        assert_eq!(ev("2 ^ 3 ^ 2"), 512.0, "right-associative");
        assert_eq!(ev("-2 ^ 2"), -4.0);
        assert_eq!(ev("2 ^ -1"), 0.5);
        assert_eq!(ev("7 % 4"), 3.0);
        assert_eq!(ev("10 / 4 - 1"), 1.5);
        assert_eq!(ev("--3"), 3.0);
        assert_eq!(ev("1.5e1 + .5"), 15.5);
    }

    #[test]
    fn logic_comparisons_and_ternary() {
        assert_eq!(ev("1 < 2 and 3 >= 3"), 1.0);
        assert_eq!(ev("1 > 2 || 0"), 0.0);
        assert_eq!(ev("not 0"), 1.0);
        assert_eq!(ev("!1 == 0"), 1.0, "! binds looser than ==");
        assert_eq!(ev("1 == 1 ? 5 : 6"), 5.0);
        assert_eq!(ev("0 ? 5 : 1 ? 7 : 8"), 7.0, "nested on the right");
        assert_eq!(ev("TRUE != false"), 1.0);
    }

    #[test]
    fn functions() {
        assert_eq!(ev("min(3, 1, 2)"), 1.0);
        assert_eq!(ev("max(3, 1, 2)"), 3.0);
        assert_eq!(ev("avg(1, 2, 3, 6)"), 3.0);
        assert_eq!(ev("clamp(5, 0, 1)"), 1.0);
        assert_eq!(ev("clamp(-5, 1, 0)"), 0.0, "bounds in either order");
        assert_eq!(ev("mix(2, 4, 0.25)"), 2.5);
        assert_eq!(ev("step(0.5, 0.7) + step(0.5, 0.2)"), 1.0);
        assert_eq!(ev("pow(2, 10)"), 1024.0);
        assert_eq!(ev("fract(2.75) + floor(1.9) + ceil(0.1) + round(0.5)"), 3.75);
        assert_eq!(ev("sign(-3) + abs(-2) + sqrt(9)"), 4.0);
        assert!((ev("sin(pi / 2)") - 1.0).abs() < 1e-12);
        assert!(
            (ev("Cos(0) + exp(0) + log(1)") - 2.0).abs() < 1e-12,
            "names ignore case"
        );
    }

    #[test]
    fn variables_and_signals() {
        let p = Program::compile("$VAL * ($max - $MIN) + $min + Kick_Level + kicklevel + other").unwrap();
        assert_eq!(
            p.refs(),
            ["kicklevel", "other"],
            "one slot per signal, names normalised"
        );
        let env = Env {
            val: 0.5,
            min: 10.0,
            max: 20.0,
            ..Env::default()
        };
        assert_eq!(p.eval(&env, &[1.0, 2.0]), 15.0 + 1.0 + 1.0 + 2.0);
        assert_eq!(p.eval(&env, &[1.0]), 17.0, "a missing value reads 0");
        let env = Env {
            beats: 3.0,
            tempo: 120.0,
            dt: 0.5,
            ..Env::default()
        };
        assert_eq!(Program::compile("$beats + $TEMPO * $dt").unwrap().eval(&env, &[]), 63.0);
    }

    #[test]
    fn non_finite_reads_zero() {
        assert_eq!(ev("1 / 0"), 0.0);
        assert_eq!(ev("sqrt(-1)"), 0.0);
        assert_eq!(ev("log(0)"), 0.0);
    }

    #[test]
    fn errors_say_what_and_where() {
        let e = |s: &str| Program::compile(s).unwrap_err();
        assert_eq!(e("").msg, "empty formula");
        assert_eq!(e("1 +").msg, "unexpected end of formula");
        assert_eq!(e("1 + 2)").at, 5);
        assert_eq!(e("(1 + 2").msg, "expected ')', found the end");
        assert!(e("foo(1)").msg.contains("unknown function"));
        assert!(e("$nope").msg.contains("unknown variable"));
        assert!(e("clamp(1, 2)").msg.contains("takes 3"));
        assert!(e("min()").msg.contains("1 or more"));
        assert!(e("a = 1").msg.contains("'=='"));
        assert!(e("1 # 2").msg.contains("'#'"));
        assert!(e("1 2").msg.contains("unexpected number"));
        assert!(e("? 1").msg.contains("unexpected '?'"));
        assert!(e("and 1").msg.contains("needs a value"));
        let deep = format!("{}1{}", "(".repeat(40), " + 1)".repeat(40));
        assert!(
            Program::compile(&deep).is_ok(),
            "nesting alone doesn't deepen the stack"
        );
        let wide = "min(1, ".repeat(70) + "1" + &")".repeat(70);
        assert!(e(&wide).msg.contains("deeply nested"));
        assert!(e(&"1".repeat(MAX_LEN + 1)).msg.contains("longer"));
    }

    #[test]
    fn names_are_ascii() {
        let e = Program::compile("Ses_Düzeyi * 2").unwrap_err();
        assert!(e.msg.contains("'ü'"), "{e}");
        assert_eq!(e.at, 5);
        let p = Program::compile("wide_lfo + x2").unwrap();
        assert_eq!(p.refs(), ["widelfo", "x2"]);
    }
}
