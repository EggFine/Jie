/// Tells a text of the interface from all others (FNV-1a). The build script has it too.
pub(crate) fn ja_key(zh: &str, en: &str) -> u32 {
    zh.bytes().chain([0]).chain(en.bytes()).fold(0x811C_9DC5, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}
