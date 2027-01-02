//! Writing single bits.

#[derive(Default)]
pub struct Bits {
    pub out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    /// The lowest `n` bits of `v`, highest first; at most 32.
    #[inline]
    pub fn put(&mut self, v: u32, n: u32) {
        debug_assert!(n <= 32 && (n == 32 || v >> n == 0));
        self.acc = self.acc << n | v as u64;
        self.n += n;
        while self.n >= 8 {
            self.n -= 8;
            self.out.push((self.acc >> self.n) as u8);
        }
    }

    /// Exp-Golomb: small numbers take few bits.
    pub fn ue(&mut self, v: u32) {
        let n = 32 - (v + 1).leading_zeros();
        self.put(0, n - 1);
        self.put(v + 1, n);
    }

    pub fn se(&mut self, v: i32) {
        self.ue(if v > 0 { v as u32 * 2 - 1 } else { v.unsigned_abs() * 2 });
    }

    /// A one and zeros up to the next whole byte.
    pub fn close(mut self) -> Vec<u8> {
        self.put(1, 1);
        self.pad()
    }

    /// Zeros up to the next whole byte.
    pub fn pad(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
        self.out
    }
}

/// Reading them again. Beyond the end there are only zeros.
pub struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(d: &'a [u8]) -> Reader<'a> {
        Reader { d, at: 0 }
    }

    /// The next 32 bits, without going on.
    #[inline]
    pub fn look(&self) -> u32 {
        let i = self.at / 8;
        let b = |k: usize| self.d.get(i + k).copied().unwrap_or(0) as u64;
        let v = b(0) << 32 | b(1) << 24 | b(2) << 16 | b(3) << 8 | b(4);
        (v >> (8 - self.at % 8)) as u32
    }

    #[inline]
    pub fn skip(&mut self, n: u32) {
        self.at += n as usize;
    }

    #[inline]
    pub fn get(&mut self, n: u32) -> u32 {
        let v = if n == 0 { 0 } else { self.look() >> (32 - n) };
        self.skip(n);
        v
    }

    /// How many zeros there are before the next one, which is read too.
    pub fn zeros(&mut self) -> Option<u32> {
        let mut n = 0;
        loop {
            let z = self.look().leading_zeros();
            if z < 32 {
                self.skip(z + 1);
                return Some(n + z);
            }
            self.skip(32);
            n += 32;
            if self.over() {
                return None;
            }
        }
    }

    pub fn ue(&mut self) -> u32 {
        let n = self.look().leading_zeros().min(31);
        self.skip(n);
        self.get(n + 1).wrapping_sub(1)
    }

    pub fn se(&mut self) -> i32 {
        let v = self.ue();
        if v & 1 == 1 { (v / 2 + 1) as i32 } else { -((v / 2) as i32) }
    }

    pub fn over(&self) -> bool {
        self.at > self.d.len() * 8
    }
}
