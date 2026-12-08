//! Expressions with units: `width/2 + 3 mm`, `1 in`, `sin(30 deg) * r`.
//! Lengths are kept in millimetres, angles in degrees.
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(char),
    Le,
    Ge,
    Eq,
    Ne,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    Ok(lex_spans(s)?.into_iter().map(|x| x.0).collect())
}

/// Tokens with the character range of their text; for a name, the range leaves out a leading # or $.
fn lex_spans(s: &str) -> Result<Vec<(Tok, usize, usize)>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out: Vec<(Tok, usize, usize)> = vec![];
    macro_rules! push {
        ($t:expr, $st:expr) => {
            out.push(($t, $st, i))
        };
    }
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|x| x.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            // exponent only when a digit follows, so that "2e" style units are not swallowed
            if i < c.len() && (c[i] == 'e' || c[i] == 'E') {
                let k = if matches!(c.get(i + 1), Some('+') | Some('-')) { i + 2 } else { i + 1 };
                if c.get(k).is_some_and(|x| x.is_ascii_digit()) {
                    i = k;
                    while i < c.len() && c[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let t: String = c[st..i].iter().collect();
            push!(Tok::Num(t.parse().map_err(|_| format!("bad number '{t}'"))?), st);
        } else if ch.is_alphabetic() || ch == '_' || ch == '#' || ch == '$' {
            let st = i;
            i += 1;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.') {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            let name = t.trim_start_matches(['#', '$']).to_string();
            let skip = t.chars().count() - name.chars().count();
            push!(Tok::Id(name), st + skip);
        } else if ch == '"' {
            i += 1;
            push!(Tok::Id("in".into()), i - 1);
        } else if ch == '°' {
            i += 1;
            push!(Tok::Id("deg".into()), i - 1);
        } else if matches!((ch, c.get(i + 1)), ('<' | '>' | '=' | '!', Some('='))) {
            i += 2;
            push!(
                match ch {
                    '<' => Tok::Le,
                    '>' => Tok::Ge,
                    '=' => Tok::Eq,
                    _ => Tok::Ne,
                },
                i - 2
            );
        } else if "+-*/^%(),<>?:".contains(ch) {
            i += 1;
            push!(Tok::Op(ch), i - 1);
        } else {
            return Err(format!("unexpected '{ch}'"));
        }
    }
    Ok(out)
}

/// What a number without a unit means.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dim {
    Length,
    Angle,
    Plain,
}

fn unit(u: &str) -> Option<(f64, Dim)> {
    Some(match u {
        "mm" | "millimeter" | "millimeters" | "мм" => (1.0, Dim::Length),
        "cm" | "centimeter" | "centimeters" | "см" => (10.0, Dim::Length),
        "m" | "meter" | "meters" | "м" => (1000.0, Dim::Length),
        "um" | "micron" => (0.001, Dim::Length),
        "in" | "inch" | "inches" => (25.4, Dim::Length),
        "ft" | "foot" | "feet" => (304.8, Dim::Length),
        "mil" | "thou" => (0.0254, Dim::Length),
        "deg" | "degree" | "degrees" | "град" => (1.0, Dim::Angle),
        "rad" | "radian" | "radians" => (180.0 / std::f64::consts::PI, Dim::Angle),
        "ul" | "su" => (1.0, Dim::Plain),
        _ => return None,
    })
}

struct P<'a> {
    t: &'a [Tok],
    i: usize,
    vars: &'a dyn Fn(&str) -> Result<f64, String>,
    /// functions of the caller, tried before the built-in ones
    funcs: Option<&'a dyn Fn(&str, &[f64]) -> Option<Result<f64, String>>>,
    /// scale of the document unit, applied to bare numbers in an expression of one term
    used_unit: bool,
}

