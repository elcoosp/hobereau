//! Runnable demo of the HM-105 capability (uses fakes on Linux): the
//! recorded clang/swiftc/ld captures are parsed, deduped across three
//! compilation units, checked against the warnings baseline ratchet and
//! matched against the recorded tbd export index for framework
//! suggestions.
//!
//! Run it with: `cargo run -p hbr-tui --example diag_render_swift`

use hbr_diag::{parse_text_diagnostics, parse_undefined_symbols};
use hbr_tui::{
    check_ratchet, dedupe, parse_baseline, parse_tbd_index, render_baseline, render_counted,
    render_suggestions, warning_keys,
};

const CLANG_RECORD: &str = "\
/Users/demo/Sources/Render/Tiles.c:12:5: error: use of undeclared identifier 'setColor'
    setColor(view, .red);
    ^~~~~~~~
    tintColor
/Users/demo/Sources/Render/Tiles.c:12:5: note: did you mean 'tintColor'?
/Users/demo/Sources/Render/Tiles.c:15:9: warning: unused variable 'index' [-Wunused-variable]
    int index = row;
        ^
";
const SWIFTC_RECORD: &str = "\
/Users/demo/Sources/App/ViewModel.swift:7:16: error: use of unresolved identifier 'sharde'
    let count = sharde().count
            ^~~~~~
/Users/demo/Sources/App/ViewModel.swift:7:16: note: did you mean 'shared'?
";
const LD_RECORD: &str = "\
Undefined symbols for architecture arm64:
  \"_OBJC_CLASS_$_DateFormatter\", referenced from:
      -[FlightViewModel render] in FlightViewModel.o
  \"_CGColorSpaceCreate\", referenced from:
      -[FlightViewModel paint] in FlightViewModel.o
ld: symbol(s) not found for architecture arm64
clang: error: linker command failed with exit code 1 (use -v to see invocation)
";
const COREGRAPHICS_TBD: &str = "\
--- !tapi-tbd-v3
archs:           [ arm64 ]
platform:        ios
install-name:    /System/Library/Frameworks/CoreGraphics.framework/CoreGraphics
exports:
  - archs:           [ arm64 ]
    symbols:         [ _CGColorCreate, _CGColorSpaceCreateDeviceRGB, _CGRectZero ]
    objc-classes:    [ ]
";
const FOUNDATION_TBD: &str = "\
--- !tapi-tbd-v3
archs:           [ arm64 ]
platform:        ios
install-name:    /System/Library/Frameworks/Foundation.framework/Foundation
exports:
  - archs:           [ arm64 ]
    symbols:
      - _NSLog
    objc-classes:    [ NSDateFormatter, NSFormatter, NSObject ]
";

fn main() {
    // The parsers: the recorded tool text becomes registry-shaped
    // diagnostics with exact spans, notes and fix-its.
    let clang = parse_text_diagnostics(CLANG_RECORD).expect("the clang record reads");
    let swiftc = parse_text_diagnostics(SWIFTC_RECORD).expect("the swiftc record reads");

    // A2: the same record compiled into three TUs dedupes with counts.
    let streams = vec![clang.clone(), swiftc.clone(), clang.clone()];
    let counted = dedupe(&streams);
    println!("=== deduped across TUs (A2) ===");
    print!("{}", render_counted(&counted));

    // A4: the warnings baseline ratchet.
    let keys: Vec<String> = streams
        .iter()
        .flat_map(|stream| warning_keys(stream))
        .collect();
    let baseline = parse_baseline(&render_baseline(&keys)).expect("the rendered baseline reads");
    let outcome = check_ratchet(&keys, &baseline);
    println!("=== the ratchet (A4) ===");
    println!(
        "total {} — carried {} — new {} (passes: {})",
        outcome.total,
        outcome.carried,
        outcome.new_warnings.len(),
        outcome.passes(),
    );

    // A3: the undefined symbols meet the recorded tbd index.
    let index = parse_tbd_index(&[COREGRAPHICS_TBD, FOUNDATION_TBD]).expect("the stubs read");
    let undefined = parse_undefined_symbols(LD_RECORD).expect("the ld block reads");
    println!("=== framework suggestions (A3) ===");
    print!("{}", render_suggestions(&undefined.symbols, &index));
}
