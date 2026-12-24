//! The same bytes and BLAKE3 implementation on both sides of the comparison.
use fastcdc::v2020::FastCDC;
use std::{collections::HashSet, time::Instant};
const MIB: usize = 1 << 20;
fn measure(
    data: &[u8],
    original: &HashSet<blake3::Hash>,
    cdc: bool,
) -> (HashSet<blake3::Hash>, usize) {
    let mut reused = 0;
    let mut catalog = HashSet::new();
    let mut visit = |chunk: &[u8]| {
        let hash = blake3::hash(chunk);
        if original.contains(&hash) {
            reused += chunk.len();
        }
        catalog.insert(hash);
    };
    if cdc {
        for item in FastCDC::new(data, 64 << 10, 256 << 10, MIB) {
            visit(&data[item.offset..item.offset + item.length]);
        }
    } else {
        for chunk in data.chunks(MIB) {
            visit(chunk);
        }
    }
    (catalog, reused)
}
#[test]
#[ignore = "128 MiB CPU and reuse benchmark"]
fn compare_chunking() {
    let mut data = vec![0; 128 * MIB];
    blake3::Hasher::new()
        .update(b"TailSync fixed vs FastCDC")
        .finalize_xof()
        .fill(&mut data);
    let mut bases = vec![];
    for cdc in [false, true] {
        let start = Instant::now();
        let (catalog, _) = measure(&data, &HashSet::new(), cdc);
        println!(
            "cdc={cdc} build={:?} chunks={}",
            start.elapsed(),
            catalog.len()
        );
        bases.push((cdc, catalog));
    }
    data.splice(..0, vec![0; 128 * 1024]);
    for (cdc, base) in bases {
        let start = Instant::now();
        let (_, reused) = measure(&data, &base, cdc);
        println!(
            "cdc={cdc} scan={:?} reused={reused} payload={}",
            start.elapsed(),
            data.len() - reused
        );
        if cdc {
            assert!(reused > 126 * MIB)
        } else {
            assert_eq!(reused, 0)
        }
    }
}