impl P<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(&Tok::Op(c)) {
            self.i += 1;
            return true;
        }
        false
    }
    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(format!("expected '{c}'"))
        }
    }
    fn tern(&mut self) -> Result<f64, String> {
        let c = self.cmp()?;
        if self.eat('?') {
            let a = self.tern()?;
            self.expect(':')?;
            let b = self.tern()?;
            return Ok(if c != 0.0 { a } else { b });
        }
        Ok(c)
    }
    fn cmp(&mut self) -> Result<f64, String> {
        let a = self.add()?;
        let t = self.peek().cloned();
        let f: fn(f64, f64) -> bool = match t {
            Some(Tok::Op('<')) => |a, b| a < b,
            Some(Tok::Op('>')) => |a, b| a > b,
            Some(Tok::Le) => |a, b| a <= b,
            Some(Tok::Ge) => |a, b| a >= b,
            Some(Tok::Eq) => |a, b| (a - b).abs() < 1e-9,
            Some(Tok::Ne) => |a, b| (a - b).abs() >= 1e-9,
            _ => return Ok(a),
        };
        self.i += 1;
        let b = self.add()?;
        Ok(f(a, b) as i32 as f64)
    }
    fn add(&mut self) -> Result<f64, String> {
        let mut a = self.mul()?;
        loop {
            if self.eat('+') {
                a += self.mul()?;
            } else if self.eat('-') {
                a -= self.mul()?;
            } else {
                return Ok(a);
            }
        }
    }
    fn mul(&mut self) -> Result<f64, String> {
        let mut a = self.unary()?;
        loop {
            if self.eat('*') {
                a *= self.unary()?;
            } else if self.eat('/') {
                let b = self.unary()?;
                if b == 0.0 {
                    return Err("division by zero".into());
                }
                a /= b;
            } else if self.eat('%') {
                a = a.rem_euclid(self.unary()?);
            } else {
                return Ok(a);
            }
        }
    }
    fn unary(&mut self) -> Result<f64, String> {
        if self.eat('-') {
            return Ok(-self.unary()?);
        }
        if self.eat('+') {
            return self.unary();
        }
        let a = self.atom()?;
        if self.eat('^') {
            return Ok(a.powf(self.unary()?));
        }
        Ok(a)
    }
    fn atom(&mut self) -> Result<f64, String> {
        let t = self.peek().cloned().ok_or("expression ends too early")?;
        self.i += 1;
        let mut v = match t {
            Tok::Num(n) => n,
            Tok::Op('(') => {
                let v = self.tern()?;
                self.expect(')')?;
                v
            }
            Tok::Id(n) => {
                if self.eat('(') {
                    let mut a = vec![];
                    if !self.eat(')') {
                        loop {
                            a.push(self.tern()?);
                            if !self.eat(',') && !self.eat(';') {
                                break;
                            }
                        }
                        self.expect(')')?;
                    }
                    match self.funcs.and_then(|f| f(&n, &a)) {
                        Some(r) => r?,
                        None => call(&n, &a)?,
                    }
                } else if n == "pi" || n == "PI" {
                    std::f64::consts::PI
                } else {
                    (self.vars)(&n)?
                }
            }
            t => return Err(format!("unexpected {t:?}")),
        };
        // postfix unit
        if let Some(Tok::Id(u)) = self.peek() {
            if let Some((k, _)) = unit(u) {
                self.i += 1;
                v *= k;
                self.used_unit = true;
                // squares of units such as mm^2 are not modelled: the exponent belongs to the unit only syntactically
            } else {
                return Err(format!("unknown unit '{u}'"));
            }
        }
        Ok(v)
    }
}

