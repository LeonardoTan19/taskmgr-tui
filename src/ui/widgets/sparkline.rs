/// Scale to the visible peak. Distinguish missing samples from measured zero.
pub fn sparkline(samples: &[Option<u64>]) -> String {
    let peak = samples.iter().flatten().max().copied().unwrap_or(0).max(1);
    samples
        .iter()
        .copied()
        .map(|v| match v {
            None => ' ',
            Some(0) => '·',
            Some(v) => ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█']
                [(u128::from(v) * 7 / u128::from(peak)) as usize],
        })
        .collect()
}

#[test]
fn preserves_gaps_zero_and_large_readings() {
    assert_eq!(sparkline(&[]), "");
    assert_eq!(sparkline(&[None, Some(0)]), " ·");
    assert_eq!(sparkline(&[Some(1), Some(u64::MAX)]), "▁█");
}
