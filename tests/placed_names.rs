//! A reader that tells where a loss is holds a place with each member name.

use rdf_jsonld_codec::{DataLoss, JsonLdReader, ReadOptions};

const NODES: usize = 20_000;

/// An item of small members, so that names are most of what is held.
fn document() -> String {
    let nodes: Vec<String> = (0..NODES)
        .map(|n| format!(r#"{{"@id":"urn:n{n}","urn:a":1,"urn:b":2,"urn:c":3}}"#))
        .collect();
    format!(r#"{{"@graph":[{}]}}"#, nodes.join(","))
}

/// The most memory that reading takes, and how many allocations.
fn cost(document: &str, change: impl FnOnce(&mut ReadOptions)) -> (u64, u64) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let scope = iri_rfc3987::Iri::parse("urn:scope").unwrap().into();
    let mut options = ReadOptions::new(scope);
    change(&mut options);
    let mut quads = 0;
    let cost = allocation_counter::measure(|| {
        runtime.block_on(async {
            let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
            while reader.lend_quad().await.unwrap().is_some() {
                quads += 1;
            }
        });
    });
    assert_eq!(quads, 3 * NODES);
    (cost.bytes_max, cost.count_total)
}

#[test]
fn places_take_no_memory_for_each_name() {
    let document = document();
    let (bytes, allocations) = cost(&document, |_| {});
    let refusing = |options: &mut ReadOptions| options.data_loss = DataLoss::Refuse;
    let counting = |options: &mut ReadOptions| options.ignored_indexes = true;
    for (told, count) in [cost(&document, refusing), cost(&document, counting)] {
        assert!(told <= bytes + 4096, "{told} bytes instead of {bytes}");
        assert!(
            count <= allocations + 100,
            "{count} allocations instead of {allocations}"
        );
    }
}