fn call(n: &str, a: &[f64]) -> Result<f64, String> {
    let need = |k: usize| if a.len() == k { Ok(()) } else { Err(format!("{n}() needs {k} argument(s)")) };
    Ok(match n {
        "sin" => { need(1)?; a[0].to_radians().sin() }
        "cos" => { need(1)?; a[0].to_radians().cos() }
        "tan" => { need(1)?; a[0].to_radians().tan() }
        "asin" => { need(1)?; a[0].asin().to_degrees() }
        "acos" => { need(1)?; a[0].acos().to_degrees() }
        "atan" => { need(1)?; a[0].atan().to_degrees() }
        "atan2" => { need(2)?; a[0].atan2(a[1]).to_degrees() }
        "sqrt" => { need(1)?; if a[0] < 0.0 { return Err("sqrt of a negative number".into()); } a[0].sqrt() }
        "abs" => { need(1)?; a[0].abs() }
        "floor" => { need(1)?; a[0].floor() }
        "ceil" => { need(1)?; a[0].ceil() }
        "round" => { if a.len() == 2 && a[1] != 0.0 { (a[0] / a[1]).round() * a[1] } else { need(1)?; a[0].round() } }
        "exp" => { need(1)?; a[0].exp() }
        "ln" | "log" => { need(1)?; a[0].ln() }
        "sign" => { need(1)?; a[0].signum() }
        "pow" => { need(2)?; a[0].powf(a[1]) }
        "mod" => { need(2)?; a[0].rem_euclid(a[1]) }
        "hypot" => { need(2)?; a[0].hypot(a[1]) }
        "if" => { need(3)?; if a[0] != 0.0 { a[1] } else { a[2] } }
        "min" if !a.is_empty() => a.iter().cloned().fold(f64::INFINITY, f64::min),
        "max" if !a.is_empty() => a.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        _ => return Err(format!("unknown function '{n}'")),
    })
}

/// Evaluates an expression. `scale` converts bare numbers when the whole expression carries no unit
/// and uses no variable (document units other than mm).
pub fn eval(s: &str, vars: &dyn Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
    eval_with(s, vars, None)
}

/// Like `eval`, with functions of the caller such as `holes(6.6)`.
pub fn eval_with(s: &str, vars: &dyn Fn(&str) -> Result<f64, String>, funcs: Option<&dyn Fn(&str, &[f64]) -> Option<Result<f64, String>>>) -> Result<f64, String> {
    let t = lex(s).map_err(|e| format!("{e} in '{s}'"))?;
    if t.is_empty() {
        return Err("empty expression".into());
    }
    let mut p = P { t: &t, i: 0, vars, funcs, used_unit: false };
    let v = p.tern().map_err(|e| format!("{e} in '{s}'"))?;
    if p.i != t.len() {
        return Err(format!("unexpected text after the expression in '{s}'"));
    }
    if !v.is_finite() {
        return Err(format!("'{s}' is not a finite number"));
    }
    Ok(v)
}

/// Is the name at token `i` a reference to a value: not a function, not a unit after a value, not pi?
fn is_ref(t: &[Tok], i: usize) -> bool {
    let Tok::Id(n) = &t[i] else { return false };
    let is_call = t.get(i + 1) == Some(&Tok::Op('('));
    let is_unit = unit(n).is_some() && i > 0 && matches!(t[i - 1], Tok::Num(_) | Tok::Op(')') | Tok::Id(_));
    !is_call && !is_unit && n != "pi" && n != "PI"
}

/// Names used by an expression.
pub fn idents(s: &str) -> Vec<String> {
    let Ok(t) = lex(s) else { return vec![] };
    (0..t.len()).filter(|i| is_ref(&t, *i)).filter_map(|i| if let Tok::Id(n) = &t[i] { Some(n.clone()) } else { None }).collect()
}

/// Is the text an expression as far as its form goes (the names in it need not exist)? Texts such as "Hello world",
/// "f2.e1|f3.e2" or "" are not.
pub fn is_expr(s: &str) -> bool {
    let Ok(t) = lex(s) else { return false };
    if t.is_empty() {
        return false;
    }
    let any = |_: &str, _: &[f64]| Some(Ok(1.0));
    let mut p = P { t: &t, i: 0, vars: &|_| Ok(1.0), funcs: Some(&any), used_unit: false };
    // only the form counts: a division by zero or an unknown unit is still an expression with names in it
    match p.tern() {
        Ok(_) => p.i == t.len(),
        Err(e) => e == "division by zero",
    }
}

