//! `core/expr@1`: the text formula language, parsed by the engine so a rule written in the web
//! editor, in Python or by an agent becomes exactly the same graph.
//!
//! Grammar (lowest to highest precedence):
//!
//! ```text
//! compare := sum (('<' | '<=' | '>' | '>=' | '==' | '!=') sum)?
//! sum     := product (('+' | '-') product)*
//! product := unary (('*' | '/') unary)*
//! unary   := '-' unary | power
//! power   := atom ('^' integer-literal)?
//! atom    := number | name | name '(' compare (',' compare)* ')' | '(' compare ')'
//! ```
//!
//! Names are the ids of the node's inputs. Functions: `abs`, `sqrt`, `exp`, `ln`, `min`, `max`, `where(cond, a, b)`.
//! A comparison gives 1 or 0 (dimensionless). Units are checked here, so a formula that adds
//! `mm` to `K` is rejected at `graph.add` with a fix, like any other op.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::units::Terms;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Abs,
    Sqrt,
    Exp,
    Ln,
    Min,
    Max,
    Where,
}

impl Func {
    fn parse(name: &str) -> Option<(Func, usize)> {
        Some(match name {
            "abs" => (Func::Abs, 1),
            "sqrt" => (Func::Sqrt, 1),
            "exp" => (Func::Exp, 1),
            "ln" => (Func::Ln, 1),
            "min" => (Func::Min, 2),
            "max" => (Func::Max, 2),
            "where" => (Func::Where, 3),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Num(f64),
    /// Index into the node's inputs.
    Var(usize),
    Neg(Box<Expr>),
    Pow(Box<Expr>, i32),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

/// A formula that does not parse, with the column (0-based) where it went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub column: usize,
    pub detail: String,
    pub fix: String,
}

/// A formula whose units do not work out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitIssue {
    /// True when the units have the same dimension but different scale (a `convert` fixes it).
    pub same_dimension: bool,
    pub detail: String,
    pub fix: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Op(&'static str),
    End,
}

fn lex(text: &str) -> Result<Vec<(usize, Tok)>, ParseError> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (pos, c) = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while i < chars.len() && (chars[i].1.is_ascii_digit() || chars[i].1 == '.') {
                i += 1;
            }
            if i < chars.len() && matches!(chars[i].1, 'e' | 'E') {
                let mut j = i + 1;
                if j < chars.len() && matches!(chars[j].1, '+' | '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].1.is_ascii_digit() {
                    while j < chars.len() && chars[j].1.is_ascii_digit() {
                        j += 1;
                    }
                    i = j;
                }
            }
            let lit: String = chars[start..i].iter().map(|(_, c)| c).collect();
            let n = lit.parse::<f64>().map_err(|_| ParseError {
                column: pos,
                detail: format!("`{lit}` is not a number"),
                fix: "write numbers like 1.44 or 2e-3".to_string(),
            })?;
            out.push((pos, Tok::Num(n)));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].1.is_ascii_alphanumeric() || chars[i].1 == '_') {
                i += 1;
            }
            // One output of a node with several is named like the input: `weather.rain`.
            if i + 1 < chars.len() && chars[i].1 == '.' && chars[i + 1].1.is_ascii_alphabetic() {
                i += 1;
                while i < chars.len() && (chars[i].1.is_ascii_alphanumeric() || chars[i].1 == '_') {
                    i += 1;
                }
            }
            out.push((
                pos,
                Tok::Name(chars[start..i].iter().map(|(_, c)| c).collect()),
            ));
        } else {
            let two: String = chars[i..].iter().take(2).map(|(_, c)| c).collect();
            let op = ["<=", ">=", "==", "!="]
                .into_iter()
                .find(|o| two == *o)
                .or_else(|| {
                    ["+", "-", "*", "/", "^", "(", ")", ",", "<", ">"]
                        .into_iter()
                        .find(|o| c.to_string() == *o)
                });
            let Some(op) = op else {
                return Err(ParseError {
                    column: pos,
                    detail: format!("unexpected character `{c}`"),
                    fix: "use numbers, input names, + - * / ^, comparisons and parentheses"
                        .to_string(),
                });
            };
            i += op.len();
            out.push((pos, Tok::Op(op)));
        }
    }
    out.push((text.len(), Tok::End));
    Ok(out)
}

