//! The worker agent (HM-129 slice a, A1): the build-farm side of the
//! REAPI contract. The agent probes its host's toolchain and SDK trees
//! through the real `hbr-toolchain` probe + fingerprint seams (the same
//! digests the client side rides — HM-99 A2's
//! `hbr.toolchain-fingerprint` / `hbr.sdk-fingerprint` platform
//! properties), advertises them as its platform properties, and refuses
//! any action whose required fingerprint properties disagree with its
//! own — a mismatching worker never executes the action (the pool
//! selector's `HBR-1915` verdict on the client side mirrors this
//! refusal on the worker side, `HBR-1916`).
//!
//! The agent is a decision layer over the real probe edge: one
//! [`WorkerAgent::probe`] per enrollment runs the real
//! [`hbr_toolchain::fingerprint::fingerprint`] walk over the probed
//! [`ToolchainLayout`]; every [`WorkerAgent::accept`] afterwards is a
//! pure property comparison, unit-testable without a host.

use hbr_toolchain::probe::ToolchainLayout;
use hbr_toolchain::{Fingerprints, fingerprint};

use crate::error::{RemoteError, RemoteResult};

/// The platform property names the agent advertises — the same wire
/// constants the client side lowers into the action spec (HM-99 A2), so
/// a runner's required properties and a worker's advertised properties
/// speak one contract by construction.
pub use crate::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};

/// The enrolled worker agent: the toolchain and SDK fingerprints its
/// host was probed with, advertised as platform properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerAgent {
    fingerprints: Fingerprints,
}

impl WorkerAgent {
    /// Enrolls one worker: probes the layout's toolchain and SDK trees
    /// through the real `hbr-toolchain` fingerprint seam (the sorted
    /// digest walk) and stores the digests as the agent's advertised
    /// fingerprints.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WorkerProbe`] (`HBR-1917`) when the walk fails
    /// I/O-wise — a worker whose trees cannot be hashed never enrolls
    /// with a guessed fingerprint.
    pub fn probe(layout: &ToolchainLayout) -> RemoteResult<Self> {
        let fingerprints = fingerprint(layout).map_err(|error| RemoteError::WorkerProbe {
            detail: error.to_string(),
        })?;
        Ok(Self { fingerprints })
    }

    /// Enrolls one worker from already-probed fingerprints (the
    /// enrollment record replay path: the nightly probe posts the
    /// digests, the agent restarts from them without re-walking the
    /// trees).
    #[must_use]
    pub fn from_fingerprints(fingerprints: Fingerprints) -> Self {
        Self { fingerprints }
    }

    /// The fingerprints the agent advertises.
    #[must_use]
    pub fn fingerprints(&self) -> &Fingerprints {
        &self.fingerprints
    }

    /// The platform properties the agent advertises, sorted by name (the
    /// REAPI canonical order): `hbr.sdk-fingerprint` (absent when the
    /// probed layout carried no SDK) and `hbr.toolchain-fingerprint`.
    #[must_use]
    pub fn advertises(&self) -> Vec<(String, String)> {
        let mut properties: Vec<(String, String)> = Vec::new();
        if let Some(sdk) = self.fingerprints.sdk.as_ref() {
            properties.push((PROPERTY_SDK_FINGERPRINT.to_owned(), sdk.clone()));
        }
        properties.push((
            PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
            self.fingerprints.toolchain.clone(),
        ));
        properties.sort();
        properties
    }

    /// The A1 gate: the action's required platform properties must agree
    /// with the agent's advertised fingerprints. A required
    /// `hbr.toolchain-fingerprint` or `hbr.sdk-fingerprint` naming a
    /// different digest (or an SDK requirement on a worker whose probed
    /// layout carried no SDK) refuses typed — the agent never executes
    /// an action for a host it is not. Properties the agent makes no
    /// claim on (any other name) pass through: they are the scheduler's
    /// contract, not the fingerprint gate's.
    ///
    /// # Errors
    ///
    /// [`RemoteError::WorkerFingerprint`] (`HBR-1916`) naming the
    /// offending property with both digests when a fingerprint
    /// requirement disagrees.
    pub fn accept(&self, required: &[(String, String)]) -> RemoteResult<()> {
        for (name, value) in required {
            let advertised = if name == PROPERTY_TOOLCHAIN_FINGERPRINT {
                Some(self.fingerprints.toolchain.as_str())
            } else if name == PROPERTY_SDK_FINGERPRINT {
                self.fingerprints.sdk.as_deref()
            } else {
                // No claim: the agent's fingerprint gate speaks only the
                // two fingerprint properties.
                continue;
            };
            if advertised != Some(value.as_str()) {
                return Err(RemoteError::WorkerFingerprint {
                    detail: format!(
                        "required {name}={value} but the worker advertises {}",
                        advertised.unwrap_or("(no SDK probed)")
                    ),
                });
            }
        }
        Ok(())
    }
}
