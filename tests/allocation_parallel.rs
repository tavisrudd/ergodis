#![cfg(feature = "parallel")]
use ergodis::allocation_surface::AllocationSource;
#[test]
#[ignore]
fn profile() {
    let families: Vec<_> = (0..192)
        .map(|j| {
            vec![
                vec![1 + j % 7, 0],
                vec![0, 1 + j % 5],
                vec![1 + j % 3, 1 + j % 4],
            ]
        })
        .collect();
    let mode = std::env::var("ALLOCATION_LAYOUT").unwrap_or_else(|_| "budget".into());
    let mut choices = vec![u32::MAX; 192];
    let workers: usize = std::env::var("ALLOCATION_THREADS")
        .unwrap_or_else(|_| "0".into())
        .parse()
        .unwrap();
    let pool = (workers > 0).then(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap()
    });
    if let Some(pool) = &pool {
        pool.broadcast(|_| ());
    }
    let mut run = || {
        let now = std::time::Instant::now();
        let (answer, transitions) = if mode == "count" {
            let mut table = AllocationSource::new(&families, 2)
                .unwrap()
                .count_surface(&[384, 384])
                .unwrap();
            if workers > 0 {
                let mut scratch = table.parallel_workspace();
                table.advance_build_parallel(192, &mut scratch);
            } else {
                table.advance_build(192);
            }
            (
                table.query(&[384, 384], &mut choices).unwrap(),
                table.transitions(),
            )
        } else {
            let mut table = AllocationSource::new(&families, 2)
                .unwrap()
                .surface(&[384, 384])
                .unwrap();
            if workers > 0 {
                let mut scratch = table.parallel_workspace();
                table.advance_build_parallel(192, &mut scratch);
            } else {
                table.advance_build(192);
            }
            (
                table.query(&[384, 384], &mut choices).unwrap(),
                table.transitions(),
            )
        };
        println!(
            "layout={mode} ms={} answer={answer} transitions={transitions} witness={}",
            now.elapsed().as_secs_f64() * 1000.,
            choices.iter().map(|x| *x as u64).sum::<u64>()
        );
    };
    if let Some(pool) = pool {
        pool.install(run);
    } else {
        run();
    }
}