enum Unresolved {
    None,
    Several(Vec<String>),
}

/// The input `name` reads: the one it names whole (`sentinel2.nir`, `rain`), else the only one
/// whose output it names (`nir`, as the node's port is called).
fn resolve(inputs: &[String], name: &str) -> Result<usize, Unresolved> {
    if let Some(i) = inputs.iter().position(|i| i == name) {
        return Ok(i);
    }
    let by_output: Vec<usize> = (0..inputs.len())
        .filter(|&i| inputs[i].split_once('.').is_some_and(|(_, o)| o == name))
        .collect();
    match by_output[..] {
        [i] => Ok(i),
        [] => Err(Unresolved::None),
        _ => Err(Unresolved::Several(
            by_output.iter().map(|&i| inputs[i].clone()).collect(),
        )),
    }
}

/// How each input is written in a formula: its output alone (`nir`) when that names it and
/// nothing else, else in full (`sentinel2.nir`).
fn short(inputs: &[String]) -> Vec<String> {
    inputs
        .iter()
        .enumerate()
        .map(|(i, full)| match full.split_once('.') {
            Some((_, output)) if matches!(resolve(inputs, output), Ok(j) if j == i) => {
                output.to_string()
            }
            _ => full.clone(),
        })
        .collect()
}

struct Parser<'a> {
    toks: Vec<(usize, Tok)>,
    at: usize,
    inputs: &'a [String],
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.at].1
    }

    fn column(&self) -> usize {
        self.toks[self.at].0
    }

    fn bump(&mut self) -> Tok {
        let t = self.toks[self.at].1.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        t
    }

    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Tok::Op(o) if *o == op) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn fail<T>(&self, detail: impl Into<String>, fix: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError {
            column: self.column(),
            detail: detail.into(),
            fix: fix.into(),
        })
    }

    fn compare(&mut self) -> Result<Expr, ParseError> {
        let lhs = self.sum()?;
        let op = match self.peek() {
            Tok::Op("<") => BinOp::Lt,
            Tok::Op("<=") => BinOp::Le,
            Tok::Op(">") => BinOp::Gt,
            Tok::Op(">=") => BinOp::Ge,
            Tok::Op("==") => BinOp::Eq,
            Tok::Op("!=") => BinOp::Ne,
            _ => return Ok(lhs),
        };
        self.bump();
        let rhs = self.sum()?;
        Ok(Expr::Bin(op, Box::new(lhs), Box::new(rhs)))
    }

    fn sum(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.product()?;
        loop {
            let op = match self.peek() {
                Tok::Op("+") => BinOp::Add,
                Tok::Op("-") => BinOp::Sub,
                _ => return Ok(lhs),
            };
            self.bump();
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Op("*") => BinOp::Mul,
                Tok::Op("/") => BinOp::Div,
                _ => return Ok(lhs),
            };
            self.bump();
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        if self.eat("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        let base = self.atom()?;
        if self.eat("^") {
            let negative = self.eat("-");
            let column = self.column();
            return match self.bump() {
                Tok::Num(n) if n.fract() == 0.0 && n.abs() <= 16.0 => {
                    let n = n as i32;
                    Ok(Expr::Pow(Box::new(base), if negative { -n } else { n }))
                }
                _ => Err(ParseError {
                    column,
                    detail: "an exponent must be an integer literal between -16 and 16".to_string(),
                    fix: "write `x ^ 2`; use `sqrt(x)` for roots".to_string(),
                }),
            };
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Expr, ParseError> {
        let column = self.column();
        match self.bump() {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Op("(") => {
                let e = self.compare()?;
                if !self.eat(")") {
                    return self.fail("missing `)`", "close the parenthesis");
                }
                Ok(e)
            }
            Tok::Name(name) => {
                if self.eat("(") {
                    let Some((func, arity)) = Func::parse(&name) else {
                        return Err(ParseError {
                            column,
                            detail: format!("unknown function `{name}`"),
                            fix: "functions: abs, sqrt, exp, ln, min, max, where".to_string(),
                        });
                    };
                    let mut args = vec![self.compare()?];
                    while self.eat(",") {
                        args.push(self.compare()?);
                    }
                    if !self.eat(")") {
                        return self.fail("missing `)`", "close the call with `)`");
                    }
                    if args.len() != arity {
                        return Err(ParseError {
                            column,
                            detail: format!(
                                "`{name}` takes {arity} argument(s), got {}",
                                args.len()
                            ),
                            fix: format!("pass exactly {arity} argument(s) to `{name}`"),
                        });
                    }
                    return Ok(Expr::Call(func, args));
                }
                match resolve(self.inputs, &name) {
                    Ok(i) => Ok(Expr::Var(i)),
                    Err(Unresolved::Several(full)) => Err(ParseError {
                        column,
                        detail: format!("`{name}` is an output of several inputs"),
                        fix: format!("say which: {}", full.join(", ")),
                    }),
                    Err(Unresolved::None) => Err(ParseError {
                        column,
                        detail: format!("`{name}` is not an input of this node"),
                        fix: if self.inputs.is_empty() {
                            "list the layers the formula uses in `inputs`".to_string()
                        } else {
                            format!("use one of the inputs: {}", short(self.inputs).join(", "))
                        },
                    }),
                }
            }
            Tok::Op(o) => Err(ParseError {
                column,
                detail: format!("unexpected `{o}`"),
                fix: "check the operators; a value is missing here".to_string(),
            }),
            Tok::End => Err(ParseError {
                column,
                detail: "the formula ends too soon".to_string(),
                fix: "finish the expression".to_string(),
            }),
        }
    }
}

impl Expr {
    /// Parses `text`, resolving names against the node's `inputs`.
    pub fn parse(text: &str, inputs: &[String]) -> Result<Expr, ParseError> {
        let mut p = Parser {
            toks: lex(text)?,
            at: 0,
            inputs,
        };
        let e = p.compare()?;
        if *p.peek() != Tok::End {
            return p.fail(
                "unexpected input after the expression",
                "remove it, or join it with an operator",
            );
        }
        Ok(e)
    }

    /// `text` with each input written as [`short`] says (`sentinel2.nir - sentinel2.red` →
    /// `nir - red`), the one way the engine writes a formula.
    pub fn canonical(text: &str, inputs: &[String]) -> Result<String, ParseError> {
        Expr::parse(text, inputs)?;
        let toks = lex(text)?;
        let names = short(inputs);
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        for (k, (pos, tok)) in toks.iter().enumerate() {
            let Tok::Name(name) = tok else { continue };
            if matches!(toks.get(k + 1), Some((_, Tok::Op("(")))) {
                continue;
            }
            if let Ok(i) = resolve(inputs, name) {
                out.push_str(&text[from..*pos]);
                out.push_str(&names[i]);
                from = pos + name.len();
            }
        }
        out.push_str(&text[from..]);
        Ok(out)
    }

    /// `text` with the inputs in `names` renamed (`rain + 1` → `rain_base + 1`), the rest
    /// untouched. Function names (`max(`) are not inputs and keep their name.
    pub fn rename(text: &str, names: &HashMap<String, String>) -> Result<String, ParseError> {
        let toks = lex(text)?;
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        for (k, (pos, tok)) in toks.iter().enumerate() {
            let Tok::Name(name) = tok else { continue };
            let call = matches!(toks.get(k + 1), Some((_, Tok::Op("("))));
            // `weather.rain` follows its node: `trees__weather.rain`.
            let new = names.get(name).cloned().or_else(|| {
                let (node, output) = name.split_once('.')?;
                Some(format!("{}.{output}", names.get(node)?))
            });
            if let Some(new) = new.filter(|_| !call) {
                out.push_str(&text[from..*pos]);
                out.push_str(&new);
                from = pos + name.len();
            }
        }
        out.push_str(&text[from..]);
        Ok(out)
    }

    /// Units of the result given the units of each input, or why they do not work out.
    pub fn units(&self, inputs: &[Terms]) -> Result<Terms, UnitIssue> {
        match self {
            Expr::Num(_) => Ok(Terms::default()),
            Expr::Var(i) => Ok(inputs[*i].clone()),
            Expr::Neg(e) => e.units(inputs),
            Expr::Pow(e, n) => Ok(e.units(inputs)?.powi(*n)),
            Expr::Bin(op, a, b) => {
                let (ua, ub) = (a.units(inputs)?, b.units(inputs)?);
                match op {
                    BinOp::Mul => Ok(ua.mul(&ub)),
                    BinOp::Div => Ok(ua.div(&ub)),
                    BinOp::Add | BinOp::Sub => same(&ua, &ub, a, b).map(|()| ua),
                    _ => same(&ua, &ub, a, b).map(|()| Terms::default()),
                }
            }
            Expr::Call(f, args) => {
                let u: Vec<Terms> = args
                    .iter()
                    .map(|a| a.units(inputs))
                    .collect::<Result<_, _>>()?;
                match f {
                    Func::Abs => Ok(u[0].clone()),
                    Func::Where => {
                        if !u[0].is_one() {
                            return Err(UnitIssue {
                                same_dimension: false,
                                detail: format!(
                                    "the condition of `where` must be dimensionless, got [{}]",
                                    u[0].render()
                                ),
                                fix: "use a comparison, e.g. `where(ndvi > 0.3, a, b)`".to_string(),
                            });
                        }
                        same(&u[1], &u[2], &args[1], &args[2]).map(|()| u[1].clone())
                    }
                    Func::Min | Func::Max => {
                        same(&u[0], &u[1], &args[0], &args[1]).map(|()| u[0].clone())
                    }
                    Func::Sqrt => u[0].sqrt().ok_or_else(|| UnitIssue {
                        same_dimension: false,
                        detail: format!("cannot take the square root of [{}]", u[0].render()),
                        fix:
                            "take the root of a quantity whose units have even exponents (m2, mm2)"
                                .to_string(),
                    }),
                    Func::Exp | Func::Ln => {
                        if u[0].is_one() {
                            Ok(Terms::default())
                        } else {
                            Err(UnitIssue {
                                same_dimension: false,
                                detail: format!(
                                    "`exp`/`ln` need a dimensionless argument, got [{}]",
                                    u[0].render()
                                ),
                                fix: "divide by a reference value with the same units first"
                                    .to_string(),
                            })
                        }
                    }
                }
            }
        }
    }

    /// Value of the formula for one pixel; `vars[i]` is input `i`. Nodata (`NaN`) propagates.
    pub fn eval(&self, vars: &[f64]) -> f64 {
        match self {
            Expr::Num(n) => *n,
            Expr::Var(i) => vars[*i],
            Expr::Neg(e) => -e.eval(vars),
            Expr::Pow(e, n) => e.eval(vars).powi(*n),
            Expr::Bin(op, a, b) => {
                let (x, y) = (a.eval(vars), b.eval(vars));
                let flag = |c: bool| {
                    if x.is_nan() || y.is_nan() {
                        f64::NAN
                    } else {
                        f64::from(c)
                    }
                };
                match op {
                    BinOp::Add => x + y,
                    BinOp::Sub => x - y,
                    BinOp::Mul => x * y,
                    BinOp::Div => x / y,
                    BinOp::Lt => flag(x < y),
                    BinOp::Le => flag(x <= y),
                    BinOp::Gt => flag(x > y),
                    BinOp::Ge => flag(x >= y),
                    BinOp::Eq => flag(x == y),
                    BinOp::Ne => flag(x != y),
                }
            }
            Expr::Call(Func::Where, args) => {
                let c = args[0].eval(vars);
                // Only the chosen branch is read, but both are valid layers: evaluate lazily.
                match c {
                    c if c.is_nan() => f64::NAN,
                    c if c != 0.0 => args[1].eval(vars),
                    _ => args[2].eval(vars),
                }
            }
            Expr::Call(f, args) => {
                let x = args[0].eval(vars);
                match f {
                    Func::Where => unreachable!("handled above"),
                    Func::Abs => x.abs(),
                    Func::Sqrt => x.sqrt(),
                    Func::Exp => x.exp(),
                    Func::Ln => x.ln(),
                    // `f64::min` ignores NaN; nodata must win.
                    Func::Min | Func::Max => {
                        let y = args[1].eval(vars);
                        if x.is_nan() || y.is_nan() {
                            f64::NAN
                        } else if *f == Func::Min {
                            x.min(y)
                        } else {
                            x.max(y)
                        }
                    }
                }
            }
        }
    }
}

impl Expr {
    /// The formula over whole layers: `cols[i]` is input `i`, all `len` long. The same values
    /// as [`Expr::eval`] pixel by pixel, one operation at a time over every pixel (both branches
    /// of `where` are computed and the condition picks).
    pub fn eval_columns(&self, cols: &[&[f64]], len: usize) -> Vec<f64> {
        self.columns(cols, len).into_owned()
    }

    fn columns<'a>(&self, cols: &[&'a [f64]], len: usize) -> Cow<'a, [f64]> {
        // `a` with `f` applied in place, reusing its buffer when it is already ours.
        fn unary<'a>(a: Cow<'a, [f64]>, f: impl Fn(f64) -> f64) -> Cow<'a, [f64]> {
            let mut a = a.into_owned();
            for x in &mut a {
                *x = f(*x);
            }
            Cow::Owned(a)
        }
        fn binary<'a>(a: Cow<'a, [f64]>, b: &[f64], f: impl Fn(f64, f64) -> f64) -> Cow<'a, [f64]> {
            let mut a = a.into_owned();
            for (x, &y) in a.iter_mut().zip(b) {
                *x = f(*x, y);
            }
            Cow::Owned(a)
        }
        // A comparison: 1 or 0, nodata when either side is.
        fn flag(c: fn(f64, f64) -> bool) -> impl Fn(f64, f64) -> f64 {
            move |x, y| {
                if x.is_nan() || y.is_nan() {
                    f64::NAN
                } else {
                    f64::from(c(x, y))
                }
            }
        }
        match self {
            Expr::Num(n) => Cow::Owned(vec![*n; len]),
            Expr::Var(i) => Cow::Borrowed(cols[*i]),
            Expr::Neg(e) => unary(e.columns(cols, len), |x| -x),
            Expr::Pow(e, n) => {
                let n = *n;
                unary(e.columns(cols, len), move |x| x.powi(n))
            }
            Expr::Bin(op, a, b) => {
                // A number on one side stays a number.
                if let Expr::Num(y) = **b {
                    let a = a.columns(cols, len);
                    return match op {
                        BinOp::Add => unary(a, |x| x + y),
                        BinOp::Sub => unary(a, |x| x - y),
                        BinOp::Mul => unary(a, |x| x * y),
                        BinOp::Div => unary(a, |x| x / y),
                        BinOp::Lt => {
                            let f = flag(|x, y| x < y);
                            unary(a, move |x| f(x, y))
                        }
                        BinOp::Le => {
                            let f = flag(|x, y| x <= y);
                            unary(a, move |x| f(x, y))
                        }
                        BinOp::Gt => {
                            let f = flag(|x, y| x > y);
                            unary(a, move |x| f(x, y))
                        }
                        BinOp::Ge => {
                            let f = flag(|x, y| x >= y);
                            unary(a, move |x| f(x, y))
                        }
                        BinOp::Eq => {
                            let f = flag(|x, y| x == y);
                            unary(a, move |x| f(x, y))
                        }
                        BinOp::Ne => {
                            let f = flag(|x, y| x != y);
                            unary(a, move |x| f(x, y))
                        }
                    };
                }
                let (a, b) = (a.columns(cols, len), b.columns(cols, len));
                match op {
                    BinOp::Add => binary(a, &b, |x, y| x + y),
                    BinOp::Sub => binary(a, &b, |x, y| x - y),
                    BinOp::Mul => binary(a, &b, |x, y| x * y),
                    BinOp::Div => binary(a, &b, |x, y| x / y),
                    BinOp::Lt => binary(a, &b, flag(|x, y| x < y)),
                    BinOp::Le => binary(a, &b, flag(|x, y| x <= y)),
                    BinOp::Gt => binary(a, &b, flag(|x, y| x > y)),
                    BinOp::Ge => binary(a, &b, flag(|x, y| x >= y)),
                    BinOp::Eq => binary(a, &b, flag(|x, y| x == y)),
                    BinOp::Ne => binary(a, &b, flag(|x, y| x != y)),
                }
            }
            Expr::Call(Func::Where, args) => {
                let c = args[0].columns(cols, len);
                let (yes, no) = (args[1].columns(cols, len), args[2].columns(cols, len));
                Cow::Owned(
                    c.iter()
                        .zip(yes.iter().zip(no.iter()))
                        .map(|(&c, (&y, &n))| match c {
                            c if c.is_nan() => f64::NAN,
                            c if c != 0.0 => y,
                            _ => n,
                        })
                        .collect(),
                )
            }
            Expr::Call(f, args) => {
                let x = args[0].columns(cols, len);
                // `f64::min` ignores NaN; nodata must win.
                let pick = |min: bool| {
                    move |x: f64, y: f64| {
                        if x.is_nan() || y.is_nan() {
                            f64::NAN
                        } else if min {
                            x.min(y)
                        } else {
                            x.max(y)
                        }
                    }
                };
                match f {
                    Func::Where => unreachable!("handled above"),
                    Func::Abs => unary(x, f64::abs),
                    Func::Sqrt => unary(x, f64::sqrt),
                    Func::Exp => unary(x, f64::exp),
                    Func::Ln => unary(x, f64::ln),
                    Func::Min => binary(x, &args[1].columns(cols, len), pick(true)),
                    Func::Max => binary(x, &args[1].columns(cols, len), pick(false)),
                }
            }
        }
    }
}

