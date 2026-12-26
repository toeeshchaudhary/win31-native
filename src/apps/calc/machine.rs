//! The calculator proper, independent of buttons and keys.

const MAX_DIGITS: usize = 13;
const MAX_DEPTH: usize = 25;
pub const INVALID: &str = "Invalid input for function.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Root,
    Mod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Digit(u8),
    Point,
    Op(Op),
    Equals,
    Percent,
    Sqrt,
    Reciprocal,
    Negate,
    Backspace,
    ClearEntry,
    Clear,
    MemClear,
    MemRecall,
    MemStore,
    MemAdd,
    Pi,
    Open,
    Close,
}

#[derive(Default)]
pub struct Calculator {
    /// The number being typed, if any; otherwise `value` is on display.
    entry: Option<String>,
    value: f64,
    pending: Option<(f64, Op)>,
    /// What was pending outside each open parenthesis.
    outer: Vec<Option<(f64, Op)>>,
    /// Whether the display holds an operand entered since the last operator.
    operand: bool,
    /// What pressing = again repeats.
    repeat: Option<(Op, f64)>,
    memory: f64,
    error: Option<&'static str>,
}

impl Calculator {
    pub fn display(&self) -> String {
        match (self.error, &self.entry) {
            (Some(e), _) => e.to_string(),
            (None, Some(entry)) => entry.clone(),
            (None, None) => format(self.value),
        }
    }

    pub fn has_memory(&self) -> bool {
        self.memory != 0.0
    }

    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    /// Number of open parentheses.
    pub fn depth(&self) -> usize {
        self.outer.len()
    }

    /// Replaces the number on display by a function of it.
    pub fn apply(&mut self, f: impl FnOnce(f64) -> Result<f64, &'static str>) {
        if !self.has_error() {
            // Outside its domain a function gives NaN.
            let valid = |v: f64| if v.is_nan() { Err(INVALID) } else { Ok(v) };
            self.show_operand(f(self.current()).and_then(valid));
        }
    }

    fn current(&self) -> f64 {
        match &self.entry {
            Some(entry) => entry.parse().unwrap_or(0.0),
            None => self.value,
        }
    }

    /// Displays the outcome of an operation.
    fn show(&mut self, result: Result<f64, &'static str>) {
        self.entry = None;
        match result {
            Ok(v) if v.is_finite() => self.value = tidy(v),
            Ok(_) => self.error = Some("Result is too large."),
            Err(e) => self.error = Some(e),
        }
    }

    fn show_operand(&mut self, result: Result<f64, &'static str>) {
        self.show(result);
        self.operand = true;
    }

    /// Enters a pasted number. Returns false if `text` is not one.
    pub fn paste(&mut self, text: &str) -> bool {
        let text = text.trim().replace(',', "");
        let plain = text.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c));
        match text.parse::<f64>() {
            Ok(v) if plain && v.is_finite() && !self.has_error() => {
                self.show_operand(Ok(v));
                true
            }
            _ => false,
        }
    }

    pub fn press(&mut self, input: Input) {
        if self.has_error() && !matches!(input, Input::Clear | Input::ClearEntry) {
            return;
        }
        let x = self.current();
        match input {
            Input::Digit(d) => {
                self.operand = true;
                let entry = self.entry.get_or_insert_default();
                if entry.trim_start_matches('-') == "0" {
                    entry.pop();
                }
                if entry.bytes().filter(u8::is_ascii_digit).count() < MAX_DIGITS {
                    entry.push(char::from(b'0' + d));
                }
            }
            Input::Point => {
                self.operand = true;
                let entry = self.entry.get_or_insert_with(|| "0".into());
                if !entry.contains('.') {
                    entry.push('.');
                }
            }
            Input::Backspace => {
                // Results cannot be edited, only what was typed.
                if let Some(entry) = &mut self.entry {
                    entry.pop();
                    if matches!(entry.as_str(), "" | "-" | "-0") {
                        *entry = "0".into();
                    }
                }
            }
            Input::Negate => match &mut self.entry {
                Some(entry) if entry.starts_with('-') => {
                    entry.remove(0);
                }
                Some(entry) if entry != "0" => entry.insert(0, '-'),
                Some(_) => {}
                None => self.show_operand(Ok(-x)),
            },
            Input::Op(op) => {
                if let Some((a, last)) = self.pending
                    && self.operand
                {
                    self.show(apply(a, last, x));
                } else {
                    self.show(Ok(x));
                }
                self.pending = (!self.has_error()).then_some((self.value, op));
                self.operand = false;
                self.repeat = None;
            }
            Input::Pi => self.show_operand(Ok(std::f64::consts::PI)),
            Input::Open if self.outer.len() < MAX_DEPTH => {
                self.outer.push(self.pending.take());
                self.show(Ok(0.0));
                self.operand = false;
                self.repeat = None;
            }
            Input::Open => {}
            Input::Close => {
                if let Some(outer) = self.outer.pop() {
                    let inner = self.pending.take();
                    self.show_operand(inner.map_or(Ok(x), |(a, op)| apply(a, op, x)));
                    self.pending = outer;
                }
            }
            Input::Equals if !self.outer.is_empty() => {
                // Closes whatever is still open.
                while !self.outer.is_empty() && !self.has_error() {
                    self.press(Input::Close);
                }
                self.press(Input::Equals);
            }
            Input::Equals => {
                if let Some((a, op)) = self.pending.take() {
                    self.repeat = Some((op, x));
                    self.show(apply(a, op, x));
                } else if let Some((op, b)) = self.repeat {
                    self.show(apply(x, op, b));
                } else {
                    self.show(Ok(x));
                }
                self.operand = false;
            }
            // "200 + 5 %" means 5% of 200.
            Input::Percent => {
                let base = self.pending.map_or(1.0, |(a, _)| a);
                self.show_operand(Ok(base * x / 100.0));
            }
            Input::Sqrt if x < 0.0 => self.show(Err(INVALID)),
            Input::Sqrt => self.show_operand(Ok(x.sqrt())),
            Input::Reciprocal => self.show_operand(apply(1.0, Op::Div, x)),
            Input::ClearEntry => {
                self.error = None;
                self.show_operand(Ok(0.0));
            }
            Input::Clear => *self = Self { memory: self.memory, ..Self::default() },
            Input::MemClear => self.memory = 0.0,
            Input::MemRecall => self.show_operand(Ok(self.memory)),
            Input::MemStore | Input::MemAdd => {
                let sum = if input == Input::MemAdd { tidy(self.memory + x) } else { x };
                if sum.is_finite() {
                    self.memory = sum;
                }
                // The next digit starts a new number.
                self.entry = None;
                self.value = x;
            }
        }
    }
}

