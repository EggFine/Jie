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
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
        self.out
    }
}
