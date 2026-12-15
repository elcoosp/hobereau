//! The HM-93 A1 coverage fixture: one function the run exercises and
//! one it never reaches, so the recorded export carries both a fully
//! covered and an uncovered region.

fn covered_path(factor: u32) -> u32 {
    let mut acc = 0u32;
    for step in 0..factor {
        acc += step * 2;
    }
    acc
}

fn uncovered_path(factor: u32) -> u32 {
    let mut acc = 1u32;
    for step in 1..=factor {
        acc *= step;
    }
    acc
}

fn main() {
    let arg = std::env::args().nth(1).and_then(|v| v.parse::<u32>().ok()).unwrap_or(3);
    println!("covered_path({arg}) = {}", covered_path(arg));
}
