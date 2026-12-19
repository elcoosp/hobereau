//! HM-35 demo (milestones/HM-35.md deliverable): the lossless `OpenStep`
//! parser end-to-end on Linux with no Apple tools — a realistic `.pbxproj`
//! fixture is parsed into the lossless CST (comments, document order and
//! duplicate keys preserved; parse-then-print byte identity), the header
//! summary and canonical AST view are dumped, the importer lowers the
//! native targets, and the typed limit diagnostics (`HBR-3001`/`HBR-3002`)
//! plus a spanned syntax error (`HBR-0405`) are rendered — the same
//! diagnostics the CLI and editor layers surface.
//!
//! Run with: `cargo run -p hbr-pbxproj --example pbxproj_dump`

use std::collections::BTreeMap;

use hbr_pbxproj::{CstNode, NodeKind, ParseLimits, PbxprojError, PlistValue, parse};

/// A small deterministic `.pbxproj` document: the header comment, the
/// objectVersion 56 form, comments in every trivia position, quoted
/// strings with escapes, a data blob, two native targets with a sources
/// phase, a resources phase, a local dependency and per-config build
/// settings — the shape the importer lowers.
const DOC: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
/* the app target — comments survive in the CST */
		AA0000000000000000000001 = {
			isa = PBXNativeTarget;
			name = "HelloApp";
			productType = "com.apple.product-type.application";
			buildConfigurationList = AA00000000000000000000CL;
			buildPhases = (
				AA00000000000000000000S1,
				AA00000000000000000000R1, /* resources phase */
			);
			dependencies = (
				AA00000000000000000000D1,
			);
		};
		BB0000000000000000000002 = {
			isa = PBXNativeTarget;
			name = "HelloCore";
			productType = "com.apple.product-type.library.static";
		};
		AA00000000000000000000S1 = {
			isa = PBXSourcesBuildPhase;
			files = (
				AA00000000000000000000BF,
			);
		};
		AA00000000000000000000R1 = {
			isa = PBXResourcesBuildPhase;
			files = (
				AA00000000000000000000RB,
			);
		};
		AA00000000000000000000BF = {
			isa = PBXBuildFile;
			fileRef = AA00000000000000000000F1;
			settings = { COMPILER_FLAGS = "-O2 \"release\""; };
		};
		AA00000000000000000000RB = {
			isa = PBXBuildFile;
			fileRef = AA00000000000000000000F2;
		};
		AA00000000000000000000F1 = {
			isa = PBXFileReference;
			path = "src/app/main.swift";
			explicitFileType = <A1B2C3D4E5F6>;
		};
		AA00000000000000000000F2 = {
			isa = PBXFileReference;
			path = "src/app/Assets/logo.png";
		};
		AA00000000000000000000D1 = {
			isa = PBXTargetDependency;
			target = BB0000000000000000000002;
		};
		AA00000000000000000000CL = {
			isa = XCConfigurationList;
			buildConfigurations = (
				AA00000000000000000000C1,
				AA00000000000000000000C2,
			);
		};
		AA00000000000000000000C1 = {
			isa = XCBuildConfiguration;
			name = Debug;
			buildSettings = {
				SDKROOT = macosx;
				MACOSX_DEPLOYMENT_TARGET = "13.0";
				PRODUCT_NAME = "HelloApp";
			};
		};
		AA00000000000000000000C2 = {
			isa = XCBuildConfiguration;
			name = Release;
			buildSettings = {
				SDKROOT = macosx;
				MACOSX_DEPLOYMENT_TARGET = "13.1";
				PRODUCT_NAME = "HelloAppPro";
			};
		};
	};
}
"#;

