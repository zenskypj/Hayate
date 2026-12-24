//! x86-64 SysV leaf loops on Linux and Windows. Only bounded register indices enter the encoding.
//! JS numbers (including literals) stay in the caller's register file.
use super::{Arithmetic, Compare, Op, Plan, REGISTERS, Reg};
use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::atomic::{AtomicU64, Ordering},
};
#[cfg(windows)]
use windows_sys::Win32::System::{
    Diagnostics::Debug::FlushInstructionCache,
    Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc,
        VirtualFree, VirtualProtect,
    },
    Threading::GetCurrentProcess,
};

const SCRATCH: Reg = 15;
const _: () = assert!(REGISTERS == u64::BITS as usize);
const PAGE: usize = 4096;

pub(in crate::js::runtime) struct Kernel {
    page: NonNull<c_void>,
    // Unique across realms, even if a program is dropped and its address reused.
    pub(super) id: u64,
}

impl Drop for Kernel {
    fn drop(&mut self) {
        // SAFETY: sole owner of this private mapping, no outstanding calls.
        unsafe {
            #[cfg(target_os = "linux")]
            libc::munmap(self.page.as_ptr(), PAGE);
            #[cfg(windows)]
            VirtualFree(self.page.as_ptr(), 0, MEM_RELEASE);
        }
    }
}

impl Kernel {
    pub(super) fn compile(plan: &Plan) -> Option<Self> {
        let code = encode(plan)?;
        if code.len() > PAGE {
            return None;
        }
        // Never wrap and accidentally match a stale site. Exhaustion
        // simply leaves subsequent loops on the portable path.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |x| x.checked_add(1))
            .ok()?;
        // SAFETY: the new mapping is private and writable, never RWX. All
        // failure paths after allocation release it through Kernel::drop.
        unsafe {
            #[cfg(target_os = "linux")]
            let page = {
                let addr = libc::mmap(
                    std::ptr::null_mut(),
                    PAGE,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                if addr == libc::MAP_FAILED {
                    return None;
                }
                let Some(ptr) = NonNull::new(addr) else {
                    libc::munmap(addr, PAGE);
                    return None;
                };
                ptr
            };
            #[cfg(windows)]
            let page = NonNull::new(VirtualAlloc(
                std::ptr::null(),
                PAGE,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            ))?;
            let kernel = Self { page, id };
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.as_ptr().cast(), code.len());
            #[cfg(target_os = "linux")]
            if libc::mprotect(page.as_ptr(), PAGE, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return None;
            }
            #[cfg(windows)]
            {
                let mut old = 0;
                if VirtualProtect(page.as_ptr(), PAGE, PAGE_EXECUTE_READ, &mut old) == 0
                    || FlushInstructionCache(GetCurrentProcess(), page.as_ptr(), code.len()) == 0
                {
                    return None;
                }
            }
            Some(kernel)
        }
    }

    pub(super) fn execute(&self, regs: &mut [f64; REGISTERS], limit: u32) -> (u32, u32) {
        if limit == 0 {
            return (0, 0);
        }
        // Explicit SysV ABI on both targets. On Win64 the Rust caller
        // preserves RDI, RSI and XMM6..15 across this foreign-ABI call.
        // SAFETY: encode emits a leaf with this ABI, touching only volatile
        // registers and the REGISTERS doubles at rdi. The page remains
        // executable and immutable for the duration of this borrow.
        unsafe {
            let run: unsafe extern "sysv64" fn(*mut f64, u32) -> u64 =
                std::mem::transmute(self.page.as_ptr());
            let counts = run(regs.as_mut_ptr(), limit);
            (counts as u32, (counts >> 32) as u32)
        }
    }
}

fn patch(code: &mut [u8], displacement: usize, target: usize) {
    let relative = target as i32 - (displacement + 4) as i32;
    code[displacement..displacement + 4].copy_from_slice(&relative.to_le_bytes());
}

