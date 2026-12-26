//! The functions of the scientific view.

use super::machine::{INVALID, Input, Op};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Angle {
    Degrees,
    Radians,
    Gradients,
}

impl Angle {
    /// Units in half a turn.
    fn half_turn(self) -> f64 {
        match self {
            Angle::Degrees => 180.0,
            Angle::Radians => std::f64::consts::PI,
            Angle::Gradients => 200.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    /// Turns the next function into its inverse.
    Inverse,
    Hyperbolic,
    Input(Input),
    Sin,
    Cos,
    Tan,
    Ln,
    Log,
    Factorial,
    Square,
    Cube,
    Power,
    Int,
}

/// Column, row, label, shortcut and meaning of each button.
pub const FUNCTIONS: &[(i32, i32, &str, char, Function)] = &[
    (0, 1, "Inv", 'i', Function::Inverse),
    (1, 1, "Hyp", 'h', Function::Hyperbolic),
    (2, 1, "(", '(', Function::Input(Input::Open)),
    (3, 1, ")", ')', Function::Input(Input::Close)),
    (0, 2, "sin", 's', Function::Sin),
    (1, 2, "cos", 'o', Function::Cos),
    (2, 2, "tan", 't', Function::Tan),
    (3, 2, "PI", 'p', Function::Input(Input::Pi)),
    (0, 3, "ln", 'n', Function::Ln),
    (1, 3, "log", 'l', Function::Log),
    (2, 3, "n!", '!', Function::Factorial),
    (3, 3, "Mod", 'm', Function::Input(Input::Op(Op::Mod))),
    (0, 4, "x^y", 'y', Function::Power),
    (1, 4, "x^2", '^', Function::Square),
    (2, 4, "x^3", '#', Function::Cube),
    (3, 4, "Int", ';', Function::Int),
];

pub fn factorial(x: f64) -> Result<f64, &'static str> {
    if x < 0.0 || x.fract() != 0.0 {
        return Err(INVALID);
    }
    // 171! is out of range; the caller reports the infinity.
    Ok((1..=x.min(171.0) as u32).map(f64::from).product())
}

impl Function {
    /// The value at `x` of functions of one number.
    pub fn value(
        self,
        x: f64,
        inverse: bool,
        hyperbolic: bool,
        angle: Angle,
    ) -> Result<f64, &'static str> {
        let half = angle.half_turn();
        let turned = x / half * std::f64::consts::PI;
        // sin(180 degrees) is 0, not the rounding error of pi.
        let clean = |v: f64| if v.abs() < 1e-15 { 0.0 } else { v };
        let back = |radians: f64| radians / std::f64::consts::PI * half;
        Ok(match (self, inverse, hyperbolic) {
            (Function::Sin, false, false) => clean(turned.sin()),
            (Function::Sin, true, false) => back(x.asin()),
            (Function::Sin, false, true) => x.sinh(),
            (Function::Sin, true, true) => x.asinh(),
            (Function::Cos, false, false) => clean(turned.cos()),
            (Function::Cos, true, false) => back(x.acos()),
            (Function::Cos, false, true) => x.cosh(),
            (Function::Cos, true, true) => x.acosh(),
            (Function::Tan, false, false) if clean(turned.cos()) == 0.0 => return Err(INVALID),
            (Function::Tan, false, false) => clean(turned.tan()),
            (Function::Tan, true, false) => back(x.atan()),
            (Function::Tan, false, true) => x.tanh(),
            (Function::Tan, true, true) if x.abs() >= 1.0 => return Err(INVALID),
            (Function::Tan, true, true) => x.atanh(),
            (Function::Ln | Function::Log, false, _) if x <= 0.0 => return Err(INVALID),
            (Function::Ln, false, _) => x.ln(),
            (Function::Ln, true, _) => x.exp(),
            (Function::Log, false, _) => x.log10(),
            (Function::Log, true, _) => 10f64.powf(x),
            (Function::Factorial, ..) => return factorial(x),
            (Function::Square, false, _) => x * x,
            (Function::Square, true, _) => x.sqrt(),
            (Function::Cube, false, _) => x * x * x,
            (Function::Cube, true, _) => x.cbrt(),
            (Function::Int, false, _) => x.trunc(),
            (Function::Int, true, _) => x.fract(),
            (
                Function::Inverse | Function::Hyperbolic | Function::Input(_) | Function::Power,
                ..,
            ) => x,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        let near = |f: Function, x, inverse, hyperbolic, angle, want: f64| {
            let v = f.value(x, inverse, hyperbolic, angle).unwrap();
            assert!((v - want).abs() < 1e-12, "{f:?}({x}) = {v}");
        };
        near(Function::Sin, 30.0, false, false, Angle::Degrees, 0.5);
        near(Function::Sin, 0.5, true, false, Angle::Degrees, 30.0);
        near(Function::Cos, 200.0, false, false, Angle::Gradients, -1.0);
        near(Function::Tan, 1.0, true, false, Angle::Radians, std::f64::consts::FRAC_PI_4);
        near(Function::Cos, 0.0, false, true, Angle::Degrees, 1.0);
        near(Function::Log, 3.0, true, false, Angle::Degrees, 1000.0);
        near(Function::Int, -2.5, false, false, Angle::Degrees, -2.0);
        near(Function::Int, -2.5, true, false, Angle::Degrees, -0.5);
        assert_eq!(Function::Sin.value(180.0, false, false, Angle::Degrees), Ok(0.0));
        assert!(Function::Tan.value(90.0, false, false, Angle::Degrees).is_err());
        assert!(Function::Ln.value(0.0, false, false, Angle::Degrees).is_err());
        assert_eq!((factorial(5.0), factorial(0.0)), (Ok(120.0), Ok(1.0)));
        assert!(factorial(2.5).is_err() && factorial(-1.0).is_err());
        assert_eq!(factorial(1e300), Ok(f64::INFINITY));
    }
}
