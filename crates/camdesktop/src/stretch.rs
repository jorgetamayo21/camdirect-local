pub fn hop_frames(sample_rate: u32) -> usize {
    (sample_rate as usize / 100).max(4)
}

pub fn search_frames(sample_rate: u32) -> usize {
    (sample_rate as usize / 200).max(2)
}

fn hann_fall(index: usize, hop: usize) -> f32 {
    let phase = std::f64::consts::PI * index as f64 / hop.max(1) as f64;
    (0.5 * (1.0 + phase.cos())) as f32
}

pub fn overlap_block(
    previous_second_half: &[[f32; 2]],
    next_first_half: &[[f32; 2]],
    hop: usize,
) -> Vec<[f32; 2]> {
    let mut output = Vec::with_capacity(hop);
    for index in 0..hop {
        let fall = hann_fall(index, hop);
        let rise = 1.0 - fall;
        let previous = previous_second_half.get(index).copied().unwrap_or([0.0; 2]);
        let next = next_first_half.get(index).copied().unwrap_or([0.0; 2]);
        output.push([
            previous[0] * fall + next[0] * rise,
            previous[1] * fall + next[1] * rise,
        ]);
    }
    output
}

pub fn find_best_offset(
    reference: &[[f32; 2]],
    candidates: &[[f32; 2]],
    hop: usize,
    max_offset: usize,
) -> usize {
    let hop = hop.min(reference.len());
    if hop == 0 || candidates.len() < hop {
        return 0;
    }
    let max_offset = max_offset.min(candidates.len().saturating_sub(hop));
    let energy_reference: f64 = reference[..hop]
        .iter()
        .map(|frame| {
            let mono = 0.5 * (frame[0] + frame[1]) as f64;
            mono * mono
        })
        .sum();
    if energy_reference <= f64::EPSILON {
        return 0;
    }
    let center = max_offset / 2;
    let mut scores = Vec::with_capacity(max_offset + 1);
    let mut best_score = f64::NEG_INFINITY;
    for offset in 0..=max_offset {
        let mut dot = 0.0_f64;
        let mut energy_candidate = 0.0_f64;
        for index in 0..hop {
            let reference_frame = reference[index];
            let candidate_frame = candidates[offset + index];
            let reference_mono = 0.5 * (reference_frame[0] + reference_frame[1]) as f64;
            let candidate_mono = 0.5 * (candidate_frame[0] + candidate_frame[1]) as f64;
            dot += reference_mono * candidate_mono;
            energy_candidate += candidate_mono * candidate_mono;
        }
        let score = dot / (energy_candidate + 1e-12).sqrt();
        best_score = best_score.max(score);
        scores.push(score);
    }
    let threshold = best_score - 0.02;
    let mut best_offset = center;
    let mut best_distance = usize::MAX;
    for (offset, score) in scores.into_iter().enumerate() {
        if score >= threshold {
            let distance = offset.abs_diff(center);
            if distance < best_distance {
                best_distance = distance;
                best_offset = offset;
            }
        }
    }
    best_offset
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_signal(frames: usize, frequency: f32, sample_rate: f32) -> Vec<[f32; 2]> {
        (0..frames)
            .map(|index| {
                let value =
                    (2.0 * std::f32::consts::PI * frequency * index as f32 / sample_rate).sin();
                [value, value]
            })
            .collect()
    }

    #[test]
    fn overlap_keeps_constant_signal() {
        let previous = vec![[0.5_f32; 2]; 100];
        let next = vec![[0.5_f32; 2]; 100];
        let output = overlap_block(&previous, &next, 100);
        for frame in output {
            assert!((frame[0] - 0.5).abs() < 1e-5);
            assert!((frame[1] - 0.5).abs() < 1e-5);
        }
    }

    #[test]
    fn finds_known_alignment_offset() {
        let hop = 128;
        let reference = sine_signal(hop, 440.0, 44_100.0);
        let mut candidates = vec![[0.0_f32; 2]; hop + 32];
        let expected = 7;
        candidates[expected..expected + hop].copy_from_slice(&reference);
        let offset = find_best_offset(&reference, &candidates, hop, 32);
        assert_eq!(offset, expected);
    }
}
