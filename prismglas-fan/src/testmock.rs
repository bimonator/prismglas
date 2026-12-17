//! Fake LpcIO module for tests: ITE key state machine, config registers, BAR gate, hardware-monitor register file.

use crate::*;
use std::cell::RefCell;

pub struct Mock {
    pub s: RefCell<MockState>,
}
pub struct MockState {
    pub chip: u16,
    pub entered: bool,
    pub key: Vec<u64>,
    pub ldn: u64,
    pub bars_found: bool,
    pub index: u8,
    pub hwm: [u8; 256],
    pub base: u16,
    pub log: Vec<(u8, u8)>,
    /// Every driver call fails (chip errors).
    pub fail: bool,
}
impl Mock {
    pub fn new(chip: u16) -> Mock {
        let mut hwm = [0u8; 256];
        hwm[0x58] = 0x90;
        hwm[0x00] = 0x10;
        hwm[0x0C] = 0x30; // fans 4+5 on, 6 off
        Mock { s: RefCell::new(MockState { chip, entered: false, key: vec![], ldn: 0, bars_found: false, index: 0, hwm, base: 0xA30, log: vec![], fail: false }) }
    }
    pub fn set(&self, reg: usize, v: u8) {
        self.s.borrow_mut().hwm[reg] = v;
    }
    pub fn reg(&self, reg: usize) -> u8 {
        self.s.borrow().hwm[reg]
    }
}
impl Executor for Mock {
    fn call(&self, name: &str, i: &[u64], _o: usize) -> Result<Vec<u64>> {
        let mut s = self.s.borrow_mut();
        if s.fail {
            return Err(FanError::Call { func: name.into(), hr: 0x8007_001Fu32 as i32 });
        }
        let denied = FanError::Call { func: name.into(), hr: 0xD000_0022u32 as i32 };
        match name {
            "ioctl_select_slot" => Ok(vec![]),
            "ioctl_pio_outb" => {
                let (port, val) = (i[0], i[1]);
                if port == 0x2E {
                    s.key.push(val);
                    if s.key.len() > 4 {
                        s.key.remove(0);
                    }
                    s.entered = s.key == [0x87, 0x01, 0x55, 0x55];
                } else if port == 0x4E {
                    // second slot: nothing there
                } else if port == u64::from(s.base) + 5 && s.bars_found {
                    s.index = val as u8;
                } else if port == u64::from(s.base) + 6 && s.bars_found {
                    let idx = s.index as usize;
                    s.hwm[idx] = val as u8;
                    let ix = s.index;
                    s.log.push((ix, val as u8));
                } else {
                    return Err(denied);
                }
                Ok(vec![])
            }
            "ioctl_pio_inb" => {
                if i[0] == u64::from(s.base) + 6 && s.bars_found {
                    let idx = s.index as usize;
                    Ok(vec![u64::from(s.hwm[idx])])
                } else {
                    Err(denied)
                }
            }
            "ioctl_find_bars" => {
                if !s.entered {
                    return Err(FanError::Call { func: name.into(), hr: 0xD000_0225u32 as i32 });
                }
                s.bars_found = true;
                Ok(vec![])
            }
            "ioctl_superio_outb" => {
                if i[0] == 0x07 {
                    s.ldn = i[1];
                } else if i[0] == 0x02 && i[1] == 0x02 {
                    s.entered = false;
                    s.key.clear();
                }
                Ok(vec![])
            }
            "ioctl_superio_inb" => Ok(vec![if !s.entered { 0xFF } else if i[0] == 0x22 { 0x02 } else { 0 }]),
            "ioctl_superio_inw" => Ok(vec![match (s.entered, i[0]) {
                (false, _) => 0xFFFF,
                (true, 0x20) => u64::from(s.chip),
                (true, 0x60) if s.ldn == LDN_ENV => u64::from(s.base),
                _ => 0,
            }]),
            _ => Err(FanError::Call { func: name.into(), hr: -1 }),
        }
    }
}

impl Executor for std::rc::Rc<Mock> {
    fn call(&self, n: &str, i: &[u64], o: usize) -> Result<Vec<u64>> {
        (**self).call(n, i, o)
    }
}
