//! Combine blocks of an integer recurrence x' = (a*x + b*i + c) % m,
//! i' = i + step. Only nonnegative, exact intermediates are eligible.
use super::series::Row;
use super::{Arithmetic, Compare, Plan, REGISTERS};

#[derive(Clone, Copy, Default)]
struct Block {
    a: u64,
    b: u64,
    c: u64,
}

impl Block {
    // Compose this block with itself. All operands are reduced modulo
    // m <= i32::MAX, so even the sum of three products fits u64.
    fn twice(self, advance: u64, m: u64) -> Self {
        Self {
            a: self.a * self.a % m,
            b: (self.a + 1) * self.b % m,
            c: ((self.a + 1) * self.c + self.b * advance) % m,
        }
    }
}

impl Plan {
    pub(super) fn reduction(&self, regs: &[f64; REGISTERS]) -> Option<(u32, Row)> {
        let (test, i, end) = self.condition;
        let [body @ .., rem, update] = &*self.ops else {
            return None;
        };
        if !matches!(test, Compare::Lt | Compare::Le)
            || !matches!(rem.kind, Arithmetic::Rem)
            || !matches!(update.kind, Arithmetic::Add)
            || update.dst != i
            || update.lhs != i
            || rem.dst == i
        {
            return None;
        }
        let state = rem.dst;
        let mut result = [0; REGISTERS];
        let mut inputs = [false; REGISTERS];
        let mut forms = [Block::default(); REGISTERS];
        let mut upper = [0u64; REGISTERS];
        for &(r, _) in &self.inputs {
            let j = r as usize;
            let x = regs[j];
            if x > i32::MAX as f64 || (x as u32 as f64).to_bits() != x.to_bits() {
                return None;
            }
            result[j] = x as i64;
            inputs[j] = true;
            upper[j] = x as u64;
            forms[j].c = upper[j];
        }
        let invariant = |r: u8| inputs[r as usize] && r != state && r != i;
        if !inputs[state as usize]
            || !invariant(end)
            || !invariant(rem.rhs)
            || !invariant(update.rhs)
        {
            return None;
        }
        let m = upper[rem.rhs as usize];
        let step = upper[update.rhs as usize];
        let start = upper[i as usize];
        let stop = upper[end as usize] + u64::from(matches!(test, Compare::Le));
        if m == 0 || step == 0 || start >= stop {
            return None;
        }
        let n = (stop - start).div_ceil(step);
        if n < 64 {
            return None;
        }
        upper[i as usize] = stop - 1;
        upper[state as usize] = upper[state as usize].max(m - 1);
        forms[i as usize] = Block { a: 0, b: 1, c: 0 };
        forms[state as usize] = Block { a: 1, b: 0, c: 0 };
        for op in body {
            let dst = op.dst as usize;
            if inputs[dst] {
                return None;
            }
            let (l, r) = (op.lhs as usize, op.rhs as usize);
            let (x, y) = (forms[l], forms[r]);
            let (bound, form) = match op.kind {
                Arithmetic::Add => (
                    upper[l] + upper[r],
                    Block {
                        a: x.a + y.a,
                        b: x.b + y.b,
                        c: x.c + y.c,
                    },
                ),
                Arithmetic::Mul if invariant(op.rhs) => (
                    upper[l].checked_mul(upper[r])?,
                    Block {
                        a: x.a * y.c,
                        b: x.b * y.c,
                        c: x.c * y.c,
                    },
                ),
                _ => return None,
            };
            if bound >= (1 << 53) {
                return None;
            }
            upper[dst] = bound;
            forms[dst] = Block {
                a: form.a % m,
                b: form.b % m,
                c: form.c % m,
            };
        }
        let mut block = forms[rem.lhs as usize];
        let mut advance = step % m;
        let mut index = start;
        let mut x = result[state as usize] as u64;
        let mut remaining = n;
        while remaining != 0 {
            if remaining & 1 != 0 {
                x = (block.a * x + block.b * index + block.c) % m;
                index = (index + advance) % m;
            }
            block = block.twice(advance, m);
            advance = 2 * advance % m;
            remaining >>= 1;
        }
        result[i as usize] = (start + n * step) as i64;
        result[state as usize] = x as i64;
        Some((n as u32, result))
    }
}