// Legacy SSE prefixes precede REX. Keep the register extensions out of
// ModRM so an XMM8..15 operand cannot change the addressing mode.
fn binary(code: &mut Vec<u8>, prefix: u8, op: u8, dst: Reg, src: Reg) {
    code.push(prefix);
    let rex = 0x40 | ((dst >> 3) << 2) | (src >> 3);
    if rex != 0x40 {
        code.push(rex);
    }
    code.extend([0x0f, op, 0xc0 | (dst & 7) << 3 | (src & 7)]);
}

// A spill slot is the original virtual register in the caller's file.
// Validate both operands here, before encoding any memory reference.
fn memory(code: &mut Vec<u8>, prefix: u8, op: u8, xmm: Reg, slot: Reg) -> Option<()> {
    if xmm > SCRATCH || usize::from(slot) >= REGISTERS {
        return None;
    }
    code.push(prefix);
    if xmm >= 8 {
        code.push(0x44);
    }
    let offset = i32::from(slot) * 8;
    let operand = (xmm & 7) << 3 | 7; // [rdi + displacement]
    if offset <= 127 {
        code.extend([0x0f, op, 0x40 | operand, offset as u8]);
    } else {
        code.extend([0x0f, op, 0x80 | operand]);
        code.extend(offset.to_le_bytes());
    }
    Some(())
}

#[derive(Clone, Copy)]
struct Allocation {
    xmm: [Option<Reg>; REGISTERS],
    used: u16,
    inputs: u64,
    direct: bool,
}

impl Allocation {
    fn new(plan: &Plan) -> Option<Self> {
        let fits = |ops: &[Op]| {
            ops.iter()
                .all(|op| op.dst.max(op.lhs).max(op.rhs) < SCRATCH)
        };
        let direct = plan.inputs.iter().all(|&(slot, _)| slot < SCRATCH)
            && fits(&plan.ops)
            && plan
                .branch
                .as_ref()
                .is_none_or(|b| fits(&b.yes) && fits(&b.no));
        let mut alloc = Self {
            direct,
            xmm: [None; REGISTERS],
            used: 0,
            inputs: 0,
        };
        // Keep the original independent registers for short expressions.
        if direct {
            for reg in 0..SCRATCH {
                alloc.xmm[reg as usize] = Some(reg);
            }
            alloc.used = (1 << SCRATCH) - 1;
            return Some(alloc);
        }
        // Reserve up to two temporary XMMs, but never evict inputs for
        // expressions that need fewer temporaries. Consider each arm separately.
        for &(slot, _) in &plan.inputs {
            alloc.inputs |= 1u64.checked_shl(u32::from(slot))?;
        }
        let temporary_count = |ops: &[Op]| {
            ops.iter()
                .filter(|op| op.dst < REGISTERS as u8 && alloc.inputs & (1 << op.dst) == 0)
                .take(2)
                .count()
        };
        let mut reserved = temporary_count(&plan.ops);
        if let Some(branch) = &plan.branch {
            reserved = reserved
                .max(temporary_count(&branch.yes))
                .max(temporary_count(&branch.no));
        }
        // Prioritize the induction variable and other mutable locals over literals.
        for locals in [true, false] {
            for &(slot, input) in &plan.inputs {
                if matches!(input, super::Input::Local(_)) != locals {
                    continue;
                }
                if (alloc.used.count_ones() as usize) < SCRATCH as usize - reserved {
                    alloc.bind(slot)?;
                }
            }
        }
        Some(alloc)
    }

    fn copy(&self, code: &mut Vec<u8>, dst: Reg, src: Reg) -> Option<()> {
        if !self.direct
            && let Some(reg) = *self.xmm.get(src as usize)?
        {
            // MOVAPD overwrites both lanes. MOVSD would merge the previous
            // upper lane, creating a dependency on an unrelated temporary.
            binary(code, 0x66, 0x28, dst, reg);
            return Some(());
        }
        self.source(code, 0xf2, 0x10, dst, src)
    }

    fn bind(&mut self, slot: Reg) -> Option<()> {
        let entry = self.xmm.get_mut(slot as usize)?;
        let free = self.used.trailing_ones() as Reg;
        if entry.is_none() && free < SCRATCH {
            self.used |= 1 << free;
            *entry = Some(free);
        }
        Some(())
    }