fn describe(e: &Expr) -> String {
    match e {
        Expr::Var(i) => format!("input #{i}"),
        Expr::Num(n) => format!("the number {n}"),
        _ => "a sub-expression".to_string(),
    }
}

fn same(ua: &Terms, ub: &Terms, a: &Expr, b: &Expr) -> Result<(), UnitIssue> {
    if ua == ub {
        return Ok(());
    }
    let same_dimension = crate::units::Unit::parse(&ua.render())
        .and_then(|x| crate::units::Unit::parse(&ub.render()).map(|y| x.compatible(&y)))
        .unwrap_or(false);
    Err(UnitIssue {
        same_dimension,
        detail: format!(
            "{} is in [{}] but {} is in [{}]",
            describe(a),
            ua.render(),
            describe(b),
            ub.render()
        ),
        fix: if same_dimension {
            "insert a core/convert@1 node so both sides use the same units".to_string()
        } else {
            "combine only quantities with the same units; a bare number is dimensionless, \
             so put constants with units in a core/const@1 node"
                .to_string()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn whole_layers_give_what_each_pixel_gives() {
        let n = f64::NAN;
        let a = [1.0, -2.0, 0.0, n, 4.5, 9.0];
        let b = [2.0, 2.0, n, 1.0, 0.0, -3.0];
        let inputs = names(&["a", "b"]);
        for text in [
            "a + b * 2 - 1",
            "(a - 3) / (a + b)",
            "-a ^ 2 + sqrt(abs(b))",
            "exp(a / 10) + ln(abs(b) + 1)",
            "min(a, b) + max(a, 3)",
            "where(a > 1, b, a) + (a <= b) + (a == 0) + (b != 2) + (a >= 4) + (b < 1)",
            "a > 2",
            "7",
            "b",
        ] {
            let e = Expr::parse(text, &inputs).unwrap();
            let got = e.eval_columns(&[&a, &b], a.len());
            for k in 0..a.len() {
                let want = e.eval(&[a[k], b[k]]);
                assert!(
                    (want.is_nan() && got[k].is_nan()) || want == got[k],
                    "{text} at {k}: {} != {want}",
                    got[k]
                );
            }
        }
    }

    fn eval(text: &str, inputs: &[&str], vars: &[f64]) -> f64 {
        Expr::parse(text, &names(inputs)).unwrap().eval(vars)
    }

    #[test]
    fn an_output_is_named_alone_when_only_one_input_has_it() {
        let inputs = names(&["s2.nir", "s2.red", "k"]);
        assert_eq!(
            eval(
                "(nir - red) * k",
                &["s2.nir", "s2.red", "k"],
                &[0.5, 0.1, 2.0]
            ),
            0.8
        );
        assert_eq!(
            Expr::canonical("(s2.nir - red) * k", &inputs).unwrap(),
            "(nir - red) * k"
        );
        // Two inputs give a `nir`: it is written whole, and `nir` alone says which to pick.
        let two = names(&["a.nir", "b.nir"]);
        assert_eq!(
            Expr::canonical("a.nir - b.nir", &two).unwrap(),
            "a.nir - b.nir"
        );
        let e = Expr::parse("nir - b.nir", &two).unwrap_err();
        assert_eq!(e.fix, "say which: a.nir, b.nir");
        // An input whose id is `nir` keeps the name: `s2.nir` stays whole.
        let id = names(&["nir", "s2.nir"]);
        assert_eq!(
            Expr::canonical("nir - s2.nir", &id).unwrap(),
            "nir - s2.nir"
        );
    }

    #[test]
    fn rename_touches_inputs_only() {
        let to = HashMap::from([("max".to_string(), "top".to_string())]);
        let renamed = Expr::rename("max(max, 2e-3) +max", &to).unwrap();
        assert_eq!(renamed, "max(top, 2e-3) +top");
    }

    #[test]
    fn precedence_and_associativity() {
        assert_eq!(eval("1 + 2 * 3", &[], &[]), 7.0);
        assert_eq!(eval("(1 + 2) * 3", &[], &[]), 9.0);
        assert_eq!(eval("10 - 4 - 3", &[], &[]), 3.0);
        assert_eq!(eval("8 / 4 / 2", &[], &[]), 1.0);
        assert_eq!(eval("-2 ^ 2", &[], &[]), -4.0); // unary minus binds looser than ^
        assert_eq!(eval("2 ^ -1", &[], &[]), 0.5);
        assert_eq!(eval("1e1 + 2.5e-1", &[], &[]), 10.25);
    }

    #[test]
    fn the_readme_kc_formula() {
        assert!((eval("1.44 * ndvi - 0.1", &["ndvi"], &[0.5]) - 0.62).abs() < 1e-12);
    }

    #[test]
    fn functions_and_comparisons() {
        assert_eq!(eval("max(a, b)", &["a", "b"], &[3.0, 5.0]), 5.0);
        assert_eq!(eval("min(a, 2)", &["a"], &[3.0]), 2.0);
        assert_eq!(eval("sqrt(abs(a))", &["a"], &[-9.0]), 3.0);
        assert_eq!(eval("a >= b", &["a", "b"], &[3.0, 3.0]), 1.0);
        assert_eq!(eval("a != b", &["a", "b"], &[3.0, 3.0]), 0.0);
        assert_eq!(
            eval("where(a < 0.5 * b, 1, 0)", &["a", "b"], &[1.0, 4.0]),
            1.0
        );
        assert!(eval("where(a < 1, 1, 0)", &["a"], &[f64::NAN]).is_nan());
    }

    #[test]
    fn nodata_propagates_through_min_max_and_comparisons() {
        assert!(eval("min(a, b)", &["a", "b"], &[f64::NAN, 1.0]).is_nan());
        assert!(eval("max(a, b)", &["a", "b"], &[1.0, f64::NAN]).is_nan());
        assert!(eval("a < 1", &["a"], &[f64::NAN]).is_nan());
    }

    #[test]
    fn syntax_errors_say_where_and_how_to_fix() {
        let cases = [
            ("1 +", 3, "ends too soon"),
            ("1 + * 2", 4, "unexpected `*`"),
            ("(1 + 2", 6, "missing `)`"),
            ("1 2", 2, "after the expression"),
            ("a ^ b", 4, "integer literal"),
            ("1 $ 2", 2, "unexpected character"),
            ("foo(1)", 0, "unknown function"),
            ("max(1)", 0, "takes 2"),
            ("nope + 1", 0, "not an input"),
        ];
        for (text, column, needle) in cases {
            let e = Expr::parse(text, &names(&["a"])).unwrap_err();
            assert_eq!(e.column, column, "{text}");
            assert!(e.detail.contains(needle), "{text}: {}", e.detail);
            assert!(!e.fix.is_empty());
        }
    }

    fn units(text: &str, inputs: &[(&str, &str)]) -> Result<String, UnitIssue> {
        let n: Vec<&str> = inputs.iter().map(|(n, _)| *n).collect();
        let t: Vec<Terms> = inputs
            .iter()
            .map(|(_, u)| Terms::parse(u).unwrap())
            .collect();
        Expr::parse(text, &names(&n))
            .unwrap()
            .units(&t)
            .map(|u| u.render())
    }

    #[test]
    fn units_multiply_divide_and_cancel() {
        let io = [("a", "mm"), ("b", "m2"), ("c", "d")];
        assert_eq!(units("a * b", &io).unwrap(), "m2.mm");
        assert_eq!(units("a / c", &io).unwrap(), "mm/d");
        assert_eq!(units("(a / c) * c", &io).unwrap(), "mm");
        assert_eq!(units("b ^ 2", &io).unwrap(), "m4");
        assert_eq!(units("sqrt(b)", &io).unwrap(), "m");
        assert_eq!(units("a / a", &io).unwrap(), "1");
        assert_eq!(units("a > 3 * a / 4", &io).unwrap(), "1");
    }

    #[test]
    fn adding_different_units_is_rejected_with_a_fix() {
        let io = [("a", "mm"), ("b", "m"), ("t", "K")];
        let e = units("a + b", &io).unwrap_err();
        assert!(e.same_dimension && e.fix.contains("core/convert@1"));
        let e = units("a + t", &io).unwrap_err();
        assert!(!e.same_dimension);
        let e = units("a + 1", &io).unwrap_err();
        assert!(e.fix.contains("core/const@1"));
        assert!(units("sqrt(a)", &io).is_err()); // mm has an odd exponent
        assert!(units("exp(a)", &io).is_err());
        assert_eq!(units("exp(a / a)", &io).unwrap(), "1");
        assert_eq!(units("where(a > 1 * a, a, 2 * a)", &io).unwrap(), "mm");
        assert!(units("where(a, a, a)", &io).is_err()); // condition has units
        assert!(units("where(a > a, a, b)", &io).is_err()); // branches differ
    }
}
