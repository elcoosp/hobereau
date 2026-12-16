//! The reference server's Prometheus metrics lane (HM-100 A4: "The
//! metrics endpoint reports hit, miss and byte counters (golden
//! scrape)"): sans-IO counters over the real exchange — content hits and
//! misses (every content observation the CAS verbs make), `ActionCache`
//! hits and misses, bytes accepted and bytes served — rendered in the
//! Prometheus 0.0.4 text exposition format the endpoint serves verbatim.
//! The render is deterministic: fixed counter order, integer values, no
//! wall-clock, no host identity (C.3).

/// The counters the metrics lane reports (A4's hit, miss and byte
/// families).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MetricsCounters {
    /// Content blobs answered from the store (CAS verbs: the consult,
    /// the batch read, the `ByteStream` read).
    pub cas_hits: u64,
    /// Content looks the store answered with a miss.
    pub cas_misses: u64,
    /// `ActionCache` entries served.
    pub ac_hits: u64,
    /// `ActionCache` looks answered with a miss.
    pub ac_misses: u64,
    /// Blob bytes accepted into the store (identity-verified puts).
    pub bytes_uploaded: u64,
    /// Blob bytes served out (the fetch lanes).
    pub bytes_served: u64,
}

impl MetricsCounters {
    /// Records one content hit.
    pub fn cas_hit(&mut self, bytes: u64) {
        self.cas_hits += 1;
        self.bytes_served += bytes;
    }

    /// Records one content miss.
    pub fn cas_miss(&mut self) {
        self.cas_misses += 1;
    }

    /// Records one `ActionCache` hit.
    pub fn ac_hit(&mut self) {
        self.ac_hits += 1;
    }

    /// Records one `ActionCache` miss.
    pub fn ac_miss(&mut self) {
        self.ac_misses += 1;
    }

    /// Records bytes accepted into the store.
    pub fn uploaded(&mut self, bytes: u64) {
        self.bytes_uploaded += bytes;
    }
}

/// The Prometheus 0.0.4 text exposition of the counters (the endpoint's
/// body, byte-for-byte what `GET /metrics` serves). Fixed order, so the
/// golden scrape is stable.
#[must_use]
pub fn render_scrape(counters: &MetricsCounters) -> String {
    use std::fmt::Write as _;

    let mut scrape = String::new();
    let line = |scrape: &mut String, name: &str, help: &str, value: u64| {
        let _ = writeln!(scrape, "# HELP {name} {help}.");
        let _ = writeln!(scrape, "# TYPE {name} counter");
        let _ = writeln!(scrape, "{name} {value}");
    };
    line(
        &mut scrape,
        "casproxy_cas_hits_total",
        "Content blobs answered from the store",
        counters.cas_hits,
    );
    line(
        &mut scrape,
        "casproxy_cas_misses_total",
        "Content looks the store answered with a miss",
        counters.cas_misses,
    );
    line(
        &mut scrape,
        "casproxy_ac_hits_total",
        "ActionCache entries served",
        counters.ac_hits,
    );
    line(
        &mut scrape,
        "casproxy_ac_misses_total",
        "ActionCache looks answered with a miss",
        counters.ac_misses,
    );
    line(
        &mut scrape,
        "casproxy_bytes_uploaded_total",
        "Blob bytes accepted into the store",
        counters.bytes_uploaded,
    );
    line(
        &mut scrape,
        "casproxy_bytes_served_total",
        "Blob bytes served out",
        counters.bytes_served,
    );
    scrape
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The render is the fixed-order Prometheus text (the golden scrape's
    /// shape): HELP, TYPE, value per counter, never re-ordered.
    #[test]
    fn the_render_is_the_fixed_prometheus_text() {
        let mut counters = MetricsCounters::default();
        counters.cas_hit(26);
        counters.cas_miss();
        counters.ac_hit();
        counters.uploaded(26);
        let scrape = render_scrape(&counters);
        assert!(
            scrape.starts_with("# HELP casproxy_cas_hits_total Content blobs answered"),
            "the first family rides the CAS hits: {scrape}"
        );
        assert!(scrape.contains("# TYPE casproxy_cas_hits_total counter\n"));
        assert!(scrape.contains("casproxy_cas_hits_total 1\n"));
        assert!(scrape.contains("casproxy_cas_misses_total 1\n"));
        assert!(scrape.contains("casproxy_ac_hits_total 1\n"));
        assert!(scrape.contains("casproxy_ac_misses_total 0\n"));
        assert!(scrape.contains("casproxy_bytes_uploaded_total 26\n"));
        assert!(scrape.contains("casproxy_bytes_served_total 26\n"));
        assert!(
            scrape.ends_with("casproxy_bytes_served_total 26\n"),
            "the byte-served family closes the document"
        );
    }

    /// The zero state renders every family at zero (the golden's anchor
    /// shape) — the endpoint never omits a counter.
    #[test]
    fn the_zero_state_renders_every_family() {
        let scrape = render_scrape(&MetricsCounters::default());
        assert_eq!(scrape.lines().count(), 18, "six families, three lines each");
        assert!(scrape.contains("casproxy_cas_hits_total 0\n"));
    }
}