    fn source(&self, code: &mut Vec<u8>, prefix: u8, op: u8, dst: Reg, src: Reg) -> Option<()> {
        if let Some(reg) = *self.xmm.get(src as usize)? {
            binary(code, prefix, op, dst, reg);
            Some(())
        } else {
            memory(code, prefix, op, dst, src)
        }
    }
}

fn jump_false(
    code: &mut Vec<u8>,
    alloc: &Allocation,
    (test, a, b): (Compare, Reg, Reg),
) -> Option<(usize, Option<usize>)> {
    // ucomisd sets CF, PF and ZF together for unordered comparisons.
    // Reverse < and <= so that unordered also exits via jbe or jb.
    let (left, right, exit) = match test {
        Compare::Lt => (b, a, 0x86),
        Compare::Le => (b, a, 0x82),
        Compare::Gt => (a, b, 0x86),
        Compare::Ge => (a, b, 0x82),
        Compare::Eq => (a, b, 0x85),
        Compare::Ne => (a, b, 0x84),
    };
    let lhs = match *alloc.xmm.get(left as usize)? {
        Some(reg) => reg,
        None => {
            memory(code, 0xf2, 0x10, SCRATCH, left)?;
            SCRATCH
        }
    };
    alloc.source(code, 0x66, 0x2e, lhs, right)?;
    let mut unordered = None;
    match test {
        Compare::Eq => {
            code.extend([0x0f, 0x8a]); // jp exit
            unordered = Some(code.len());
            code.extend([0; 4]);
        }
        Compare::Ne => code.extend([0x7a, 6]), // jp body (skip je)
        _ => {}
    }
    code.extend([0x0f, exit]);
    let done = code.len();
    code.extend([0; 4]);

    Some((done, unordered))
}

fn resolve(code: &mut [u8], (done, unordered): (usize, Option<usize>), end: usize) {
    patch(code, done, end);
    if let Some(jump) = unordered {
        patch(code, jump, end);
    }
}

fn emit_ops(code: &mut Vec<u8>, mut alloc: Allocation, ops: &[Op]) -> Option<()> {
    // Each arm and the suffix consist of complete expressions. Only inputs
    // survive a join or back edge. Recycle temporary XMMs after their last read.
    if alloc.direct {
        for op in ops {
            emit_op(code, &alloc, op)?;
        }
        return Some(());
    }
    let pinned = alloc.used;
    let mut last = [0; REGISTERS];
    for (i, op) in ops.iter().enumerate() {
        *last.get_mut(op.lhs as usize)? = i;
        *last.get_mut(op.rhs as usize)? = i;
    }
    for (i, op) in ops.iter().enumerate() {
        // A spilled input must stay in memory across iterations. All pinned
        // registers remain occupied even when a temporary expires.
        if alloc.inputs & 1u64.checked_shl(u32::from(op.dst))? == 0 {
            alloc.bind(op.dst)?;
        }
        emit_op(code, &alloc, op)?;
        for slot in [op.lhs, op.rhs] {
            let slot = slot as usize;
            if last[slot] == i
                && let Some(reg) = alloc.xmm[slot]
                && pinned & (1 << reg) == 0
            {
                alloc.used &= !(1 << reg);
                alloc.xmm[slot] = None;
            }
        }
    }
    Some(())
}