/// Rewrites the references of an expression: every name for which `f` gives a new one is replaced, the rest of the
/// text stays as it was, spaces included. Function names, units and pi are not references and are never touched.
pub fn map_refs(s: &str, f: &dyn Fn(&str) -> Option<String>) -> String {
    let Ok(t) = lex_spans(s) else { return s.to_string() };
    let toks: Vec<Tok> = t.iter().map(|x| x.0.clone()).collect();
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    for (i, (k, a, b)) in t.iter().enumerate() {
        let Tok::Id(n) = k else { continue };
        if !is_ref(&toks, i) {
            continue;
        }
        if let Some(m) = f(n) {
            out.extend(&c[at..*a]);
            out.push_str(&m);
            at = *b;
        }
    }
    out.extend(&c[at..]);
    out
}

/// Replaces the reference `old` by `new` in an expression: `rename_refs("w/2 + w2", "w", "width")` is `width/2 + w2`.
/// `old` may be a dotted name such as `s1.width` (a dimension of sketch s1).
pub fn rename_refs(s: &str, old: &str, new: &str) -> String {
    map_refs(s, &|n| (n == old).then(|| new.to_string()))
}

/// Replaces the first part of dotted references: `rename_heads("s1.width*2", "s1", "base")` is `base.width*2`.
pub fn rename_heads(s: &str, old: &str, new: &str) -> String {
    map_refs(s, &|n| n.strip_prefix(old).filter(|r| r.starts_with('.')).map(|r| format!("{new}{r}")))
}

/// Can this be a name inside an expression: a letter or _, then letters, digits and _, and not a unit or a constant?
pub fn is_name(n: &str) -> bool {
    n.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && n.chars().all(|c| c.is_alphanumeric() || c == '_') && unit(n).is_none() && n != "pi" && n != "PI"
}

fn unknown(n: &str) -> String {
    // kept measurements of the document (decisions/0026)
    if let Some(m) = n.strip_prefix("m.") {
        let name = m.split('.').next().unwrap_or(m);
        return format!("unknown parameter '{n}': there is no kept measurement '{name}'. Keep one with measure {{a, b, keep: \"{name}\"}}; measure_list lists them");
    }
    match n.split_once('.') {
        Some((s, d)) => format!("unknown parameter '{n}': there is no sketch '{s}' with a dimension named '{d}'. Name a dimension with sketch_edit {{sketch: \"{s}\", set: {{\"c1\": {{\"name\": \"{d}\"}}}}}}; a sketch whose name has spaces is reached by its id, such as f3.{d}"),
        None => format!("unknown parameter '{n}'"),
    }
}

/// Resolves a set of named parameters that may refer to each other.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub vals: BTreeMap<String, Result<f64, String>>,
    /// the definitions it was made from, so that a scope with more names can be made from it
    pub defs: Vec<(String, String)>,
}