fn apply(a: f64, op: Op, b: f64) -> Result<f64, &'static str> {
    let sum = |v: f64| {
        // What is left when nearly equal numbers cancel out is only rounding error.
        if v.abs() < a.abs() * 1e-14 { 0.0 } else { v }
    };
    match op {
        Op::Add => Ok(sum(a + b)),
        Op::Sub => Ok(sum(a - b)),
        Op::Mul => Ok(a * b),
        Op::Div if b == 0.0 => Err("Cannot divide by zero."),
        Op::Div => Ok(a / b),
        Op::Mod if b == 0.0 => Err("Cannot divide by zero."),
        Op::Mod => Ok(a % b),
        Op::Pow | Op::Root => {
            let v = match op {
                Op::Root if a < 0.0 && b % 2.0 != 0.0 && b.fract() == 0.0 => -(-a).powf(1.0 / b),
                Op::Root => a.powf(1.0 / b),
                _ => a.powf(b),
            };
            if v.is_nan() { Err(INVALID) } else { Ok(v) }
        }
    }
}

/// Rounds to 15 significant digits, so that 0.1 + 0.2 is 0.3. Also turns -0 into 0.
fn tidy(v: f64) -> f64 {
    format!("{v:.14e}").parse::<f64>().unwrap_or(v) + 0.0
}