fn emit_op(code: &mut Vec<u8>, alloc: &Allocation, op: &Op) -> Option<()> {
    let opcode = match op.kind {
        Arithmetic::Copy => None,
        Arithmetic::Add => Some(0x58),
        Arithmetic::Sub => Some(0x5c),
        Arithmetic::Mul => Some(0x59),
        Arithmetic::Div => Some(0x5e),
        Arithmetic::Rem => return None,
    };
    let lhs = alloc.xmm[op.lhs as usize];
    let rhs = alloc.xmm[op.rhs as usize];
    let target = alloc.xmm[op.dst as usize];
    let dst = if target == rhs && target != lhs {
        SCRATCH
    } else {
        target.unwrap_or(SCRATCH)
    };
    if lhs != Some(dst) {
        alloc.copy(code, dst, op.lhs)?;
    }
    if let Some(opcode) = opcode {
        alloc.source(code, 0xf2, opcode, dst, op.rhs)?;
    }
    match target {
        Some(reg) if reg != dst => binary(code, 0xf2, 0x10, reg, dst),
        None => memory(code, 0xf2, 0x11, dst, op.dst)?,
        _ => {}
    }
    Some(())
}

fn encode(plan: &Plan) -> Option<Vec<u8>> {
    if plan.lookup.is_some() {
        return None;
    }
    // rdi = register file, esi = positive iteration limit. Return total
    // iterations in eax and the true-arm count in the upper 32 bits.
    let mut code = vec![0xf3, 0x0f, 0x1e, 0xfa, 0x31, 0xc0, 0x31, 0xd2]; // endbr64; xor eax,eax; xor edx,edx
    let alloc = Allocation::new(plan)?;
    for &(slot, _) in &plan.inputs {
        if let Some(reg) = *alloc.xmm.get(slot as usize)? {
            memory(&mut code, 0xf2, 0x10, reg, slot)?;
        }
    }
    let header = code.len();
    let done = jump_false(&mut code, &alloc, plan.condition)?;
    if let Some(branch) = &plan.branch {
        let otherwise = jump_false(&mut code, &alloc, branch.test)?;
        emit_ops(&mut code, alloc, &branch.yes)?;
        code.extend([0xff, 0xc2, 0xe9]); // inc edx; jmp join
        let join = code.len();
        code.extend([0; 4]);
        let no = code.len();
        resolve(&mut code, otherwise, no);
        emit_ops(&mut code, alloc, &branch.no)?;
        let suffix = code.len();
        patch(&mut code, join, suffix);
    }
    emit_ops(&mut code, alloc, &plan.ops)?;
    code.extend([0xff, 0xc0, 0x39, 0xf0, 0x0f, 0x82]); // inc eax; cmp eax,esi; jb header
    let back = code.len();
    code.extend([0; 4]);
    let end = code.len();
    patch(&mut code, back, header);
    resolve(&mut code, done, end);
    for &(slot, _) in &plan.inputs {
        if let Some(reg) = *alloc.xmm.get(slot as usize)? {
            memory(&mut code, 0xf2, 0x11, reg, slot)?;
        }
    }
    code.extend([0x48, 0xc1, 0xe2, 0x20, 0x48, 0x09, 0xd0]); // shl rdx,32; or rax,rdx
    code.push(0xc3);
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::super::{Input, Op};
    use super::*;

    #[test]
    fn spills_and_recycled_temporaries_match_ir() {
        use Arithmetic::*;
        let op = |kind, dst, lhs, rhs| Op {
            kind,
            dst,
            lhs,
            rhs,
        };
        let mut plan = Plan {
            inputs: (0..=63)
                .filter(|i| !(18..=22).contains(i))
                .map(|i| (i, Input::Local(i as usize)))
                .collect(),
            condition: (Compare::Lt, 62, 63),
            iteration_steps: 24,
            lookup: None,
            branch: Some(Box::new(super::super::Branch {
                test: (Compare::Lt, 62, 16),
                yes: Box::new([op(Sub, 15, 16, 15)]),
                no: Box::new([op(Add, 15, 15, 1)]),
                yes_steps: 5,
                no_steps: 4,
            })),
            // Three simultaneously live intermediates, a memory rhs, a
            // destination aliasing its rhs, and both disp8/disp32 addresses.
            ops: Box::new([
                op(Mul, 18, 15, 1),
                op(Add, 19, 16, 2),
                op(Sub, 20, 17, 3),
                op(Div, 21, 18, 19),
                op(Add, 22, 21, 20),
                op(Sub, 9, 22, 9),
                op(Copy, 17, 9, 9),
                op(Add, 62, 62, 1),
            ]),
        };
        assert!(encode(&plan).is_some());
        if let Some(kernel) = Kernel::compile(&plan) {
            let mut regs = std::array::from_fn(|i| i as f64);
            regs[62] = 0.;
            let mut expected = regs;
            let branch = plan.branch.as_ref().unwrap();
            for i in 0..63 {
                Plan::apply(if i < 16 { &branch.yes } else { &branch.no }, &mut expected);
                Plan::apply(&plan.ops, &mut expected);
            }
            assert_eq!(kernel.execute(&mut regs, 100), (63, 16));
            for &(slot, _) in &plan.inputs {
                assert_eq!(
                    regs[slot as usize].to_bits(),
                    expected[slot as usize].to_bits()
                );
            }
        }
        plan.ops[0].dst = 64;
        assert!(encode(&plan).is_none());
        plan.ops[0].dst = 18;
        plan.ops[1].rhs = 255;
        assert!(encode(&plan).is_none());
    }

    #[test]
    fn extended_registers_and_conditional_counts() {
        let plan = Plan {
            inputs: Box::new([
                (8, Input::Local(0)),
                (9, Input::Local(1)),
                (10, Input::Local(2)),
                (14, Input::Local(3)),
            ]),
            condition: (Compare::Lt, 8, 9),
            iteration_steps: 9,
            lookup: None,
            branch: Some(Box::new(super::super::Branch {
                test: (Compare::Lt, 8, 10),
                yes: Box::new([Op {
                    kind: Arithmetic::Sub,
                    dst: 14,
                    lhs: 9,
                    rhs: 14,
                }]),
                no: Box::new([Op {
                    kind: Arithmetic::Add,
                    dst: 14,
                    lhs: 14,
                    rhs: 10,
                }]),
                yes_steps: 5,
                no_steps: 4,
            })),
            ops: Box::new([Op {
                kind: Arithmetic::Add,
                dst: 8,
                lhs: 8,
                rhs: 10,
            }]),
        };
        assert!(encode(&plan).is_some());
        let Some(kernel) = Kernel::compile(&plan) else {
            return;
        };
        let mut regs = [0.; REGISTERS];
        regs[9] = 3.;
        regs[10] = 1.;
        regs[14] = 2.;
        assert_eq!(kernel.execute(&mut regs, 10), (3, 1));
        assert_eq!((regs[8], regs[14]), (3., 3.));
    }

    #[test]
    fn compares_ordered_and_unordered_values_and_stops_at_limit() {
        for test in [
            Compare::Lt,
            Compare::Le,
            Compare::Gt,
            Compare::Ge,
            Compare::Eq,
            Compare::Ne,
        ] {
            let plan = Plan {
                inputs: Box::new([
                    (0, Input::Local(0)),
                    (1, Input::Local(1)),
                    (2, Input::Local(2)),
                ]),
                ops: Box::new([Op {
                    kind: Arithmetic::Sub,
                    dst: 2,
                    lhs: 1,
                    rhs: 2,
                }]),
                condition: (test, 0, 1),
                iteration_steps: 10,
                branch: None,
                lookup: None,
            };
            let Some(kernel) = Kernel::compile(&plan) else {
                // Hosts may forbid executable mappings. Still test encoding.
                assert!(encode(&plan).is_some());
                continue;
            };
            for a in [f64::NAN, -0., 1., 2., f64::INFINITY] {
                let mut regs = [0.; REGISTERS];
                regs[0] = a;
                regs[1] = 1.;
                regs[2] = 3.;
                let enter = match test {
                    Compare::Lt => a < 1.,
                    Compare::Le => a <= 1.,
                    Compare::Gt => a > 1.,
                    Compare::Ge => a >= 1.,
                    Compare::Eq => a == 1.,
                    Compare::Ne => a != 1.,
                };
                assert_eq!(kernel.execute(&mut regs, 3).0, if enter { 3 } else { 0 });
                assert_eq!(regs[2], if enter { -2. } else { 3. });
            }
        }
    }
}
