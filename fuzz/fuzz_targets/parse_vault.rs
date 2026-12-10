#![no_main]

use libfuzzer_sys::fuzz_target;

// The vault parser and the recovery-key parser take untrusted input: a file
// someone may have edited, and text a person types. The parser reads formats
// v1 and v2; each input is also tried with the magic and version field set
// to each, so the fuzzer reaches both layouts without first guessing them.
fuzz_target!(|data: &[u8]| {
    let _ = salted_core::testing::parse_vault(data);
    for version in [1u16, 2] {
        let mut file = b"SALTCELR".to_vec();
        file.extend_from_slice(&version.to_le_bytes());
        file.extend_from_slice(data);
        let _ = salted_core::testing::parse_vault(&file);
    }
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = salted_core::testing::parse_recovery(text);
    }
});
