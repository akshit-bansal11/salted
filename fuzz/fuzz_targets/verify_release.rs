#![no_main]

use libfuzzer_sys::fuzz_target;

// A downloaded signature file is untrusted input. The first two bytes pick
// where the rest splits into public key and signature.
fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let split = usize::from(u16::from_le_bytes(*head)) % (rest.len() + 1);
    let (public, signature) = rest.split_at(split);
    let _ = salted_core::testing::verify_release(public, b"SHA512SUMS", signature);
});