/// At most `MAX_DIGITS` significant digits, with an exponent for very large or small numbers.
fn format(v: f64) -> String {
    let trim = |s: &str| match s.contains('.') {
        true => s.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => s.to_string(),
    };
    let rounded = format!("{v:.*e}", MAX_DIGITS - 1);
    let (mantissa, exponent) = rounded.split_once('e').unwrap_or((&rounded, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if v == 0.0 {
        "0".into()
    } else if (-7..MAX_DIGITS as i32).contains(&exponent) {
        trim(&format!("{v:.*}", (MAX_DIGITS as i32 - 1 - exponent) as usize))
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{}e{sign}{:03}", trim(mantissa), exponent.abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scientific() {
        let calc = |keys| feed(&mut Calculator::default(), keys);
        assert_eq!(calc("2^10="), "1024");
        assert_eq!(calc("27\\3="), "3");
        assert_eq!(calc("8n\\3="), "-2");
        assert_eq!(calc("17m5="), "2");
        assert_eq!(calc("2*(3+4)="), "14");
        assert_eq!(calc("2*(3+(4-1"), "1");
        assert_eq!(calc("2*(3+(4-1="), "12");
        assert_eq!(calc("5)="), "5");
        assert_eq!(calc("1/(2-2)="), "Cannot divide by zero.");
        assert_eq!(calc("4n^.5="), INVALID);
        let mut c = Calculator::default();
        feed(&mut c, "9");
        c.apply(|x| Ok(x.ln() * f64::NAN));
        assert_eq!(c.display(), INVALID);
    }

    fn feed(calc: &mut Calculator, keys: &str) -> String {
        for c in keys.chars().filter(|c| *c != ' ') {
            calc.press(match c {
                '0'..='9' => Input::Digit(c as u8 - b'0'),
                '.' => Input::Point,
                '+' => Input::Op(Op::Add),
                '-' => Input::Op(Op::Sub),
                '*' => Input::Op(Op::Mul),
                '/' => Input::Op(Op::Div),
                '=' => Input::Equals,
                '%' => Input::Percent,
                'r' => Input::Sqrt,
                'i' => Input::Reciprocal,
                'n' => Input::Negate,
                '<' => Input::Backspace,
                'e' => Input::ClearEntry,
                'c' => Input::Clear,
                '^' => Input::Op(Op::Pow),
                '\\' => Input::Op(Op::Root),
                'm' => Input::Op(Op::Mod),
                '(' => Input::Open,
                ')' => Input::Close,
                'L' => Input::MemClear,
                'R' => Input::MemRecall,
                'S' => Input::MemStore,
                'P' => Input::MemAdd,
                _ => panic!("{c}"),
            });
        }
        calc.display()
    }

    fn check(cases: &[(&str, &str)]) {
        for (keys, want) in cases {
            assert_eq!(feed(&mut Calculator::default(), keys), *want, "{keys}");
        }
    }

    #[test]
    fn arithmetic_runs_left_to_right() {
        check(&[
            ("", "0"),
            ("2+3*4=", "20"),
            ("2+3*", "5"),
            ("9-*2=", "18"), // a second operator replaces the first
            ("7/2=", "3.5"),
            ("0.1+0.2=", "0.3"),
            ("0.1+0.2-0.3=", "0"),
            ("1/3*3=", "1"),
            ("9999999999999*9999999999999=", "9.999999999998e+025"),
        ]);
    }

    #[test]
    fn equals_repeats_the_last_operation() {
        check(&[("2+3==", "8"), ("2*==", "8"), ("2+3=4=", "7"), ("2+3=*2=", "10"), ("5=", "5")]);
    }

    #[test]
    fn typing_numbers() {
        check(&[
            ("007", "7"),
            ("1.2.3", "1.23"),
            (".5", "0.5"),
            ("12345678901234567", "1234567890123"),
            ("12<", "1"),
            ("1<<", "0"),
            ("5n<", "0"),
            ("5n", "-5"),
            ("5nn", "5"),
            ("0n", "0"),
            ("2+3=<", "5"),
            ("2+3=7", "7"),
            ("1.50", "1.50"),
            ("1.50=", "1.5"),
        ]);
    }

    #[test]
    fn functions() {
        check(&[
            ("9r", "3"),
            ("16r+9r=", "7"),
            ("4i", "0.25"),
            ("200+5%=", "210"),
            ("50%", "0.5"),
            ("8-3n=", "11"),
            ("5-5=n", "0"),
        ]);
    }

    #[test]
    fn errors_stick_until_cleared() {
        let mut c = Calculator::default();
        assert_eq!(feed(&mut c, "5/0="), "Cannot divide by zero.");
        assert_eq!(feed(&mut c, "7+1="), "Cannot divide by zero.");
        assert!(!c.paste("4"));
        assert_eq!(feed(&mut c, "c7+1="), "8");
        assert_eq!(feed(&mut c, "4nr"), "Invalid input for function.");
        assert_eq!(feed(&mut c, "e2"), "2");
        assert_eq!(feed(&mut c, "c0i"), "Cannot divide by zero.");
        assert_eq!(feed(&mut c, "c5/0+"), "Cannot divide by zero.");
        assert_eq!(feed(&mut c, "e3="), "3");
        c.press(Input::Clear);
        assert!(c.paste("1e300"));
        assert_eq!(feed(&mut c, "*="), "Result is too large.");
    }

    #[test]
    fn clearing() {
        let mut c = Calculator::default();
        assert_eq!(feed(&mut c, "5+7e2="), "7");
        assert_eq!(feed(&mut c, "5+7c2="), "2");
    }

    #[test]
    fn memory_survives_clear() {
        let mut c = Calculator::default();
        assert_eq!(feed(&mut c, "5S3P"), "3");
        assert!(c.has_memory());
        assert_eq!(feed(&mut c, "4"), "4");
        assert_eq!(feed(&mut c, "c2*R="), "16");
        feed(&mut c, "L");
        assert!(!c.has_memory());
    }

    #[test]
    fn pasting() {
        let mut c = Calculator::default();
        assert!(c.paste(" 1,234.5\n"));
        assert_eq!(feed(&mut c, "+1="), "1235.5");
        for bad in ["", "abc", "inf", "NaN", "1 2", "--1"] {
            assert!(!c.paste(bad), "{bad}");
        }
        assert_eq!(c.display(), "1235.5");
        assert_eq!((format(1e-9), format(-0.5)), ("1e-009".into(), "-0.5".into()));
    }
}
