//! The [`Ld64Linker`] (docs/ARCHITECTURE.md §5.5): Apple's classic linker
//! located under the developer dir, driven with ld64-shaped argv through
//! the §5.4 [`ToolDriver`](hbr_toolchain::ToolDriver) seam.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_fixtures::FixtureSet;
use hbr_toolchain::ToolDriver;

use crate::linker::{LinkOutput, Linker, LinkerCaps, LinkerId, link_request, probe_linker};
use crate::request::LinkRequest;
use hbr_diag::Diagnostic;

/// Apple `ld64`, located per §5.5:
/// `<DEVELOPER_DIR>/Toolchains/XcodeDefault.xctoolchain/usr/bin/ld`.
pub struct Ld64Linker {
    ld_path: PathBuf,
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

impl Ld64Linker {
    /// Builds the linker over an explicit ld path.
    #[must_use]
    pub fn new(ld_path: PathBuf, root: PathBuf, driver: Arc<dyn ToolDriver>) -> Self {
        Ld64Linker {
            ld_path,
            root,
            driver,
        }
    }

    /// Builds the linker from a developer dir (§5.5 layout).
    #[must_use]
    pub fn from_developer_dir(
        developer_dir: &Path,
        root: PathBuf,
        driver: Arc<dyn ToolDriver>,
    ) -> Self {
        let ld_path = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
        Ld64Linker::new(ld_path, root, driver)
    }

    /// The ld path this linker drives.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.ld_path
    }
}

impl Linker for Ld64Linker {
    fn id(&self) -> LinkerId {
        LinkerId::Ld64
    }

    fn probe(&self, fx: &FixtureSet) -> Result<LinkerCaps, Diagnostic> {
        probe_linker(
            LinkerId::Ld64,
            &self.ld_path,
            &[self.ld_path.display().to_string(), "-V".to_owned()],
            &self.root,
            &*self.driver,
            fx,
        )
    }

    fn link(&self, req: &LinkRequest) -> Result<LinkOutput, Diagnostic> {
        link_request(&self.ld_path, req, &self.root, &*self.driver)
    }
}
