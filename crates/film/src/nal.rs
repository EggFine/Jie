//! H.264 and HEVC as encoders put them out, and as files want them.

/// The units of a stream in which each begins with 00 00 01.
pub fn units(d: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= d.len() {
        if d[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let end = |k: usize| starts.get(k + 1).copied().unwrap_or(d.len());
    // Zeros before the next start belong to it.
    let cut = |s: usize, e: usize| &d[s + 3..e - d[s + 3..e].iter().rev().take_while(|b| **b == 0).count()];
    starts.iter().enumerate().map(|(k, s)| cut(*s, end(k))).filter(|u| !u.is_empty()).collect()
}

/// The same with lengths in place of the starts. What belongs into the head of the file,
/// and the marks between pictures, are left out.
pub fn packed(d: &[u8], hevc: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len() + 16);
    for u in units(d) {
        let extra = if hevc { matches!(u[0] >> 1 & 63, 32..=35) } else { matches!(u[0] & 31, 7..=9) };
        if !extra {
            out.extend((u.len() as u32).to_be_bytes());
            out.extend(u);
        }
    }
    out
}

pub fn is_key(d: &[u8], hevc: bool) -> bool {
    units(d).iter().any(|u| if hevc { matches!(u[0] >> 1 & 63, 16..=21) } else { u[0] & 31 == 5 })
}

/// The same for pictures with lengths in place of the starts.
pub fn is_key_packed(d: &[u8], hevc: bool) -> bool {
    let mut at = 0;
    while let Some(n) = d.get(at..at + 5) {
        if if hevc { matches!(n[4] >> 1 & 63, 16..=21) } else { n[4] & 31 == 5 } {
            return true;
        }
        at += 4 + u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize;
    }
    false
}

/// What a player of H.264 has to know first, for the file's head.
pub fn avc_setup(d: &[u8]) -> Option<Vec<u8>> {
    let all = units(d);
    let (sps, pps) = (all.iter().find(|u| u[0] & 31 == 7)?, all.iter().find(|u| u[0] & 31 == 8)?);
    let mut o = vec![1, *sps.get(1)?, *sps.get(2)?, *sps.get(3)?, 0xFF, 0xE1];
    o.extend((sps.len() as u16).to_be_bytes());
    o.extend(*sps);
    o.push(1);
    o.extend((pps.len() as u16).to_be_bytes());
    o.extend(*pps);
    if sps[1] >= 100 {
        // Colour at half the size, eight bits.
        o.extend([0xFD, 0xF8, 0xF8, 0]);
    }
    Some(o)
}

/// The same for HEVC.
pub fn hevc_setup(d: &[u8]) -> Option<Vec<u8>> {
    let all = units(d);
    let of = |k: u8| all.iter().find(|u| u[0] >> 1 & 63 == k).copied();
    let (vps, sps, pps) = (of(32)?, of(33)?, of(34)?);
    let plain = without_guards(sps);
    // Profile, tier and level stand at the same place in both.
    let about = plain.get(3..15)?;
    let mut o = vec![1];
    o.extend(about);
    o.extend([0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 3]);
    for (k, u) in [(32, vps), (33, sps), (34, pps)] {
        o.extend([0x80 | k, 0, 1]);
        o.extend((u.len() as u16).to_be_bytes());
        o.extend(u);
    }
    Some(o)
}

/// Back to units that begin with 00 00 00 01.
pub fn unpacked(d: &[u8], out: &mut Vec<u8>) {
    let mut at = 0;
    while let Some(n) = d.get(at..at + 4) {
        let n = u32::from_be_bytes([n[0], n[1], n[2], n[3]]) as usize;
        let Some(u) = d.get(at + 4..at + 4 + n) else { return };
        out.extend([0, 0, 0, 1]);
        out.extend(u);
        at += 4 + n;
    }
}

/// What the head of a file says about the codec, as units in front of the first picture.
pub fn head(setup: &[u8], hevc: bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = if hevc { 23 } else { 6 };
    let mut unit = |at: &mut usize| -> Option<()> {
        let n = u16::from_be_bytes([*setup.get(*at)?, *setup.get(*at + 1)?]) as usize;
        out.extend([0, 0, 0, 1]);
        out.extend(setup.get(*at + 2..*at + 2 + n)?);
        *at += 2 + n;
        Some(())
    };
    if hevc {
        for _ in 0..*setup.get(22)? {
            let n = u16::from_be_bytes([*setup.get(at + 1)?, *setup.get(at + 2)?]);
            at += 3;
            (0..n).try_for_each(|_| unit(&mut at))?;
        }
    } else {
        (0..setup.get(5)? & 31).try_for_each(|_| unit(&mut at))?;
        at += 1;
        (0..*setup.get(at - 1)?).try_for_each(|_| unit(&mut at))?;
    }
    Some(out)
}

/// Inside a unit a 3 guards zeros that would look like a start.
pub fn without_guards(u: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(u.len());
    let mut zeros = 0;
    for b in u {
        if *b == 3 && zeros >= 2 {
            zeros = 0;
            continue;
        }
        zeros = if *b == 0 { zeros + 1 } else { 0 };
        o.push(*b);
    }
    o
}

/// The other way round.
pub fn with_guards(u: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(u.len() + u.len() / 64);
    let mut zeros = 0;
    for b in u {
        if zeros >= 2 && *b <= 3 {
            o.push(3);
            zeros = 0;
        }
        zeros = if *b == 0 { zeros + 1 } else { 0 };
        o.push(*b);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_found() {
        let d = [0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x68, 4, 0, 0, 0, 1, 0x65, 9, 0, 0, 3, 1, 0, 0];
        assert_eq!(units(&d), [&[0x67u8, 1, 2, 3][..], &[0x68, 4], &[0x65, 9, 0, 0, 3, 1]]);
        assert_eq!(packed(&d, false), [0, 0, 0, 6, 0x65, 9, 0, 0, 3, 1]);
        assert!(is_key(&d, false));
        assert_eq!(avc_setup(&d).unwrap(), [1, 1, 2, 3, 0xFF, 0xE1, 0, 4, 0x67, 1, 2, 3, 1, 0, 2, 0x68, 4]);
    }

    #[test]
    fn guards_come_and_go() {
        for d in [&[0u8, 0, 0, 0, 0, 1][..], &[0, 0, 3, 0, 0, 3], &[1, 0, 0, 2, 0, 0], &[5, 0, 0, 4]] {
            let g = with_guards(d);
            assert!(g.windows(3).all(|w| !(w[0] == 0 && w[1] == 0 && w[2] < 3)), "{g:?}");
            assert_eq!(without_guards(&g), d);
        }
    }
}