fn main() {
    println!("== lossless parse ==");
    let cst = parse(DOC, "project.pbxproj", &ParseLimits::default()).expect("the fixture parses");

    // HM-35 A2: the input bytes come back out of the tree.
    let printed = cst.print();
    println!(
        "print() byte-identical: {} ({} bytes)",
        printed == DOC,
        DOC.len()
    );

    // HM-35 scope: "header comment, objectVersion 46-77" — values stay
    // strings; the semantic checks are HM-36's object layer.
    let header = cst.header();
    println!(
        "header: archiveVersion = {:?}, objectVersion = {:?}",
        header.archive_version.as_deref(),
        header.object_version.as_deref()
    );

    // The canonical AST view: sorted keys, data normalized, escapes
    // decoded — what the importer lowers and the goldens pin.
    let ast = cst.to_ast();
    println!(
        "ast root keys: {:?}",
        ast.as_dict()
            .map(|dict| dict.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    );

    // CST statistics: every trivia byte is a recorded node.
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    count_nodes(cst.root(), &mut counts);
    println!("cst nodes: {counts:?}");

    // The importer rides the same parse (native targets lower into the
    // canonical model; unknown product types would fail closed HBR-0408).
    let targets = hbr_pbxproj::import_targets(DOC).expect("targets lower");
    for target in &targets {
        println!(
            "target {} ({}, min macOS {}): sources {:?}",
            target.name, target.product, target.min_os, target.sources
        );
    }

    // Duplicate keys: the CST keeps both entries; the AST view is
    // canonical (last wins).
    let dup = "{ k = first; other = keep; k = second; }";
    let dup_cst = parse(dup, "dup.pbxproj", &ParseLimits::default()).expect("parses");
    let dup_entries = dup_cst
        .root_dict()
        .expect("the root is a dict")
        .children
        .iter()
        .filter(|node| node.kind == NodeKind::DictEntry)
        .count();
    println!(
        "\nduplicate keys: cst entries = {dup_entries}, ast k = {:?}",
        dup_cst
            .to_ast()
            .as_dict()
            .and_then(|dict| dict.get("k"))
            .and_then(PlistValue::as_str)
    );

    println!("\n== typed limit diagnostics ==");
    // HBR-3001: the depth limit is a typed diagnostic, not a stack
    // overflow.
    let deep = format!("{}0{}", "{ l = ".repeat(200), "; }".repeat(200));
    match parse(&deep, "deep.pbxproj", &ParseLimits::default()) {
        Err(error) => dump_diagnostic(&error),
        Ok(_) => panic!("the deep document must hit the depth limit"),
    }

    // HBR-3002: the size limit fires before any scan.
    let tiny = ParseLimits {
        max_size: 16,
        ..ParseLimits::default()
    };
    match parse(DOC, "small.pbxproj", &tiny) {
        Err(error) => dump_diagnostic(&error),
        Ok(_) => panic!("the fixture must exceed a 16-byte limit"),
    }

    println!("\n== spanned parse errors ==");
    // HBR-0405: a broken dictionary entry points at the offending token.
    let broken = "{\n\tkey = value\n}";
    match parse(broken, "broken.pbxproj", &ParseLimits::default()) {
        Err(error) => dump_diagnostic(&error),
        Ok(_) => panic!("the missing ';' must fail"),
    }
}

/// The count of CST nodes per kind.
fn count_nodes(node: &CstNode, counts: &mut BTreeMap<&'static str, usize>) {
    let kind = match node.kind {
        NodeKind::Document => "document",
        NodeKind::Whitespace => "whitespace",
        NodeKind::LineComment => "line_comment",
        NodeKind::BlockComment => "block_comment",
        NodeKind::Dict => "dict",
        NodeKind::DictEntry => "dict_entry",
        NodeKind::Array => "array",
        NodeKind::ArrayItem => "array_item",
        NodeKind::QuotedString => "quoted_string",
        NodeKind::Atom => "atom",
        NodeKind::Data => "data",
        NodeKind::Punct(_) => "punct",
    };
    *counts.entry(kind).or_insert(0) += 1;
    for child in &node.children {
        count_nodes(child, counts);
    }
}

/// Renders one error the way the diagnostics layer surfaces it: code,
/// severity, message, remediation and the primary span.
fn dump_diagnostic(error: &PbxprojError) {
    let diagnostic = error.diagnostic();
    let primary = diagnostic
        .labels()
        .iter()
        .find(|label| label.primary)
        .map(|label| label.span.location())
        .unwrap_or_default();
    println!(
        "  {} [{}]: {}\n    remediation: {}",
        diagnostic.code(),
        primary,
        diagnostic.message(),
        diagnostic.remediation()
    );
}
