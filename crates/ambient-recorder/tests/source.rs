use ambient_recorder::{
    Error,
    capture::MAX_FRAMES,
    recording::{Source, frame_duration},
};
use chrono::{TimeZone, Utc};

#[test]
fn converters_keep_channels_aligned_through_input_gaps_and_wall_corrections() {
    for rate in [16_000, 44_100, 48_000, 96_000] {
        let mut source = Source::new(f64::from(rate), 2).unwrap();
        let mut batches = Vec::new();
        let base = Utc.with_ymd_and_hms(2026, 10, 14, 1, 0, 0).unwrap();
        let mut persist = |at, pcm: &[Vec<f32>]| {
            assert_eq!(pcm.len(), 3);
            batches.push((at, pcm[0].len()));
            Ok(())
        };
        // The largest block the capture queue delivers is bounded.
        let frames = (rate as usize / 10).min(MAX_FRAMES);
        for offset in [0, 5, 3] {
            source
                .write(
                    base + chrono::Duration::seconds(offset),
                    &vec![0.1; frames * 3],
                    &mut persist,
                )
                .unwrap();
        }
        source.finish(&mut persist).unwrap();
        source.finish(&mut persist).unwrap();
        let total = (frames as f64 * 3. * 48_000. / f64::from(rate)).round() as usize;
        assert_eq!(batches.iter().map(|b| b.1).sum::<usize>(), total);
        let mut output = 0;
        for (index, (at, count)) in batches.iter().enumerate() {
            let input_index = index.min(2);
            let expected = base + chrono::Duration::seconds([0, 5, 3][input_index])
                - frame_duration((frames * input_index) as u64, rate).unwrap()
                + frame_duration(output, 48_000).unwrap();
            assert_eq!(*at, expected, "rate={rate} batch={index}");
            output += *count as u64;
        }
    }
}

#[test]
fn interleaved_channels_are_separated_in_order() {
    let mut source = Source::new(48_000., 2).unwrap();
    let pcm = [0.1, 0.2, 0.3, -0.1, -0.2, -0.3];
    let mut seen = Vec::new();
    source
        .write(Utc::now(), &pcm, |_, pcm| {
            seen = pcm.to_vec();
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, [[0.1, -0.1], [0.2, -0.2], [0.3, -0.3]]);
    for invalid in [vec![0.; 4], vec![0.; (MAX_FRAMES + 1) * 3]] {
        assert!(matches!(
            source.write(Utc::now(), &invalid, |_, _| Ok(())),
            Err(Error::Invalid(_))
        ));
    }
    assert!(matches!(Source::new(48_000., 0), Err(Error::Invalid(_))));
    let failed = source.write(Utc::now(), &pcm, |_, _| Err(Error::Cancelled));
    assert!(matches!(failed, Err(Error::Cancelled)));
}
