//! Extension counters in the stats (decision 0016 open question 4; crs-h5u7).
#![cfg(feature = "ext")]

use std::sync::Arc;

use chisel_core::ext::{Counters, SessionCtx, SessionFacts};
use chisel_core::signal::extension_stats;

fn ctx(counters: &Arc<Counters>) -> SessionCtx {
    SessionCtx::new(1, None, SessionFacts::new(None, 1)).with_counters(counters.clone())
}

/// The stats lines of `extension`; other tests' counters are in the same process.
fn lines_of(extension: &str) -> Vec<String> {
    let prefix = format!("extension {extension}: ");
    let mut lines = extension_stats();
    lines.retain(|l| l.starts_with(&prefix));
    lines
}

#[test]
fn counters_add_up_across_sessions_and_report_by_name() {
    let counters = Counters::register("adds");
    ctx(&counters).counter("frames-in").add(2);
    ctx(&counters).counter("frames-in").add(3);
    ctx(&counters).counter("drops").add(1);
    assert_eq!(lines_of("adds"), ["extension adds: drops=1 frames-in=5"]);
    drop(counters);
    assert!(lines_of("adds").is_empty(), "a server that is gone");
}

#[test]
fn an_extension_has_a_bounded_number_of_well_formed_counters() {
    let counters = Counters::register("bounded");
    let ctx = ctx(&counters);
    ctx.counter("Not A Name\n").add(1);
    assert!(lines_of("bounded").is_empty());
    for n in 0..40 {
        ctx.counter(&format!("c{n:02}")).add(1);
    }
    let line = &lines_of("bounded")[0];
    assert_eq!(line.matches('=').count(), 32, "{line}");
}

/// A context no host gave counters counts to nowhere.
#[test]
fn without_counters_adding_does_nothing() {
    SessionCtx::new(1, None, SessionFacts::new(None, 1))
        .counter("x")
        .add(1);
}
