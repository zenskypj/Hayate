//! Streaming reductions over ordinary packed arrays. No heap pointer or
//! value survives a batch. A failed guard resumes before the offending read.
use super::super::own_properties::OwnProperties;
use super::{Instruction, ObjectKind, Realm, RuntimeResult, Value};

#[derive(Clone, Copy)]
enum Bound {
    Slot(usize),
    Constant(f64),
    Length(usize),
}

#[derive(Clone, Copy)]
enum Fold {
    Sum,
    Product(usize),
    Weighted(Bound),
}

pub(super) struct Scan {
    pub(super) header: usize,
    end: Bound,
    index: usize,
    acc: usize,
    data: usize,
    fold: Fold,
    cost: u32,
}

impl Bound {
    fn operand(op: &Instruction) -> Option<Self> {
        match op {
            Instruction::Load(slot) => Some(Self::Slot(*slot)),
            Instruction::Constant(Value::Number(n)) => Some(Self::Constant(*n)),
            _ => None,
        }
    }
    fn value(self, stack: &[Value], realm: &Realm) -> Option<f64> {
        match self {
            Self::Constant(n) => Some(n),
            Self::Slot(s) => number(&stack[s]),
            Self::Length(s) => Some(packed(realm, &stack[s])?.len() as f64),
        }
    }
}

fn number(v: &Value) -> Option<f64> {
    if let Value::Number(n) = v {
        Some(*n)
    } else {
        None
    }
}

fn packed<'a>(realm: &'a Realm, v: &Value) -> Option<&'a [Value]> {
    let Value::Object(id) = v else { return None };
    let obj = &realm.objects[id.0];
    let ObjectKind::Array(len) = obj.kind else {
        return None;
    };
    let OwnProperties::Dense(values) = &obj.properties else {
        return None;
    };
    (obj.descriptors.is_empty() && values.len() == len as usize).then_some(values)
}

// Group only the type and bounds checks. Sum in JS order, then finish
// the partial group up to (but not including) the first non-number.
#[inline(never)]
fn sum_prefix(mut values: &[Value], mut sum: f64) -> (usize, f64) {
    use Value::Number;
    let len = values.len();
    while let [Number(a), Number(b), Number(c), Number(d), rest @ ..] = values {
        sum = (((sum + a) + b) + c) + d;
        values = rest;
    }
    while let [Number(next), rest @ ..] = values {
        sum += next;
        values = rest;
    }
    (len - values.len(), sum)
}

impl Scan {
    pub(super) fn lower(header: usize, code: &[Instruction]) -> Option<Box<Self>> {
        use Instruction::*;
        let [
            Load(i),
            tail @ ..,
            Store(acc),
            Pop,
            Update(step, true, _),
            Pop,
            Jump(back),
        ] = code
        else {
            return None;
        };
        if i != step || i == acc || *back != header {
            return None;
        }
        let (end, exit, body) = match tail {
            [
                Load(s),
                Read(Some(key), _, false, _),
                Binary("<"),
                WhenFalse(exit),
                body @ ..,
            ] if super::super::is_ascii(key.units(), "length") => (Bound::Length(*s), exit, body),
            [op, Binary("<"), WhenFalse(exit), body @ ..] => (Bound::operand(op)?, exit, body),
            _ => return None,
        };
        if *exit != header + code.len() || matches!(end, Bound::Slot(s) if s == *i || s == *acc) {
            return None;
        }
        let [Load(initial), expr @ .., Binary("+")] = body else {
            return None;
        };
        if initial != acc {
            return None;
        }
        let (data, fold) = match expr {
            [Load(a), Load(j), Read(None, _, false, _)] if j == i => (*a, Fold::Sum),
            [
                Load(a),
                Load(j),
                Read(None, _, false, _),
                Load(b),
                Load(k),
                Read(None, _, false, _),
                Binary("*"),
            ] if j == i && k == i => (*a, Fold::Product(*b)),
            [
                factor,
                Binary("*"),
                Load(a),
                Load(j),
                Read(None, _, false, _),
            ] if j == i => {
                let factor = Bound::operand(factor)?;
                if matches!(factor, Bound::Slot(s) if s == *i || s == *acc) {
                    return None;
                }
                (*a, Fold::Weighted(factor))
            }
            _ => return None,
        };
        Some(Box::new(Self {
            header,
            end,
            index: *i,
            acc: *acc,
            data,
            fold,
            cost: code.len() as u32,
        }))
    }

    pub(super) fn resume(&self, realm: &mut Realm, stack: &mut [Value]) -> RuntimeResult<usize> {
        let (Some(start), Some(mut sum), Some(end)) = (
            number(&stack[self.index]),
            number(&stack[self.acc]),
            self.end.value(stack, realm),
        ) else {
            return Ok(self.header);
        };
        let mut i = start as usize;
        if i as f64 != start || start >= end || end.is_nan() || realm.profile.is_some() {
            return Ok(self.header);
        }
        let stop = end.ceil() as usize;
        let weight = if let Fold::Weighted(factor) = self.fold {
            let Some(n) = factor.value(stack, realm) else {
                return Ok(self.header);
            };
            n
        } else {
            1.0
        };
        while i < stop {
            let mut budget = realm.steps.min(65536);
            if realm.deadline.is_some() {
                budget = budget.min(4095 - realm.charge_ticks as usize % 4096);
            }
            let limit = budget / self.cost as usize;
            if limit == 0 {
                break;
            }
            let Some(a) = packed(realm, &stack[self.data]) else {
                break;
            };
            let last = stop.min(a.len()).min(i.saturating_add(limit));
            if i >= last {
                break;
            }
            let first = i;
            match self.fold {
                Fold::Product(slot) => {
                    let Some(b) = packed(realm, &stack[slot]) else {
                        break;
                    };
                    let Some(rhs) = b.get(first..last.min(b.len())) else {
                        break;
                    };
                    for (x, y) in a[first..last].iter().zip(rhs) {
                        let (Value::Number(x), Value::Number(y)) = (x, y) else {
                            break;
                        };
                        sum += x * y;
                        i += 1;
                    }
                }
                Fold::Sum => {
                    let (processed, result) = sum_prefix(&a[first..last], sum);
                    sum = result;
                    i += processed;
                }
                Fold::Weighted(_) => {
                    for x in &a[first..last] {
                        let Value::Number(x) = x else { break };
                        sum = sum * weight + x;
                        i += 1;
                    }
                }
            }
            let used = (i - first) as u32 * self.cost;
            realm.steps -= used as usize;
            realm.charge_ticks = realm.charge_ticks.wrapping_add(used);
            if i != last {
                break;
            }
        }
        if i != start as usize {
            stack[self.acc] = Value::Number(sum);
            stack[self.index] = Value::Number(i as f64);
        }
        // Retest the condition normally, including the last false test.
        Ok(self.header)
    }
}

#[test]
fn sum_preserves_rounding_and_stops_at_each_possible_lane() {
    let mut data = [1e20, -1e20, 3., 4., 5., 6., 7., 8., 9.].map(Value::Number);
    for n in (0..=data.len()).rev() {
        if n < data.len() {
            data[n] = Value::Null;
        }
        let expected = data[..n].iter().fold(1., |a, x| a + number(x).unwrap());
        assert_eq!(sum_prefix(&data, 1.), (n, expected));
    }
}