impl Scope {
    pub fn new(defs: &[(String, String)]) -> Scope {
        let map: HashMap<&str, &str> = defs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let mut s = Scope { defs: defs.to_vec(), ..Default::default() };
        for (n, _) in defs {
            let mut stack = vec![];
            let _ = s.resolve(n, &map, &mut stack);
        }
        s
    }
    fn resolve(&mut self, n: &str, map: &HashMap<&str, &str>, stack: &mut Vec<String>) -> Result<f64, String> {
        if let Some(v) = self.vals.get(n) {
            return v.clone();
        }
        if stack.iter().any(|x| x == n) {
            return Err(format!("parameters refer to each other in a circle: {} -> {n}", stack.join(" -> ")));
        }
        let Some(e) = map.get(n) else { return Err(unknown(n)) };
        stack.push(n.to_string());
        let mut dep = BTreeMap::new();
        for i in idents(e) {
            let r = self.resolve(&i, map, stack);
            dep.insert(i, r);
        }
        stack.pop();
        let r = eval(e, &|k| dep.get(k).cloned().unwrap_or_else(|| Err(unknown(k))));
        self.vals.insert(n.to_string(), r.clone());
        r
    }
    pub fn get(&self, n: &str) -> Result<f64, String> {
        match self.vals.get(n) {
            Some(Ok(v)) => Ok(*v),
            Some(Err(e)) => Err(format!("parameter '{n}': {e}")),
            None => Err(unknown(n)),
        }
    }
    pub fn eval(&self, s: &str) -> Result<f64, String> {
        eval(s, &|n| self.get(n))
    }
    /// Evaluates a JSON number or expression string.
    pub fn num(&self, v: &serde_json::Value) -> Result<f64, String> {
        match v {
            serde_json::Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(s) => self.eval(s),
            serde_json::Value::Bool(b) => Ok(*b as i32 as f64),
            _ => Err(format!("expected a number or an expression, got {v}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(s: &str) -> Result<f64, String> {
        Scope::new(&[("w".into(), "20 mm".into()), ("h".into(), "w/2 + 1 in".into()), ("a".into(), "b".into()), ("b".into(), "a".into())]).eval(s)
    }
    #[test]
    fn arithmetic_units_and_functions() {
        assert_eq!(e("1 in").unwrap(), 25.4);
        assert_eq!(e("2 cm + 5").unwrap(), 25.0);
        assert_eq!(e("w*2").unwrap(), 40.0);
        assert!((e("h").unwrap() - 35.4).abs() < 1e-12);
        assert!((e("sin(30 deg)*10").unwrap() - 5.0).abs() < 1e-12);
        assert_eq!(e("-2^2").unwrap(), -4.0);
        assert_eq!(e("max(1, w, 3) > 5 ? 1 : 2").unwrap(), 1.0);
        assert_eq!(e("(w + 2)mm").unwrap(), 22.0);
        assert_eq!(e("1e3").unwrap(), 1000.0);
        assert_eq!(e("#w / 4").unwrap(), 5.0);
    }
    #[test]
    fn errors_are_readable() {
        assert!(e("a").unwrap_err().contains("circle"));
        assert!(e("nope + 1").unwrap_err().contains("unknown parameter 'nope'"));
        assert!(e("m.gap * 2").unwrap_err().contains("no kept measurement 'gap'"));
        assert!(e("1 parsec").unwrap_err().contains("unknown unit"));
        assert!(e("1/0").is_err());
    }
    #[test]
    fn renames_only_references() {
        assert_eq!(rename_refs("w/2", "w", "width"), "width/2");
        assert_eq!(rename_refs("if(w>10, w, 2*w)  +w2", "w", "width"), "if(width>10, width, 2*width)  +w2");
        assert_eq!(rename_refs("#w + $w", "w", "width"), "#width + $width");
        // functions, units and the inch mark stay
        assert_eq!(rename_refs("max(w, 1 in) + 3\" + 2 mm", "max", "x"), "max(w, 1 in) + 3\" + 2 mm");
        assert_eq!(rename_refs("2 mm + mm", "mm", "q"), "2 mm + q");
        assert_eq!(rename_refs("s1.width*2", "s1.width", "s1.w"), "s1.w*2");
        assert_eq!(rename_refs("s1.width*2", "s1", "base"), "s1.width*2");
        assert_eq!(rename_heads("s1.width*2 + s1 + s10.x", "s1", "base"), "base.width*2 + s1 + s10.x");
        assert_eq!(rename_refs("w > 1 ? w : 0", "w", "ширина"), "ширина > 1 ? ширина : 0");
        // what is not an expression comes back as it was
        assert_eq!(rename_refs("w @ 2", "w", "width"), "w @ 2");
    }
    #[test]
    fn tells_expressions_from_text() {
        for x in ["w/2", "if(w>10, 1, 2)", "s1.width", "XY", "10", "1/0", "a ? b : c"] {
            assert!(is_expr(x), "{x}");
        }
        for x in ["Hello world", "f2.e1|f3.e2", "", "w @ 2", "(w"] {
            assert!(!is_expr(x), "{x}");
        }
        assert!(is_name("width") && is_name("_a1") && !is_name("mm") && !is_name("1a") && !is_name("a.b") && !is_name("pi"));
    }
}
