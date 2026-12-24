//! Immutable, contiguous strict-equality chains. Each call still performs
//! the lookup and accounts for exactly the path the interpreter would take.
use super::{Instruction, Reg, Value};
use std::sync::Arc;

pub(in crate::js::runtime::bytecode) struct Table {
    first: i32,
    values: Box<[f64]>,
    default: f64,
    tail_steps: u32,
}

impl Table {
    pub(in crate::js::runtime::bytecode) fn parse(code: &[Instruction]) -> Option<Arc<Self>> {
        use Instruction::*;
        let [UnlessNumber(0, first, _), ..] = code else {
            return None;
        };
        let base = *first as i32;
        if f64::from(base) != *first {
            return None;
        }
        let mut rest = code;
        let mut values = Vec::new();
        while let [
            UnlessNumber(0, key, jump),
            Constant(Value::Number(n)),
            Return,
            tail @ ..,
        ] = rest
        {
            if *key != *first + values.len() as f64 || *jump != (values.len() + 1) * 3 {
                return None;
            }
            values.push(*n);
            rest = tail;
        }
        if values.len() < 4 {
            return None;
        }
        let default = match rest {
            [Constant(Value::Number(n)), Return] => *n,
            [Constant(Value::Number(n)), Unary("-"), Return] => -*n,
            _ => return None,
        };
        Some(Arc::new(Self {
            first: base,
            values: values.into_boxed_slice(),
            default,
            tail_steps: rest.len() as u32,
        }))
    }

    pub(in crate::js::runtime::bytecode) fn retained_bytes(&self) -> usize {
        size_of::<Self>() + size_of_val(&*self.values) + 2 * size_of::<usize>()
    }

    pub(in crate::js::runtime::bytecode) fn lookup(&self, value: f64) -> (f64, u32) {
        let first = f64::from(self.first);
        let index = (value - first) as usize;
        // Compare the original value, since subtraction can round a fraction.
        if let Some(&n) = self.values.get(index)
            && value == first + index as f64
        {
            (n, 4 * (index as u32 + 1) + 2)
        } else {
            (self.default, 4 * self.values.len() as u32 + self.tail_steps)
        }
    }
}

pub(super) struct Lookup {
    pub table: Arc<Table>,
    pub split: usize,
    pub arg: Reg,
    pub dst: Reg,
}
