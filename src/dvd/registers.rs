//! Evaluate bounded DVD virtual machine commands against trial registers.
use super::*;
// DVD VM class 1 jump conditions compare two registers in bytes 6-7.
// An unavailable operand must never make even a "not equal" test succeed.
#[derive(Default, Clone)]
pub(super) struct Registers {
    pub(super) general: [Option<usize>; 16],
    pub(super) angle: usize,
    pub(super) title: usize,
    pub(super) volume_title: Option<usize>,
    pub(super) chapter: usize,
}
impl Registers {
    fn read(&self, code: u8, button: usize) -> Option<usize> {
        match code {
            0..=15 => self.general[code as usize],
            0x83 => Some(self.angle),
            0x84 => self.volume_title,
            0x85 => Some(self.title),
            0x87 => Some(self.chapter),
            0x88 => Some(button << 10),
            _ => None,
        }
    }
    pub(super) fn allows(&self, cmd: &[u8], button: usize) -> bool {
        self.condition(cmd, button) == Some(true)
    }
    fn compare(op: u8, a: usize, b: usize) -> Option<bool> {
        Some(match op {
            1 => a & b != 0,
            2 => a == b,
            3 => a != b,
            4 => a >= b,
            5 => a > b,
            6 => a <= b,
            7 => a < b,
            _ => return None,
        })
    }
    fn condition(&self, cmd: &[u8], button: usize) -> Option<bool> {
        let op = cmd[1] >> 4 & 7;
        let (left, right) = match cmd[0] {
            0 => (3, 4),
            0x30 if cmd[1] & 128 == 0 => (6, 6),
            0x20 => (3, 4),
            0x60..=0x7f => (2, 6),
            _ => return None,
        };
        if op == 0 {
            return Some(true);
        }
        let a = self.read(cmd[left], button)?;
        let b = if cmd[1] & 128 != 0 {
            u16at(cmd, right)?
        } else {
            self.read(cmd[right + 1], button)?
        };
        Self::compare(op, a, b)
    }
    fn source(&self, cmd: &[u8], button: usize) -> Option<usize> {
        if cmd[0] & 16 != 0 {
            u16at(cmd, 4)
        } else {
            self.read(cmd[5], button)
        }
    }
    fn assign(&mut self, cmd: &[u8], button: usize) -> Option<()> {
        let src = self.source(cmd, button)?;
        let slot = self.general.get_mut(cmd[3] as usize)?;
        let prior = *slot;
        *slot = Some(match cmd[0] & 15 {
            1 => src,
            3 => (prior? + src).min(65535),
            4 => prior?.saturating_sub(src),
            5 => prior?.saturating_mul(src).min(65535),
            6 => prior?.checked_div(src).unwrap_or(65535),
            7 => prior?.checked_rem(src).unwrap_or(65535),
            9 => prior? & src,
            10 => prior? | src,
            11 => prior? ^ src,
            _ => return None,
        });
        Some(())
    }
    // Resolve only a bounded, deterministic path to a direct jump. Values
    // stay in a trial register bank until a valid destination is selected.
    pub(super) fn run<'a>(&mut self, commands: &'a [u8], button: usize) -> Option<&'a [u8]> {
        self.execute(commands, button).flatten()
    }
    // None rejects an unsupported program, Some(None) means normal fall-through.
    pub(super) fn execute<'a>(
        &mut self,
        commands: &'a [u8],
        button: usize,
    ) -> Option<Option<&'a [u8]>> {
        let mut pc = 0usize;
        for _ in 0..256 {
            if pc * 8 == commands.len() {
                return Some(None);
            }
            let cmd = commands.get(pc * 8..pc * 8 + 8)?;
            pc += 1;
            if !self.condition(cmd, button)? {
                continue;
            }
            match (cmd[0], cmd[1] & 15) {
                (0, 0) => {}
                (0, 1) => pc = (cmd[7] as usize).checked_sub(1)?,
                (0x30, _) | (0x20, 4..=6) => return Some(Some(cmd)),
                (0x60..=0x7f, 0) => self.assign(cmd, button)?,
                _ => return None,
            }
        }
        None
    }
}
