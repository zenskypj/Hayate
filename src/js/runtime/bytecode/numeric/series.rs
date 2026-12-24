//! Eliminate an entire counted loop when every live value is an exact
//! integer polynomial in the iteration number, of degree at most two.
use super::{Arithmetic, Compare, Plan, REGISTERS, Realm, RuntimeResult};

const MAX: i64 = (1 << 53) - 1;
pub(super) type Row = [i64; REGISTERS];

// Coefficients in the basis 1, k, k*(k-1)/2. The absolute sum bounds
// every intermediate result, including those overwritten later in the body.
#[derive(Clone, Copy, Default, PartialEq)]
struct Series(i64, i64, i64);

impl Series {
    fn at(self, k: u32) -> Option<i64> {
        let k = i128::from(k);
        let a = i128::from(self.0);
        let b = i128::from(self.1) * k;
        let c = i128::from(self.2) * (k * (k - 1) / 2);
        if a.abs() + b.abs() + c.abs() > i128::from(MAX) {
            return None;
        }
        Some((a + b + c) as i64)
    }
}

impl Plan {
    fn integer_step(&self, mut row: Row) -> Option<Row> {
        for op in &self.ops {
            let x = row[op.lhs as usize];
            let y = row[op.rhs as usize];
            let z = match op.kind {
                Arithmetic::Copy => x,
                Arithmetic::Add => x + y,
                Arithmetic::Sub => x - y,
                _ => return None,
            };
            if z.abs() > MAX {
                return None;
            }
            row[op.dst as usize] = z;
        }
        Some(row)
    }

    fn summarize(&self, regs: &[f64; REGISTERS]) -> Option<(u32, Row)> {
        let (test, lhs, rhs) = self.condition;
        let (lo, hi, inclusive) = match test {
            Compare::Lt | Compare::Le => (lhs, rhs, matches!(test, Compare::Le)),
            Compare::Gt | Compare::Ge => (rhs, lhs, matches!(test, Compare::Ge)),
            _ => return None,
        };
        let mut start = [0; REGISTERS];
        for &(r, _) in &self.inputs {
            let x = regs[r as usize];
            // Bit comparison excludes -0, NaNs, fractions and infinities.
            if x.abs() > MAX as f64 || (x as i64 as f64).to_bits() != x.to_bits() {
                return None;
            }
            start[r as usize] = x as i64;
        }
        let next = self.integer_step(start)?;
        let gap = |row: &Row| row[hi as usize] - row[lo as usize] + i64::from(inclusive);
        let distance = gap(&start);
        let stride = distance - gap(&next);
        if stride <= 0 || distance <= 0 {
            return None;
        }
        let n = u32::try_from((distance + stride - 1) / stride).ok()?;
        if n < 64 {
            return None;
        }
        let second = self.integer_step(next)?;
        if gap(&next) - gap(&second) != stride {
            return None;
        }
        let mut forms = [Series::default(); REGISTERS];
        let mut result = [0; REGISTERS];
        for &(r, _) in &self.inputs {
            let i = r as usize;
            let form = Series(
                start[i],
                next[i] - start[i],
                second[i] - 2 * next[i] + start[i],
            );
            result[i] = form.at(n)?;
            forms[i] = form;
        }

        // The samples only propose a recurrence. Prove the polynomial
        // identity body(P(k)) == P(k+1) for every input, coefficient by
        // coefficient. No JavaScript, heap accesses or floating rounding.
        let initial = forms;
        for op in &self.ops {
            let a = forms[op.lhs as usize];
            let b = forms[op.rhs as usize];
            let z = match op.kind {
                Arithmetic::Copy => a,
                Arithmetic::Add => Series(a.0 + b.0, a.1 + b.1, a.2 + b.2),
                Arithmetic::Sub => Series(a.0 - b.0, a.1 - b.1, a.2 - b.2),
                _ => return None,
            };
            z.at(n - 1)?;
            forms[op.dst as usize] = z;
        }
        for &(r, _) in &self.inputs {
            let i = r as usize;
            let Series(a, b, c) = initial[i];
            if forms[i] != Series(a + b, b + c, c) {
                return None;
            }
        }
        Some((n, result))
    }

    pub(super) fn try_series(
        &self,
        realm: &mut Realm,
        regs: &mut [f64; REGISTERS],
        inlined: bool,
    ) -> RuntimeResult<bool> {
        if realm.profile.is_some() || (inlined && realm.deadline.is_some()) {
            return Ok(false);
        }
        let Some((n, result)) = self.summarize(regs).or_else(|| self.reduction(regs)) else {
            return Ok(false);
        };
        let Some(mut cost) = (n as usize)
            .checked_mul(self.iteration_steps as usize)
            .and_then(|v| v.checked_add(4))
            .filter(|&v| v <= realm.steps)
        else {
            return Ok(false);
        };
        // Preserve all watchdog polls. If interrupted inside a leaf call,
        // bytecode must attribute the fault, hence the guard above.
        if realm.deadline.is_some() {
            loop {
                let distance = 4096 - realm.charge_ticks as usize % 4096;
                if cost < distance {
                    break;
                }
                realm.charge_instructions((distance - 1) as u32)?;
                realm.charge(1)?;
                cost -= distance;
            }
        }
        realm.steps -= cost;
        realm.charge_ticks = realm.charge_ticks.wrapping_add(cost as u32);
        for &(r, _) in &self.inputs {
            regs[r as usize] = result[r as usize] as f64;
        }
        Ok(true)
    }
}
