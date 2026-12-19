//! The HM-66 platform-model demo (runnable on Linux; pure data): the
//! derivation table over every admitted destination, a universal
//! destination plan with its single lipo merge, the `ONLY_ACTIVE_ARCH`
//! collapse, and the per-edge platform filters.
//!
//! ```text
//! cargo run -p hbr-model --example platform_matrix
//! ```

use std::collections::BTreeMap;

use hbr_model::{Arch, Dependency, DependencyKind, Destination, Environment, Platform};

fn main() {
    // 1. The derivation table: one row per admitted (Platform,
    //    Environment) pair; every column derives from the one value.
    println!("== derivation table (HM-66 A1) ==");
    for platform in Platform::ALL {
        for environment in platform.environments() {
            let destination = Destination::new(platform, *environment)
                .expect("admitted platform/environment pair");
            let first = destination.archs()[0];
            println!(
                "{:<9} {:<10} sdk={:<18} linker={:<18} target={:<26} archs={}",
                platform,
                environment,
                destination.sdk_name(),
                destination.linker_platform_name(),
                destination.triple(first, "13.0"),
                destination
                    .archs()
                    .iter()
                    .map(|arch| arch.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }

    // 2. A universal macOS plan: two per-arch actions, one lipo merge.
    println!("\n== universal plan (HM-66 A2) ==");
    let macos = Destination::new(Platform::MacOs, Environment::Device).expect("macos");
    let archs = macos
        .select_archs(&[Arch::Arm64, Arch::X86_64], None)
        .expect("both archs admitted");
    let plan = macos
        .plan(&archs, "13.0", "build/bin/App")
        .expect("the plan builds");
    for action in &plan.archs {
        println!(
            "action {} -> {} (linker {}, setting {})",
            action.arch,
            action.output,
            action.linker_platform_name,
            action.deployment_target_setting
        );
    }
    let lipo = plan.lipo.as_ref().expect("multi-arch plans merge");
    println!("lipo {} <- {}", lipo.output, lipo.inputs.join(" "));

    // 3. ONLY_ACTIVE_ARCH collapses the same destination to one action
    //    and no merge.
    let active = macos
        .select_archs(&[Arch::Arm64, Arch::X86_64], Some(Arch::Arm64))
        .expect("the active arch is admitted");
    let only_active = macos
        .plan(&active, "13.0", "build/bin/App")
        .expect("the plan builds");
    println!(
        "ONLY_ACTIVE_ARCH -> {} action(s), lipo={}",
        only_active.archs.len(),
        only_active.lipo.is_some()
    );

    // 4. Unsupported combinations refuse typed at planning time (A4),
    //    never as a late link failure.
    println!("\n== typed refusals (HM-66 A4) ==");
    let ios = Destination::new(Platform::Ios, Environment::Device).expect("ios");
    match ios.select_archs(&[Arch::Arm64_32], None) {
        Err(error) => println!(
            "{} {}",
            error.diagnostic().code(),
            error.diagnostic().message()
        ),
        Ok(_) => unreachable!("arm64_32 is not an iOS arch"),
    }

    // 5. Per-edge platform filters include and exclude per target
    //    platform (A3).
    println!("\n== dependency platform filters (HM-66 A3) ==");
    let filter = Dependency::platform_filter(&["ios", "macos"]).expect("the filter names resolve");
    let mut edge = Dependency::from_kind(DependencyKind::Framework, "SharedKit");
    edge.platforms = filter;
    for platform in Platform::ALL {
        println!(
            "SharedKit applies to {platform}: {}",
            edge.applies_to(platform)
        );
    }

    // 6. SUPPORTED_PLATFORMS and the SDK platform directory per platform
    //    (the SDKROOT=auto discovery key).
    println!("\n== SUPPORTED_PLATFORMS / SDK platform dir ==");
    let mut supported: BTreeMap<String, String> = BTreeMap::new();
    for platform in Platform::ALL {
        supported.insert(
            platform.to_string(),
            format!(
                "{} ({})",
                platform.supported_platforms().join(" "),
                platform.sdk_platform_dir()
            ),
        );
    }
    for (platform, line) in &supported {
        println!("{platform:<9} {line}");
    }
}
