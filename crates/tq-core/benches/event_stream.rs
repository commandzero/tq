//! Per-event execution, including VM creation, effects, and destruction.
use criterion::{BenchmarkId, Throughput, criterion_group, criterion_main};
use std::hint::black_box;
use tq_core::{
    AnalysisContext, ResolveOptions, Vm, VmLimits, analyze_with_context, parse, resolve,
};
#[path = "../../../benchmarks/micro/support.rs"]
mod support;

fn benchmarks(c: &mut criterion::Criterion) {
    support::validate_small_contract();
    let query = support::verified(parse(support::QUERY));
    let resolved = support::verified(resolve(query, &ResolveOptions::default()));
    let compiled = support::verified(
        analyze_with_context(
            resolved,
            AnalysisContext {
                event_input: true,
                whole_input: false,
                automatic_streaming: false,
            },
        )
        .compile(),
    );
    let plan = support::verified(compiled.event_plan());
    let mut group = c.benchmark_group("event-stream/execute-events");
    for shape in support::SHAPES {
        for size in support::SIZES {
            let fixture = support::Fixture::new(shape, size);
            for class in ["accepted", "rejected", "end", "mixed"] {
                let records: Vec<_> = fixture
                    .records
                    .iter()
                    .filter(|record| {
                        let json = support::verified(record.to_json());
                        let fields =
                            support::verified(json.as_array().ok_or("expected a record array"));
                        match (class, fields.as_slice()) {
                            ("accepted" | "rejected", [path, _]) => {
                                let path = support::verified(
                                    path.as_array().ok_or("expected a path array"),
                                );
                                (path.len() == 1) == (class == "accepted")
                            }
                            ("end", [_]) | ("mixed", _) => true,
                            _ => false,
                        }
                    })
                    .cloned()
                    .collect();
                let mut actual = Vec::new();
                for record in &records {
                    let mut vm = Vm::new_events(&plan, record.clone(), VmLimits::default());
                    crate::support::verified(vm.for_each_result(|value| {
                        actual.push(value);
                        true
                    }));
                    assert_eq!(vm.take_effects(), <[u8; 0]>::default());
                }
                let expected = if class == "accepted" || class == "mixed" {
                    fixture.results.clone()
                } else {
                    Vec::new()
                };
                assert_eq!(actual, expected);
                group.throughput(Throughput::Elements(support::count(records.len())));
                group.bench_function(BenchmarkId::new(format!("{class}/{shape}"), size), |b| {
                    b.iter(|| {
                        for record in &records {
                            let mut vm = Vm::new_events(
                                black_box(&plan),
                                black_box(record.clone()),
                                VmLimits::default(),
                            );
                            crate::support::verified(vm.for_each_result(|value| {
                                black_box(value);
                                true
                            }));
                            black_box(vm.take_effects());
                        }
                    });
                });
            }
        }
    }
    group.finish();
}
criterion_group! { name = benches; config = support::configuration(); targets = benchmarks }
criterion_main!(benches);
